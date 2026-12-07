//! Per-run and global state event bus for push streaming without polling storms.
//!
//! Replaces the single global `Notify` waiter (which suffered from both
//! thundering-herd wakeups and a missed-notification window before `select!`)
//! with per-run `broadcast` channels plus a global domain invalidation channel.

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    sync::{
        Mutex,
        atomic::{AtomicU64, Ordering},
    },
};
use tokio::sync::{Notify, broadcast};

const RUN_CHANNEL_CAPACITY: usize = 256;
const GLOBAL_CHANNEL_CAPACITY: usize = 512;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct EventBusMetrics {
    pub published_global_events: u64,
    pub published_run_events: u64,
    pub active_run_channels: usize,
    pub global_subscribers: usize,
}

pub struct EventBus {
    runs: Mutex<HashMap<String, broadcast::Sender<Value>>>,
    global: broadcast::Sender<Value>,
    queue_wake: Notify,
    global_seq: AtomicU64,
    run_events: AtomicU64,
}

impl Default for EventBus {
    fn default() -> Self {
        let (global, _) = broadcast::channel(GLOBAL_CHANNEL_CAPACITY);
        Self {
            runs: Mutex::new(HashMap::new()),
            global,
            queue_wake: Notify::new(),
            global_seq: AtomicU64::new(0),
            run_events: AtomicU64::new(0),
        }
    }
}

impl EventBus {
    /// Subscribe to live events for a specific run.
    ///
    /// Callers MUST invoke this before reading catch-up events from SQLite and
    /// deduplicate by `event["seq"] > last_seq` so no events are lost between
    /// the database snapshot and live delivery.
    pub fn subscribe_run(&self, rid: &str) -> broadcast::Receiver<Value> {
        let mut guard = self
            .runs
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard
            .entry(rid.to_owned())
            .or_insert_with(|| broadcast::channel(RUN_CHANNEL_CAPACITY).0)
            .subscribe()
    }

    /// Publish a persisted run event to active subscribers for `rid`.
    pub fn publish_run_event(&self, rid: &str, event: Value) {
        self.run_events.fetch_add(1, Ordering::Relaxed);
        let kind = event["kind"].as_str().unwrap_or("").to_owned();
        let thread_id = event["thread_id"].as_str().map(str::to_owned);
        let terminal = kind == "run_complete";
        tracing::trace!(run_id = %rid, kind = %kind, terminal, "event_bus publish_run_event");
        {
            let mut guard = self
                .runs
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if let Some(sender) = guard.get(rid) {
                let _ = sender.send(event);
            }
            if terminal {
                guard.remove(rid);
            }
        }
        if terminal {
            self.publish_domain("runs_changed", Some(rid));
            if let Some(tid) = thread_id.as_deref() {
                self.publish_domain("threads_changed", Some(tid));
            }
            self.queue_wake.notify_one();
        } else if matches!(
            kind.as_str(),
            "approval_required"
                | "user_question_required"
                | "mcp_elicitation_required"
                | "mcp_elicitation_resolved"
        ) {
            self.publish_domain("attention_changed", Some(rid));
        }
    }

    /// Close and drop the per-run channel once a run task has fully exited.
    pub fn close_run(&self, rid: &str) {
        {
            let mut guard = self
                .runs
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            guard.remove(rid);
        }
        self.publish_domain("runs_changed", Some(rid));
        self.queue_wake.notify_one();
    }

    /// Broadcast a lightweight global state-change notice for push subscribers.
    pub fn publish_domain(&self, topic: &str, entity_id: Option<&str>) {
        let seq = self.global_seq.fetch_add(1, Ordering::Relaxed) + 1;
        tracing::trace!(seq, topic, entity_id = ?entity_id, "event_bus publish_domain");
        let _ = self.global.send(json!({
            "seq": seq,
            "kind": topic,
            "entity_id": entity_id,
            "at": codex_workbench_types::now(),
        }));
        if matches!(topic, "queue_changed" | "runs_changed") {
            self.queue_wake.notify_one();
        }
    }

    /// Subscribe to global domain invalidation events (`/api/events/stream`).
    pub fn subscribe_global(&self) -> broadcast::Receiver<Value> {
        self.global.subscribe()
    }

    /// Snapshot live event bus throughput and subscriber counts.
    pub fn metrics(&self) -> EventBusMetrics {
        EventBusMetrics {
            published_global_events: self.global_seq.load(Ordering::Relaxed),
            published_run_events: self.run_events.load(Ordering::Relaxed),
            active_run_channels: self.active_run_channels(),
            global_subscribers: self.global.receiver_count(),
        }
    }

    /// Future that resolves when queued user inputs or run completions may allow
    /// the background queue dispatcher to advance immediately.
    pub fn queue_notified(&self) -> tokio::sync::futures::Notified<'_> {
        self.queue_wake.notified()
    }

    pub fn active_run_channels(&self) -> usize {
        self.runs
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn per_run_delivery_is_isolated_and_cleans_up_on_terminal_event() {
        let bus = EventBus::default();
        let mut rx_a = bus.subscribe_run("run-a");
        let mut rx_b = bus.subscribe_run("run-b");
        let mut global = bus.subscribe_global();

        bus.publish_run_event("run-a", json!({"kind":"status","seq":0,"run_id":"run-a"}));
        assert_eq!(rx_a.recv().await.unwrap()["seq"], 0);
        assert!(rx_b.try_recv().is_err());

        bus.publish_run_event(
            "run-a",
            json!({"kind":"run_complete","seq":1,"run_id":"run-a","thread_id":"t-1"}),
        );
        assert_eq!(rx_a.recv().await.unwrap()["kind"], "run_complete");
        assert_eq!(bus.active_run_channels(), 1);

        let g1 = global.recv().await.unwrap();
        assert_eq!(g1["kind"], "runs_changed");
        assert_eq!(g1["entity_id"], "run-a");

        let g2 = global.recv().await.unwrap();
        assert_eq!(g2["kind"], "threads_changed");
        assert_eq!(g2["entity_id"], "t-1");
    }
}

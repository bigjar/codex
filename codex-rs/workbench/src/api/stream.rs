//! Push-based NDJSON event streaming for individual runs and global state changes.
//!
//! Run streams subscribe to [`crate::events::EventBus`] *before* reading durable
//! catch-up events from SQLite, eliminating missed notifications and 250ms DB
//! polling loops while preserving exact sequence ordering and `Lagged` recovery.

use crate::Workbench;
use axum::{
    body::{Body, Bytes},
    http::header,
    response::{IntoResponse, Response},
};
use serde_json::{Value, json};
use std::{sync::Arc, time::Duration};
use tokio::sync::broadcast;

const RUN_HEARTBEAT_INTERVAL: Duration = Duration::from_secs(10);
const GLOBAL_HEARTBEAT_INTERVAL: Duration = Duration::from_secs(15);

struct RunStreamState {
    app: Arc<Workbench>,
    rid: String,
    after: i64,
    rx: broadcast::Receiver<Value>,
    needs_db_sync: bool,
    done: bool,
}

fn format_events(events: &[Value], after: &mut i64) -> (String, bool) {
    let mut lines = String::new();
    let mut terminal = false;
    for event in events {
        if let Some(seq) = event["seq"].as_i64() {
            if seq <= *after {
                continue;
            }
            *after = seq;
        }
        if event["kind"] == "run_complete" {
            terminal = true;
        }
        lines.push_str(&format!("{event}\n"));
    }
    (lines, terminal)
}

pub fn stream(app: Arc<Workbench>, rid: &str, after: i64) -> Response {
    // Subscribe BEFORE any DB query so no event emitted concurrently can be missed.
    let rx = app.runtime.events.subscribe_run(rid);
    let initial = RunStreamState {
        app,
        rid: rid.to_string(),
        after,
        rx,
        needs_db_sync: true,
        done: false,
    };

    let body_stream = futures::stream::unfold(initial, |mut state| async move {
        if state.done {
            return None;
        }
        loop {
            if state.needs_db_sync {
                state.needs_db_sync = false;
                let events = state
                    .app
                    .store
                    .events_async(state.rid.clone(), state.after)
                    .await
                    .unwrap_or_default();
                if !events.is_empty() {
                    let (lines, terminal) = format_events(&events, &mut state.after);
                    if !lines.is_empty() {
                        state.done = terminal;
                        return Some((Ok::<Bytes, std::io::Error>(Bytes::from(lines)), state));
                    }
                }
                let still_active = state
                    .app
                    .store
                    .run_async(state.rid.clone())
                    .await
                    .ok()
                    .is_some_and(|r| matches!(r["status"].as_str(), Some("running" | "waiting")));
                if !still_active {
                    return None;
                }
            }

            match tokio::time::timeout(RUN_HEARTBEAT_INTERVAL, state.rx.recv()).await {
                Ok(Ok(event)) => {
                    let (lines, terminal) = format_events(&[event], &mut state.after);
                    if !lines.is_empty() {
                        state.done = terminal;
                        return Some((Ok::<Bytes, std::io::Error>(Bytes::from(lines)), state));
                    }
                }
                Ok(Err(broadcast::error::RecvError::Lagged(_))) => {
                    // Catch up durably from SQLite without dropping any event.
                    state.needs_db_sync = true;
                }
                Ok(Err(broadcast::error::RecvError::Closed)) => {
                    // Perform one final DB read to flush any terminal event written
                    // right before the channel closed, then terminate cleanly.
                    let events = state
                        .app
                        .store
                        .events_async(state.rid.clone(), state.after)
                        .await
                        .unwrap_or_default();
                    let (lines, _) = format_events(&events, &mut state.after);
                    if !lines.is_empty() {
                        state.done = true;
                        return Some((Ok::<Bytes, std::io::Error>(Bytes::from(lines)), state));
                    }
                    return None;
                }
                Err(_) => {
                    // Check if the run terminated without an active sender (e.g.
                    // external store finish) before emitting a heartbeat.
                    let still_active = state
                        .app
                        .store
                        .run_async(state.rid.clone())
                        .await
                        .ok()
                        .is_some_and(|r| {
                            matches!(r["status"].as_str(), Some("running" | "waiting"))
                        });
                    if !still_active {
                        state.needs_db_sync = true;
                        continue;
                    }
                    return Some((
                        Ok::<Bytes, std::io::Error>(Bytes::from(
                            "{\"kind\":\"stream_heartbeat\"}\n",
                        )),
                        state,
                    ));
                }
            }
        }
    });

    (
        [
            (header::CONTENT_TYPE, "application/x-ndjson"),
            (header::CACHE_CONTROL, "no-cache"),
        ],
        Body::from_stream(body_stream),
    )
        .into_response()
}

/// Global domain state invalidation stream (`GET /api/events/stream`).
///
/// Allows web and desktop clients to subscribe to real-time thread, run, queue,
/// project, schedule, and attention change notices instead of high-frequency polling.
pub fn global_stream(app: Arc<Workbench>) -> Response {
    let rx = app.runtime.events.subscribe_global();
    let initial = (rx, true);

    let body_stream = futures::stream::unfold(initial, |(mut rx, send_hello)| async move {
        if send_hello {
            let hello = format!(
                "{}\n",
                json!({"kind":"connected","seq":0,"at":crate::types::now()})
            );
            return Some((Ok::<Bytes, std::io::Error>(Bytes::from(hello)), (rx, false)));
        }
        match tokio::time::timeout(GLOBAL_HEARTBEAT_INTERVAL, rx.recv()).await {
            Ok(Ok(event)) => Some((
                Ok::<Bytes, std::io::Error>(Bytes::from(format!("{event}\n"))),
                (rx, false),
            )),
            Ok(Err(broadcast::error::RecvError::Lagged(skipped))) => {
                let notice = format!(
                    "{}\n",
                    json!({"kind":"resync_required","skipped":skipped,"at":crate::types::now()})
                );
                Some((
                    Ok::<Bytes, std::io::Error>(Bytes::from(notice)),
                    (rx, false),
                ))
            }
            Ok(Err(broadcast::error::RecvError::Closed)) => None,
            Err(_) => Some((
                Ok::<Bytes, std::io::Error>(Bytes::from("{\"kind\":\"stream_heartbeat\"}\n")),
                (rx, false),
            )),
        }
    });

    (
        [
            (header::CONTENT_TYPE, "application/x-ndjson"),
            (header::CACHE_CONTROL, "no-cache"),
        ],
        Body::from_stream(body_stream),
    )
        .into_response()
}

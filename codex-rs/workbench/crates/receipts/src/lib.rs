//! Shared fail-closed idempotent operation receipt state machine.
//!
//! Side-effecting workbench workflows (external editor launches, native plugin
//! mutations, remote handoffs, worktree operations, and thread deletions) share
//! the same durability invariants:
//! - Same operation ID with different payload fingerprint is rejected (`Conflict`).
//! - State transitions are persisted atomically via SQLite CAS (`compare_and_put`).
//! - Cold-start in-flight (`preparing` / `executing`) receipts from a prior
//!   process generation fail closed into `unknown` and are NEVER replayed.
//! - Rotating an epoch invalidates stale replays while retaining `unknown`
//!   receipts until explicitly reconciled.

use anyhow::{Result, ensure};
use codex_workbench_error::AppError;
use codex_workbench_store::Store;
use codex_workbench_types::{now, sha};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ReceiptStatus {
    Preparing,
    Executing,
    Succeeded,
    Failed,
    Unknown,
    Reconciled,
}

impl ReceiptStatus {
    pub fn is_in_flight(self) -> bool {
        matches!(self, Self::Preparing | Self::Executing)
    }

    pub fn is_terminal(self) -> bool {
        matches!(self, Self::Succeeded | Self::Failed | Self::Reconciled)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct OperationReceipt {
    pub id: String,
    pub domain: String,
    pub epoch: u64,
    pub generation: String,
    pub fingerprint: String,
    pub status: ReceiptStatus,
    #[serde(default)]
    pub payload: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub outcome: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, PartialEq)]
pub enum BeginOutcome {
    /// Caller won the CAS insert and owns executing this operation.
    Started(OperationReceipt),
    /// An existing receipt with matching fingerprint already exists; caller must
    /// inspect its status and MUST NOT replay side effects.
    Existing(OperationReceipt),
}

/// CAS-backed durable ledger for a specific side-effecting operation domain.
#[derive(Clone)]
pub struct ReceiptLedger {
    store: Store,
    domain: String,
    entity_kind: String,
    epoch_entity_id: String,
    generation: String,
}

impl ReceiptLedger {
    pub fn new(store: Store, domain: impl Into<String>, generation: impl Into<String>) -> Self {
        let domain = domain.into();
        let entity_kind = format!("receipt:{domain}");
        let epoch_entity_id = format!("receipt_epoch:{domain}");
        Self {
            store,
            domain,
            entity_kind,
            epoch_entity_id,
            generation: generation.into(),
        }
    }

    pub fn fingerprint(payload: &Value) -> Result<String> {
        Ok(sha(&serde_json::to_vec(payload)?))
    }

    pub fn current_epoch(&self) -> Result<u64> {
        Ok(self
            .store
            .entity("receipt_meta", &self.epoch_entity_id)?
            .and_then(|v| v["epoch"].as_u64())
            .unwrap_or(1))
    }

    /// Increment the domain epoch and prune confirmed terminal receipts from
    /// prior epochs while preserving any `unknown` or in-flight receipts so
    /// uncertain side effects can never be laundered or replayed.
    pub fn rotate_epoch(&self) -> Result<u64> {
        let current = self.store.entity("receipt_meta", &self.epoch_entity_id)?;
        let current_epoch = current
            .as_ref()
            .and_then(|v| v["epoch"].as_u64())
            .unwrap_or(1);
        let next_epoch = current_epoch.saturating_add(1);
        let next_meta = json!({
            "id": self.epoch_entity_id,
            "domain": self.domain,
            "epoch": next_epoch,
            "updated_at": now(),
        });
        let ok = match current.as_ref() {
            Some(prev) => self.store.compare_and_put(
                "receipt_meta",
                &self.epoch_entity_id,
                prev,
                &next_meta,
            )?,
            None => {
                self.store
                    .insert_if_absent("receipt_meta", &self.epoch_entity_id, &next_meta)?
            }
        };
        ensure!(ok, AppError::conflict("纪元更新并发冲突，请重试"));

        let all = self.list()?;
        for receipt in all {
            if receipt.epoch < next_epoch && receipt.status.is_terminal() {
                let _ = self.store.delete(&self.entity_kind, &receipt.id);
            }
        }
        tracing::info!(domain = %self.domain, epoch = next_epoch, "receipt epoch rotated");
        Ok(next_epoch)
    }

    pub fn get(&self, id: &str) -> Result<Option<OperationReceipt>> {
        self.store
            .entity(&self.entity_kind, id)?
            .map(|raw| Ok(serde_json::from_value(raw)?))
            .transpose()
    }

    pub fn list(&self) -> Result<Vec<OperationReceipt>> {
        self.store
            .entities(&self.entity_kind)?
            .into_iter()
            .map(|raw| Ok(serde_json::from_value(raw)?))
            .collect()
    }

    /// Atomically claim `id` in `preparing` status, or return an existing receipt.
    pub fn begin(&self, id: &str, payload: Value) -> Result<BeginOutcome> {
        ensure!(
            !id.trim().is_empty(),
            AppError::bad_request("操作标识不能为空")
        );
        let fingerprint = Self::fingerprint(&payload)?;
        let epoch = self.current_epoch()?;
        let timestamp = now();
        let candidate = OperationReceipt {
            id: id.to_owned(),
            domain: self.domain.clone(),
            epoch,
            generation: self.generation.clone(),
            fingerprint: fingerprint.clone(),
            status: ReceiptStatus::Preparing,
            payload,
            outcome: None,
            error: None,
            created_at: timestamp.clone(),
            updated_at: timestamp,
        };
        let candidate_val = serde_json::to_value(&candidate)?;
        if self
            .store
            .insert_if_absent(&self.entity_kind, id, &candidate_val)?
        {
            tracing::debug!(domain = %self.domain, operation_id = %id, epoch, "receipt started");
            return Ok(BeginOutcome::Started(candidate));
        }

        let existing = self
            .get(id)?
            .ok_or_else(|| AppError::conflict("操作记录并发变更，请重试"))?;
        if existing.fingerprint != fingerprint {
            return Err(AppError::conflict("相同操作标识的请求内容不一致，拒绝执行").into());
        }
        if existing.epoch < epoch && existing.status != ReceiptStatus::Unknown {
            return Err(AppError::conflict("操作属于历史纪元，禁止重放").into());
        }
        if existing.status.is_in_flight() && existing.generation != self.generation {
            let sealed = self.transition(
                &existing,
                ReceiptStatus::Unknown,
                None,
                Some("进程重启后原操作结果未知，禁止自动重放".to_owned()),
            )?;
            return Ok(BeginOutcome::Existing(sealed));
        }
        Ok(BeginOutcome::Existing(existing))
    }

    pub fn mark_executing(&self, receipt: &OperationReceipt) -> Result<OperationReceipt> {
        ensure!(
            receipt.status == ReceiptStatus::Preparing,
            AppError::conflict("仅 preparing 状态的收据可进入 executing")
        );
        self.transition(receipt, ReceiptStatus::Executing, None, None)
    }

    pub fn complete_succeeded(
        &self,
        receipt: &OperationReceipt,
        outcome: Value,
    ) -> Result<OperationReceipt> {
        ensure!(
            receipt.status.is_in_flight(),
            AppError::conflict("非执行中收据无法标记成功")
        );
        self.transition(receipt, ReceiptStatus::Succeeded, Some(outcome), None)
    }

    pub fn complete_failed(
        &self,
        receipt: &OperationReceipt,
        error: impl Into<String>,
    ) -> Result<OperationReceipt> {
        ensure!(
            receipt.status.is_in_flight(),
            AppError::conflict("非执行中收据无法标记失败")
        );
        self.transition(receipt, ReceiptStatus::Failed, None, Some(error.into()))
    }

    pub fn mark_unknown(
        &self,
        receipt: &OperationReceipt,
        reason: impl Into<String>,
    ) -> Result<OperationReceipt> {
        ensure!(
            receipt.status.is_in_flight(),
            AppError::conflict("非执行中收据无法标记未知态")
        );
        self.transition(receipt, ReceiptStatus::Unknown, None, Some(reason.into()))
    }

    /// Explicitly reconcile an `unknown` receipt after human or host verification.
    pub fn reconcile_unknown(&self, id: &str, resolution: Value) -> Result<OperationReceipt> {
        let existing = self
            .get(id)?
            .ok_or_else(|| AppError::not_found("操作收据不存在"))?;
        ensure!(
            existing.status == ReceiptStatus::Unknown,
            AppError::conflict("仅 unknown 状态的收据需要人工核对收束")
        );
        self.transition(&existing, ReceiptStatus::Reconciled, Some(resolution), None)
    }

    /// Cold-start sweep: transition all in-flight receipts from previous process
    /// generations into `unknown` so they can be inspected but never replayed.
    pub fn seal_cold_in_flight(&self) -> Result<usize> {
        let mut sealed = 0usize;
        for receipt in self.list()? {
            if receipt.status.is_in_flight() && receipt.generation != self.generation {
                let _ = self.transition(
                    &receipt,
                    ReceiptStatus::Unknown,
                    None,
                    Some("冷启动恢复：原操作结果未确认，已封存为未知态".to_owned()),
                )?;
                sealed += 1;
            }
        }
        if sealed > 0 {
            tracing::warn!(
                domain = %self.domain,
                sealed,
                "sealed cold in-flight receipts as unknown"
            );
        }
        Ok(sealed)
    }

    fn transition(
        &self,
        current: &OperationReceipt,
        next_status: ReceiptStatus,
        outcome: Option<Value>,
        error: Option<String>,
    ) -> Result<OperationReceipt> {
        let expected = serde_json::to_value(current)?;
        let mut next = current.clone();
        next.status = next_status;
        if outcome.is_some() {
            next.outcome = outcome;
        }
        if error.is_some() {
            next.error = error;
        }
        next.updated_at = now();
        let next_val = serde_json::to_value(&next)?;
        ensure!(
            self.store
                .compare_and_put(&self.entity_kind, &current.id, &expected, &next_val)?,
            AppError::conflict("操作收据状态已变更，发生并发冲突")
        );
        tracing::debug!(
            domain = %self.domain,
            operation_id = %current.id,
            status = ?next_status,
            "receipt transitioned"
        );
        Ok(next)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_store() -> (tempfile::TempDir, Store) {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(&dir.path().join("receipts.sqlite")).unwrap();
        (dir, store)
    }

    #[test]
    fn cas_lifecycle_idempotency_and_mismatch_rejection() {
        let (_dir, store) = temp_store();
        let ledger = ReceiptLedger::new(store, "editor_launch", "gen-1");
        let payload = json!({"path": "a.txt", "line": 10});

        let BeginOutcome::Started(started) = ledger.begin("op-1", payload.clone()).unwrap() else {
            panic!("expected fresh operation to start");
        };
        assert_eq!(started.status, ReceiptStatus::Preparing);

        // Same ID with different payload fails closed with Conflict.
        let mismatch = ledger
            .begin("op-1", json!({"path": "b.txt", "line": 10}))
            .unwrap_err();
        assert_eq!(AppError::from_anyhow(mismatch).code(), "conflict");

        // Same ID with identical payload returns Existing without replaying.
        let BeginOutcome::Existing(existing) = ledger.begin("op-1", payload).unwrap() else {
            panic!("expected existing receipt");
        };
        assert_eq!(existing.id, "op-1");

        let executing = ledger.mark_executing(&started).unwrap();
        assert_eq!(executing.status, ReceiptStatus::Executing);

        // Stale transition from old Preparing snapshot fails CAS.
        assert!(ledger.mark_executing(&started).is_err());

        let done = ledger
            .complete_succeeded(&executing, json!({"pid": 1234}))
            .unwrap();
        assert_eq!(done.status, ReceiptStatus::Succeeded);
        assert_eq!(done.outcome, Some(json!({"pid": 1234})));
    }

    #[test]
    fn cold_restart_seals_in_flight_to_unknown_and_epoch_rotation_retains_unknown() {
        let (_dir, store) = temp_store();
        let gen1 = ReceiptLedger::new(store.clone(), "plugin_install", "gen-1");

        let BeginOutcome::Started(op_a) = gen1.begin("op-a", json!({"pkg": "alpha"})).unwrap()
        else {
            panic!("expected start");
        };
        let op_a = gen1.mark_executing(&op_a).unwrap();
        let _ = gen1.complete_succeeded(&op_a, json!({"ok": true})).unwrap();

        let BeginOutcome::Started(op_b) = gen1.begin("op-b", json!({"pkg": "beta"})).unwrap()
        else {
            panic!("expected start");
        };
        let _op_b = gen1.mark_executing(&op_b).unwrap();

        // Simulate cold restart with new generation.
        let gen2 = ReceiptLedger::new(store, "plugin_install", "gen-2");
        assert_eq!(gen2.seal_cold_in_flight().unwrap(), 1);
        let reloaded_b = gen2.get("op-b").unwrap().unwrap();
        assert_eq!(reloaded_b.status, ReceiptStatus::Unknown);

        // Rotate epoch: confirmed terminal op-a is pruned, unknown op-b MUST stay.
        let new_epoch = gen2.rotate_epoch().unwrap();
        assert_eq!(new_epoch, 2);
        assert!(gen2.get("op-a").unwrap().is_none());
        assert_eq!(
            gen2.get("op-b").unwrap().unwrap().status,
            ReceiptStatus::Unknown
        );

        // Explicit reconciliation resolves unknown op-b.
        let reconciled = gen2
            .reconcile_unknown("op-b", json!({"reviewed_by": "user"}))
            .unwrap();
        assert_eq!(reconciled.status, ReceiptStatus::Reconciled);
    }
}

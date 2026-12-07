//! Explain only failures still present in the final progress snapshot. A failed
//! historical tool call alone does not establish an unresolved operation.
use crate::Workbench;
use anyhow::Result;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

fn strings(value: &Value) -> BTreeSet<&str> {
    value
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect()
}

fn diagnosis(call: &Value, unknown: bool) -> String {
    let stderr = call["stderr_tail"]
        .as_str()
        .and_then(|s| s.lines().rev().map(str::trim).find(|l| !l.is_empty()));
    let detail = call["error"]
        .as_str()
        .filter(|s| !s.trim().is_empty())
        .or(stderr)
        .map(|s| {
            s.chars()
                .filter(|c| !c.is_control())
                .take(280)
                .collect::<String>()
        });
    if unknown {
        return detail.map_or_else(
            || "操作结果未知，请核对运行记录".into(),
            |s| format!("操作结果未知。{s}"),
        );
    }
    match (call["exit_code"].as_i64(), detail) {
        (Some(code), Some(s)) => format!("退出码 {code}。{s}"),
        (Some(code), None) => format!("操作退出码为 {code}"),
        (None, Some(s)) => s,
        _ => "操作未通过，原回执没有具体错误说明".into(),
    }
}

pub(super) fn list(
    app: &Workbench,
    rid: &str,
    run: &Value,
    delivery: &Value,
    covered: &BTreeSet<&str>,
) -> Result<Vec<Value>> {
    let progress = &run["runtime_snapshot"]["progress"];
    if !progress.is_object() {
        if run["status"] == "needs_attention" && covered.is_empty() {
            return Ok(vec![
                json!({"id":"missing-progress","tool":"task","reason":"原任务需要处理，缺少可定位具体操作的进度记录"}),
            ]);
        }
        return Ok(vec![]);
    }
    let probes = strings(&progress["probe_failures"]);
    let superseded = strings(&delivery["verification"]["superseded_failures"]);
    let mut pending = BTreeMap::new();
    for key in strings(&progress["failures"]) {
        if !covered.contains(key)
            && !probes.contains(key)
            && !(delivery["verification"]["covers_changes"] == true && superseded.contains(key))
        {
            pending.insert(key, false);
        }
    }
    // Unknown side effects stay unresolved regardless of a later successful
    // attempt or a verified document.
    for key in strings(&progress["unknown"]) {
        if !covered.contains(key) {
            pending.insert(key, true);
        }
    }
    if pending.is_empty() {
        return Ok(vec![]);
    }
    let mut remaining_bytes = 2_000_000;
    let keys: Vec<_> = pending
        .keys()
        .copied()
        .filter(|key| {
            if key.len() > remaining_bytes {
                return false;
            }
            remaining_bytes -= key.len();
            true
        })
        .take(64)
        .collect();
    let mut matched = BTreeMap::new();
    for call in app.store.blocked_delivery_calls(rid, &keys)? {
        let Some(key) = call["slot"]
            .as_u64()
            .and_then(|slot| keys.get(slot as usize))
        else {
            continue;
        };
        let Some(was_unknown) = pending.remove(key) else {
            continue;
        };
        let Some(id) = call["id"].as_str() else {
            continue;
        };
        let unknown = was_unknown || call["unknown"] == 1;
        // A single unknown operation can have both an effect key and a call ID.
        // Retain the stronger verdict when the two records point to one call.
        if unknown || !matched.contains_key(id) {
            matched.insert(
                id.to_owned(),
                json!({"id":id,"tool":call["tool"],"reason":diagnosis(&call,unknown)}),
            );
        }
    }
    let mut blockers: Vec<_> = matched.into_values().collect();
    let unknown = pending.values().filter(|u| **u).count();
    for (n, id, label) in [
        (pending.len() - unknown, "unmatched-failures", "未通过"),
        (unknown, "unmatched-unknown", "结果未知"),
    ] {
        if n > 0 {
            blockers.push(json!({"id":id,"tool":"task",
                "reason":format!("另有 {n} 条{label}的进度记录，缺少可在本次摘要中定位的操作回执")}));
        }
    }
    Ok(blockers)
}

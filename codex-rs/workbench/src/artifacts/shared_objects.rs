//! Versioned operation journal with explicit multi-value object registers. Independent of
//! Y.Text/cell values: the journal stores typed native edits, never whole-file JSON text.
use crate::types::{sha, valid_id};
use anyhow::{Result, ensure};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
fn key(op: &Value, id: &str) -> Result<String> {
    let kind = op["kind"]
        .as_str()
        .ok_or_else(|| anyhow::anyhow!("共享对象操作缺少kind"))?;
    let field = |name: &str| op[name].as_str().unwrap_or("");
    Ok(match kind {
        "set_run_style" => format!("run:{}", field("id")),
        "set_object_frame" | "set_object_fill" | "delete_object" | "move_object" => {
            format!("object:{}#{}", field("slide"), field("object_id"))
        }
        "set_speaker_notes" => format!("notes:{}", field("slide")),
        "format_range" => format!("sheet-format:{}", field("sheet")),
        "delete_chart" => format!("sheet-chart:{}", field("sheet")),
        "add_sheet" | "rename_sheet" | "delete_sheet" => "workbook-structure".into(),
        "add_slide" | "delete_slide" | "move_slide" | "import_slides" => {
            "presentation-structure".into()
        }
        "add_paragraph" | "add_textbox" | "insert_image" | "insert_chart" | "add_chart" => {
            format!("insert:{id}")
        }
        _ => anyhow::bail!("不支持的共享结构操作"),
    })
}
fn destructive(op: &Value) -> bool {
    matches!(
        op["kind"].as_str(),
        Some(
            "delete_sheet"
                | "rename_sheet"
                | "delete_slide"
                | "move_slide"
                | "delete_object"
                | "move_object"
                | "delete_chart"
        )
    )
}
fn payload(ops: Vec<Value>) -> Value {
    let mut native = Vec::new();
    let mut styles = BTreeMap::<String, Value>::new();
    for op in ops {
        if op["kind"] == "set_run_style" {
            let id = op["id"].as_str().unwrap_or("").to_owned();
            let value = styles.entry(id).or_insert_with(|| json!({}));
            if let Some(style) = op["style"].as_object() {
                for (k, v) in style {
                    value[k] = v.clone()
                }
            }
        } else {
            native.push(op)
        }
    }
    json!({"parts":[],"operations":native,"style_edits":styles.into_iter().map(|(id,style)|json!({"id":id,"style":style})).collect::<Vec<_>>()})
}
pub(super) fn initialize(record: &mut Value) {
    record["object_entries"] = json!({});
    record["object_candidates"] = json!({});
    record["object_registers"] = json!({});
    record["last_content_revision"] = json!(0);
}
fn chain(record: &Value, ids: &[Value], key: &str) -> Result<Vec<Value>> {
    let mut entries = BTreeSet::new();
    for id in ids {
        let id = id
            .as_str()
            .ok_or_else(|| anyhow::anyhow!("共享结构观察身份无效"))?;
        let candidate = &record["object_candidates"][id];
        ensure!(
            candidate.is_object() && candidate["key"] == key,
            "观察了未知或其他对象的候选"
        );
        for entry in candidate["entries"].as_array().into_iter().flatten() {
            entries.insert(
                entry
                    .as_str()
                    .ok_or_else(|| anyhow::anyhow!("共享日志条目损坏"))?
                    .to_owned(),
            );
        }
    }
    Ok(entries.into_iter().map(Value::String).collect())
}
fn ordered(record: &Value, ids: impl Iterator<Item = String>) -> Result<Vec<Value>> {
    let mut values = Vec::new();
    for id in ids {
        let entry = record["object_entries"][&id].clone();
        ensure!(entry.is_object(), "共享日志条目缺失");
        values.push(entry)
    }
    values.sort_by(|a, b| {
        a["revision"]
            .as_u64()
            .cmp(&b["revision"].as_u64())
            .then_with(|| a["id"].as_str().cmp(&b["id"].as_str()))
    });
    Ok(values)
}
fn active(record: &Value) -> impl Iterator<Item = &Value> {
    record["object_registers"]
        .as_object()
        .into_iter()
        .flat_map(|m| m.values())
        .flat_map(|v| v.as_array().into_iter().flatten())
        .filter_map(|id| id.as_str())
        .map(|id| &record["object_candidates"][id])
}
fn review_needed(record: &Value, candidate: &Value) -> bool {
    let entries = candidate["entries"].as_array().cloned().unwrap_or_default();
    if !entries
        .iter()
        .any(|id| destructive(&record["object_entries"][id.as_str().unwrap_or("")]["operation"]))
    {
        return false;
    }
    let review = candidate["review_revision"].as_u64().unwrap_or(0);
    if record["last_content_revision"].as_u64().unwrap_or(0) > review {
        return true;
    }
    record["object_entries"]
        .as_object()
        .into_iter()
        .flat_map(|m| m.iter())
        .any(|(id, entry)| {
            entry["revision"].as_u64().unwrap_or(0) > review && !entries.iter().any(|v| v == id)
        })
}
pub(super) fn status(record: &Value) -> Value {
    let mut candidates = record["object_candidates"]
        .as_object()
        .cloned()
        .map(Value::Object)
        .unwrap_or_else(|| json!({}));
    for candidate in candidates
        .as_object_mut()
        .into_iter()
        .flat_map(|m| m.values_mut())
    {
        candidate["needs_review"] = json!(review_needed(record, candidate));
    }
    json!({"entries":record["object_entries"].as_object().cloned().unwrap_or_default(),"candidates":candidates,"registers":record["object_registers"].as_object().cloned().unwrap_or_default(),"supported":record["object_enabled"]==true,"notice":"结构操作使用独立版本日志。同一对象/结构的并发分支保留候选；显式采用、合并或舍弃后才保存。删除/重排遇到后续修改须重新核对。新增对象保存并重新加入后可继续按其ID编辑。"})
}
pub(super) fn apply(
    record: &mut Value,
    source: &[u8],
    client: u32,
    known: u64,
    changes: &[Value],
) -> Result<bool> {
    if changes.is_empty() {
        return Ok(false);
    }
    ensure!(record["object_enabled"] == true, "此格式没有共享结构操作");
    ensure!(
        known <= record["revision"].as_u64().unwrap_or(0),
        "共享结构观察版本来自未来"
    );
    if record["object_entries"].is_null() {
        initialize(record)
    }
    let mut changed = false;
    for change in changes {
        let observed = change["known_revision"].as_u64().unwrap_or(known);
        ensure!(observed <= known, "结构操作声称尚未同步的观察版本");
        let operation_id = change["id"]
            .as_str()
            .filter(|s| valid_id(s))
            .ok_or_else(|| anyhow::anyhow!("共享结构操作缺少幂等身份"))?;
        let id = format!("{client}:{operation_id}");
        let receipt = format!("object:{id}");
        let fingerprint = sha(change.to_string().as_bytes());
        if let Some(old) = record["receipts"].get(&receipt) {
            ensure!(old == &json!(fingerprint), "共享结构幂等身份不能复用");
            continue;
        }
        ensure!(
            record["object_candidates"]
                .as_object()
                .map_or(0, serde_json::Map::len)
                < 512,
            "共享结构候选达到512项，请保存并新建会话"
        );
        let seen = change["seen"]
            .as_array()
            .filter(|s| s.len() <= 8)
            .ok_or_else(|| anyhow::anyhow!("共享结构观察候选无效"))?;
        let op = change.get("operation");
        let key = if let Some(op) = op {
            ensure!(
                record["object_entries"]
                    .as_object()
                    .map_or(0, serde_json::Map::len)
                    < 64,
                "共享结构操作达到64项，请保存后新建会话"
            );
            let k = key(op, &id)?;
            ensure!(seen.len() <= 1, "请先显式解决同一对象的并发候选");
            let body = payload(vec![op.clone()]);
            super::edited(record["path"].as_str().unwrap_or(""), source, &body)?;
            k
        } else {
            change["key"]
                .as_str()
                .filter(|v| v.len() <= 512)
                .ok_or_else(|| anyhow::anyhow!("解决结构冲突缺少对象身份"))?
                .to_owned()
        };
        let mut entries = chain(record, seen, &key)?;
        if let Some(op) = op {
            record["object_entries"][&id] = json!({"id":id,"operation":op,"client_id":client,"revision":record["revision"].as_u64().unwrap_or(0)+1});
            entries.push(json!(id));
        } else {
            ensure!(!seen.is_empty(), "请选择已看到的结构候选");
            let action = change["action"].as_str().unwrap_or("");
            match action {
                "adopt" => {
                    let selected = change["candidate"]
                        .as_str()
                        .ok_or_else(|| anyhow::anyhow!("请选择一个候选"))?;
                    ensure!(seen.iter().any(|v| v == selected), "只能采用已观察的候选");
                    entries = record["object_candidates"][selected]["entries"]
                        .as_array()
                        .cloned()
                        .unwrap_or_default()
                }
                "merge" => {}
                "discard" => entries.clear(),
                _ => anyhow::bail!("请选择采用、合并或舍弃"),
            }
        }
        let list = record["object_registers"]
            .as_object_mut()
            .ok_or_else(|| anyhow::anyhow!("共享结构寄存器损坏"))?
            .entry(key.clone())
            .or_insert_with(|| json!([]))
            .as_array_mut()
            .ok_or_else(|| anyhow::anyhow!("共享结构候选损坏"))?;
        list.retain(|id| !seen.contains(id));
        ensure!(list.len() < 8, "同一结构已有8个并发候选，请先解决");
        list.push(json!(id));
        record["object_candidates"][&id] = json!({"id":id,"key":key,"entries":entries,"client_id":client,"revision":record["revision"].as_u64().unwrap_or(0)+1,"review_revision":observed});
        record["receipts"][receipt] = json!(fingerprint);
        changed = true;
    }
    Ok(changed)
}
pub(super) fn append_payload(record: &Value, body: &mut Value) -> Result<()> {
    let mut ids = BTreeSet::new();
    for list in record["object_registers"]
        .as_object()
        .into_iter()
        .flat_map(|m| m.values())
    {
        ensure!(
            list.as_array().is_some_and(|v| v.len() <= 1),
            "还有共享对象/结构并发冲突，请明确采用、合并或舍弃"
        );
    }
    for candidate in active(record) {
        ensure!(
            !review_needed(record, candidate),
            "删除或重排操作之后出现新修改，请同步预览并重新核对结构候选"
        );
        for id in candidate["entries"].as_array().into_iter().flatten() {
            ids.insert(
                id.as_str()
                    .ok_or_else(|| anyhow::anyhow!("共享日志身份无效"))?
                    .to_owned(),
            );
        }
    }
    let operations = ordered(record, ids.into_iter())?
        .into_iter()
        .map(|v| v["operation"].clone())
        .collect();
    let extra = payload(operations);
    if extra["operations"].as_array().is_some_and(Vec::is_empty)
        && extra["style_edits"].as_array().is_some_and(Vec::is_empty)
    {
        return Ok(());
    }
    body["operations"] = extra["operations"].clone();
    body["style_edits"] = extra["style_edits"].clone();
    Ok(())
}

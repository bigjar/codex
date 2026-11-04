//! Opt-in same-machine drafts. Yrs text CRDT plus explicit multi-value cell registers; never auto-writes files.
use crate::{
    Workbench,
    types::{now, sha, valid_id},
    workspace::Scope,
};
use anyhow::{Result, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    path::Path,
};
use yrs::updates::decoder::Decode;
use yrs::{Doc, GetString, OffsetKind, Options, Out, ReadTxn, StateVector, Text, Transact, Update};
const TEXT_LIMIT: usize = 1_000_000;
const UPDATE_LIMIT: usize = 128_000;
const SNAPSHOT_LIMIT: usize = 4_000_000;
const RECORD_LIMIT: usize = 12_000_000;
const UPDATE_COUNT: usize = 4096;
fn document() -> Doc {
    Doc::with_options(Options {
        client_id: yrs::block::ClientID::new(1),
        offset_kind: OffsetKind::Utf16,
        ..Options::default()
    })
}
fn bytes(value: &Value, limit: usize) -> Result<Vec<u8>> {
    let text = value
        .as_str()
        .ok_or_else(|| anyhow::anyhow!("共享更新缺少base64数据"))?;
    ensure!(text.len() <= limit.div_ceil(3) * 4, "共享更新编码过大");
    let bytes = STANDARD.decode(text)?;
    ensure!(bytes.len() <= limit, "共享更新过大");
    Ok(bytes)
}
fn load(record: &Value) -> Result<Doc> {
    let doc = document();
    for field in record["fields"].as_array().into_iter().flatten() {
        if let Some(key) = field["key"].as_str() {
            doc.get_or_insert_text(key);
        }
    }
    let state = bytes(&record["state"], SNAPSHOT_LIMIT)?;
    doc.transact_mut()
        .apply_update(Update::decode_v1(&state)?)?;
    Ok(doc)
}
fn store_doc(record: &mut Value, doc: &Doc) -> Result<()> {
    let txn = doc.transact();
    let encoded = txn.encode_state_as_update_v1(&StateVector::default());
    ensure!(
        encoded.len() <= SNAPSHOT_LIMIT,
        "共享CRDT快照超过4 MB（含删除记录/未完成依赖）"
    );
    ensure!(
        txn.store().pending_update().is_none() && txn.store().pending_ds().is_none(),
        "更新缺少先前依赖，请先重发较早更新"
    );
    record["state"] = json!(STANDARD.encode(encoded));
    Ok(())
}
fn validate_document(record: &Value, doc: &Doc) -> Result<()> {
    let txn = doc.transact();
    let allowed = record["fields"]
        .as_array()
        .ok_or_else(|| anyhow::anyhow!("共享字段缺失"))?
        .iter()
        .filter_map(|field| field["key"].as_str())
        .collect::<HashSet<_>>();
    let mut total = 0;
    for (name, value) in txn.root_refs() {
        ensure!(allowed.contains(name), "更新包含未知共享字段");
        let Out::YText(text) = value else {
            anyhow::bail!("共享根字段仅接受纯文字")
        };
        let value = text.get_string(&txn);
        ensure!(
            value.len() <= 100_000 && !value.contains('\0'),
            "共享文字单元无效或过大"
        );
        total += value.len();
    }
    ensure!(total <= TEXT_LIMIT, "共享文字合计超过1 MB");
    Ok(())
}
// Bound V1's declared allocation counts before library decoding. Only string/deleted/GC structs are accepted.
struct Cursor<'a> {
    data: &'a [u8],
    index: usize,
}
impl<'a> Cursor<'a> {
    fn byte(&mut self) -> Result<u8> {
        let value = *self
            .data
            .get(self.index)
            .ok_or_else(|| anyhow::anyhow!("共享更新截断"))?;
        self.index += 1;
        Ok(value)
    }
    fn number(&mut self) -> Result<u32> {
        let mut value = 0u64;
        for shift in (0..35).step_by(7) {
            let byte = self.byte()?;
            value |= u64::from(byte & 127) << shift;
            if byte < 128 {
                ensure!(value <= u32::MAX as u64, "共享整数溢出");
                return Ok(value as u32);
            }
        }
        anyhow::bail!("共享变长整数溢出")
    }
    fn string(&mut self, limit: usize) -> Result<&'a str> {
        let length = self.number()? as usize;
        ensure!(
            length <= limit && length <= self.data.len().saturating_sub(self.index),
            "共享文字长度无效"
        );
        let value = std::str::from_utf8(&self.data[self.index..self.index + length])?;
        self.index += length;
        Ok(value)
    }
    fn id(&mut self, known: &HashSet<u32>) -> Result<()> {
        ensure!(known.contains(&self.number()?), "共享引用客户端未获授权");
        ensure!(self.number()? <= 4_000_000, "共享引用时钟过大");
        Ok(())
    }
}
fn preflight(update: &[u8], client: u32, record: &Value) -> Result<()> {
    ensure!(update.len() <= UPDATE_LIMIT, "共享更新超过128 KB");
    let known = record["members"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|member| member["client_id"].as_u64())
        .map(|id| id as u32)
        .chain(std::iter::once(1))
        .collect::<HashSet<_>>();
    let roots = record["fields"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|field| field["key"].as_str())
        .collect::<HashSet<_>>();
    let mut cursor = Cursor {
        data: update,
        index: 0,
    };
    let clients = cursor.number()?;
    ensure!(clients <= 1, "一次文字更新只允许当前加入客户端");
    let mut count = 0u32;
    for _ in 0..clients {
        let blocks = cursor.number()?;
        count = count.saturating_add(blocks);
        ensure!(
            count <= 4096 && blocks as usize <= update.len(),
            "共享结构声明过多"
        );
        ensure!(
            cursor.number()? == client,
            "共享更新不能借用其他加入客户端ID"
        );
        let mut clock = cursor.number()?;
        for _ in 0..blocks {
            let info = cursor.byte()?;
            let reference = info & 31;
            let length = if info == 0 || info == 10 {
                cursor.number()?
            } else {
                ensure!(
                    matches!(reference, 1 | 4) && info & 32 == 0,
                    "仅接受纯Y.Text文字/删除，不接受Map、嵌入、格式或子文档"
                );
                if info & 128 != 0 {
                    cursor.id(&known)?
                }
                if info & 64 != 0 {
                    cursor.id(&known)?
                }
                if info & 192 == 0 {
                    ensure!(cursor.number()? == 1, "共享文字必须是已知根字段");
                    ensure!(roots.contains(cursor.string(512)?), "未知共享文字根字段");
                }
                if reference == 4 {
                    let value = cursor.string(UPDATE_LIMIT)?;
                    ensure!(!value.contains('\0'), "共享文字含空字符");
                    value.encode_utf16().count() as u32
                } else {
                    cursor.number()?
                }
            };
            ensure!(
                length > 0 && length <= TEXT_LIMIT as u32,
                "共享结构长度无效"
            );
            clock = clock
                .checked_add(length)
                .ok_or_else(|| anyhow::anyhow!("共享时钟溢出"))?;
            ensure!(clock <= 4_000_000, "共享编辑时钟超过本地会话上限");
        }
    }
    let deletes = cursor.number()?;
    ensure!(deletes <= 257, "共享删除客户端过多");
    let mut ranges = 0u32;
    for _ in 0..deletes {
        ensure!(known.contains(&cursor.number()?), "删除引用未知共享客户端");
        let count = cursor.number()?;
        ranges = ranges.saturating_add(count);
        ensure!(
            ranges <= 4096 && count as usize <= update.len(),
            "共享删除区间过多"
        );
        for _ in 0..count {
            let start = cursor.number()?;
            let length = cursor.number()?;
            ensure!(
                length > 0
                    && start
                        .checked_add(length)
                        .is_some_and(|end| end <= 4_000_000),
                "共享删除范围无效"
            );
        }
    }
    ensure!(cursor.index == update.len(), "共享更新含尾随未知数据");
    Ok(())
}
fn fresh(app: &Workbench, scope: &Scope, body: &Value) -> Result<()> {
    ensure!(
        Scope::resolve(app, &scope.project, &scope.thread)?.root == scope.root
            && body["root"] == json!(scope.root),
        "共享编辑工作目录或权限已变化"
    );
    Ok(())
}
fn source(app: &Workbench, scope: &Scope, record: &Value) -> Result<Vec<u8>> {
    ensure!(
        record["project_id"] == scope.project && record["root"] == json!(scope.root),
        "共享会话跨项目或工作目录"
    );
    let raw = record["path"]
        .as_str()
        .ok_or_else(|| anyhow::anyhow!("共享文件缺少路径"))?;
    let path = scope.path(app, raw)?;
    ensure!(
        json!(path) == record["canonical_file"],
        "共享来源文件位置已变化"
    );
    super::read_file(&path)
}
fn member<'a>(record: &'a Value, scope: &Scope, body: &Value) -> Result<&'a Value> {
    let token = body["token"]
        .as_str()
        .filter(|token| valid_id(token))
        .ok_or_else(|| anyhow::anyhow!("未加入共享会话"))?;
    record["members"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|member| {
            member["token"] == token
                && member["thread_id"] == scope.thread
                && member["active"] == true
        })
        .ok_or_else(|| anyhow::anyhow!("此加入凭证已撤销或不属于当前聊天"))
}
fn record(app: &Workbench, scope: &Scope, id: &str, body: &Value) -> Result<(Value, Vec<u8>)> {
    ensure!(valid_id(id), "共享会话身份无效");
    fresh(app, scope, body)?;
    let record = app
        .store
        .entity("artifact_shared_session", id)?
        .ok_or_else(|| anyhow::anyhow!("共享会话不存在"))?;
    let bytes = source(app, scope, &record)?;
    member(&record, scope, body)?;
    Ok((record, bytes))
}
fn persist(app: &Workbench, id: &str, before: &Value, after: &Value) -> Result<bool> {
    ensure!(
        serde_json::to_vec(after)?.len() <= RECORD_LIMIT,
        "共享会话总快照超过12 MB"
    );
    app.store
        .compare_and_put("artifact_shared_session", id, before, after)
}
fn field_values(record: &Value, doc: &Doc) -> Result<Value> {
    let txn = doc.transact();
    let mut values = serde_json::Map::new();
    for field in record["fields"].as_array().into_iter().flatten() {
        let key = field["key"]
            .as_str()
            .ok_or_else(|| anyhow::anyhow!("共享字段身份无效"))?;
        let text = txn
            .get_text(key)
            .ok_or_else(|| anyhow::anyhow!("共享文字字段缺失"))?;
        values.insert(key.into(), json!(text.get_string(&txn)));
    }
    Ok(Value::Object(values))
}
fn response(record: &Value, scope: &Scope, body: &Value, include_state: bool) -> Result<Value> {
    let doc = load(record)?;
    let peers = record["members"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|m| m["active"] == true)
        .map(|m| json!({"client_id":m["client_id"],"thread_id":m["thread_id"]}))
        .collect::<Vec<_>>();
    let me = member(record, scope, body)?;
    let mut value = json!({"id":record["id"],"status":record["status"],"path":record["path"],"root":record["root"],"base_version":record["base_version"],"revision":record["revision"],"mode":record["mode"],"client_id":me["client_id"],"members":peers,"commit":record["commit"],"notice":"显式加入的本机共享草稿。文字使用Y.Text CRDT；表格同格并发保留多值，解决冲突后才能确认保存。不会自动写项目文件。"});
    if include_state {
        value["state"] = record["state"].clone();
        value["fields"] = record["fields"].clone();
        value["values"] = field_values(record, &doc)?;
        value["cells"] = record["cells"].clone();
        value["sheets"] = record["sheets"].clone();
        value["objects"] = super::shared_objects::status(record);
    } else {
        value["unchanged"] = json!(true)
    }
    Ok(value)
}
fn initial(
    app: &Workbench,
    scope: &Scope,
    path: &Path,
    raw: &str,
    bytes: &[u8],
    id: &str,
) -> Result<Value> {
    let artifact = super::parse(raw, bytes)?;
    ensure!(artifact["editable"] == true, "此产物不支持共享文字草稿");
    let mut record = json!({"id":id,"project_id":scope.project,"root":scope.root,"canonical_file":path,"path":raw,"base_version":sha(bytes),"status":"open","revision":0,"created_at":now(),"members":[],"receipts":{},"cells":{},"sheets":[],"fields":[]});
    super::shared_objects::initialize(&mut record);
    record["format"] = artifact["format"].clone();
    record["object_enabled"] = json!(artifact["object_operations_version"] == 1);
    let doc = document();
    let mut fields = Vec::new();
    let mut cells = serde_json::Map::new();
    if let Some(sheets) = artifact["sheets"].as_array() {
        record["mode"] = json!("cells_mv");
        record["format"] = artifact["format"].clone();
        for sheet in sheets {
            let sheet_id = sheet["id"]
                .as_str()
                .ok_or_else(|| anyhow::anyhow!("共享表格ID缺失"))?;
            record["sheets"]
                .as_array_mut()
                .ok_or_else(|| anyhow::anyhow!("共享工作表结构无效"))?
                .push(json!({"id":sheet_id,"name":sheet["name"]}));
            for cell in sheet["cells"].as_array().into_iter().flatten() {
                let address = cell["address"]
                    .as_str()
                    .ok_or_else(|| anyhow::anyhow!("共享单元格地址缺失"))?;
                let key = format!("{sheet_id}#{address}");
                let text = cell["input"].as_str().unwrap_or("");
                cells.insert(key.clone(),json!([{"id":format!("seed-{}",sha(key.as_bytes())),"value":text,"client_id":1,"revision":0}]));
            }
        }
        record["cells"] = Value::Object(cells);
    } else {
        record["mode"] = json!("text_crdt");
        if let Some(content) = artifact["content"].as_str() {
            fields.push(json!({"key":"content","kind":"content","label":"正文"}));
            let text = doc.get_or_insert_text("content");
            text.insert(&mut doc.transact_mut(), 0, content);
        }
        for (n, part) in artifact["parts"]
            .as_array()
            .into_iter()
            .flatten()
            .enumerate()
        {
            let key = format!("part:{n}");
            fields.push(json!({"key":key,"kind":"part","id":part["id"],"label":part["label"]}));
            let text = doc.get_or_insert_text(key);
            text.insert(
                &mut doc.transact_mut(),
                0,
                part["text"].as_str().unwrap_or(""),
            );
        }
        record["fields"] = json!(fields);
    }
    validate_document(&record, &doc)?;
    store_doc(&mut record, &doc)?;
    ensure!(
        serde_json::to_vec(&record)?.len() <= RECORD_LIMIT,
        "共享初始结构过大"
    );
    let _ = app;
    Ok(record)
}
fn join(app: &Workbench, scope: &Scope, body: &Value) -> Result<Value> {
    fresh(app, scope, body)?;
    ensure!(
        body["reviewed"] == true && body["personal_dirty"] == false,
        "请先保存或保留个人草稿，再明确加入共享会话"
    );
    let raw = body["path"]
        .as_str()
        .ok_or_else(|| anyhow::anyhow!("缺少共享产物路径"))?;
    let path = scope.path(app, raw)?;
    let raw = crate::workspace::project_roots::display(app, &scope.project, &scope.root, &path)?;
    let bytes = super::read_file(&path)?;
    let version = sha(&bytes);
    ensure!(
        body["version"] == version,
        "共享来源已变化，请重新读取后加入"
    );
    let index = sha(json!([scope.project, scope.root, path, version])
        .to_string()
        .as_bytes());
    for _ in 0..8 {
        let pointer = app.store.entity("artifact_shared_index", &index)?;
        let existing = pointer
            .as_ref()
            .and_then(|p| p["id"].as_str())
            .map(|id| app.store.entity("artifact_shared_session", id))
            .transpose()?
            .flatten();
        let record = if let Some(record) =
            existing.filter(|r| r["status"] != "closed" && r["status"] != "committed")
        {
            record
        } else {
            let id = format!("shared-{}", uuid::Uuid::new_v4().simple());
            let record = initial(app, scope, &path, &raw, &bytes, &id)?;
            app.store
                .put("artifact_shared_session", &id, record.clone())?;
            let next = json!({"id":id});
            let claimed = if let Some(before) = pointer {
                app.store
                    .compare_and_put("artifact_shared_index", &index, &before, &next)?
            } else {
                app.store
                    .insert_if_absent("artifact_shared_index", &index, &next)?
            };
            if !claimed {
                app.store.delete("artifact_shared_session", &id)?;
                continue;
            }
            record
        };
        ensure!(
            record["status"] == "open",
            "共享会话正在保存或等待核对，请先查看其回执"
        );
        let mut after = record.clone();
        if after["object_registers"].is_null() {
            super::shared_objects::initialize(&mut after);
            let parsed = super::parse(&raw, &bytes)?;
            after["format"] = parsed["format"].clone();
            after["object_enabled"] = json!(parsed["object_operations_version"] == 1);
            after["last_content_revision"] = record["revision"].clone();
        }
        let members = after["members"]
            .as_array_mut()
            .ok_or_else(|| anyhow::anyhow!("共享成员结构损坏"))?;
        ensure!(
            members.len() < 256 && members.iter().filter(|m| m["active"] == true).count() < 64,
            "共享会话成员达到上限，请结束后重新加入新会话"
        );
        let mut client;
        loop {
            client = u32::from_le_bytes(uuid::Uuid::new_v4().as_bytes()[..4].try_into()?);
            if client > 1 && !members.iter().any(|m| m["client_id"] == client) {
                break;
            }
        }
        let token = format!("peer-{}", uuid::Uuid::new_v4().simple());
        members.push(json!({"token":token,"client_id":client,"thread_id":scope.thread,"active":true,"joined_at":now()}));
        let id = record["id"]
            .as_str()
            .ok_or_else(|| anyhow::anyhow!("共享身份缺失"))?;
        if persist(app, id, &record, &after)? {
            let mut request = body.clone();
            request["token"] = json!(token);
            let mut value = response(&after, scope, &request, true)?;
            value["token"] = json!(token);
            return Ok(value);
        }
    }
    anyhow::bail!("共享会话正在并发加入，请重试")
}
fn increment(record: &mut Value) -> Result<u64> {
    let value = record["revision"]
        .as_u64()
        .ok_or_else(|| anyhow::anyhow!("共享版本损坏"))?
        .checked_add(1)
        .ok_or_else(|| anyhow::anyhow!("共享版本溢出"))?;
    record["revision"] = json!(value);
    record["updated_at"] = json!(now());
    Ok(value)
}
fn sync(app: &Workbench, scope: &Scope, id: &str, body: &Value) -> Result<Value> {
    for _ in 0..8 {
        let (before, source) = record(app, scope, id, body)?;
        let current = sha(&source);
        let mut after = before.clone();
        if before["status"] == "committing" {
            after["status"] = json!(if before["commit"]["output_sha"] == current {
                "committed"
            } else {
                "commit_unknown"
            });
            if !persist(app, id, &before, &after)? {
                continue;
            }
            let mut value = response(&after, scope, body, true)?;
            if after["status"] == "committed" {
                value["artifact"] = super::view(app, scope, after["path"].as_str().unwrap_or(""))?;
            }
            return Ok(value);
        }
        let updates = body["updates"].as_array().cloned().unwrap_or_default();
        let changes = body["cells"].as_array().cloned().unwrap_or_default();
        let objects = body["objects"].as_array().cloned().unwrap_or_default();
        ensure!(
            updates.len() <= 32 && changes.len() <= 32 && objects.len() <= 32,
            "一次共享同步最多32项更新"
        );
        if updates.is_empty() && changes.is_empty() && objects.is_empty() {
            let mut value = response(
                &before,
                scope,
                body,
                body["known_revision"] != before["revision"],
            )?;
            value["stale"] = json!(
                current != before["base_version"]
                    && !(before["status"] == "committed"
                        && before["commit"]["output_sha"] == current)
            );
            if before["status"] == "committed" && before["commit"]["output_sha"] == current {
                value["artifact"] = super::view(app, scope, before["path"].as_str().unwrap_or(""))?;
            }
            return Ok(value);
        }
        ensure!(
            before["status"] == "open" && current == before["base_version"],
            "共享来源版本已变化或会话已结束；保留本机队列，不覆盖新文件"
        );
        let client = member(&before, scope, body)?["client_id"]
            .as_u64()
            .ok_or_else(|| anyhow::anyhow!("共享客户端ID缺失"))? as u32;
        let doc = load(&before)?;
        let mut changed = false;
        for encoded in updates {
            ensure!(before["mode"] == "text_crdt", "表格会话不接受文字CRDT更新");
            let update = bytes(&encoded, UPDATE_LIMIT)?;
            preflight(&update, client, &before)?;
            let receipt = format!("text:{}", sha(&update));
            if after["receipts"].get(&receipt).is_some() {
                continue;
            }
            ensure!(
                after["receipts"]
                    .as_object()
                    .map_or(0, serde_json::Map::len)
                    < UPDATE_COUNT,
                "共享更新达到4096项上限，请确认保存并新建会话"
            );
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| -> Result<()> {
                doc.transact_mut()
                    .apply_update(Update::decode_v1(&update)?)?;
                Ok(())
            }))
            .map_err(|_| anyhow::anyhow!("共享更新结构无效"))??;
            after["receipts"][receipt] = json!(client);
            changed = true;
        }
        for change in changes {
            ensure!(before["mode"] == "cells_mv", "文字会话不接受单元格更新");
            let operation = change["id"]
                .as_str()
                .filter(|id| valid_id(id))
                .ok_or_else(|| anyhow::anyhow!("单元格操作缺少幂等身份"))?;
            let receipt = format!("cell:{client}:{operation}");
            let fingerprint = sha(change.to_string().as_bytes());
            if let Some(old) = after["receipts"].get(&receipt) {
                ensure!(
                    old == &json!(fingerprint),
                    "单元格幂等身份不能复用于不同输入"
                );
                continue;
            }
            ensure!(
                after["receipts"]
                    .as_object()
                    .map_or(0, serde_json::Map::len)
                    < UPDATE_COUNT,
                "共享操作达到上限"
            );
            let sheet = change["sheet"]
                .as_str()
                .ok_or_else(|| anyhow::anyhow!("单元格缺少工作表"))?;
            ensure!(
                before["sheets"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .any(|s| s["id"] == sheet),
                "单元格工作表不属于共享来源"
            );
            let address = change["address"]
                .as_str()
                .ok_or_else(|| anyhow::anyhow!("单元格地址缺失"))?;
            super::spreadsheet::coordinate(address)?;
            let input = change["input"]
                .as_str()
                .filter(|v| v.len() <= 100_000 && !v.contains('\0'))
                .ok_or_else(|| anyhow::anyhow!("单元格输入无效或过大"))?;
            let seen = change["seen"]
                .as_array()
                .filter(|v| v.len() <= 8)
                .ok_or_else(|| anyhow::anyhow!("单元格观察版本无效"))?;
            ensure!(seen.iter().all(Value::is_string), "单元格观察身份无效");
            let key = format!("{sheet}#{address}");
            let cells = after["cells"]
                .as_object_mut()
                .ok_or_else(|| anyhow::anyhow!("共享单元格损坏"))?;
            ensure!(
                cells.len() < 10000 || cells.contains_key(&key),
                "共享单元格超过10000个"
            );
            let list = cells
                .entry(key)
                .or_insert_with(|| json!([]))
                .as_array_mut()
                .ok_or_else(|| anyhow::anyhow!("共享单元格候选损坏"))?;
            list.retain(|candidate| !seen.iter().any(|id| id == &candidate["id"]));
            ensure!(list.len() < 8, "同格并发候选达到8项，请先解决冲突");
            list.push(json!({"id":format!("{client}:{operation}"),"value":input,"client_id":client,"revision":before["revision"].as_u64().unwrap_or(0)+1}));
            after["receipts"][receipt] = json!(fingerprint);
            changed = true;
        }
        if changed {
            after["last_content_revision"] = json!(before["revision"].as_u64().unwrap_or(0) + 1);
        }
        changed |= super::shared_objects::apply(
            &mut after,
            &source,
            client,
            body["known_revision"].as_u64().unwrap_or(0),
            &objects,
        )?;
        validate_document(&after, &doc)?;
        store_doc(&mut after, &doc)?;
        let cell_size = after["cells"]
            .as_object()
            .into_iter()
            .flat_map(|cells| cells.values())
            .flat_map(|v| v.as_array().into_iter().flatten())
            .filter_map(|v| v["value"].as_str())
            .map(str::len)
            .sum::<usize>();
        ensure!(cell_size <= TEXT_LIMIT, "共享单元格候选文字超过1 MB");
        if changed {
            increment(&mut after)?;
            if !persist(app, id, &before, &after)? {
                continue;
            }
        }
        return response(&after, scope, body, true);
    }
    anyhow::bail!("共享会话正在并发更新，请重试")
}
fn save_body(record: &Value, source: &[u8]) -> Result<Value> {
    let artifact = super::parse(record["path"].as_str().unwrap_or(""), source)?;
    let mut body =
        json!({"root":record["root"],"path":record["path"],"version":record["base_version"]});
    if record["mode"] == "text_crdt" {
        let doc = load(record)?;
        let values = field_values(record, &doc)?;
        let mut parts = Vec::new();
        for field in record["fields"].as_array().into_iter().flatten() {
            let value = &values[field["key"].as_str().unwrap_or("")];
            if field["kind"] == "content" {
                body["content"] = value.clone()
            } else {
                parts.push(json!({"id":field["id"],"text":value}));
            }
        }
        body["parts"] = json!(parts);
    } else {
        let mut values = HashMap::new();
        for (key, list) in record["cells"].as_object().into_iter().flatten() {
            let candidates = list
                .as_array()
                .ok_or_else(|| anyhow::anyhow!("共享候选损坏"))?;
            let distinct = candidates
                .iter()
                .filter_map(|v| v["value"].as_str())
                .collect::<HashSet<_>>();
            ensure!(
                distinct.len() <= 1,
                "还有同格并发冲突；请明确选择或合并后保存"
            );
            if let Some(value) = candidates.first() {
                values.insert(key.as_str(), value["value"].as_str().unwrap_or(""));
            }
        }
        if record["format"] == "xlsx" {
            body["parts"] = json!(
                values
                    .iter()
                    .map(|(id, value)| json!({"id":id,"text":value}))
                    .collect::<Vec<_>>()
            );
        } else {
            let mut rows = artifact["rows"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|row| {
                    row.as_array()
                        .into_iter()
                        .flatten()
                        .map(|v| v.as_str().unwrap_or("").to_owned())
                        .collect::<Vec<_>>()
                })
                .collect::<Vec<_>>();
            for (key, value) in values {
                let (_, address) = key
                    .rsplit_once('#')
                    .ok_or_else(|| anyhow::anyhow!("单元格身份无效"))?;
                let (row, column) = super::spreadsheet::coordinate(address)?;
                let (row, column) = (row as usize - 1, column as usize - 1);
                ensure!(
                    (row + 1).saturating_mul(column + 1) <= 10000,
                    "CSV展开超过10000单元"
                );
                while rows.len() <= row {
                    rows.push(Vec::new())
                }
                let width = rows[row].len().max(column + 1);
                rows[row].resize(width, String::new());
                rows[row][column] = value.into();
            }
            let separator = if record["format"] == "tsv" { '\t' } else { ',' };
            let text = rows
                .iter()
                .map(|row| {
                    row.iter()
                        .map(|value| {
                            if value.contains([separator, '"', '\n', '\r']) {
                                format!("\"{}\"", value.replace('"', "\"\""))
                            } else {
                                value.clone()
                            }
                        })
                        .collect::<Vec<_>>()
                        .join(&separator.to_string())
                })
                .collect::<Vec<_>>()
                .join("\n")
                + "\n";
            body["content"] = json!(text);
        }
    }
    super::shared_objects::append_payload(record, &mut body)?;
    Ok(body)
}
fn preview(app: &Workbench, scope: &Scope, id: &str, body: &Value) -> Result<Value> {
    let (record, source) = record(app, scope, id, body)?;
    ensure!(
        record["status"] == "open" && sha(&source) == record["base_version"],
        "共享来源已变化，不能生成新预览"
    );
    ensure!(
        body["revision"] == record["revision"],
        "预览共享版本已变化，请重新同步"
    );
    let payload = save_body(&record, &source)?;
    let raw = record["path"].as_str().unwrap_or("");
    let edited = super::edited(raw, &source, &payload)?;
    let mut artifact = super::parse(raw, &edited)?;
    artifact["root"] = record["root"].clone();
    artifact["version"] = json!(sha(&edited));
    Ok(json!({"revision":record["revision"],"draft_artifact":artifact,"source_written":false}))
}
fn commit(app: &Workbench, scope: &Scope, id: &str, body: &Value) -> Result<Value> {
    let (before, source) = record(app, scope, id, body)?;
    scope.writable(app, body)?;
    ensure!(
        body["reviewed"] == true
            && body["version"] == before["base_version"]
            && body["revision"] == before["revision"],
        "请同步完整共享版本后明确确认保存"
    );
    ensure!(
        before["status"] == "open" && sha(&source) == before["base_version"],
        "共享来源已变化或正在写入，拒绝覆盖"
    );
    let payload = save_body(&before, &source)?;
    let path = before["path"]
        .as_str()
        .ok_or_else(|| anyhow::anyhow!("共享来源路径无效"))?;
    let edited = super::edited(path, &source, &payload)?;
    ensure!(edited.len() <= super::FILE_LIMIT, "共享产物超过5 MB");
    let mut claimed = before.clone();
    claimed["status"] = json!("committing");
    claimed["commit"] = json!({"output_sha":sha(&edited),"revision":before["revision"],"thread_id":scope.thread,"started_at":now()});
    ensure!(
        persist(app, id, &before, &claimed)?,
        "共享草稿刚被另一窗口更新，请重新同步确认"
    );
    let outcome = super::commit_bytes(app, scope, path, &source, &edited);
    let actual = scope
        .path(app, path)
        .and_then(|path| super::read_file(&path))
        .map(|bytes| sha(&bytes));
    let mut after = claimed.clone();
    after["status"] = json!(if actual
        .as_ref()
        .is_ok_and(|sha| claimed["commit"]["output_sha"] == *sha)
    {
        "committed"
    } else {
        "commit_unknown"
    });
    after["commit"]["closed_at"] = json!(now());
    if let Err(error) = outcome {
        after["commit"]["error"] = json!(error.to_string())
    }
    ensure!(
        persist(app, id, &claimed, &after)?,
        "文件写入回执未确认，请核对来源与共享回执"
    );
    let mut value = response(&after, scope, body, true)?;
    if after["status"] == "committed" {
        value["artifact"] = super::view(app, scope, path)?;
    }
    Ok(value)
}
pub fn handle(
    app: &Workbench,
    scope: &Scope,
    method: &str,
    parts: &[&str],
    body: &Value,
) -> Result<Value> {
    ensure!(method == "POST", "共享会话使用经认证POST，凭证不进入URL");
    if parts.is_empty() {
        return join(app, scope, body);
    }
    let id = parts
        .first()
        .ok_or_else(|| anyhow::anyhow!("共享会话身份缺失"))?;
    match parts {
        [_, "sync"] => sync(app, scope, id, body),
        [_, "commit"] => commit(app, scope, id, body),
        [_, "preview"] => preview(app, scope, id, body),
        [_, action @ ("leave" | "close" | "reconcile")] => {
            for _ in 0..8 {
                let (before, source) = record(app, scope, id, body)?;
                let mut after = before.clone();
                if *action == "leave" {
                    let token = body["token"].as_str().unwrap_or("");
                    for member in after["members"]
                        .as_array_mut()
                        .ok_or_else(|| anyhow::anyhow!("共享成员损坏"))?
                    {
                        if member["token"] == token {
                            member["active"] = json!(false)
                        }
                    }
                } else {
                    ensure!(body["reviewed"] == true, "请明确确认共享会话操作");
                    if *action == "close" {
                        ensure!(
                            before["status"] != "committing",
                            "正在写入的共享会话不能关闭"
                        );
                        after["status"] = json!("closed");
                    } else {
                        ensure!(
                            before["status"] == "commit_unknown"
                                || before["status"] == "committing",
                            "无需核对共享写入回执"
                        );
                        let version = sha(&source);
                        after["status"] = json!(if before["commit"]["output_sha"] == version {
                            "committed"
                        } else if before["base_version"] == version {
                            "open"
                        } else {
                            "stale"
                        });
                    }
                }
                if persist(app, id, &before, &after)? {
                    return Ok(
                        json!({"id":id,"status":after["status"],"left":*action=="leave","replayed_write":false}),
                    );
                }
            }
            anyhow::bail!("共享会话操作并发冲突，请重试")
        }
        _ => anyhow::bail!("共享会话路径无效"),
    }
}

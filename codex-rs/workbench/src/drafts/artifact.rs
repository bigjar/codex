//! Per-file, source-version-bound rich drafts. Persistence never writes source files.
use crate::{
    Workbench,
    types::{id, now, sha},
    workspace::Scope,
};
use anyhow::{Result, ensure};
use serde_json::{Value, json};
const KIND: &str = "artifact_draft";
const LIMIT: usize = 6_000_000;
fn belongs(record: &Value, scope: &Scope) -> bool {
    record["project_id"] == scope.project
        && record["thread_id"] == scope.thread
        && record["root"] == json!(scope.root)
}
fn key(scope: &Scope, path: &str) -> String {
    sha(json!([scope.project, scope.thread, scope.root, path])
        .to_string()
        .as_bytes())
}
fn valid_version(v: &Value) -> bool {
    v.as_str()
        .is_some_and(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()))
}
fn text(v: &Value, max: usize) -> bool {
    v.as_str()
        .is_some_and(|s| s.len() <= max && !s.contains('\0'))
}
fn validate(data: &Value) -> Result<()> {
    let fields = data
        .as_object()
        .ok_or_else(|| anyhow::anyhow!("产物草稿格式无效"))?;
    ensure!(
        fields.keys().all(|k| matches!(
            k.as_str(),
            "version" | "content" | "parts" | "sheets" | "style_edits"
        )),
        "产物草稿只保存可编辑数据，不保存二进制、图片或宿主字段"
    );
    ensure!(valid_version(&data["version"]), "产物草稿缺少来源版本");
    ensure!(
        data.to_string().len() <= LIMIT,
        "单个产物草稿超过6MB，请先下载保留"
    );
    ensure!(
        data["content"].is_null() || text(&data["content"], 1_000_000),
        "产物草稿正文无效"
    );
    let parts = data["parts"]
        .as_array()
        .filter(|v| v.len() <= 30_000)
        .ok_or_else(|| anyhow::anyhow!("产物草稿文字单元无效"))?;
    let mut ids = std::collections::HashSet::new();
    for part in parts {
        ensure!(
            part.as_object().is_some_and(|v| v
                .keys()
                .all(|k| matches!(k.as_str(), "id" | "label" | "text")))
                && text(&part["id"], 2048)
                && text(&part["label"], 2048)
                && text(&part["text"], 1_000_000),
            "产物草稿文字单元字段无效"
        );
        ensure!(
            ids.insert(part["id"].as_str().unwrap_or("")),
            "产物草稿文字ID重复"
        );
    }
    if !data["sheets"].is_null() {
        let sheets = data["sheets"]
            .as_array()
            .filter(|v| v.len() <= 50)
            .ok_or_else(|| anyhow::anyhow!("产物草稿工作表无效"))?;
        let mut count = 0;
        for sheet in sheets {
            ensure!(
                sheet.as_object().is_some_and(|v| v.keys().all(|k| matches!(
                    k.as_str(),
                    "id" | "name" | "row_count" | "column_count" | "cells"
                ))) && text(&sheet["id"], 2048)
                    && text(&sheet["name"], 300),
                "产物草稿工作表字段无效"
            );
            ensure!(
                sheet["row_count"].as_u64().is_some_and(|n| n <= 5000)
                    && sheet["column_count"].as_u64().is_some_and(|n| n <= 256),
                "产物草稿工作表范围无效"
            );
            let cells = sheet["cells"]
                .as_array()
                .ok_or_else(|| anyhow::anyhow!("产物草稿单元无效"))?;
            count += cells.len();
            ensure!(count <= 10_000, "产物草稿超过10000单元");
            for cell in cells {
                ensure!(
                    cell.as_object().is_some_and(|v| v
                        .keys()
                        .all(|k| matches!(k.as_str(), "address" | "row" | "column" | "input")))
                        && text(&cell["address"], 16)
                        && text(&cell["input"], 100_000)
                        && cell["row"]
                            .as_u64()
                            .is_some_and(|n| (1..=5000).contains(&n))
                        && cell["column"]
                            .as_u64()
                            .is_some_and(|n| (1..=256).contains(&n)),
                    "产物草稿单元字段无效"
                );
            }
        }
    }
    if !data["style_edits"].is_null() {
        let edits = data["style_edits"]
            .as_array()
            .filter(|v| v.len() <= 30_000)
            .ok_or_else(|| anyhow::anyhow!("产物格式草稿无效"))?;
        for edit in edits {
            ensure!(
                edit.as_object()
                    .is_some_and(|v| v.keys().all(|k| matches!(k.as_str(), "id" | "style")))
                    && text(&edit["id"], 2048),
                "产物格式草稿ID无效"
            );
            let styles = edit["style"]
                .as_object()
                .ok_or_else(|| anyhow::anyhow!("产物格式草稿无效"))?;
            ensure!(
                styles.len() <= 7
                    && styles.iter().all(|(k, v)| match k.as_str() {
                        "bold" | "italic" | "underline" => v.is_boolean(),
                        "font_size" => v.as_f64().is_some_and(|n| (6.0..=100.0).contains(&n)),
                        "color" | "font_family" | "align" => text(v, 100),
                        _ => false,
                    }),
                "产物格式草稿字段无效"
            );
        }
    }
    Ok(())
}
pub fn list(app: &Workbench, scope: &Scope) -> Result<Value> {
    list_roots(app, scope, false)
}
fn list_roots(app: &Workbench, scope: &Scope, include_prior_roots: bool) -> Result<Value> {
    let records = app.store.entities(KIND)?;
    let drafts=records.iter().filter(|r|r["project_id"]==scope.project&&r["thread_id"]==scope.thread&&(include_prior_roots||r["root"]==json!(scope.root))&&r["dirty"]==true).map(|r|json!({"path":r["path"],"root":r["root"],"revision":r["revision"],"source_version":r["source_version"],"updated_at":r["updated_at"],"dirty":true})).collect::<Vec<_>>();
    Ok(json!({"root":scope.root,"drafts":drafts}))
}
pub fn ensure_clean(app: &Workbench, scope: &Scope) -> Result<()> {
    ensure!(
        list(app, scope)?["drafts"]
            .as_array()
            .is_none_or(Vec::is_empty),
        "当前聊天有未保存的富产物草稿，请保存或明确丢弃后启动任务"
    );
    Ok(())
}
pub fn handle(
    app: &Workbench,
    scope: &Scope,
    method: &str,
    parts: &[&str],
    body: &Value,
) -> Result<Value> {
    if parts.is_empty() {
        ensure!(method == "GET", "产物草稿接口不存在");
        return list_roots(
            app,
            scope,
            body["include_prior_roots"] == "1" || body["include_prior_roots"] == true,
        );
    }
    ensure!(parts == ["file"], "产物草稿接口不存在");
    let path = body["path"]
        .as_str()
        .filter(|s| s.len() <= 4096)
        .ok_or_else(|| anyhow::anyhow!("缺少产物草稿路径"))?;
    ensure!(crate::artifacts::supported(path), "不支持此产物草稿类型");
    let selected_root = body["draft_root"]
        .as_str()
        .unwrap_or_else(|| scope.root.to_str().unwrap_or(""));
    ensure!(
        selected_root.len() <= 4096 && std::path::Path::new(selected_root).is_absolute(),
        "产物草稿根目录无效"
    );
    let private_scope = Scope {
        project: scope.project.clone(),
        thread: scope.thread.clone(),
        root: selected_root.into(),
    };
    let prior_root = private_scope.root != scope.root;
    if !prior_root {
        ensure!(
            selected_root == scope.root.to_str().unwrap_or(""),
            "产物草稿根目录须与当前规范目录完全一致"
        )
    }
    ensure!(
        !prior_root || matches!(method, "GET" | "DELETE"),
        "旧工作目录的私有草稿只能导出或明确丢弃，不会迁入当前目录"
    );
    let key = key(&private_scope, path);
    let prior = app.store.entity(KIND, &key)?;
    if let Some(prior) = &prior {
        ensure!(
            belongs(prior, &private_scope) && prior["path"] == path,
            "产物草稿范围不匹配"
        )
    }
    let source = if prior_root {
        Err(anyhow::anyhow!("只访问旧目录私有草稿，不读取live文件"))
    } else {
        scope.path(app, path)
    };
    // A private buffer remains downloadable/discardable after its source is
    // deleted or an additional-directory grant is revoked. That exception
    // never authorizes a new draft write or a live read outside current scope.
    ensure!(
        source.is_ok() || prior.is_some() && matches!(method, "GET" | "DELETE"),
        "产物草稿来源已离开授权目录，未保存新内容"
    );
    let response = |record: Value| -> Value {
        let mut record = record;
        let actual = source.as_ref().ok().and_then(|source| {
            std::fs::metadata(source)
                .ok()
                .filter(|m| m.is_file() && m.len() <= crate::artifacts::FILE_LIMIT as u64)
                .and_then(|_| std::fs::read(source).ok())
                .map(|b| sha(&b))
        });
        record["current_source_version"] = json!(actual.as_deref());
        record["source_unavailable"] = json!(actual.is_none());
        record["current_root"] = json!(scope.root);
        record["prior_root"] = json!(prior_root);
        record["source_changed"] = json!(
            record["dirty"] == true && actual.as_deref() != record["source_version"].as_str()
        );
        record
    };
    if method == "GET" {
        return Ok(response(prior.unwrap_or(
            json!({"root":scope.root,"path":path,"revision":null,"data":null,"dirty":false}),
        )));
    }
    ensure!(matches!(method, "PUT" | "DELETE"), "产物草稿接口不存在");
    ensure!(
        body["root"] == json!(private_scope.root),
        "产物草稿目录已变化，保留原窗口内容"
    );
    if prior_root {
        ensure!(
            body["current_root"] == json!(scope.root),
            "当前工作目录已变化，旧草稿未丢弃"
        )
    }
    let revision = prior
        .as_ref()
        .map(|r| &r["revision"])
        .unwrap_or(&Value::Null);
    if method == "PUT"
        && prior
            .as_ref()
            .is_some_and(|r| r["dirty"] == true && r["data"] == body["data"])
    {
        return Ok(response(prior.unwrap_or(Value::Null)));
    }
    ensure!(
        revision == &body["revision"],
        "产物草稿版本冲突，保留本地内容，请核对其他窗口"
    );
    if method == "DELETE" {
        ensure!(body["reviewed"] == true, "请明确确认草稿已保存或丢弃")
    } else {
        validate(&body["data"])?
    }
    let data = if method == "DELETE" {
        Value::Null
    } else {
        body["data"].clone()
    };
    let records = app.store.entities(KIND)?;
    if method == "PUT" && prior.as_ref().is_none_or(|r| r["dirty"] != true) {
        ensure!(
            records.iter().filter(|r| r["dirty"] == true).count() < 128,
            "活动产物草稿过多，请先保存部分草稿"
        );
        ensure!(
            records
                .iter()
                .filter(|r| belongs(r, scope) && r["dirty"] == true)
                .count()
                < 32,
            "当前聊天已有32个产物草稿，请先保存部分草稿"
        );
    }
    ensure!(
        records
            .iter()
            .filter(|r| r["dirty"] == true && !(belongs(r, &private_scope) && r["path"] == path))
            .map(|r| r["data"].to_string().len())
            .sum::<usize>()
            + data.to_string().len()
            <= 64_000_000,
        "本机产物草稿总量超过64MB，请先下载或保存部分草稿"
    );
    let record = json!({"root":private_scope.root,"project_id":scope.project,"thread_id":scope.thread,"path":path,"revision":id("artifact-draft"),"source_version":data["version"],"data":data,"dirty":method=="PUT","updated_at":now()});
    let stored = if let Some(prior) = prior {
        app.store.compare_and_put(KIND, &key, &prior, &record)?
    } else {
        app.store.insert_if_absent(KIND, &key, &record)?
    };
    ensure!(stored, "产物草稿版本冲突，保留本地内容，请核对其他窗口");
    Ok(response(record))
}

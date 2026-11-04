//! Protected local draft persistence with optimistic version checks.
use crate::{Workbench, workspace::Scope};
use anyhow::{Result, ensure};
use serde_json::{Value, json};
pub mod artifact;
pub fn handle(
    app: &Workbench,
    scope: &Scope,
    method: &str,
    kind: &str,
    body: &Value,
) -> Result<Value> {
    ensure!(matches!(kind, "editor" | "composer"), "草稿类型无效");
    let key = crate::types::sha(
        json!([scope.project, scope.thread, scope.root, kind])
            .to_string()
            .as_bytes(),
    );
    let prior = app.store.entity("draft", &key)?;
    if method == "GET" {
        return Ok(prior.unwrap_or(json!({"revision":null,"data":null,"root":scope.root})));
    }
    ensure!(method == "PUT", "草稿接口不存在");
    ensure!(
        body["root"].as_str() == scope.root.to_str(),
        "草稿目录已变化"
    );
    ensure!(
        prior
            .as_ref()
            .map(|p| &p["revision"])
            .unwrap_or(&Value::Null)
            == &body["revision"],
        "草稿版本冲突，保留本地内容，请核对其他窗口"
    );
    let data = &body["data"];
    ensure!(
        data.to_string().len() <= 6_000_000,
        "草稿超过6MB，请先保存部分文件"
    );
    if kind == "editor" {
        let drafts = data
            .as_array()
            .filter(|v| v.len() <= 32)
            .ok_or_else(|| anyhow::anyhow!("文件草稿格式无效"))?;
        let mut paths = std::collections::HashSet::new();
        for draft in drafts {
            let path = draft["path"]
                .as_str()
                .ok_or_else(|| anyhow::anyhow!("草稿文件路径无效"))?;
            scope.path(app, path)?;
            ensure!(paths.insert(path), "草稿路径重复");
            ensure!(
                draft["root"].as_str() == scope.root.to_str(),
                "草稿文件目录不匹配"
            );
            for field in ["content", "saved"] {
                ensure!(
                    draft[field].as_str().is_some_and(
                        |s| s.len() <= crate::workspace::TEXT_LIMIT && !s.contains('\0')
                    ),
                    "文件草稿内容无效"
                );
            }
        }
    } else {
        ensure!(
            data["text"].as_str().is_some_and(|s| s.len() <= 240000)
                && data["plugins"].as_array().is_some_and(|a| a.len() <= 50),
            "输入框草稿格式无效"
        );
    }
    if kind == "composer" {
        let refs = crate::attachments::refs(&data["attachments"])?;
        crate::attachments::validate(app, scope, &refs, true)?;
        for plugin in data["plugins"].as_array().into_iter().flatten() {
            ensure!(
                plugin["id"]
                    .as_str()
                    .is_some_and(|s| !s.is_empty() && s.len() <= 200)
                    && plugin["name"]
                        .as_str()
                        .is_some_and(|s| !s.is_empty() && s.len() <= 300),
                "插件草稿格式无效"
            );
        }
    }
    let record = json!({"revision":crate::types::id("draft"),"root":scope.root,"data":data,"updated_at":crate::types::now()});
    app.store.put("draft", &key, record.clone())?;
    Ok(record)
}

pub fn ensure_clean(app: &Workbench, scope: &Scope) -> Result<()> {
    let key = crate::types::sha(
        json!([scope.project, scope.thread, scope.root, "editor"])
            .to_string()
            .as_bytes(),
    );
    if let Some(draft) = app.store.entity("draft", &key)? {
        ensure!(
            !draft["data"].as_array().is_some_and(|files| files
                .iter()
                .any(|f| f["content"] != f["saved"] || f["create"] == true)),
            "当前聊天有未保存的文件草稿，请保存或关闭草稿后启动任务"
        );
    }
    artifact::ensure_clean(app, scope)?;
    Ok(())
}

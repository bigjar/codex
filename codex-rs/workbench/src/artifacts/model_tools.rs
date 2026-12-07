//! Typed document tools use the same run authority/approvals and observed-version
//! boundary as file tools; UI busy guards are not an authority shortcut.
use crate::{
    execution::files::Files,
    runtime::RunContext,
    types::{Permission, sha},
    workspace::Scope,
};
use anyhow::{Result, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde_json::{Value, json};
use std::io::Write;
use std::sync::Arc;

fn current_scope(ctx: &RunContext) -> Result<Scope> {
    let scope = Scope::resolve(&ctx.app, &ctx.request.workspace_id, &ctx.request.thread_id)?;
    ensure!(scope.root == ctx.root, "产物工作目录已变化，请重新开始运行");
    Ok(scope)
}
fn projection(
    mut view: Value,
    start: usize,
    limit: usize,
    offset: usize,
    content_limit: usize,
) -> Value {
    fn strip_binary(value: &mut Value) {
        match value {
            Value::Object(object) => {
                if object.remove("data").is_some() {
                    object.insert("binary_omitted".into(), json!(true));
                }
                for value in object.values_mut() {
                    strip_binary(value);
                }
            }
            Value::Array(values) => {
                for value in values {
                    strip_binary(value);
                }
            }
            _ => {}
        }
    }
    strip_binary(&mut view);
    if let Some(object) = view.as_object_mut() {
        object.remove("data");
        object.remove("layout");
    }
    let parts = view["parts"].as_array().cloned().unwrap_or_default();
    view["total_parts"] = json!(parts.len());
    view["parts"] = json!(
        parts
            .into_iter()
            .skip(start)
            .take(limit)
            .collect::<Vec<_>>()
    );
    view["start_part"] = json!(start);
    let total = view["total_parts"].as_u64().unwrap_or(0) as usize;
    if start + limit < total {
        view["next_part"] = json!(start + limit)
    }
    if let Some(sheets) = view["sheets"].as_array_mut() {
        for sheet in sheets {
            if let Some(cells) = sheet["cells"].as_array_mut() {
                let total = cells.len();
                cells.truncate(200);
                sheet["total_cells"] = json!(total);
                sheet["cells_truncated"] = json!(total > 200)
            }
        }
    }
    if let Some(rows) = view["rows"].as_array_mut() {
        rows.truncate(200)
    }
    if let Some(content) = view["content"].as_str() {
        let total = content.chars().count();
        let page = content
            .chars()
            .skip(offset)
            .take(content_limit)
            .collect::<String>();
        let end = offset.saturating_add(page.chars().count());
        view["content"] = json!(page);
        view["content_offset"] = json!(offset);
        view["total_content_chars"] = json!(total);
        view["content_truncated"] = json!(offset > 0 || end < total);
        if end < total {
            view["next_content_offset"] = json!(end)
        }
    }
    view["untrusted"] = json!(true);
    view
}
async fn create_presentation(ctx: &RunContext, raw: &str, slides: &Value) -> Result<Value> {
    ensure!(
        ctx.request.permission_mode != Permission::ReadOnly,
        "只读模式禁止新建产物"
    );
    ensure!(
        super::extension(raw) == "pptx",
        "新建演示文稿需要 .pptx 文件名"
    );
    let bytes = super::objects::create_presentation(slides)?;
    let version = sha(&bytes);
    let _gate = ctx.app.configuration_gate.acquire().await?;
    let scope = current_scope(ctx)?;
    let path = scope.path(&ctx.app, raw)?;
    crate::workspace::reject_symlinks(&ctx.app, &scope, raw)?;
    ensure!(
        !path.exists(),
        "目标已存在，请另选文件名或用 artifact_edit 编辑原件"
    );
    let parent = path.parent().ok_or_else(|| anyhow::anyhow!("缺少父目录"))?;
    let mut temp = tempfile::NamedTempFile::new_in(parent)?;
    temp.write_all(&bytes)?;
    temp.as_file().sync_all()?;
    let edit = crate::types::id("edit");
    let mut record = json!({"id":edit,"kind":"presentation_created","run_id":ctx.rid,"thread_id":scope.thread,"project_id":scope.project,"root":scope.root,"path":path,"after_hash":version,"status":"prepared"});
    ctx.app.store.put("edit", &edit, record.clone())?;
    let commit = (|| -> Result<()> {
        ensure!(!ctx.cancel.is_cancelled(), "任务已取消");
        crate::workspace::reject_symlinks(&ctx.app, &scope, raw)?;
        ensure!(scope.path(&ctx.app, raw)? == path, "目标路径已变化");
        temp.persist_noclobber(&path)?;
        Ok(())
    })();
    if let Err(error) = commit {
        record["status"] = json!("failed");
        ctx.app.store.put("edit", &edit, record)?;
        return Err(error);
    }
    record["status"] = json!("finished");
    ctx.app.store.put("edit", &edit, record).map_err(|e| {
        crate::integrations::ExternalOutcomeUnknown(format!("演示文稿已保存，回执待核对：{e}"))
    })?;
    Ok(
        json!({"path":raw,"version":version,"size":bytes.len(),"edit_id":edit,"slide_count":slides.as_array().map(Vec::len)}),
    )
}

pub async fn execute(ctx: Arc<RunContext>, name: &str, body: Value) -> Result<Value> {
    let scope = current_scope(&ctx)?;
    let raw = body["path"]
        .as_str()
        .ok_or_else(|| anyhow::anyhow!("缺少产物路径"))?;
    ensure!(super::supported(raw), "不支持此类型化产物");
    if name == "create_presentation" {
        return create_presentation(&ctx, raw, &body["slides"]).await;
    }
    let path = scope.path(&ctx.app, raw)?;
    super::reject_links(&ctx.app, &scope, raw)?;
    let original = Files::new(&ctx).read_artifact(&path).await?;
    let version = sha(&original);
    if name == "artifact_open" {
        if let Some(check) = body.get("delivery_check") {
            ensure!(ctx.agent_id.is_none(), "最终交付校验需要主会话");
            let verified = super::verification::check(raw, &original, check)?;
            let relative = crate::workspace::project_roots::display(
                &ctx.app,
                &scope.project,
                &scope.root,
                &path,
            )?;
            return Ok(json!({"ok":true,"result":verified,"verified_files":{relative:version}}));
        }
        ctx.observed
            .lock()
            .await
            .insert(ctx.observed_key(&path), version);
        let start = body["start_part"].as_u64().unwrap_or(0) as usize;
        let limit = body["max_parts"].as_u64().unwrap_or(100).clamp(1, 200) as usize;
        let offset = body["content_offset"].as_u64().unwrap_or(0).min(5_000_000) as usize;
        let content_limit = body["content_limit"]
            .as_u64()
            .unwrap_or(4000)
            .clamp(1, 16000) as usize;
        let mut view = super::parse(raw, &original)?;
        view["path"] = json!(raw);
        return Ok(projection(view, start, limit, offset, content_limit));
    }
    ensure!(
        name == "artifact_edit" && ctx.request.permission_mode != Permission::ReadOnly,
        "只读模式禁止修改产物"
    );
    ensure!(
        body["version"] == version
            && ctx.observed.lock().await.get(&ctx.observed_key(&path)) == Some(&version),
        "编辑前必须artifact_open读取当前版本，不能覆盖变化后的文件"
    );
    // Keep large image bytes out of model arguments and tool evidence. Only a
    // current-scope immutable image attachment can supply an object resource;
    // inherited history preview alone is not permission to reuse an attachment.
    let mut edit_body = body.clone();
    if let Some(operations) = edit_body
        .get_mut("operations")
        .and_then(Value::as_array_mut)
    {
        for operation in operations {
            if operation["kind"] != "insert_image" {
                continue;
            }
            let Some(id) = operation["attachment_id"].as_str() else {
                continue;
            };
            ensure!(
                operation.get("data").is_none(),
                "图片只能选择附件或base64中的一种来源"
            );
            let item = crate::attachments::load(
                &ctx.app,
                &scope,
                &crate::attachments::AttachmentRef { id: id.to_owned() },
            )?;
            ensure!(item["kind"] == "image", "Office图片对象需要PNG或JPEG附件");
            let preview = crate::attachments::preview(&ctx.app, &scope, id)?;
            let data = preview["image_url"]
                .as_str()
                .and_then(|s| s.split_once(','))
                .map(|(_, data)| data.to_owned())
                .ok_or_else(|| anyhow::anyhow!("图片附件快照不可用"))?;
            operation["data"] = json!(data);
            if operation.get("name").is_none() {
                operation["name"] = item["name"].clone();
            }
        }
    }
    let bytes = super::edited(raw, &original, &edit_body)?;
    let after = sha(&bytes);
    let edit = crate::types::id("edit");
    let before_revision = sha(json!([scope.project, scope.root, raw, version])
        .to_string()
        .as_bytes());
    let mut record = json!({"id":edit,"kind":"artifact","run_id":ctx.rid,"thread_id":ctx.request.thread_id,"project_id":scope.project,"root":scope.root,"path":path,"relative_path":raw,"before_revision":before_revision,"before_hash":version,"after_hash":after,"status":"prepared"});
    let _gate = ctx.app.configuration_gate.acquire().await?;
    current_scope(&ctx)?;
    ensure!(!ctx.cancel.is_cancelled(), "任务已取消");
    ctx.app.store.put("edit", &edit, record.clone())?;
    if let Err(error) = super::commit_bytes(&ctx.app, &scope, raw, &original, &bytes) {
        let unknown = super::read_file(&path)
            .ok()
            .is_none_or(|current| current != original);
        record["status"] = json!(if unknown { "unknown" } else { "failed" });
        let _ = ctx.app.store.put("edit", &edit, record);
        if unknown {
            return Err(crate::integrations::ExternalOutcomeUnknown(format!(
                "产物写入结果需核对：{error}"
            ))
            .into());
        }
        return Err(error);
    }
    record["status"] = json!("finished");
    ctx.app.store.put("edit", &edit, record).map_err(|error| {
        crate::integrations::ExternalOutcomeUnknown(format!("产物已写入，编辑回执未保存：{error}"))
    })?;
    ctx.observed
        .lock()
        .await
        .insert(ctx.observed_key(&path), after);
    Ok(
        json!({"path":raw,"edit_id":edit,"artifact":projection(super::parse(raw,&bytes)?,0,100,0,4000),"notice":"修改已保存并记录不可变版本；edit_restore仅在没有后续修改且旧快照尚未过期时恢复。"}),
    )
}
pub async fn restore(ctx: Arc<RunContext>, mut edit: Value) -> Result<Value> {
    ensure!(
        ctx.request.permission_mode != Permission::ReadOnly,
        "只读模式禁止恢复产物"
    );
    let scope = current_scope(&ctx)?;
    ensure!(
        edit["project_id"] == scope.project
            && edit["root"] == json!(scope.root)
            && edit["thread_id"] == scope.thread,
        "产物修改不属于当前工作目录或聊天"
    );
    ensure!(
        edit["status"] == "finished",
        "产物编辑未确认或已恢复，请先核对现场"
    );
    let raw = edit["relative_path"]
        .as_str()
        .ok_or_else(|| anyhow::anyhow!("产物回执路径缺失"))?
        .to_owned();
    let path = scope.path(&ctx.app, &raw)?;
    super::reject_links(&ctx.app, &scope, &raw)?;
    let original = Files::new(&ctx).read_artifact(&path).await?;
    ensure!(
        sha(&original) == edit["after_hash"],
        "产物已有后续修改，拒绝覆盖"
    );
    let revision = edit["before_revision"]
        .as_str()
        .ok_or_else(|| anyhow::anyhow!("旧版本快照缺失"))?;
    let view =
        super::revisions::handle(&ctx.app, &scope, "GET", &[revision], &json!({"path":raw}))?;
    let bytes = STANDARD.decode(view["data"].as_str().unwrap_or(""))?;
    ensure!(sha(&bytes) == edit["before_hash"], "旧版本快照不匹配");
    let _gate = ctx.app.configuration_gate.acquire().await?;
    current_scope(&ctx)?;
    ensure!(!ctx.cancel.is_cancelled(), "任务已取消");
    super::commit_bytes(&ctx.app, &scope, &raw, &original, &bytes).map_err(|error| {
        crate::integrations::ExternalOutcomeUnknown(format!("恢复结果需核对：{error}"))
    })?;
    edit["status"] = json!("restored");
    let id = edit["id"].as_str().unwrap_or("").to_string();
    ctx.app.store.put("edit", &id, edit).map_err(|error| {
        crate::integrations::ExternalOutcomeUnknown(format!("已恢复，但回执未保存：{error}"))
    })?;
    let version = sha(&bytes);
    ctx.observed
        .lock()
        .await
        .insert(ctx.observed_key(&path), version.clone());
    Ok(json!({"path":raw,"restored":true,"version":version}))
}

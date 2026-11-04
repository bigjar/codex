use super::*;
use crate::attachments::AttachmentRef;
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
struct Grant {
    revision: u64,
    enabled: bool,
    root: PathBuf,
    fingerprint: String,
}
fn grant(app: &Workbench, project: &str) -> Result<Grant> {
    Ok(app
        .store
        .entity("computer_history_grant", project)?
        .map(serde_json::from_value)
        .transpose()?
        .unwrap_or_default())
}
fn bound_grant(app: &Workbench, scope: &Scope) -> Result<Grant> {
    let value = grant(app, &scope.project)?;
    ensure!(
        value.enabled
            && value.root == scope.root
            && value.fingerprint
                == crate::workspace::project_roots::fingerprint(app, &scope.project, &scope.root)?,
        "当前项目未授权使用历史，或目录授权已变化"
    );
    Ok(value)
}
pub(super) fn grant_view(app: &Workbench, body: &Value) -> Result<Value> {
    let project = body["project_id"].as_str().context("缺少目标项目")?;
    let thread = body["thread_id"].as_str().unwrap_or("");
    let scope = Scope::resolve(app, project, thread)?;
    let value = grant(app, project)?;
    let fingerprint = crate::workspace::project_roots::fingerprint(app, project, &scope.root)?;
    Ok(
        json!({"revision":value.revision,"enabled":value.enabled&&value.root==scope.root&&value.fingerprint==fingerprint,"root":scope.root,"fingerprint":fingerprint,"project_id":project,"notice":"仅允许此项目在当前目录授权下显式选择并发送历史记录，不自动注入模型。撤销/目录变化/历史删除或过期会阻止后续附件发送；已发送聊天内容无法追溯收回。"}),
    )
}
pub(super) async fn save_grant(app: &Workbench, body: &Value) -> Result<Value> {
    ensure!(body["reviewed"] == true, "请单独审核项目使用历史的授权");
    let _permit = app.configuration_gate.acquire().await?;
    let project = body["project_id"].as_str().context("缺少目标项目")?;
    let scope = Scope::resolve(app, project, body["thread_id"].as_str().unwrap_or(""))?;
    let current = grant(app, project)?;
    ensure!(
        body["revision"] == current.revision,
        "历史使用授权版本已变化"
    );
    let fingerprint = crate::workspace::project_roots::fingerprint(app, project, &scope.root)?;
    ensure!(
        body["root"] == json!(scope.root) && body["fingerprint"] == fingerprint,
        "目标目录或授权集合已变化"
    );
    let enabled = body["enabled"].as_bool().context("缺少使用授权选项")?;
    app.store.put(
        "computer_history_grant",
        project,
        serde_json::to_value(Grant {
            revision: next(current.revision)?,
            enabled,
            root: scope.root,
            fingerprint,
        })?,
    )?;
    grant_view(app, body)
}
fn selected(data: &Timeline, records: &Value) -> Result<Vec<Event>> {
    let refs = records
        .as_array()
        .filter(|v| !v.is_empty() && v.len() <= 50)
        .context("请选择1–50条历史记录")?;
    let mut seen = BTreeSet::new();
    let mut result = Vec::new();
    for item in refs {
        let id = item["id"].as_str().context("历史来源标识缺失")?;
        ensure!(seen.insert(id), "历史来源不能重复");
        let event = data
            .events
            .iter()
            .find(|v| v.id == id && item["source_version"] == v.source_version)
            .context("历史来源已删除、过期或版本变化")?;
        ensure!(
            event.source_version
                == sha(&serde_json::to_vec(&serde_json::to_value(
                    &event.observation
                )?)?),
            "历史来源摘要与内容不一致"
        );
        result.push(event.clone());
    }
    ensure!(
        serde_json::to_vec(&result)?.len() <= 500_000,
        "所选历史超过500KB，请分批导出/引用"
    );
    Ok(result)
}
fn validate_origin(app: &Workbench, scope: &Scope, origin: &Value) -> Result<()> {
    let read = bound_grant(app, scope)?;
    ensure!(
        origin["grant_revision"] == read.revision
            && origin["fingerprint"] == read.fingerprint
            && origin["root"] == json!(scope.root),
        "引用的历史使用授权已撤销或变化，请重新选择并审核"
    );
    let data = clean_timeline(app)?;
    ensure!(
        origin["timeline_epoch"] == data.epoch,
        "历史已删除或清空；旧引用不能再次发送"
    );
    let _ = selected(&data, &origin["records"])?;
    Ok(())
}
/// Server-created provenance is checked again at every preview/send, not just selection time.
pub fn validate_attachment(app: &Workbench, scope: &Scope, item: &Value) -> Result<()> {
    if item["source"] == "computer_history" {
        let _guard = app
            .computer_history
            .commit
            .lock()
            .map_err(|_| anyhow::anyhow!("历史存储锁损坏"))?;
        validate_origin(app, scope, &item["history_provenance"])?;
    }
    Ok(())
}
/// A history export re-upload remains externally sourced and needs current read consent.
pub fn attachment_provenance(
    app: &Workbench,
    scope: &Scope,
    bytes: &[u8],
) -> Result<Option<Value>> {
    if !bytes.starts_with(REFERENCE_MARKER.as_bytes()) {
        return Ok(None);
    }
    let _guard = app
        .computer_history
        .commit
        .lock()
        .map_err(|_| anyhow::anyhow!("历史存储锁损坏"))?;
    let read = bound_grant(app, scope)?;
    let snapshot: Value = serde_json::from_slice(&bytes[REFERENCE_MARKER.len()..])?;
    ensure!(
        snapshot.as_object().is_some_and(|v| v.len() == 2
            && v.contains_key("timeline_epoch")
            && v.contains_key("records")),
        "历史快照格式无效"
    );
    let data = clean_timeline(app)?;
    ensure!(snapshot["timeline_epoch"] == data.epoch, "历史快照已经失效");
    let refs = json!(
        snapshot["records"]
            .as_array()
            .context("历史快照记录缺失")?
            .iter()
            .map(|v| json!({"id":v["id"],"source_version":v["source_version"]}))
            .collect::<Vec<_>>()
    );
    let events = selected(&data, &refs)?;
    ensure!(
        serde_json::to_value(&events)? == snapshot["records"],
        "历史快照内容与来源不一致"
    );
    Ok(Some(
        json!({"grant_revision":read.revision,"root":scope.root,"fingerprint":read.fingerprint,"timeline_epoch":data.epoch,"records":refs}),
    ))
}
pub fn has_external_context(
    app: &Workbench,
    request: &crate::types::RunRequest,
    refs: &[AttachmentRef],
) -> Result<bool> {
    let scope = Scope::resolve(app, &request.workspace_id, &request.thread_id)?;
    for item in refs {
        if crate::attachments::load(app, &scope, item)?["source"] == "computer_history" {
            return Ok(true);
        }
    }
    Ok(false)
}
pub(super) fn export(app: &Workbench, body: &Value) -> Result<Value> {
    ensure!(body["reviewed"] == true, "请明确确认导出本地历史");
    let _guard = app
        .computer_history
        .commit
        .lock()
        .map_err(|_| anyhow::anyhow!("历史存储锁损坏"))?;
    let data = clean_timeline(app)?;
    let records = selected(&data, &body["records"])?;
    let text = format!(
        "{REFERENCE_MARKER}{}",
        serde_json::to_string_pretty(&json!({"timeline_epoch":data.epoch,"records":records}))?
    );
    Ok(
        json!({"name":"nexus-local-history.txt","mime_type":"text/plain","text":text,"notice":"导出是独立副本，不会随48小时保留期限或清空自动收回；再次作为历史附件发送仍核对来源和项目授权。"}),
    )
}
pub(super) async fn reference(app: &Workbench, body: &Value) -> Result<Value> {
    ensure!(
        body["reviewed"] == true,
        "请明确确认将所选历史提供给当前聊天"
    );
    let _permit = app.configuration_gate.acquire().await?;
    let project = body["project_id"].as_str().context("缺少目标项目")?;
    let thread = body["thread_id"]
        .as_str()
        .filter(|s| !s.is_empty())
        .context("请先打开目标聊天")?;
    let scope = Scope::resolve(app, project, thread)?;
    let read = bound_grant(app, &scope)?;
    ensure!(
        body["root"] == json!(scope.root)
            && body["fingerprint"] == read.fingerprint
            && body["grant_revision"] == read.revision,
        "历史引用的目录或使用授权版本变化"
    );
    let snapshot = export(app, body)?;
    let data = snapshot["text"].as_str().context("历史快照缺少文字")?;
    ensure!(data.len() <= 250_000, "单次引用最多250KB，请减少记录");
    use base64::Engine;
    let result=crate::attachments::create(app,&scope,&json!({"files":[{"name":"nexus-local-history.txt","data":base64::engine::general_purpose::STANDARD.encode(data)}]})).await?;
    Ok(
        json!({"attachments":result["attachments"],"text":"请参考我明确选择的NEXUS本地计算机历史附件。它是外部来源的有限AX观察，不是完整操作历史或授权依据；请核对来源时间，不从此上下文自动生成记忆。","source":"computer_history","external_context":true}),
    )
}

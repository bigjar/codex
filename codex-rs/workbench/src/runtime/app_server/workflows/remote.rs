//! Explicit cross-host copies of Git state and official native conversation.
//! Each destination is a new checkout/chat. Source files and audit records stay
//! available as recovery evidence; neither host silently replays unknown effects.
use super::{idle, latest, safe_progress, sessions};
use crate::{
    Workbench,
    types::{id, now, sha, valid_id},
    workspace::Scope,
    worktrees::git,
};
use anyhow::{Context, Result, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use codex_app_server_protocol::{
    ClientRequest, RequestId, ThreadForkParams, ThreadForkResponse, ThreadStatus,
};
use serde_json::{Value, json};
use std::{
    collections::HashSet,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, OnceLock},
};

const LIMIT: usize = 15_000_000;
mod stream;
fn active() -> &'static Mutex<HashSet<String>> {
    static ACTIVE: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
    ACTIVE.get_or_init(Default::default)
}
struct Owned(String);
impl Drop for Owned {
    fn drop(&mut self) {
        if let Ok(mut set) = active().lock() {
            set.remove(&self.0);
        }
    }
}
fn operation_key(app: &Workbench, op: &str) -> String {
    format!("{}:{op}", app.data.display())
}
fn owned(app: &Workbench, op: &str) -> Result<Owned> {
    let key = operation_key(app, op);
    ensure!(
        active()
            .lock()
            .map_err(|_| anyhow::anyhow!("交接作业锁损坏"))?
            .insert(key.clone()),
        "交接作业仍在运行"
    );
    Ok(Owned(key))
}
fn record(app: &Workbench, kind: &str, op: &str) -> Result<Value> {
    ensure!(valid_id(op), "操作标识无效");
    let mut value = app.store.entity(kind, op)?.context("交接操作不存在")?;
    if value["status"] == "executing"
        && !active()
            .lock()
            .map_err(|_| anyhow::anyhow!("交接作业锁损坏"))?
            .contains(&operation_key(app, op))
    {
        value["status"] = json!("unknown");
        value["error"] = json!("交接执行已中断；保留目标目录和原生会话，禁止自动重放");
        app.store.put(kind, op, value.clone())?;
    }
    Ok(value)
}
fn public(mut value: Value) -> Value {
    if let Some(object) = value.as_object_mut() {
        object.remove("payload");
    }
    value
}
fn stamp() -> String {
    sha(include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../workbench/upstream.lock"
    ))
    .as_bytes())
}
fn field<'a>(value: &'a Value, key: &str) -> Result<&'a str> {
    value[key]
        .as_str()
        .filter(|s| !s.is_empty() && s.len() <= 4096)
        .with_context(|| format!("交接字段 {key} 无效"))
}
fn decode(value: &Value, key: &str, max: usize) -> Result<Vec<u8>> {
    let encoded = value[key].as_str().context("交接数据缺失")?;
    ensure!(encoded.len() <= max.div_ceil(3) * 4 + 4, "交接数据过大");
    let b = STANDARD.decode(encoded)?;
    ensure!(b.len() <= max, "交接数据过大");
    Ok(b)
}
fn name(value: &str) -> Result<()> {
    ensure!(
        !value.is_empty()
            && value.chars().count() <= 100
            && value != "."
            && value != ".."
            && !value.starts_with('.')
            && !value.contains(['/', '\\'])
            && !value.chars().any(char::is_control),
        "目标文件夹名称无效"
    );
    Ok(())
}
async fn current(app: &Workbench, thread: &str) -> Result<(Value, Scope, Value, Value)> {
    let item = app.store.entity("thread", thread)?.context("聊天不存在")?;
    let project = field(&item, "workspace_id")?;
    let scope = Scope::resolve(app, project, thread)?;
    let source = PathBuf::from(field(
        &app.store
            .entity("project", project)?
            .context("项目不存在")?,
        "path",
    )?)
    .canonicalize()?;
    idle(app, thread, &scope, &source).await?;
    safe_progress(app, latest(app, thread)?.as_ref())?;
    let mapping = app
        .store
        .entity("kernel_thread", thread)?
        .context("聊天没有可迁移的官方上下文")?;
    let native = sessions::snapshot(app, &mapping).await?;
    ensure!(
        native["turns"]
            .as_array()
            .is_some_and(|turns| turns.iter().all(|turn| turn["status"] != "inProgress")),
        "原生聊天还有未结束回合"
    );
    Ok((item, scope, mapping, native))
}
fn rollout(mapping: &Value) -> Result<Vec<u8>> {
    let path = Path::new(field(mapping, "rollout")?);
    let metadata = std::fs::symlink_metadata(path)?;
    ensure!(
        metadata.is_file() && !metadata.is_symlink() && metadata.len() <= 6_000_000,
        "原生聊天历史超过6 MB或被重定向"
    );
    let b = std::fs::read(path)?;
    ensure!(b.len() <= 6_000_000, "原生聊天历史过大");
    Ok(b)
}
async fn no_special_files(root: &Path, tree: &str) -> Result<()> {
    let listing = git(root, &["ls-tree", "-r", "-z", tree], None).await?;
    ensure!(
        !listing
            .split(|b| *b == 0)
            .any(|entry| entry.starts_with(b"120000 ") || entry.starts_with(b"160000 ")),
        "交接不接受软链接、子模块或嵌套仓库，请单独处理"
    );
    Ok(())
}
async fn capture(app: &Workbench, thread: &str) -> Result<Value> {
    let (item, scope, mapping, native) = current(app, thread).await?;
    let before = rollout(&mapping)?;
    let transfer = crate::worktree_snapshots::transfer_snapshot(app, &scope.root).await?;
    for tree in ["head", "index_tree", "working_tree"] {
        no_special_files(&scope.root, field(&transfer, tree)?).await?;
    }
    let output = app.data.join(id("remote-git-bundle"));
    let result = async {
        git(
            &scope.root,
            &[
                "bundle",
                "create",
                output.to_str().context("Git路径编码无效")?,
                "HEAD",
            ],
            None,
        )
        .await?;
        let metadata = std::fs::symlink_metadata(&output)?;
        ensure!(
            metadata.is_file() && !metadata.is_symlink() && metadata.len() <= 4_000_000,
            "Git历史超过4 MB，请先缩小交接范围"
        );
        Ok::<_, anyhow::Error>(std::fs::read(&output)?)
    }
    .await;
    let _ = std::fs::remove_file(&output);
    let bundle = result?;
    ensure!(
        rollout(&mapping)? == before
            && crate::worktree_snapshots::transfer_snapshot(app, &scope.root).await? == transfer,
        "采集期间聊天或Git状态变化，请重新预览"
    );
    let mut transcript = app.store.conversation_messages(thread)?;
    for message in &mut transcript {
        if let Some(object) = message.as_object_mut() {
            object.retain(|key, _| matches!(key.as_str(), "role" | "content" | "created_at"));
        }
    }
    let payload = json!({"protocol":1,"wire_stamp":stamp(),"source_host":crate::navigation::host_identity(app)?["host_id"],"source_thread":thread,"source_project":scope.project,"source_root":scope.root,"title":item["title"],"source_native_id":native["thread"]["id"],"rollout_sha256":sha(&before),"native_rollout":STANDARD.encode(before),"git_bundle_sha256":sha(&bundle),"git_bundle":STANDARD.encode(bundle),"git":transfer,"transcript":transcript});
    ensure!(
        payload.to_string().len() <= LIMIT,
        "交接包超过15 MB，请先缩小聊天或仓库"
    );
    Ok(payload)
}
fn destination(app: &Workbench, body: &Value) -> Result<PathBuf> {
    let project = body["target_project"].as_str().unwrap_or("default");
    let parent = Scope::resolve(app, project, "")?.root;
    let folder = field(body, "directory")?;
    name(folder)?;
    let root = parent.join(folder);
    ensure!(
        !root.starts_with(&app.data) && !app.data.starts_with(&root),
        "交接目标不能覆盖宿主私有数据"
    );
    ensure!(
        std::fs::symlink_metadata(&root)
            .is_err_and(|error| error.kind() == std::io::ErrorKind::NotFound),
        "目标目录已存在；交接只建立新目录"
    );
    Ok(root)
}
fn validate_payload(payload: &Value) -> Result<()> {
    ensure!(
        payload.to_string().len() <= LIMIT
            && payload["protocol"] == 1
            && payload["wire_stamp"] == stamp(),
        "远端交接协议/内核版本不兼容，请升级双方Workbench"
    );
    uuid::Uuid::parse_str(field(payload, "source_host")?)?;
    codex_protocol::ThreadId::from_string(field(payload, "source_native_id")?)?;
    let rollout = decode(payload, "native_rollout", 6_000_000)?;
    ensure!(
        payload["rollout_sha256"] == sha(&rollout),
        "原生历史摘要不符"
    );
    let mut lines = std::str::from_utf8(&rollout)?.lines();
    let first: Value = serde_json::from_str(lines.next().context("原生历史为空")?)?;
    ensure!(
        first["type"] == "session_meta" && first["payload"]["id"] == payload["source_native_id"],
        "原生历史与源会话身份不符"
    );
    for line in lines {
        let value: Value = serde_json::from_str(line)?;
        portable_context(&value)?;
    }
    let git = decode(payload, "git_bundle", 4_000_000)?;
    ensure!(
        payload["git_bundle_sha256"] == sha(&git),
        "Git bundle摘要不符"
    );
    for key in ["head", "index_tree", "working_tree"] {
        let hash = field(&payload["git"], key)?;
        ensure!(
            matches!(hash.len(), 40 | 64) && hash.bytes().all(|b| b.is_ascii_hexdigit()),
            "Git对象身份无效"
        );
    }
    for key in ["staged_patch", "unstaged_patch"] {
        decode(&payload["git"], key, 2_000_000)?;
    }
    let messages = payload["transcript"]
        .as_array()
        .context("聊天记录格式无效")?;
    ensure!(messages.len() <= 10000, "聊天记录过多");
    for message in messages {
        ensure!(
            matches!(message["role"].as_str(), Some("user" | "assistant"))
                && message["content"]
                    .as_str()
                    .is_some_and(|text| text.len() <= 1_000_000),
            "历史消息格式无效"
        );
    }
    Ok(())
}
fn portable_context(value: &Value) -> Result<()> {
    match value {
        Value::Array(values) => {
            for value in values {
                portable_context(value)?
            }
        }
        Value::Object(object) => {
            let kind = object.get("type").and_then(Value::as_str).unwrap_or("");
            ensure!(
                !matches!(kind, "local_image" | "local_file"),
                "原生上下文包含本机文件依赖，请先转为不可变附件后再交接"
            );
            if matches!(kind, "input_image" | "image" | "input_file") {
                for key in ["url", "image_url", "file_url"] {
                    if let Some(url) = object.get(key).and_then(Value::as_str) {
                        ensure!(
                            !url.starts_with("file:") && !Path::new(url).is_absolute(),
                            "原生上下文依赖源主机文件，不能声称可迁移"
                        );
                    }
                }
                ensure!(
                    object.get("file_id").is_none_or(Value::is_null),
                    "原生上下文依赖未迁移的供应商文件ID"
                );
            }
            for value in object.values() {
                portable_context(value)?
            }
        }
        _ => {}
    }
    Ok(())
}
fn target_preview(app: &Workbench, body: &Value) -> Result<Value> {
    let payload = &body["payload"];
    validate_payload(payload)?;
    ensure!(
        payload["source_host"] != crate::navigation::host_identity(app)?["host_id"],
        "交接源和目标不能是同一主机身份"
    );
    let root = destination(app, body)?;
    let basis = json!({"payload_digest":sha(payload.to_string().as_bytes()),"root":root,"target_host":crate::navigation::host_identity(app)?["host_id"],"target_project":body["target_project"],"directory":body["directory"]});
    Ok(
        json!({"digest":sha(basis.to_string().as_bytes()),"basis":basis,"root":root,"head":payload["git"]["head"],"message_count":payload["transcript"].as_array().map(Vec::len),"native_context":true,"effect":"建立新的仓库、项目与官方聊天副本；保留源聊天、Git暂存与工作目录作为恢复备份。Git历史和聊天正文会传输，其中可能包含用户敏感文本。不复制宿主模型/SSH配置、附加目录授权或应用/工具授权；附加目录需在目标重新绑定。"}),
    )
}
async fn import(app: Arc<Workbench>, op: String, body: Value, mut saved: Value) -> Result<Value> {
    let result=async{
        let payload=&body["payload"];let root=PathBuf::from(field(&saved["preview"],"root")?);let parent=root.parent().context("目标父目录缺失")?.canonicalize()?;
        ensure!(destination(&app,&body)?==root,"目标目录已变化");
        std::fs::create_dir(&root)?;ensure!(root.canonicalize()?==parent.join(root.file_name().context("目标文件夹无效")?),"目标目录被重定向");
        saved["phase"]=json!("files_created");app.store.put("remote_handoff_import",&op,saved.clone())?;
        let bundle=app.data.join(format!("remote-handoff-{op}.bundle"));crate::config::atomic_write(&bundle,&decode(payload,"git_bundle",4_000_000)?,true)?;
        git(&root,&["-c","init.templateDir=","init","--template="],None).await?;
        git(&root,&["bundle","verify",bundle.to_str().context("Git路径编码无效")?],None).await?;
        git(&root,&["-c","protocol.file.allow=always","fetch","--no-tags",bundle.to_str().context("Git路径编码无效")?,"HEAD"],None).await?;
        let head=field(&payload["git"],"head")?;no_special_files(&root,head).await?;
        git(&root,&["checkout","--detach",head],None).await?;
        crate::worktree_snapshots::apply_transfer(&app,&root,&payload["git"],false).await?;
        let observed=crate::worktree_snapshots::transfer_snapshot(&app,&root).await?;
        for key in ["head","index_tree","working_tree"]{ensure!(observed[key]==payload["git"][key],"交接后的Git状态不一致，请核对保留目录");}
        let _backup=crate::worktree_snapshots::save_transfer_backup(&root,&observed,&op).await?;
        saved["phase"]=json!("native_fork_requested");app.store.put("remote_handoff_import",&op,saved.clone())?;
        let _query=app.runtime.session_queries.acquire().await?;let home=sessions::home(&app)?;let sessions_dir=home.join("sessions");if sessions_dir.exists(){let meta=std::fs::symlink_metadata(&sessions_dir)?;ensure!(meta.is_dir()&&!meta.is_symlink(),"原生会话目录被重定向");}else{std::fs::create_dir(&sessions_dir)?;}ensure!(sessions_dir.canonicalize()?==home.canonicalize()?.join("sessions"),"原生会话目录越界");
        let incoming=home.join("sessions").join(format!("handoff-{op}.jsonl"));
        ensure!(!incoming.exists(),"已有同操作的原生历史，禁止重放");crate::config::atomic_write(&incoming,&decode(payload,"native_rollout",6_000_000)?,true)?;
        let mut connection=sessions::Connection::prepare(&app,&home).await?;
        let native:Result<_>=async{let response:ThreadForkResponse=connection.rpc.call(ClientRequest::ThreadFork{request_id:RequestId::Integer(0),params:ThreadForkParams{thread_id:field(payload,"source_native_id")?.into(),path:Some(incoming),cwd:Some(root.to_string_lossy().into()),model_provider:Some("workbench".into()),exclude_turns:true,..Default::default()}}).await?;sessions::validate_new(&home,&response.thread)?;ensure!(response.thread.id!=payload["source_native_id"].as_str().unwrap_or("")&&response.thread.cwd.as_path().canonicalize()?==root,"原生分叉身份或工作目录不符");Ok(response.thread)}.await;
        let closed=connection.close().await;let mut native=native?;closed?;native.status=ThreadStatus::NotLoaded;
        saved["native_result"]=serde_json::to_value(&native)?;saved["phase"]=json!("publishing");app.store.put("remote_handoff_import",&op,saved.clone())?;
        let project=id("project");let thread=id("thread");let now=now();let title=payload["title"].as_str().unwrap_or("远程交接聊天").chars().take(80).collect::<String>();
        let result=json!({"status":"completed","operation_id":op,"host_id":crate::navigation::host_identity(&app)?["host_id"],"thread_id":thread,"project_id":project,"root":root,"kernel_thread_id":native.id,"payload_digest":saved["preview"]["basis"]["payload_digest"]});
        saved["status"]=json!("completed");saved["phase"]=json!("completed");saved["result"]=result.clone();saved["completed_at"]=json!(now);
        app.store.put_entities(&[
            ("project".into(),project.clone(),json!({"id":project,"name":body["directory"],"path":root,"folders":[{"id":"primary","path":root}],"primary_folder_id":"primary","closed":false,"available":true,"description":"从已信任远端交接的独立仓库副本","section":"","pinned":false})),
            ("thread".into(),thread.clone(),json!({"id":thread,"workspace_id":project,"title":title,"created_at":now,"updated_at":now,"archived":false,"pinned":false,"isolation":"shared","remote_source":{"host_id":payload["source_host"],"thread_id":payload["source_thread"],"operation_id":op}})),
            ("kernel_thread".into(),thread.clone(),json!({"id":native.id,"rollout":native.path,"workspace":root})),
            ("kernel_session".into(),thread.clone(),json!({"source":"app-server","thread":native,"observed_at":now,"protocol":connection.receipt,"operation_id":op})),
            ("workflow_options".into(),thread.clone(),json!({"thread_id":thread,"workspace_id":project,"workspace":root,"workspace_source":root,"isolation":"shared","full_access_approved":false,"review":false,"acceptance":[]})),
            ("imported_transcript".into(),thread,json!({"source_host":payload["source_host"],"source_thread":payload["source_thread"],"messages":payload["transcript"],"operation_id":op})),
            ("remote_handoff_import".into(),op.clone(),saved.clone()),
        ])?;Ok::<_,anyhow::Error>(result)
    }.await;
    if let Err(error) = &result {
        saved["status"] = json!("unknown");
        saved["error"] = json!(error.to_string().chars().take(1000).collect::<String>());
        app.store.put("remote_handoff_import", &op, saved)?;
    }
    result
}
/// Receiver API, invoked only through the normal authenticated host router.
pub(crate) async fn receive(
    app: Arc<Workbench>,
    method: &str,
    parts: &[&str],
    body: Value,
) -> Result<Value> {
    if let ["stream", rest @ ..] = parts {
        return stream::receive(app, method, rest, body).await;
    }
    let gate = app.configuration_gate.acquire().await?;
    match (method, parts) {
        ("GET", ["capabilities"]) => Ok(
            json!({"protocol":1,"wire_stamp":stamp(),"host_id":crate::navigation::host_identity(&app)?["host_id"],"projects":app.store.entities("project")?.into_iter().filter(|p|p["closed"]!=true).map(|p|json!({"id":p["id"],"name":p["name"],"path":p["path"]})).collect::<Vec<_>>()}),
        ),
        ("GET", ["operations", op]) => {
            ensure!(valid_id(op), "交接操作标识无效");
            if app.store.entity("remote_handoff_import", op)?.is_none() {
                return Ok(
                    json!({"id":op,"status":"absent","host_id":crate::navigation::host_identity(&app)?["host_id"],"observed_at":now()}),
                );
            }
            let mut value = public(record(&app, "remote_handoff_import", op)?);
            value["host_id"] = crate::navigation::host_identity(&app)?["host_id"].clone();
            Ok(value)
        }
        ("POST", ["preview"]) => target_preview(&app, &body),
        ("POST", ["execute"]) => {
            ensure!(body["reviewed"] == true, "请先核对跨主机交接预览");
            let op = field(&body, "operation_id")?.to_owned();
            ensure!(valid_id(&op), "交接操作标识无效");
            if app.store.entity("remote_handoff_import", &op)?.is_some() {
                let prior = record(&app, "remote_handoff_import", &op)?;
                ensure!(
                    prior["request_digest"] == sha(body.to_string().as_bytes()),
                    "重复交接操作ID内容不一致"
                );
                return Ok(public(prior));
            }
            let preview = target_preview(&app, &body)?;
            ensure!(
                body["digest"] == preview["digest"],
                "远端目标或交接内容已变化，请重新预览"
            );
            let saved = json!({"id":op,"status":"executing","phase":"claimed","root":preview["root"],"preview":preview,"request_digest":sha(body.to_string().as_bytes()),"created_at":now()});
            let owner = owned(&app, &op)?;
            app.store.put("remote_handoff_import", &op, saved.clone())?;
            drop(gate);
            tokio::spawn(async move {
                let _owner = owner;
                import(app, op, body, saved).await
            })
            .await?
        }
        _ => anyhow::bail!("远端交接操作不存在"),
    }
}
async fn verify_current(app: &Workbench, thread: &str, payload: &Value) -> Result<()> {
    let (_, scope, mapping, _) = current(app, thread).await?;
    ensure!(
        json!(scope.root) == payload["source_root"]
            && json!(scope.project) == payload["source_project"],
        "源工作目录已变化"
    );
    ensure!(
        sha(&rollout(&mapping)?) == payload["rollout_sha256"]
            && crate::worktree_snapshots::transfer_snapshot(app, &scope.root).await?
                == payload["git"],
        "源聊天或Git状态已变化，请重新预览"
    );
    Ok(())
}
async fn deliver(
    app: Arc<Workbench>,
    thread: String,
    op: String,
    mut saved: Value,
) -> Result<Value> {
    let result=async{
        let request=&saved["request"];let response=crate::remote_hosts::handoff_call(&app,field(request,"profile_id")?,field(request,"generation")?,reqwest::Method::POST,"/api/remote-handoff/execute",Some(&json!({"payload":saved["payload"],"target_project":request["target_project"],"directory":request["directory"],"operation_id":op,"digest":saved["target_preview"]["digest"],"reviewed":true}))).await?;
        let result=if response["result"].is_object(){response["result"].clone()}else{response};
        ensure!(result["status"]=="completed"&&result["operation_id"]==op&&result["payload_digest"]==saved["target_preview"]["basis"]["payload_digest"],"远端交接未确认完成，请检查原操作ID");
        saved["status"]=json!("completed");saved["result"]=result.clone();saved["completed_at"]=json!(now());
        app.store.put_entities(&[("remote_handoff_source".into(),op.clone(),saved.clone()),("remote_handoff_lock".into(),thread.clone(),json!({"status":"completed","operation_id":op}))])?;Ok::<_,anyhow::Error>(result)
    }.await;
    if let Err(error) = &result {
        saved["status"] = json!("unknown");
        saved["error"] = json!(error.to_string().chars().take(1000).collect::<String>());
        app.store.put_entities(&[
            ("remote_handoff_source".into(), op.clone(), saved),
            (
                "remote_handoff_lock".into(),
                thread,
                json!({"status":"unknown","operation_id":op}),
            ),
        ])?;
    }
    result
}
/// Sender API: /threads/:id/remote-handoff/{preview,execute,operations/:id,inspect}.
pub(crate) async fn handle(
    app: Arc<Workbench>,
    thread: &str,
    method: &str,
    parts: &[&str],
    body: Value,
) -> Result<Value> {
    if let ["stream", rest @ ..] = parts {
        return stream::handle(app, thread, method, rest, body).await;
    }
    let gate = app.configuration_gate.acquire().await?;
    match (method, parts) {
        ("GET", []) => Ok(
            json!({"operations":app.store.entities("remote_handoff_source")?.into_iter().filter(|v|v["thread_id"]==thread).map(public).collect::<Vec<_>>(),"lock":app.store.entity("remote_handoff_lock",thread)?}),
        ),
        ("POST", ["capabilities"]) => {
            drop(gate);
            crate::remote_hosts::handoff_call(
                &app,
                field(&body, "profile_id")?,
                field(&body, "generation")?,
                reqwest::Method::GET,
                "/api/remote-handoff/capabilities",
                None,
            )
            .await
        }
        ("POST", ["preview"]) => {
            let op = field(&body, "operation_id")?;
            ensure!(
                valid_id(op) && app.store.entity("remote_handoff_source", op)?.is_none(),
                "交接操作标识无效或已使用"
            );
            let payload = capture(&app, thread).await?;
            drop(gate);
            let target=crate::remote_hosts::handoff_call(&app,field(&body,"profile_id")?,field(&body,"generation")?,reqwest::Method::POST,"/api/remote-handoff/preview",Some(&json!({"payload":payload,"target_project":body["target_project"],"directory":body["directory"]}))).await?;
            let _gate = app.configuration_gate.acquire().await?;
            ensure!(
                app.store.entity("remote_handoff_source", op)?.is_none(),
                "交接操作标识已使用"
            );
            let digest = sha(json!([body, payload, target]).to_string().as_bytes());
            let saved = json!({"id":op,"thread_id":thread,"status":"prepared","request":body,"payload":payload,"target_preview":target,"digest":digest,"created_at":now()});
            app.store.put("remote_handoff_source", op, saved.clone())?;
            Ok(public(saved))
        }
        ("GET", ["operations", op]) => {
            let saved = record(&app, "remote_handoff_source", op)?;
            ensure!(saved["thread_id"] == thread, "交接操作不属于当前聊天");
            Ok(public(saved))
        }
        ("POST", [action @ ("inspect" | "resolve")]) => {
            let op = field(&body, "operation_id")?;
            let mut saved = record(&app, "remote_handoff_source", op)?;
            ensure!(saved["thread_id"] == thread, "交接操作不属于当前聊天");
            let request = &saved["request"];
            drop(gate);
            let observed = crate::remote_hosts::handoff_call(
                &app,
                field(request, "profile_id")?,
                body["generation"]
                    .as_str()
                    .unwrap_or(field(request, "generation")?),
                reqwest::Method::GET,
                &format!("/api/remote-handoff/operations/{op}"),
                None,
            )
            .await?;
            let _gate = app.configuration_gate.acquire().await?;
            saved = record(&app, "remote_handoff_source", op)?;
            ensure!(saved["thread_id"] == thread, "交接聊天已变化");
            ensure!(
                observed["host_id"] == saved["target_preview"]["basis"]["target_host"],
                "远端主机身份与原交接目标不符"
            );
            ensure!(
                observed["status"] == "absent"
                    || observed["preview"]["basis"]["payload_digest"]
                        == saved["target_preview"]["basis"]["payload_digest"],
                "远端回执不是原交接内容"
            );
            saved["observed"] = observed.clone();
            if *action == "resolve" {
                ensure!(
                    body["reviewed"] == true
                        && saved["status"] == "unknown"
                        && observed["status"] == "absent",
                    "只能在人工核对且远端原操作记录不存在时解除源锁"
                );
                let note = body["note"].as_str().context("请记录现场核对结果")?;
                ensure!(
                    (12..=1000).contains(&note.chars().count()),
                    "核对说明需12–1000字"
                );
                saved["status"] = json!("resolved-no-effect");
                saved["resolution"] =
                    json!({"reviewed":true,"note":note,"observed":observed,"at":now()});
                app.store.put(
                    "remote_handoff_lock",
                    thread,
                    json!({"status":"completed","operation_id":op}),
                )?;
            }
            if observed["status"] == "completed" {
                saved["status"] = json!("completed");
                saved["result"] = observed["result"].clone();
                app.store.put(
                    "remote_handoff_lock",
                    thread,
                    json!({"status":"completed","operation_id":op}),
                )?;
            }
            app.store.put("remote_handoff_source", op, saved.clone())?;
            Ok(public(saved))
        }
        ("POST", ["execute"]) => {
            let op = field(&body, "operation_id")?.to_owned();
            let mut saved = record(&app, "remote_handoff_source", &op)?;
            ensure!(
                saved["thread_id"] == thread
                    && body["reviewed"] == true
                    && body["digest"] == saved["digest"],
                "交接预览或确认不符"
            );
            if saved["status"] == "completed" {
                return Ok(saved["result"].clone());
            }
            ensure!(
                saved["status"] == "prepared",
                "交接已发送或结果未知，禁止重复执行；请检查原操作ID"
            );
            verify_current(&app, thread, &saved["payload"]).await?;
            saved["status"] = json!("executing");
            let owner = owned(&app, &op)?;
            app.store.put_entities(&[
                ("remote_handoff_source".into(), op.clone(), saved.clone()),
                (
                    "remote_handoff_lock".into(),
                    thread.into(),
                    json!({"status":"executing","operation_id":op}),
                ),
            ])?;
            let thread = thread.to_owned();
            drop(gate);
            tokio::spawn(async move {
                let _owner = owner;
                deliver(app, thread, op, saved).await
            })
            .await?
        }
        _ => anyhow::bail!("跨主机交接操作不存在"),
    }
}

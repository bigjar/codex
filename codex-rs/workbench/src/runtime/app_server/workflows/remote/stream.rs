//! Resumable, versioned cross-host copies. Data upload is idempotent; native
//! forks are not. The import claim is durable before any filesystem/native effect.
use super::*;
use git_isolation::run as git;
use std::io::{Read, Seek, SeekFrom};
use storage::*;
#[path = "stream_capture.rs"]
mod capture;
#[path = "stream_git.rs"]
mod git_isolation;
#[path = "stream_storage.rs"]
mod storage;
const SOURCE: &str = "remote_handoff_stream_source";
const TARGET: &str = "remote_handoff_stream_import";
fn digest(m: &Manifest) -> Result<String> {
    Ok(sha(&serde_json::to_vec(m)?))
}
fn manifest(saved: &Value) -> Result<Manifest> {
    let m: Manifest = serde_json::from_value(saved["manifest"].clone())?;
    validate(&m)?;
    Ok(m)
}
fn status(app: &Workbench, kind: &str, op: &str) -> Result<Value> {
    let mut saved = record(app, kind, op)?;
    if saved["status"] == "uploading"
        && !active()
            .lock()
            .map_err(|_| anyhow::anyhow!("迁移锁损坏"))?
            .contains(&operation_key(app, op))
    {
        saved["status"] = json!(if saved["phase"] == "import-requested" {
            "unknown"
        } else {
            "paused"
        });
        app.store.put(kind, op, saved.clone())?;
    }
    Ok(saved)
}
fn exposed(mut saved: Value) -> Value {
    if let Some(o) = saved.as_object_mut() {
        o.remove("manifest");
    }
    public(saved)
}
fn preview(app: &Workbench, body: &Value) -> Result<Value> {
    let m: Manifest = serde_json::from_value(body["manifest"].clone())?;
    validate(&m)?;
    let target_host = crate::navigation::host_identity(app)?["host_id"].clone();
    ensure!(
        m.source_host != target_host.as_str().unwrap_or(""),
        "不能交接到同一主机"
    );
    let container = destination(app, body)?;
    let roots=m.roots.iter().map(|r|json!({"id":r.id,"source":r.source,"target":container.join("roots").join(&r.id),"kind":r.kind,"submodules":r.submodules.len(),"read_write_grant":true})).collect::<Vec<_>>();
    let basis = json!({"manifest_digest":digest(&m)?,"container":container,"roots":roots,"target_host":target_host,"target_project":body["target_project"],"directory":body["directory"]});
    Ok(
        json!({"digest":sha(basis.to_string().as_bytes()),"basis":basis,"root":basis["roots"][0]["target"],"head":m.roots[0].state["head"],"message_count":m.message_count,"total_bytes":m.blobs.iter().map(|b|b.size).sum::<u64>(),"chunk_bytes":CHUNK,"roots":roots,"effect":"复制全部列出的项目根和本地已检出子模块到目标新容器；确认本预览同时授权这些新根的读写。源目录/聊天保留，不复制SSH/模型配置、工具授权和未保存草稿。普通目录排除Git/凭据/宿主状态；Git历史可能包含敏感文本。上传可暂停并按摘要续传，原生导入未知时只核对原操作。"}),
    )
}
fn expected<'a>(saved: &'a Value, body: &Value) -> Result<&'a str> {
    let digest = field(saved, "manifest_digest")?;
    ensure!(
        body["manifest_digest"] == digest && body["source_host"] == saved["source_host"],
        "迁移manifest或源主机不符"
    );
    Ok(digest)
}
fn part_path(root: &Path, b: &Blob, n: usize) -> Result<PathBuf> {
    ensure!(hash(&b.hash) && n < b.chunks.len(), "chunk身份无效");
    let p = root.join(format!("{}.{n}.chunk", b.hash));
    if let Ok(m) = std::fs::symlink_metadata(&p) {
        ensure!(m.is_file() && !m.is_symlink(), "chunk暂存被重定向");
    }
    Ok(p)
}
fn chunk_size(b: &Blob, n: usize) -> usize {
    (b.size as usize - n * CHUNK).min(CHUNK)
}
fn missing(app: &Workbench, op: &str, m: &Manifest) -> Result<Vec<Value>> {
    let root = spool(app, "target", op)?;
    let mut missing = Vec::new();
    for b in &m.blobs {
        if file(&root, &b.hash)?.exists() {
            ensure!(
                digest_file(&file(&root, &b.hash)?, MAX_BLOB)? == b.hash,
                "目标完整对象被篡改"
            );
            continue;
        }
        for n in 0..b.chunks.len() {
            let p = part_path(&root, b, n)?;
            if p.exists() {
                ensure!(
                    std::fs::metadata(&p)?.len() == chunk_size(b, n) as u64
                        && digest_file(&p, CHUNK as u64)? == b.chunks[n],
                    "已上传chunk损坏；请取消此数据上传后重新预览"
                );
            } else {
                missing.push(json!({"blob":b.hash,"index":n}));
            }
        }
    }
    Ok(missing)
}
fn assemble(app: &Workbench, op: &str, m: &Manifest) -> Result<()> {
    let root = spool(app, "target", op)?;
    ensure!(missing(app, op, m)?.is_empty(), "迁移仍缺数据块");
    for b in &m.blobs {
        let target = file(&root, &b.hash)?;
        if target.exists() {
            continue;
        }
        let temp = root.join(id("assemble"));
        let mut out = std::fs::OpenOptions::new()
            .create_new(true)
            .write(true)
            .open(&temp)?;
        let result = (|| {
            for n in 0..b.chunks.len() {
                let mut input = std::fs::File::open(part_path(&root, b, n)?)?;
                std::io::copy(&mut input, &mut out)?;
            }
            out.sync_all()?;
            ensure!(
                std::fs::metadata(&temp)?.len() == b.size
                    && digest_file(&temp, MAX_BLOB)? == b.hash,
                "完整迁移对象摘要不符"
            );
            std::fs::rename(&temp, target)?;
            Ok::<_, anyhow::Error>(())
        })();
        let _ = std::fs::remove_file(temp);
        result?;
    }
    Ok(())
}
async fn remote(
    app: &Workbench,
    request: &Value,
    generation: Option<&str>,
    method: reqwest::Method,
    path: &str,
    body: Option<&Value>,
) -> Result<Value> {
    crate::remote_hosts::handoff_call(
        app,
        field(request, "profile_id")?,
        generation.unwrap_or(field(request, "generation")?),
        method,
        &format!("/api/remote-handoff/stream/{path}"),
        body,
    )
    .await
}
fn receiver_request(saved: &Value) -> Value {
    json!({"operation_id":saved["id"],"source_host":saved["manifest"]["source_host"],"manifest_digest":saved["manifest_digest"],"manifest":saved["manifest"],"target_project":saved["request"]["target_project"],"directory":saved["request"]["directory"],"digest":saved["target_preview"]["digest"],"reviewed":true})
}
fn receiver_result(value: Value) -> Value {
    if value["result"].is_object() {
        value["result"].clone()
    } else {
        value
    }
}
async fn deliver(
    app: Arc<Workbench>,
    thread: String,
    op: String,
    mut saved: Value,
) -> Result<Value> {
    let result=async{let m=manifest(&saved)?;let request=saved["request"].clone();let receiver=receiver_request(&saved);let observed=remote(&app,&request,None,reqwest::Method::POST,"prepare",Some(&receiver)).await?;ensure!(observed["host_id"]==saved["target_preview"]["basis"]["target_host"]&&observed["manifest_digest"]==saved["manifest_digest"],"目标接收身份已变化");if observed["status"]=="completed"{return Ok(receiver_result(observed))}ensure!(matches!(observed["status"].as_str(),Some("receiving")),"目标已经请求原生导入，禁止重放");let missing=observed["missing"].as_array().context("目标缺块清单无效")?;let store=spool(&app,"source",&op)?;let mut sent=0;
 for item in missing{let current=status(&app,SOURCE,&op)?;ensure!(current["pause_requested"]!=true,"上传已暂停，数据可按原操作续传");let blob=m.blobs.iter().find(|b|item["blob"]==b.hash).context("目标请求了未声明对象")?;let n=item["index"].as_u64().context("chunk序号无效")? as usize;ensure!(n<blob.chunks.len(),"chunk序号无效");let path=file(&store,&blob.hash)?;let mut input=std::fs::File::open(path)?;input.seek(SeekFrom::Start((n*CHUNK)as u64))?;let mut bytes=vec![0;chunk_size(blob,n)];input.read_exact(&mut bytes)?;ensure!(sha(&bytes)==blob.chunks[n],"源暂存chunk已损坏");let response=remote(&app,&request,None,reqwest::Method::POST,"chunk",Some(&json!({"operation_id":op,"manifest_digest":saved["manifest_digest"],"source_host":m.source_host,"blob":blob.hash,"index":n,"data":STANDARD.encode(bytes)}))).await?;ensure!(response["accepted"]==true,"chunk未确认");sent+=1;saved["pause_requested"]=status(&app,SOURCE,&op)?["pause_requested"].clone();saved["chunks_sent"]=json!(sent);app.store.put(SOURCE,&op,saved.clone())?;}
 let checked=remote(&app,&request,None,reqwest::Method::POST,"verify",Some(&receiver)).await?;ensure!(checked["verified"]==true,"目标内容未验证完成");capture::verify(&app,&thread,&op,&m).await?;saved["phase"]=json!("import-requested");app.store.put(SOURCE,&op,saved.clone())?;
 let imported=remote(&app,&request,None,reqwest::Method::POST,"execute",Some(&receiver)).await?;let result=receiver_result(imported);ensure!(result["status"]=="completed"&&result["operation_id"]==op&&result["manifest_digest"]==saved["manifest_digest"],"原生导入结果未确认，请核对原操作ID");Ok::<_,anyhow::Error>(result)}.await;
    match result {
        Ok(result) => {
            saved["status"] = json!("completed");
            saved["result"] = result.clone();
            saved["completed_at"] = json!(now());
            app.store.put_entities(&[
                (SOURCE.into(), op.clone(), saved),
                (
                    "remote_handoff_lock".into(),
                    thread,
                    json!({"status":"completed","operation_id":op}),
                ),
            ])?;
            Ok(result)
        }
        Err(error) => {
            let unknown = saved["phase"] == "import-requested";
            saved["status"] = json!(if unknown { "unknown" } else { "paused" });
            saved["error"] = json!(error.to_string());
            app.store.put_entities(&[
                (SOURCE.into(), op.clone(), saved),
                (
                    "remote_handoff_lock".into(),
                    thread,
                    json!({"status":if unknown{"unknown"}else{"paused"},"operation_id":op}),
                ),
            ])?;
            Err(error)
        }
    }
}
fn safe_dir(path: &Path) -> Result<()> {
    if path.exists() {
        let m = std::fs::symlink_metadata(path)?;
        ensure!(m.is_dir() && !m.is_symlink(), "导入目录被重定向");
    } else {
        std::fs::create_dir(path)?;
    }
    Ok(())
}
#[async_recursion::async_recursion]
async fn restore_root(store: &Path, root: &Path, r: &Root) -> Result<()> {
    safe_dir(root)?;
    if r.kind == "git" {
        let bundle = file(store, r.bundle.as_deref().context("Git bundle缺失")?)?;
        git(
            root,
            &["-c", "init.templateDir=", "init", "--template="],
            None,
        )
        .await?;
        git(
            root,
            &["bundle", "verify", bundle.to_str().context("Git路径无效")?],
            None,
        )
        .await?;
        git(
            root,
            &[
                "-c",
                "protocol.file.allow=always",
                "fetch",
                "--no-tags",
                bundle.to_str().context("Git路径无效")?,
                field(&r.state, "working_commit")?,
            ],
            None,
        )
        .await?;
        for key in ["head", "index_tree", "working_tree"] {
            let (_, actual_submodules) = capture::tree_entries(root, field(&r.state, key)?).await?;
            if key == "working_tree" {
                validate_submodule_paths(r, &actual_submodules)?;
            }
            ensure!(
                r.state[format!("{key}_bytes")]
                    == capture::tree_size(root, field(&r.state, key)?).await?,
                "实际Git检出大小与manifest不符"
            );
        }
        // Read trees directly after validation. No patch-size cap and no source filters,
        // hooks, .git/config or remote credentials are copied or executed.
        git(
            root,
            &["checkout", "--detach", field(&r.state, "head")?],
            None,
        )
        .await?;
        git(
            root,
            &[
                "read-tree",
                "--reset",
                "-u",
                field(&r.state, "working_tree")?,
            ],
            None,
        )
        .await?;
        git(root, &["read-tree", field(&r.state, "index_tree")?], None).await?;
        for sub in &r.submodules {
            let path = root.join(relative(&sub.id)?);
            let mut current = root.to_path_buf();
            for part in relative(&sub.id)?.components() {
                current.push(part);
                safe_dir(&current)?;
            }
            restore_root(store, &path, sub).await?;
        }
        let observed = capture::target_state(root).await?;
        for key in ["head", "index_tree", "working_tree"] {
            ensure!(observed[key] == r.state[key], "导入Git状态不符");
        }
    } else {
        for e in r.entries.iter().filter(|e| e.kind == "directory") {
            let mut path = root.to_owned();
            for part in relative(&e.path)?.components() {
                path.push(part);
                safe_dir(&path)?;
            }
        }
        for e in r.entries.iter().filter(|e| e.kind == "file") {
            let target = root.join(relative(&e.path)?);
            ensure!(!target.exists(), "导入目标文件已存在");
            let mut input =
                std::fs::File::open(file(store, e.blob.as_deref().context("文件摘要缺失")?)?)?;
            let mut out = std::fs::OpenOptions::new()
                .create_new(true)
                .write(true)
                .open(&target)?;
            std::io::copy(&mut input, &mut out)?;
            out.sync_all()?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                std::fs::set_permissions(
                    target,
                    std::fs::Permissions::from_mode(if e.executable { 0o755 } else { 0o644 }),
                )?;
            }
        }
        validate_links(&r.entries)?;
        for e in r.entries.iter().filter(|e| e.kind == "symlink") {
            let target = root.join(relative(&e.path)?);
            ensure!(
                std::fs::symlink_metadata(&target).is_err(),
                "链接目标已存在"
            );
            #[cfg(unix)]
            std::os::unix::fs::symlink(e.target.as_deref().context("链接目标缺失")?, &target)?;
            #[cfg(not(unix))]
            anyhow::bail!("此平台尚无已验证链接创建支持");
        }
    }
    Ok(())
}
async fn import(app: Arc<Workbench>, op: String, body: Value, mut saved: Value) -> Result<Value> {
    let result=async{let m=manifest(&saved)?;let target=preview(&app,&body)?;ensure!(target["digest"]==saved["preview"]["digest"],"目标路径已变化");let container=PathBuf::from(field(&target["basis"],"container")?);ensure!(!container.exists(),"目标容器已存在");std::fs::create_dir(&container)?;let roots_dir=container.join("roots");std::fs::create_dir(&roots_dir)?;saved["phase"]=json!("files-created");app.store.put(TARGET,&op,saved.clone())?;let store=spool(&app,"target",&op)?;let mut folders=Vec::new();for r in &m.roots{let path=roots_dir.join(&r.id);restore_root(&store,&path,r).await?;folders.push(json!({"id":r.id,"path":path}));}let root=PathBuf::from(field(&folders[0],"path")?);
 saved["phase"]=json!("native-fork-requested");app.store.put(TARGET,&op,saved.clone())?;let _query=app.runtime.session_queries.acquire().await?;let home=sessions::home(&app)?;let sessions_dir=home.join("sessions");safe_dir(&sessions_dir)?;ensure!(sessions_dir.canonicalize()?==home.canonicalize()?.join("sessions"),"原生历史目录被重定向");let incoming=sessions_dir.join(format!("handoff-stream-{op}.jsonl"));ensure!(!incoming.exists(),"同操作原生历史已存在，禁止重放");{let mut src=std::fs::File::open(file(&store,&m.rollout)?)?;let mut dst=std::fs::OpenOptions::new().create_new(true).write(true).open(&incoming)?;std::io::copy(&mut src,&mut dst)?;dst.sync_all()?;}
 let mut connection=sessions::Connection::prepare(&app,&home).await?;let native:Result<_>=async{let response:ThreadForkResponse=connection.rpc.call(ClientRequest::ThreadFork{request_id:RequestId::Integer(0),params:ThreadForkParams{thread_id:m.source_native_id.clone(),path:Some(incoming),cwd:Some(root.to_string_lossy().into()),model_provider:Some("workbench".into()),exclude_turns:true,..Default::default()}}).await?;sessions::validate_new(&home,&response.thread)?;ensure!(response.thread.id!=m.source_native_id&&response.thread.cwd.as_path().canonicalize()?==root,"分叉结果身份不符");Ok(response.thread)}.await;let closed=connection.close().await;let mut native=native?;closed?;native.status=ThreadStatus::NotLoaded;saved["native_result"]=serde_json::to_value(&native)?;
 let transcript:Value=serde_json::from_reader(std::fs::File::open(file(&store,&m.transcript)?)?)?;ensure!(transcript.as_array().is_some_and(|v|v.len()==m.message_count),"消息摘要数量不符");let project=id("project");let thread=id("thread");let time=now();let result=json!({"status":"completed","operation_id":op,"host_id":crate::navigation::host_identity(&app)?["host_id"],"thread_id":thread,"project_id":project,"root":root,"folders":folders,"kernel_thread_id":native.id,"manifest_digest":saved["manifest_digest"]});saved["status"]=json!("completed");saved["phase"]=json!("completed");saved["result"]=result.clone();saved["completed_at"]=json!(time);
 app.store.put_entities(&[("project".into(),project.clone(),json!({"id":project,"name":body["directory"],"path":root,"folders":folders,"primary_folder_id":m.roots[0].id,"closed":false,"available":true,"description":"多目录SSH交接的独立副本，根授权来自已审核映射","section":"","pinned":false})),("thread".into(),thread.clone(),json!({"id":thread,"workspace_id":project,"title":m.title,"created_at":time,"updated_at":time,"archived":false,"pinned":false,"isolation":"shared","remote_source":{"host_id":m.source_host,"thread_id":m.source_thread,"operation_id":op}})),("kernel_thread".into(),thread.clone(),json!({"id":native.id,"rollout":native.path,"workspace":root})),("kernel_session".into(),thread.clone(),json!({"source":"app-server","thread":native,"observed_at":time,"protocol":connection.receipt,"operation_id":op})),("workflow_options".into(),thread.clone(),json!({"thread_id":thread,"workspace_id":project,"workspace":root,"workspace_source":root,"isolation":"shared","full_access_approved":false,"review":false,"acceptance":[]})),("imported_transcript".into(),thread,json!({"source_host":m.source_host,"source_thread":m.source_thread,"messages":transcript,"operation_id":op})),(TARGET.into(),op.clone(),saved.clone())])?;Ok::<_,anyhow::Error>(result)}.await;
    if let Err(error) = &result {
        saved["status"] = json!("unknown");
        saved["error"] = json!(error.to_string());
        app.store.put(TARGET, &op, saved)?;
    }
    result
}
pub(super) async fn receive(
    app: Arc<Workbench>,
    method: &str,
    parts: &[&str],
    body: Value,
) -> Result<Value> {
    let gate = app.configuration_gate.acquire().await?;
    match (method, parts) {
        ("GET", ["capabilities"]) => Ok(
            json!({"protocol":2,"wire_stamp":stamp(),"host_id":crate::navigation::host_identity(&app)?["host_id"],"chunk_bytes":CHUNK,"total_limit":MAX_TOTAL,"projects":app.store.entities("project")?.into_iter().filter(|p|p["closed"]!=true&&p["projectless"]!=true).map(|p|json!({"id":p["id"],"name":p["name"],"path":p["path"]})).collect::<Vec<_>>()}),
        ),
        ("POST", ["preview"]) => preview(&app, &body),
        ("GET", ["operations", op]) => {
            ensure!(valid_id(op), "操作身份无效");
            if app.store.entity(TARGET, op)?.is_none() {
                return Ok(
                    json!({"id":op,"status":"absent","host_id":crate::navigation::host_identity(&app)?["host_id"]}),
                );
            }
            let mut saved = exposed(status(&app, TARGET, op)?);
            saved["host_id"] = crate::navigation::host_identity(&app)?["host_id"].clone();
            if saved["status"] == "receiving" {
                let m = manifest(&app.store.entity(TARGET, op)?.context("操作丢失")?)?;
                saved["missing"] = json!(missing(&app, op, &m)?);
            }
            Ok(saved)
        }
        ("POST", ["prepare"]) => {
            ensure!(body["reviewed"] == true, "请审核完整目录映射及内容摘要");
            let op = field(&body, "operation_id")?;
            ensure!(valid_id(op), "操作身份无效");
            let m: Manifest = serde_json::from_value(body["manifest"].clone())?;
            validate(&m)?;
            let md = digest(&m)?;
            ensure!(
                body["manifest_digest"] == md && body["source_host"] == m.source_host,
                "源内容身份不符"
            );
            if let Some(prior) = app.store.entity(TARGET, op)? {
                ensure!(
                    prior["request_digest"] == sha(body.to_string().as_bytes()),
                    "同操作ID内容/目标不符"
                );
                let mut prior = exposed(status(&app, TARGET, op)?);
                prior["host_id"] = crate::navigation::host_identity(&app)?["host_id"].clone();
                if prior["status"] == "receiving" {
                    prior["missing"] = json!(missing(&app, op, &m)?);
                }
                return Ok(prior);
            }
            let target = preview(&app, &body)?;
            ensure!(body["digest"] == target["digest"], "远端预览已变化");
            let _ = spool(&app, "target", op)?;
            let saved = json!({"id":op,"status":"receiving","manifest":m,"manifest_digest":md,"source_host":m.source_host,"preview":target,"request_digest":sha(body.to_string().as_bytes()),"created_at":now()});
            app.store.put(TARGET, op, saved.clone())?;
            let mut public = exposed(saved);
            public["missing"] = json!(missing(&app, op, &m)?);
            public["host_id"] = crate::navigation::host_identity(&app)?["host_id"].clone();
            Ok(public)
        }
        ("POST", ["chunk"]) => {
            let op = field(&body, "operation_id")?;
            let saved = status(&app, TARGET, op)?;
            expected(&saved, &body)?;
            ensure!(
                saved["status"] == "receiving",
                "该操作已封存或取消，不能上传"
            );
            let m = manifest(&saved)?;
            let b = m
                .blobs
                .iter()
                .find(|b| body["blob"] == b.hash)
                .context("未声明的数据对象")?;
            let n = body["index"].as_u64().context("chunk序号无效")? as usize;
            ensure!(n < b.chunks.len(), "chunk序号越界");
            let bytes = decode(&body, "data", CHUNK)?;
            ensure!(
                bytes.len() == chunk_size(b, n) && sha(&bytes) == b.chunks[n],
                "chunk长度或摘要不符"
            );
            let path = part_path(&spool(&app, "target", op)?, b, n)?;
            if path.exists() {
                ensure!(
                    digest_file(&path, CHUNK as u64)? == b.chunks[n],
                    "已有chunk摘要不同，不能覆盖"
                );
            } else {
                crate::config::atomic_write(&path, &bytes, true)?;
            }
            Ok(
                json!({"accepted":true,"blob":b.hash,"index":n,"manifest_digest":saved["manifest_digest"]}),
            )
        }
        ("POST", ["verify"]) => {
            let op = field(&body, "operation_id")?;
            let saved = status(&app, TARGET, op)?;
            expected(&saved, &body)?;
            ensure!(saved["status"] == "receiving", "迁移已封存");
            let m = manifest(&saved)?;
            assemble(&app, op, &m)?;
            validate_context(&spool(&app, "target", op)?, &m)?;
            Ok(json!({"verified":true,"manifest_digest":saved["manifest_digest"]}))
        }
        ("POST", ["cancel"]) => {
            let op = field(&body, "operation_id")?;
            let mut saved = status(&app, TARGET, op)?;
            expected(&saved, &body)?;
            ensure!(
                body["reviewed"] == true && saved["status"] == "receiving",
                "原生导入已请求，不能当作纯数据取消"
            );
            let root = spool(&app, "target", op)?;
            std::fs::remove_dir_all(root)?;
            saved["status"] = json!("cancelled");
            app.store.put(TARGET, op, saved)?;
            Ok(json!({"status":"cancelled","no_import_effect":true}))
        }
        ("POST", ["execute"]) => {
            let op = field(&body, "operation_id")?.to_owned();
            let mut saved = status(&app, TARGET, &op)?;
            expected(&saved, &body)?;
            ensure!(
                body["reviewed"] == true
                    && saved["request_digest"] == sha(body.to_string().as_bytes()),
                "执行请求与已审核目录不符"
            );
            if saved["status"] == "completed" {
                return Ok(saved["result"].clone());
            }
            ensure!(
                saved["status"] == "receiving",
                "原生导入已请求，必须检查原操作，不能重放"
            );
            let m = manifest(&saved)?;
            assemble(&app, &op, &m)?;
            validate_context(&spool(&app, "target", &op)?, &m)?;
            let target = preview(&app, &body)?;
            ensure!(
                target["digest"] == saved["preview"]["digest"],
                "目标目录已变化"
            );
            saved["status"] = json!("executing");
            saved["phase"] = json!("claimed");
            let owner = owned(&app, &op)?;
            app.store.put(TARGET, &op, saved.clone())?;
            drop(gate);
            tokio::spawn(async move {
                let _owner = owner;
                import(app, op, body, saved).await
            })
            .await?
        }
        _ => anyhow::bail!("分块迁移接收接口不存在"),
    }
}
fn validate_context(store: &Path, m: &Manifest) -> Result<()> {
    use std::io::{BufRead, BufReader};
    let mut reader = BufReader::new(std::fs::File::open(file(store, &m.rollout)?)?);
    let mut first = true;
    loop {
        let mut line = Vec::new();
        let n = std::io::Read::by_ref(&mut reader)
            .take(32_000_001)
            .read_until(b'\n', &mut line)?;
        if n == 0 {
            break;
        }
        ensure!(n <= 32_000_000, "单条历史超过32MB");
        let value: Value = serde_json::from_slice(&line)?;
        if first {
            ensure!(
                value["type"] == "session_meta" && value["payload"]["id"] == m.source_native_id,
                "会话历史身份不符"
            );
            first = false;
        }
        super::portable_context(&value)?;
    }
    ensure!(!first, "历史为空");
    let transcript: Value =
        serde_json::from_reader(std::fs::File::open(file(store, &m.transcript)?)?)?;
    let messages = transcript.as_array().context("消息格式无效")?;
    ensure!(messages.len() == m.message_count, "消息数量不符");
    for v in messages {
        ensure!(
            matches!(v["role"].as_str(), Some("user" | "assistant"))
                && v["content"].as_str().is_some_and(|s| s.len() <= 1_000_000),
            "历史消息格式无效"
        );
    }
    Ok(())
}
pub(super) async fn handle(
    app: Arc<Workbench>,
    thread: &str,
    method: &str,
    parts: &[&str],
    body: Value,
) -> Result<Value> {
    let gate = app.configuration_gate.acquire().await?;
    match (method, parts) {
        ("GET", []) => Ok(
            json!({"operations":app.store.entities(SOURCE)?.into_iter().filter(|v|v["thread_id"]==thread).map(|v|status(&app,SOURCE,v["id"].as_str().unwrap_or("")).map(exposed)).collect::<Result<Vec<_>>>()?,"lock":app.store.entity("remote_handoff_lock",thread)?}),
        ),
        ("POST", ["capabilities"]) => {
            drop(gate);
            remote(
                &app,
                &body,
                None,
                reqwest::Method::GET,
                "capabilities",
                None,
            )
            .await
        }
        ("POST", ["preview"]) => {
            let op = field(&body, "operation_id")?;
            ensure!(
                valid_id(op) && app.store.entity(SOURCE, op)?.is_none(),
                "操作ID无效或已使用"
            );
            let m = capture::capture(&app, thread, op).await?;
            let md = digest(&m)?;
            drop(gate);
            let target=remote(&app,&body,None,reqwest::Method::POST,"preview",Some(&json!({"manifest":m,"target_project":body["target_project"],"directory":body["directory"]}))).await?;
            let _gate = app.configuration_gate.acquire().await?;
            ensure!(app.store.entity(SOURCE, op)?.is_none(), "操作ID已使用");
            let digest = sha(json!([body, md, target]).to_string().as_bytes());
            let saved = json!({"id":op,"thread_id":thread,"status":"prepared","manifest":m,"manifest_digest":md,"request":body,"target_preview":target,"digest":digest,"created_at":now()});
            app.store.put(SOURCE, op, saved.clone())?;
            Ok(exposed(saved))
        }
        ("GET", ["operations", op]) => {
            let saved = status(&app, SOURCE, op)?;
            ensure!(saved["thread_id"] == thread, "操作不属于当前聊天");
            Ok(exposed(saved))
        }
        ("POST", ["pause"]) => {
            let op = field(&body, "operation_id")?;
            let mut saved = status(&app, SOURCE, op)?;
            ensure!(
                saved["thread_id"] == thread
                    && saved["phase"] != "import-requested"
                    && matches!(saved["status"].as_str(), Some("uploading" | "paused")),
                "导入已请求或操作不能暂停"
            );
            saved["pause_requested"] = json!(true);
            app.store.put(SOURCE, op, saved)?;
            Ok(json!({"status":"pause-requested","operation_id":op}))
        }
        ("POST", [action @ ("inspect" | "resolve")]) => {
            let op = field(&body, "operation_id")?;
            let mut saved = status(&app, SOURCE, op)?;
            ensure!(saved["thread_id"] == thread, "操作不属于当前聊天");
            let request = saved["request"].clone();
            drop(gate);
            let observed = remote(
                &app,
                &request,
                body["generation"].as_str(),
                reqwest::Method::GET,
                &format!("operations/{op}"),
                None,
            )
            .await?;
            let _gate = app.configuration_gate.acquire().await?;
            saved = status(&app, SOURCE, op)?;
            ensure!(
                observed["host_id"] == saved["target_preview"]["basis"]["target_host"]
                    && (observed["status"] == "absent"
                        || observed["manifest_digest"] == saved["manifest_digest"]),
                "远端身份/原操作摘要不符"
            );
            saved["observed"] = observed.clone();
            if *action == "resolve" {
                let note = body["note"].as_str().context("请记录现场核对结果")?;
                ensure!(
                    body["reviewed"] == true
                        && saved["status"] == "unknown"
                        && matches!(
                            observed["status"].as_str(),
                            Some("absent" | "unknown" | "cancelled")
                        )
                        && (12..=1000).contains(&note.chars().count()),
                    "仅可人工核对未知原操作后记录12–1000字说明"
                );
                let retained = observed["status"] == "unknown";
                ensure!(
                    !retained || body["retain_unknown_effects"] == true,
                    "远端影响不确定；须明确保留这些结果，不能声明无效果"
                );
                saved["status"] = json!(if retained {
                    "resolved-retained-effects"
                } else {
                    "resolved-no-import"
                });
                saved["resolution"] = json!({"reviewed":true,"note":note,"retained_unknown_effects":retained,"observed":observed,"at":now(),"replayed":false});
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
            app.store.put(SOURCE, op, saved.clone())?;
            Ok(exposed(saved))
        }
        ("POST", [action @ ("execute" | "resume")]) => {
            let op = field(&body, "operation_id")?.to_owned();
            let mut saved = status(&app, SOURCE, &op)?;
            ensure!(
                saved["thread_id"] == thread
                    && body["reviewed"] == true
                    && body["digest"] == saved["digest"],
                "请重新核对原操作内容和目标目录"
            );
            if saved["status"] == "completed" {
                return Ok(saved["result"].clone());
            }
            ensure!(
                if *action == "execute" {
                    saved["status"] == "prepared"
                } else {
                    saved["status"] == "paused" && saved["phase"] != "import-requested"
                },
                "上传或导入结果未确认，不能重放"
            );
            let m = manifest(&saved)?;
            capture::verify(&app, thread, &op, &m).await?;
            if let Some(generation) = body["generation"].as_str() {
                let request = saved["request"].clone();
                drop(gate);
                let capabilities = remote(
                    &app,
                    &request,
                    Some(generation),
                    reqwest::Method::GET,
                    "capabilities",
                    None,
                )
                .await?;
                ensure!(
                    capabilities["host_id"] == saved["target_preview"]["basis"]["target_host"],
                    "重连主机不是原目标"
                );
                let _gate = app.configuration_gate.acquire().await?;
                let current = status(&app, SOURCE, &op)?;
                ensure!(current["status"] == saved["status"], "交接状态已变化");
                saved["request"]["generation"] = json!(generation);
                saved["pause_requested"] = json!(false);
                saved["status"] = json!("uploading");
                saved["phase"] = json!("uploading");
                let owner = owned(&app, &op)?;
                app.store.put_entities(&[
                    (SOURCE.into(), op.clone(), saved.clone()),
                    (
                        "remote_handoff_lock".into(),
                        thread.into(),
                        json!({"status":"uploading","operation_id":op}),
                    ),
                ])?;
                let thread = thread.to_owned();
                drop(_gate);
                return tokio::spawn(async move {
                    let _owner = owner;
                    deliver(app, thread, op, saved).await
                })
                .await?;
            }
            saved["pause_requested"] = json!(false);
            saved["status"] = json!("uploading");
            saved["phase"] = json!("uploading");
            let owner = owned(&app, &op)?;
            app.store.put_entities(&[
                (SOURCE.into(), op.clone(), saved.clone()),
                (
                    "remote_handoff_lock".into(),
                    thread.into(),
                    json!({"status":"uploading","operation_id":op}),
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
        ("POST", ["cancel"]) => {
            let op = field(&body, "operation_id")?;
            let mut saved = status(&app, SOURCE, op)?;
            ensure!(
                saved["thread_id"] == thread
                    && body["reviewed"] == true
                    && matches!(saved["status"].as_str(), Some("prepared" | "paused")),
                "上传在运行或原生结果未知，不能清理"
            );
            if saved["status"] == "paused" {
                let request = saved["request"].clone();
                let receiver = receiver_request(&saved);
                drop(gate);
                let observed = remote(
                    &app,
                    &request,
                    body["generation"].as_str(),
                    reqwest::Method::GET,
                    &format!("operations/{op}"),
                    None,
                )
                .await?;
                ensure!(
                    observed["host_id"] == saved["target_preview"]["basis"]["target_host"],
                    "目标身份变化"
                );
                if observed["status"] == "receiving" {
                    remote(
                        &app,
                        &request,
                        body["generation"].as_str(),
                        reqwest::Method::POST,
                        "cancel",
                        Some(&receiver),
                    )
                    .await?;
                } else {
                    ensure!(
                        matches!(observed["status"].as_str(), Some("absent" | "cancelled")),
                        "目标已有导入影响，禁止清理"
                    );
                }
                let _gate = app.configuration_gate.acquire().await?;
                ensure!(
                    status(&app, SOURCE, op)?["status"] == saved["status"],
                    "交接状态已变化"
                );
            }
            let root = spool(&app, "source", op)?;
            std::fs::remove_dir_all(root)?;
            saved["status"] = json!("cancelled");
            app.store.put_entities(&[
                (SOURCE.into(), op.into(), saved),
                (
                    "remote_handoff_lock".into(),
                    thread.into(),
                    json!({"status":"completed","operation_id":op}),
                ),
            ])?;
            Ok(json!({"status":"cancelled","no_import_effect":true}))
        }
        _ => anyhow::bail!("分块迁移发送接口不存在"),
    }
}

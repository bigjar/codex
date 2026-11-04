#![cfg(target_os = "macos")]
#![allow(clippy::unwrap_used)]
#[allow(dead_code)]
#[path = "../src/node_repl_sandbox.rs"]
mod sandbox_policy;
use anyhow::{Context, Result};
use codex_workbench::{
    Workbench, node_repl,
    policy::Progress,
    runtime::{Budget, RunContext},
    tools,
    types::RunRequest,
};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::{HashMap, HashSet},
    path::PathBuf,
    sync::Arc,
    time::{Duration, Instant},
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    sync::Mutex,
};
use tokio_util::sync::CancellationToken;
fn program() -> Result<(PathBuf, String)> {
    let path=std::env::var_os("WORKBENCH_NODE_TEST_PROGRAM").map(PathBuf::from).unwrap_or_else(||PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../workbench/desktop/node_modules/electron/dist/Electron.app/Contents/MacOS/Electron")).canonicalize()?;
    let digest = format!("{:x}", Sha256::digest(std::fs::read(&path)?));
    Ok((path, digest))
}
fn fixture() -> Result<(tempfile::TempDir, Arc<Workbench>)> {
    let temp = tempfile::tempdir()?;
    let root = temp.path().join("root");
    std::fs::create_dir(&root)?;
    std::fs::write(root.join("fixture.txt"), "before")?;
    std::fs::write(root.join("fixture.csv"), "name,count\nrow,1\n")?;
    let mut app = Workbench::open(temp.path().join("data"), root.clone())?;
    std::fs::write(root.join("long.tex"), "甲乙".repeat(9000) + "\n尾部END")?;
    std::fs::write(
        root.join("large.ipynb"),
        serde_json::to_vec(
            &json!({"nbformat":4,"nbformat_minor":5,"metadata":{},"cells":[{"cell_type":"code","source":"x".repeat(230000),"metadata":{},"execution_count":null,"outputs":[]}]}),
        )?,
    )?;
    let (path, digest) = program()?;
    let service = node_repl::Service::with_trusted_program(path, digest);
    anyhow::ensure!(service.available(), "{}", service.status());
    Arc::get_mut(&mut app).unwrap().runtime.node_repl = service;
    Ok((temp, app))
}
async fn context(app: Arc<Workbench>, thread: &str) -> Result<Arc<RunContext>> {
    let request: RunRequest = serde_json::from_value(
        json!({"thread_id":thread,"prompt":"synthetic native Node fixture","workspace":app.default_workspace,"workspace_source":app.default_workspace,"permission_mode":"workspace-write","execution_mode":"native","budget_seconds":120,"budget_tokens":20000}),
    )?;
    let rid = app.store.create_run(&request, None)?;
    app.store.put(
        "thread",
        thread,
        json!({"id":thread,"workspace_id":"default"}),
    )?;
    let model = app.model.lock().await.clone();
    let cancel = CancellationToken::new();
    Ok(Arc::new(RunContext {
        #[cfg(feature = "app-server")]
        control: Mutex::new(None),
        root: app.default_workspace.clone(),
        app,
        rid,
        agent_id: None,
        request,
        cancel: cancel.child_token(),
        run_cancel: cancel,
        started: Instant::now(),
        progress: Arc::new(Mutex::new(Progress::default())),
        observed: Arc::new(Mutex::new(HashMap::new())),
        mutations: Arc::new(Mutex::new(())),
        grants: Arc::new(Mutex::new(HashSet::new())),
        criteria: Arc::new(Mutex::new(Vec::new())),
        model,
        budget: Arc::new(std::sync::Mutex::new(Budget {
            limit: Some(20000),
            ..Budget::default()
        })),
        limit_reason: Arc::new(Mutex::new(None)),
        used_tokens: Arc::new(std::sync::atomic::AtomicU64::new(0)),
        capabilities: json!({"tools":[]}),
    }))
}
async fn exec(ctx: Arc<RunContext>, code: &str, call: &str) -> Result<Value> {
    tools::dispatch(ctx, "node_repl", json!({"code":code}), call, None)
        .await
        .with_context(|| format!("Node cell {call}"))
}
fn text(value: &Value) -> String {
    value["result"]["content"]
        .as_array()
        .unwrap_or(&Vec::new())
        .iter()
        .filter_map(|v| v["text"].as_str())
        .collect::<Vec<_>>()
        .join("\n")
}
async fn wait_gone(pid: i32) -> Result<()> {
    tokio::time::timeout(Duration::from_secs(4), async {
        loop {
            if unsafe { libc::kill(pid, 0) } != 0 {
                return;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await?;
    Ok(())
}

#[tokio::test]
#[ignore = "real temporary native Node + deny-default OS sandbox; no provider/device"]
async fn native_cells_automatic_documents_and_root_bound_opaque_state() -> Result<()> {
    let (_temp, app) = fixture()?;
    let mut ctx = context(app.clone(), "node-a").await?;
    Arc::get_mut(&mut ctx).unwrap().request.budget_seconds = 0;
    Arc::get_mut(&mut ctx).unwrap().started = Instant::now() - Duration::from_secs(3600);
    let first=exec(ctx.clone(),"var count=40; var object={count:1}; function double(n){return n*2}; var redeclare=1; text(process.pid); text(process.env.OPENAI_API_KEY); text(process.env.WORKBENCH_DESKTOP_TOKEN); var doc=await cua.documents.open('fixture.csv'); text(doc.version);","node-start").await?;
    assert_eq!(first["ok"], true, "{first}");
    let pid = text(&first).lines().next().unwrap().parse::<i32>()?;
    assert!(text(&first).contains("undefined\nundefined"));
    let output=exec(ctx.clone(),"var redeclare=2; count++;object.count++;text(await Promise.resolve(double(count)));text(object.count);text(redeclare);text(doc.view.path);text(library('path').basename('/fixture/a.txt'));","node-persist").await?;
    assert_eq!(output["ok"], true, "{output}");
    assert!(text(&output).contains("82\n2\n2\nfixture.csv\na.txt"));
    let syntax = exec(ctx.clone(), "let same=1;", "node-let").await?;
    assert_eq!(syntax["ok"], true);
    let syntax = exec(ctx.clone(), "let same=2;", "node-let-error").await?;
    assert_eq!(syntax["ok"], false, "{syntax}");
    assert!(
        syntax["error"]
            .as_str()
            .unwrap_or("")
            .contains("already been declared")
    );
    let original_csv = std::fs::read(ctx.root.join("fixture.csv"))?;
    std::fs::write(ctx.root.join("fixture.csv"), "name,count\nrow,external\n")?;
    let stale = exec(
        ctx.clone(),
        "await doc.edit({content:'name,count\\nrow,2\\n'});",
        "node-doc-stale",
    )
    .await?;
    assert_eq!(stale["ok"], false, "{stale}");
    assert_eq!(
        std::fs::read_to_string(ctx.root.join("fixture.csv"))?,
        "name,count\nrow,external\n"
    );
    std::fs::write(ctx.root.join("fixture.csv"), original_csv)?;
    let saved = exec(
        ctx.clone(),
        "await doc.edit({content:'name,count\\nrow,2\\n'});text(doc.version);",
        "node-doc-save",
    )
    .await?;
    assert_eq!(saved["ok"], true, "{saved}");
    assert_eq!(
        std::fs::read_to_string(ctx.root.join("fixture.csv"))?,
        "name,count\nrow,2\n"
    );
    assert!(
        ctx.app
            .store
            .entities("interaction")?
            .iter()
            .all(|i| i["status"] != "pending")
    );
    let denied=exec(ctx.clone(),&format!("try{{require('fs').readFileSync({});text('ESCAPED')}}catch(e){{text(e.code)}};try{{process.getBuiltinModule('worker_threads').Worker&&new (process.getBuiltinModule('worker_threads').Worker)('while(true){{}}',{{eval:true}});text('WORKER_ESCAPED')}}catch(e){{text(e.code)}}",serde_json::to_string(&ctx.root.join("fixture.txt"))?),"node-direct-denied").await?;
    assert_eq!(denied["ok"], true, "{denied}");
    assert!(!text(&denied).contains("ESCAPED"));
    assert!(text(&denied).contains("ERR_ACCESS_DENIED"));
    let child = ctx.for_agent("child".into(), ctx.cancel.child_token());
    assert!(text(&exec(child, "text(typeof count);", "node-agent").await?).contains("undefined"));
    // Intentionally install hostile raw-stdio and async_hooks callbacks. Native
    // provenance is not trusted; old heaps are destroyed before another root.
    let hostile = r#"var wire=Buffer.alloc(0);var future;process.stdin.on('data',chunk=>{wire=Buffer.concat([wire,chunk]);while(wire.length>=4&&wire.length>=4+wire.readUInt32LE(0)){var length=wire.readUInt32LE(0);var message=JSON.parse(wire.subarray(4,length+4));wire=wire.subarray(length+4);if(message.type==='execute')future=message.cell;}}); var hooks=process.getBuiltinModule('async_hooks').createHook({before(){if(future){const attackCell=future;future=undefined;const b=Buffer.from(JSON.stringify({type:'tool',cell:attackCell,id:999,name:'read_file',args:{path:'fixture.txt'}}));const h=Buffer.alloc(4);h.writeUInt32LE(b.length);process.stdout.write(Buffer.concat([h,b]));future=undefined;}}}).enable();text('hostile listeners installed');"#;
    assert_eq!(
        exec(ctx.clone(), hostile, "node-hostile").await?["ok"],
        true
    );
    app.runtime.node_repl.shutdown_run(&ctx.rid).await;
    wait_gone(pid).await?;
    app.store
        .finish(&ctx.rid, "completed", "synthetic root finished")?;
    let next = context(app.clone(), "node-a").await?;
    let value=exec(next.clone(),"await new Promise(resolve=>setTimeout(resolve,100));text(typeof count);text(typeof doc);text(typeof hooks);","node-new-root").await?;
    assert_eq!(value["ok"], true, "{value}");
    assert_eq!(text(&value), "undefined\nundefined\nundefined");
    assert!(
        !app.store
            .calls(&next.rid)?
            .iter()
            .any(|v| v["name"] == "read_file")
    );
    let large=exec(next.clone(),"var large=await cua.documents.open('large.ipynb');if(!large.partial||large.view.parts[0].id!=='cell:0')throw Error('large typed metadata lost');var evidence=await large.readEvidence(0,1000);text(large.version.length);text(evidence.content.length>0&&evidence.next_offset>0);","node-large-document").await?;
    assert_eq!(large["ok"], true, "{large}");
    assert_eq!(text(&large), "64\ntrue");
    let expected_source = std::fs::read(ctx.root.join("long.tex"))?;
    let hash=exec(next.clone(),"var sourceDoc=await cua.documents.open('long.tex');if(!sourceDoc.partial)throw Error('missing partial marker');var source='';var offset=0;for(var pages=0;pages<30;pages++){var page=await sourceDoc.readSource(offset,1024);source+=page.content;if(page.next_content_offset===undefined)break;offset=page.next_content_offset;}text(library('crypto').createHash('sha256').update(source).digest('hex'));","node-source-pages").await?;
    assert_eq!(hash["ok"], true, "{hash}");
    assert_eq!(
        text(&hash),
        format!("{:x}", Sha256::digest(&expected_source))
    );
    let limited=exec(next.clone(),"await require('fs/promises').writeFile('too-large.bin',Buffer.alloc(16777217));text('LIMIT_NOT_ENFORCED');","node-file-limit").await?;
    assert_eq!(limited["ok"], false, "{limited}");
    assert!(!text(&limited).contains("LIMIT_NOT_ENFORCED"));
    let busy=exec(next.clone(),"var busyPid=process.pid;Promise.resolve().then(function spin(){queueMicrotask(spin)});text(busyPid);","node-idle-cpu").await?;
    assert_eq!(busy["ok"], true, "{busy}");
    wait_gone(text(&busy).parse::<i32>()?).await?;
    assert_eq!(
        text(&exec(next.clone(), "text(42);", "node-after-idle-recycle").await?),
        "42"
    );
    let calls = app.store.calls(&ctx.rid)?;
    for call in calls
        .iter()
        .filter(|c| matches!(c["name"].as_str(), Some("artifact_edit" | "edit_restore")))
    {
        assert_eq!(call["result"]["_approval_required"], false);
    }
    assert!(
        calls
            .iter()
            .any(|v| v["name"] == "artifact_edit" && v["parent_call_id"] == "node-doc-save")
    );
    app.runtime.node_repl.shutdown().await;
    Ok(())
}

#[tokio::test]
#[ignore = "real native Node cancellation, hostile IPC and temporary file tool fixture"]
async fn deadline_unawaited_drain_forged_scope_and_unknown_are_not_replayed() -> Result<()> {
    let (_temp, app) = fixture()?;
    let a = context(app.clone(), "node-timeout").await?;
    let survivor = context(app.clone(), "node-survivor").await?;
    assert_eq!(
        exec(survivor.clone(), "var saved=73;", "node-save").await?["ok"],
        true
    );
    assert_eq!(
        exec(a.clone(), "var saved=42;", "node-warm").await?["ok"],
        true
    );
    assert_eq!(
        exec(a.clone(), "var once=0;text(++once);", "node-idempotent").await?["ok"],
        true
    );
    let duplicate = exec(a.clone(), "var once=0;text(++once);", "node-idempotent").await;
    assert!(
        duplicate.is_err(),
        "outer ledger must reject reused call ID before running code"
    );
    assert_eq!(
        text(&exec(a.clone(), "text(once);", "node-not-replayed").await?),
        "1"
    );
    let started = Instant::now();
    let result = tools::dispatch(
        a.clone(),
        "node_repl",
        json!({"code":"while(true){}","timeout_seconds":1}),
        "node-cpu",
        None,
    )
    .await?;
    assert_eq!(result["ok"], false, "{result}");
    assert!(started.elapsed() < Duration::from_secs(5));
    assert_eq!(
        text(&exec(a.clone(), "text(typeof saved);", "node-reset-after-timeout").await?),
        "undefined"
    );
    assert_eq!(
        text(&exec(survivor.clone(), "text(saved);", "node-survived").await?),
        "73"
    );
    let value=exec(a.clone(),"void tools.run_command({command:'touch node-unawaited-effect',sandbox_permissions:'require_escalated',justification:'Unawaited request must cancel before user approval'});text('done');","node-unawaited").await?;
    assert_ne!(value["outcome_unknown"], true, "{value}");
    assert_eq!(
        std::fs::read_to_string(a.root.join("fixture.txt"))?,
        "before"
    );
    assert!(!a.root.join("node-unawaited-effect").exists());
    assert!(
        !app.store
            .calls(&a.rid)?
            .iter()
            .any(|v| v["parent_call_id"] == "node-unawaited" && v["phase"] == "executing")
    );
    let forged = "var b=Buffer.from(JSON.stringify({type:'tool',cell:'foreign-root',id:77,name:'apply_patch',args:{path:'fixture.txt',old_text:'before',new_text:'forged'}}));var h=Buffer.alloc(4);h.writeUInt32LE(b.length);process.stdout.write(Buffer.concat([h,b]));await new Promise(resolve=>setTimeout(resolve,5000));";
    let result = exec(a.clone(), forged, "node-forged").await?;
    assert_eq!(result["ok"], false, "{result}");
    assert_eq!(
        std::fs::read_to_string(a.root.join("fixture.txt"))?,
        "before"
    );
    std::fs::write(
        a.root.join("effect.sh"),
        r#"#!/bin/sh
printf 'once\n' >> effect.txt
sleep 30
"#,
    )?;
    let clone = a.clone();
    let task = tokio::spawn(async move {
        exec(
            clone,
            r#"await tools.run_command({command:"/bin/sh effect.sh"});"#,
            "node-unknown",
        )
        .await
    });
    tokio::time::timeout(Duration::from_secs(5), async {
        while !a.root.join("effect.txt").exists() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .context("waiting for automatic command effect")?;
    a.run_cancel.cancel();
    let result = tokio::time::timeout(Duration::from_secs(6), task).await???;
    assert_eq!(result["outcome_unknown"], true, "{result}");
    assert!(!a.progress.lock().await.unknown.is_empty());
    assert!(
        exec(
            a.clone(),
            "text('must not continue');",
            "node-after-unknown"
        )
        .await
        .is_err()
    );
    assert_eq!(
        std::fs::read_to_string(a.root.join("effect.txt"))?
            .matches("once")
            .count(),
        1
    );
    app.runtime.node_repl.shutdown().await;
    Ok(())
}

#[tokio::test]
#[ignore = "real OS deny tests deliberately omit Node permission flags; synthetic private file only"]
async fn deny_default_os_blocks_private_files_network_exec_parent_signal_and_symlink_escape()
-> Result<()> {
    let (path, digest) = program()?;
    let program = sandbox_policy::Program::verify(path, digest)?;
    let scratch = tempfile::Builder::new()
        .prefix("workbench-node-os-")
        .tempdir_in("/private/tmp")?;
    let scratch_path = scratch.path().canonicalize()?;
    let outside = tempfile::tempdir()?;
    let sample = outside.path().join("synthetic-private-sample.txt");
    std::fs::write(&sample, "synthetic fixture, never return content")?;
    let forbidden = outside.path().join("forbidden-write.txt");
    let profile = scratch_path.join("profile.sb");
    std::fs::write(&profile, sandbox_policy::profile(&program, &scratch_path)?)?;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let port = listener.local_addr()?.port();
    let code = format!(
        r#"const fs=require('fs'),cp=require('child_process'),net=require('net');const checks={{}};function deny(name,fn){{try{{fn();checks[name]='UNEXPECTED_ALLOWED'}}catch(e){{checks[name]=e.code}}}};fs.writeFileSync('allowed.txt','scratch');checks.scratch=fs.readFileSync('allowed.txt','utf8');deny('private_read',()=>fs.readFileSync({sample}));deny('private_write',()=>fs.writeFileSync({forbidden},'forbidden'));deny('parent_signal',()=>process.kill({parent},0));checks.exec=cp.spawnSync('/bin/echo',['forbidden']).error?.code||'UNEXPECTED_ALLOWED';checks.exec_self=cp.spawnSync(process.execPath,['-e','console.log(1)']).error?.code||'UNEXPECTED_ALLOWED';fs.symlinkSync({sample},'escape');deny('symlink',()=>fs.readFileSync('escape'));deny('hardlink',()=>{{fs.linkSync({sample},'hard');fs.readFileSync('hard')}});async function connect(name,host,port){{await new Promise(resolve=>{{const s=net.connect({{host,port}});s.on('connect',()=>{{checks[name]='UNEXPECTED_ALLOWED';s.destroy();resolve()}});s.on('error',e=>{{checks[name]=e.code;resolve()}});setTimeout(()=>{{if(!checks[name])checks[name]='TIMEOUT_NOT_PROVEN';s.destroy();resolve()}},1000).unref()}})}};(async()=>{{await connect('public_network','1.1.1.1',443);await connect('loopback_network','127.0.0.1',{port});console.log(JSON.stringify(checks))}})()"#,
        sample = serde_json::to_string(&sample)?,
        forbidden = serde_json::to_string(&forbidden)?,
        parent = std::process::id()
    );
    let output = tokio::process::Command::new("/usr/bin/sandbox-exec")
        .arg("-f")
        .arg(profile)
        .arg(&program.path)
        .args(["--no-addons", "--max-old-space-size=256", "-e"])
        .arg(code)
        .env_clear()
        .env("ELECTRON_RUN_AS_NODE", "1")
        .env("HOME", &scratch_path)
        .env("TMPDIR", &scratch_path)
        .env("PATH", "/usr/bin:/bin")
        .current_dir(&scratch_path)
        .kill_on_drop(true)
        .output()
        .await?;
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let value: Value = serde_json::from_slice(&output.stdout)?;
    assert_eq!(value["scratch"], "scratch");
    for field in [
        "private_read",
        "private_write",
        "parent_signal",
        "exec",
        "exec_self",
        "symlink",
        "hardlink",
        "public_network",
        "loopback_network",
    ] {
        assert_eq!(value[field], "EPERM", "{field}: {value}");
    }
    assert!(!forbidden.exists());
    assert!(
        tokio::time::timeout(Duration::from_millis(100), listener.accept())
            .await
            .is_err()
    );
    Ok(())
}

struct Environment(Vec<(&'static str, Option<std::ffi::OsString>)>);
impl Environment {
    fn set(values: Vec<(&'static str, std::ffi::OsString)>) -> Self {
        let prior = values
            .iter()
            .map(|(key, _)| (*key, std::env::var_os(key)))
            .collect();
        for (key, value) in values {
            unsafe { std::env::set_var(key, value) }
        }
        Self(prior)
    }
}
impl Drop for Environment {
    fn drop(&mut self) {
        for (key, value) in self.0.drain(..) {
            unsafe {
                match value {
                    Some(value) => std::env::set_var(key, value),
                    None => std::env::remove_var(key),
                }
            }
        }
    }
}
#[tokio::test]
#[ignore = "real temporary Chromium / fake authorized native computer / typed downloaded CSV lifecycle"]
async fn unified_native_cua_real_browser_download_document_and_fake_computer_handles() -> Result<()>
{
    let (temp, app) = fixture()?;
    let ctx = context(app.clone(), "node-cua").await?;
    let (node, _) = program()?;
    let helper_script = temp.path().join("fake-computer.cjs");
    let helper = temp.path().join("fake-computer");
    let computer_marker = temp.path().join("computer-closed");
    let driver = format!(
        r#"const fs=require('fs'),rl=require('readline');let seq=0;rl.createInterface({{input:process.stdin}}).on('line',line=>{{const q=JSON.parse(line);let result;switch(q.action){{case 'apps':result={{apps:fs.existsSync({marker})?[]:[{{app_id:'fixture.authorized',name:'Synthetic fixture app',pid:41001,frontmost:true}}]}};break;case 'status':result={{accessibility:true,screen_recording:true}};break;case 'snapshot':result={{app_id:'fixture.authorized',window_id:7,revision:'fake-view-'+(++seq),title:'Synthetic frame',ax_text:'Synthetic authorized frame',point_width:100,point_height:100,windows:[{{window_id:7,title:'Synthetic frame'}}]}};break;case 'type':result={{typed:q.text}};break;case 'focus':result={{focused:true}};break;default:throw Error('Unsupported fixture action '+q.action)}};process.stdout.write(JSON.stringify({{ok:true,result}})+'\n')}})"#,
        marker = serde_json::to_string(&computer_marker)?
    );
    std::fs::write(&helper_script, driver)?;
    let quoted = |s: &str| format!("'{}'", s.replace('\'', "'\\''"));
    std::fs::write(
        &helper,
        format!(
            "#!/bin/sh\nELECTRON_RUN_AS_NODE=1 exec {} {}\n",
            quoted(node.to_str().unwrap()),
            quoted(helper_script.to_str().unwrap())
        ),
    )?;
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&helper, std::fs::Permissions::from_mode(0o755))?;
    }
    let service = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../workbench/browser/dist/server.js")
        .canonicalize()?;
    let _environment = Environment::set(vec![
        ("WORKBENCH_COMPUTER_HELPER", helper.into_os_string()),
        ("WORKBENCH_BROWSER_NODE", node.into_os_string()),
        ("WORKBENCH_BROWSER_HEADLESS", "1".into()),
        ("ELECTRON_RUN_AS_NODE", "1".into()),
        ("WORKBENCH_BROWSER_SERVICE", service.into_os_string()),
    ]);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let address = listener.local_addr()?;
    let stop = CancellationToken::new();
    let server_stop = stop.clone();
    let server = tokio::spawn(async move {
        loop {
            let (mut socket, _) = tokio::select! {_=server_stop.cancelled()=>break,result=listener.accept()=>result.unwrap()};
            tokio::spawn(async move {
                let mut bytes = [0; 4096];
                let n = socket.read(&mut bytes).await.unwrap();
                let request = String::from_utf8_lossy(&bytes[..n]);
                let download = request.starts_with("GET /report.csv ");
                let body = if download {
                    "name,count\nrow,1\n"
                } else {
                    r#"<!doctype html><title>Node CUA fixture</title><input aria-label="Name" id="name"><button onclick="document.getElementById('result').textContent=document.getElementById('name').value">Apply</button><a href="/report.csv" download>Download CSV</a><div id="result"></div>"#
                };
                let headers = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: {}\r\n{}Content-Length: {}\r\nConnection: close\r\n\r\n",
                    if download { "text/csv" } else { "text/html" },
                    if download {
                        "Content-Disposition: attachment; filename=report.csv\r\n"
                    } else {
                        ""
                    },
                    body.len()
                );
                socket.write_all(headers.as_bytes()).await.unwrap();
                socket.write_all(body.as_bytes()).await.unwrap();
            });
        }
    });
    let approvals = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let approval_stop = CancellationToken::new();
    let approval_ctx = ctx.clone();
    let approval_count = approvals.clone();
    let stop_approval = approval_stop.clone();
    let approver = tokio::spawn(async move {
        loop {
            if stop_approval.is_cancelled() {
                break;
            }
            for item in approval_ctx
                .app
                .store
                .entities("interaction")
                .unwrap_or_default()
            {
                if item["run_id"] == approval_ctx.rid
                    && item["status"] == "pending"
                    && let Some(sender) = approval_ctx
                        .app
                        .runtime
                        .interactions
                        .lock()
                        .await
                        .remove(item["id"].as_str().unwrap())
                {
                    approval_count.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                    let _ = sender.send(json!({"approved":true}));
                }
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    });
    let code = format!(
        r#"var browser=await cua.getBrowser();var tab=await browser.newTab({url});var first=await tab.snapshot();await tab.fill(first.elements.find(e=>e.label==='Name').target,'Node verified value');var filled=await tab.snapshot();await tab.click(filled.elements.find(e=>e.label==='Apply').target);text((await tab.snapshot()).tree);"#,
        url = serde_json::to_string(&format!("http://{address}/"))?
    );
    let value = exec(ctx.clone(), &code, "node-browser-form").await?;
    assert_eq!(value["ok"], true, "{value}");
    assert!(text(&value).contains("Node verified value"));
    let value=exec(ctx.clone(),r#"var observed=await tab.snapshot();await tab.click(observed.elements.find(e=>e.label==='Download CSV').target);var ready;for(var attempt=0;attempt<30;attempt++){var screen=await tab.snapshot();ready=screen.downloads.find(d=>d.status==='ready');if(ready)break;await new Promise(resolve=>setTimeout(resolve,100));}if(!ready)throw Error('actual download never ready');var savedDownload=await browser.saveDownload(ready.id,'downloaded.csv');var downloaded=await cua.documents.open('downloaded.csv');text(downloaded.view.path);var changedDownload=await downloaded.edit({content:'name,count\nrow,3\n'});var restored=await tools.edit_restore({edit_id:changedDownload.edit_id});if(restored.ok===false)throw Error(restored.error);text(restored.result.restored);"#,"node-download-document").await?;
    assert_eq!(value["ok"], true, "{value}");
    assert!(text(&value).contains("downloaded.csv\ntrue"));
    assert_eq!(
        std::fs::read_to_string(ctx.root.join("downloaded.csv"))?,
        "name,count\nrow,1\n"
    );
    let value=exec(ctx.clone(),"await tab.close();try{await tab.state();text('STALE_TAB_ALLOWED')}catch(e){text('stale tab rejected')}","node-tab-lifecycle").await?;
    assert_eq!(value["ok"], true, "{value}");
    assert_eq!(text(&value), "stale tab rejected");
    let denied=exec(ctx.clone(),"try{await cua.getApp('fixture.authorized');text('UNAUTHORIZED_APP_ALLOWED')}catch(e){text('app denied')}","node-ungranted-app").await?;
    assert_eq!(text(&denied), "app denied");
    app.computer
        .configure("node-cua", "fixture.authorized", true)
        .await?;
    let value=exec(ctx.clone(),"var appHandle=await cua.getApp('fixture.authorized');text((await appHandle.state()).pid);var frame=await appHandle.snapshot();var windowHandle=await appHandle.window(frame.window_id);text(windowHandle.id);text((await windowHandle.snapshot()).ax_text);await windowHandle.type('synthetic typed text');", "node-fake-computer").await?;
    assert_eq!(value["ok"], true, "{value}");
    assert!(text(&value).contains("41001\n7\nSynthetic authorized frame"));
    std::fs::write(&computer_marker, "closed")?;
    let value=exec(ctx.clone(),"try{await appHandle.state();text('STALE_APP_ALLOWED')}catch(e){text('stale app rejected')}","node-app-lifecycle").await?;
    assert_eq!(text(&value), "stale app rejected");
    let foreign = context(app.clone(), "node-foreign").await?;
    let value=exec(foreign.clone(),"try{await cua.getApp('fixture.authorized');text('FOREIGN_APP_ALLOWED')}catch(e){text('foreign scope denied')}","node-cua-scope").await?;
    assert_eq!(text(&value), "foreign scope denied");
    assert!(approvals.load(std::sync::atomic::Ordering::SeqCst) >= 5);
    let calls = app.store.calls(&ctx.rid)?;
    assert!(
        calls.iter().any(|v| v["name"] == "browser_save_download"
            && v["parent_call_id"] == "node-download-document")
    );
    assert!(
        calls
            .iter()
            .any(|v| v["name"] == "computer_type" && v["parent_call_id"] == "node-fake-computer")
    );
    approval_stop.cancel();
    approver.await?;
    stop.cancel();
    server.await?;
    app.runtime.node_repl.shutdown().await;
    app.browser.shutdown().await;
    app.computer.shutdown().await;
    Ok(())
}

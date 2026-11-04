#![allow(clippy::unwrap_used)]
use anyhow::Result;
use base64::{Engine, engine::general_purpose::STANDARD};
use codex_workbench::{
    Workbench, integrations, mcp_apps,
    plugin_hooks::{self, asynchronous},
    plugins,
    policy::Progress,
    runtime::{Budget, RunContext},
    types::RunRequest,
};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
    time::Instant,
};
use tokio::sync::Mutex;
fn fixture() -> Result<(tempfile::TempDir, Arc<Workbench>)> {
    let t = tempfile::tempdir()?;
    let root = t.path().join("root");
    std::fs::create_dir(&root)?;
    let app = Workbench::open(t.path().join("data"), root)?;
    app.store.put(
        "thread",
        "main",
        json!({"id":"main","workspace_id":"default","isolation":"shared"}),
    )?;
    Ok((t, app))
}
fn local_package() -> Value {
    json!({"files":[{"path":".codex-plugin/plugin.json","data":STANDARD.encode(json!({"name":"local-fixture","version":"1.0.0","skills":["./skills"],"hooks":"./hooks.json","mcpServers":{"fixture":{"url":"https://example.invalid/mcp","env":{"TOKEN":"private"},"headers":{"Authorization":"private"}}}}).to_string())},{"path":"skills/helper/SKILL.md","data":STANDARD.encode("---\nname: package-helper\ndescription: local fixture\n---\nRead template.txt next to this skill.")},{"path":"skills/helper/template.txt","data":STANDARD.encode("package resource 中文")},{"path":"hooks.json","data":STANDARD.encode(json!({"hooks":{"PreToolUse":[{"hooks":[{"type":"command","command":"cat ${PLUGIN_ROOT}/skills/helper/template.txt"}]}]}}).to_string())}]})
}
#[test]
fn local_package_keeps_declared_skills_resources_and_hooks_without_starting_commands() -> Result<()>
{
    let (_t, app) = fixture()?;
    let prepared = plugins::prepare_package(&local_package(), &app.data)?;
    assert_eq!(prepared["id"], "local-fixture");
    assert_eq!(prepared["skills"][0]["name"], "package-helper");
    assert!(
        prepared["hooks"]["PreToolUse"][0]["hooks"][0]["command"]
            .as_str()
            .unwrap()
            .contains("plugins/packages/")
    );
    assert!(
        prepared["package"]["mcp_servers"]["fixture"]
            .get("env")
            .is_none()
    );
    assert!(
        prepared["package"]["mcp_servers"]["fixture"]
            .get("headers")
            .is_none()
    );
    let dest = app.data.join("native-integrations/fixture/package");
    plugins::materialize_package(&app.data, &prepared, &dest)?;
    assert_eq!(
        std::fs::read_to_string(dest.join("skills/helper/template.txt"))?,
        "package resource 中文"
    );
    assert!(!dest.join(".codex-plugin/plugin.json").exists());
    let root = std::path::Path::new(prepared["package"]["root"].as_str().unwrap());
    std::fs::write(root.join("skills/helper/template.txt"), "tampered")?;
    assert!(
        plugins::materialize_package(
            &app.data,
            &prepared,
            &app.data.join("native-integrations/other/package")
        )
        .is_err()
    );
    Ok(())
}
#[test]
fn package_paths_and_secrets_are_rejected_before_snapshot_creation() -> Result<()> {
    let (_t, app) = fixture()?;
    for path in ["../escape", "/absolute", ".env", "folder/auth.json"] {
        let mut value = local_package();
        value["files"]
            .as_array_mut()
            .unwrap()
            .push(json!({"path":path,"data":STANDARD.encode("fixture")}));
        assert!(plugins::prepare_package(&value, &app.data).is_err());
    }
    assert!(!app.data.join("plugins/packages").exists());
    Ok(())
}
fn app_item(app: &Workbench) -> Result<Value> {
    app.store.put("connector","fixture",json!({"id":"fixture","name":"Fixture","connected":true,"tools":[{"name":"open","inputSchema":{"type":"object"},"policy":"read","description":"Fixture"}]}))?;
    app.store.put("plugin","fixture",json!({"id":"fixture","name":"Fixture","connector":true,"connector_id":"fixture","global_enabled":true,"skills":[]}))?;
    let source = integrations::tool_snapshot(app, "default")?[0].clone();
    let item = json!({"id":"app-fixture","project_id":"default","thread_id":"main","root":app.default_workspace,"connector_id":"fixture","source_tool":"open","fingerprint":source["fingerprint"],"view_id":"view1","status":"ready","html":"<h1>fixture</h1>","network_policy":{"connectDomains":["https://api.example.invalid"],"resourceDomains":["https://cdn.example.invalid"],"frameDomains":[]}});
    app.store.put("mcp_app", "app-fixture", item.clone())?;
    Ok(item)
}
#[test]
fn network_grants_bind_exact_view_and_declaration_and_revocation_blocks_proxy() -> Result<()> {
    let (_t, app) = fixture()?;
    let _ = app_item(&app)?;
    let scope = json!({"project_id":"default","thread_id":"main","view_id":"view1"});
    let review = mcp_apps::network_policy(&app, "app-fixture", &scope)?;
    assert_eq!(review["approved"], false);
    let (_, policy) = mcp_apps::proxy_html(&app, "app-fixture", &scope)?;
    assert!(policy.contains("connect-src 'none'"));
    assert!(!policy.contains("api.example.invalid"));
    let mut decision = scope.clone();
    decision["policy_digest"] = review["policy_digest"].clone();
    decision["enabled"] = json!(true);
    assert!(mcp_apps::approve_network(&app, "app-fixture", &decision).is_err());
    decision["reviewed"] = json!(true);
    mcp_apps::approve_network(&app, "app-fixture", &decision)?;
    let (html, policy) = mcp_apps::proxy_html(&app, "app-fixture", &scope)?;
    assert!(policy.contains("connect-src https://api.example.invalid"));
    assert!(policy.contains("script-src 'unsafe-inline' https://cdn.example.invalid"));
    // Execute the actual emitted proxy initializer against a small DOM recorder.
    // The shared template also contains a separate device-sidecar branch; its
    // JavaScript source text does not describe this ordinary proxy's sandbox.
    // Real browser origin isolation is additionally covered by mcp-network.cjs.
    let script = r#"
const vm = require('node:vm');
const html = require('node:fs').readFileSync(0, 'utf8');
const listeners = {}, frames = [];
const parent = {postMessage() {}};
const context = vm.createContext({
  parent, location: {origin: 'https://unrelated.example'}, Blob,
  URL: {createObjectURL() {return 'blob:fixture';}, revokeObjectURL() {}},
  addEventListener(name, callback) {listeners[name] = callback;},
  document: {
    createElement(name) {if (name !== 'iframe') throw Error('Unexpected element'); return {};},
    body: {append(frame) {frames.push(frame);}}
  }
});
const source = html.match(/<script>([\s\S]*?)<\/script>/);
if (!source) throw Error('Missing proxy initializer');
vm.runInContext(source[1], context, {timeout: 1000});
const config = JSON.parse(vm.runInContext('JSON.stringify({permissions,deviceOrigin,frozenHtml})', context));
listeners.message({source: parent, data: {
  type: 'nexus-mcp-app-init', token: 'fixture-token', html: '<h1>fixture</h1>'
}});
process.stdout.write(JSON.stringify({config, frames: frames.map(frame => ({
  sandbox: frame.sandbox, allow: frame.allow ?? null, referrerPolicy: frame.referrerPolicy
}))}));
"#;
    let mut child = std::process::Command::new("node")
        .args(["-e", script])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()?;
    {
        use std::io::Write;
        child.stdin.take().unwrap().write_all(html.as_bytes())?;
    }
    let output = child.wait_with_output()?;
    assert!(
        output.status.success(),
        "proxy initializer failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let rendered: Value = serde_json::from_slice(&output.stdout)?;
    assert_eq!(
        rendered,
        json!({"config":{"permissions":[],"deviceOrigin":null,"frozenHtml":null},"frames":[{"sandbox":"allow-scripts","allow":null,"referrerPolicy":"no-referrer"}]})
    );
    decision["enabled"] = json!(false);
    mcp_apps::approve_network(&app, "app-fixture", &decision)?;
    assert!(
        mcp_apps::proxy_html(&app, "app-fixture", &scope)?
            .1
            .contains("connect-src 'none'")
    );
    let mut item = app.store.entity("mcp_app", "app-fixture")?.unwrap();
    item["view_id"] = json!("view2");
    app.store.put("mcp_app", "app-fixture", item)?;
    assert!(mcp_apps::approve_network(&app, "app-fixture", &decision).is_err());
    assert!(mcp_apps::proxy_html(&app, "app-fixture", &scope).is_err());
    Ok(())
}
fn context(app: Arc<Workbench>, request: RunRequest, rid: String) -> RunContext {
    RunContext {
        #[cfg(feature = "app-server")]
        control: Mutex::new(None),
        app: app.clone(),
        request,
        root: app.default_workspace.clone(),
        rid,
        agent_id: None,
        cancel: tokio_util::sync::CancellationToken::new(),
        run_cancel: tokio_util::sync::CancellationToken::new(),
        started: Instant::now(),
        progress: Arc::new(Mutex::new(Progress::default())),
        observed: Arc::new(Mutex::new(HashMap::new())),
        mutations: Arc::new(Mutex::new(())),
        grants: Arc::new(Mutex::new(HashSet::new())),
        criteria: Arc::new(Mutex::new(Vec::new())),
        budget: Arc::new(std::sync::Mutex::new(Budget::default())),
        limit_reason: Arc::new(Mutex::new(None)),
        used_tokens: Arc::new(std::sync::atomic::AtomicU64::new(0)),
        capabilities: json!({}),
        model: app.model.try_lock().unwrap().clone(),
    }
}
#[test]
fn reviewed_async_result_is_once_only_and_does_not_rewrite_the_running_input() -> Result<()> {
    let (_t, app) = fixture()?;
    let hooks = json!({"PreToolUse":[{"hooks":[{"type":"command","command":"printf fixture","async":true}]}]});
    app.store.put("plugin","hook-fixture",json!({"id":"hook-fixture","name":"Hook","version":"1","global_enabled":true,"skills":[],"hooks":hooks}))?;
    let snapshot = plugin_hooks::snapshot(&app, "default")?;
    let digest = snapshot[0]["digest"].clone();
    app.store.put(
        "plugin_hook_trust",
        "default:hook-fixture",
        json!({"enabled":true,"digest":digest}),
    )?;
    let request: RunRequest = serde_json::from_value(
        json!({"prompt":"original","thread_id":"main","workspace_id":"default"}),
    )?;
    let source = app.store.create_run(&request, None)?;
    app.store.finish(&source, "completed", "original result")?;
    app.store.put("plugin_hook_async","job",json!({"id":"job","run_id":source,"project_id":"default","thread_id":"main","root":app.default_workspace,"plugin_id":"hook-fixture","digest":digest,"status":"completed","outcome_unknown":false,"result":{"output":"REFERENCE_RESULT"}}))?;
    assert!(asynchronous::prepare_context(&app, &source, "job", &json!({})).is_err());
    let pending = asynchronous::prepare_context(&app, &source, "job", &json!({"reviewed":true}))?;
    assert_eq!(pending["status"], "pending");
    let rid = app.store.create_run(&request, None)?;
    let ctx = context(app.clone(), request, rid);
    let input = asynchronous::for_turn(&ctx)?;
    assert!(input.contains("REFERENCE_RESULT"));
    assert!(asynchronous::for_turn(&ctx)?.is_empty());
    let prior = asynchronous::prepare_context(&app, &source, "job", &json!({"reviewed":true}))?;
    assert_eq!(prior["status"], "consumed");
    assert_eq!(app.store.run(&source)?["result"], "original result");
    Ok(())
}

#[tokio::test]
async fn private_skill_resources_use_real_dispatcher_and_preserve_scope_digest_and_revocation()
-> Result<()> {
    let (_t, app) = fixture()?;
    let mut package = local_package();
    let files = package["files"].as_array_mut().unwrap();
    for (path, bytes) in [
        (
            "skills/helper/references/guide.txt",
            "reference 中文".as_bytes(),
        ),
        (
            "skills/helper/scripts/check.sh",
            b"touch should-not-execute".as_slice(),
        ),
        ("assets/shared.txt", b"package shared resource".as_slice()),
        ("skills/helper/assets/binary.bin", b"\0binary".as_slice()),
    ] {
        files.push(json!({"path":path,"data":STANDARD.encode(bytes)}));
    }
    files.push(json!({"path":"skills/helper/references/oversized.txt","data":STANDARD.encode(vec![b'x';1_000_001])}));
    let plugin = plugins::prepare_package(&package, &app.data)?;
    app.store.put("plugin", "local-fixture", plugin.clone())?;
    let request: RunRequest = serde_json::from_value(
        json!({"prompt":"read package resources","thread_id":"main","workspace_id":"default","workspace":app.default_workspace,"workspace_source":app.default_workspace,"permission_mode":"read-only"}),
    )?;
    let rid = app.store.create_run(&request, None)?;
    let mut ctx = context(app.clone(), request, rid);
    ctx.capabilities = json!({"skills":integrations::skills(&app,"default").await?,"tools":[]});
    let ctx = Arc::new(ctx);
    let read = |resource: Option<&str>, call: &str| {
        let ctx = ctx.clone();
        let mut args = json!({"name":"local-fixture.package-helper"});
        if let Some(resource) = resource {
            args["resource"] = json!(resource)
        }
        let call = call.to_owned();
        async move { codex_workbench::tools::dispatch(ctx, "wb_skill", args, &call, None).await }
    };
    let main = read(None, "resource-main").await?;
    assert_eq!(main["ok"], true, "{main}");
    assert!(
        main["result"]["resources"]
            .as_array()
            .unwrap()
            .iter()
            .any(|resource| resource["package_resource"] == "package:assets/shared.txt")
    );
    let reference = read(Some("references/guide.txt"), "resource-reference").await?;
    assert_eq!(reference["result"]["content"], "reference 中文");
    assert_eq!(
        reference["result"]["package_digest"],
        plugin["package"]["digest"]
    );
    let script = read(Some("scripts/check.sh"), "resource-script").await?;
    assert_eq!(script["result"]["executable"], false);
    assert!(!app.default_workspace.join("should-not-execute").exists());
    assert_eq!(
        read(Some("package:assets/shared.txt"), "resource-shared").await?["result"]["content"],
        "package shared resource"
    );
    for (n, path) in [
        "../template.txt",
        "/etc/passwd",
        "package:.codex-plugin/plugin.json",
        "package:hooks.json",
        "assets/binary.bin",
        "references/oversized.txt",
    ]
    .into_iter()
    .enumerate()
    {
        let value = read(Some(path), &format!("resource-denied-{n}")).await?;
        assert_eq!(value["ok"], false, "{path}: {value}");
    }
    assert!(
        app.store
            .calls(&ctx.rid)?
            .iter()
            .any(|call| call["name"] == "skill" && call["phase"] == "finished")
    );
    let mut changed = plugin.clone();
    changed["package"]["digest"] = json!("f".repeat(64));
    app.store.put("plugin", "local-fixture", changed)?;
    assert_eq!(
        read(Some("template.txt"), "resource-captured-digest").await?["ok"],
        false
    );
    app.store.put("plugin", "local-fixture", plugin.clone())?;
    app.store.put(
        "integration_lock",
        "plugin:local-fixture",
        json!({"status":"unknown"}),
    )?;
    assert_eq!(
        read(Some("template.txt"), "resource-unconfirmed").await?["ok"],
        false
    );
    app.store.put(
        "integration_lock",
        "plugin:local-fixture",
        json!({"status":"completed"}),
    )?;
    let foreign_request = ctx.request.clone();
    let mut foreign = context(app.clone(), foreign_request, ctx.rid.clone());
    foreign.capabilities = ctx.capabilities.clone();
    foreign.root = app.data.join("foreign-scope");
    let rejected = codex_workbench::tools::dispatch(
        Arc::new(foreign),
        "skill",
        json!({"name":"local-fixture.package-helper","resource":"template.txt"}),
        "resource-foreign-root",
        None,
    )
    .await?;
    assert_eq!(rejected["ok"], false);
    assert!(rejected["error"].as_str().unwrap().contains("工作目录"));
    let root = std::path::Path::new(plugin["package"]["root"].as_str().unwrap());
    std::fs::write(root.join("skills/helper/references/guide.txt"), "tampered")?;
    assert_eq!(
        read(Some("references/guide.txt"), "resource-tampered").await?["ok"],
        false
    );
    #[cfg(unix)]
    {
        std::fs::remove_file(root.join("skills/helper/references/guide.txt"))?;
        std::os::unix::fs::symlink(
            root.join("skills/helper/template.txt"),
            root.join("skills/helper/references/guide.txt"),
        )?;
        assert_eq!(
            read(Some("references/guide.txt"), "resource-linked").await?["ok"],
            false
        );
    }
    let mut revoked = plugin.clone();
    revoked["global_enabled"] = json!(false);
    app.store.put("plugin", "local-fixture", revoked)?;
    assert_eq!(
        read(Some("template.txt"), "resource-revoked").await?["ok"],
        false
    );
    app.store.put("plugin", "local-fixture", plugin.clone())?;
    app.store.put(
        "skill_state",
        "default:local-fixture.package-helper",
        json!(false),
    )?;
    assert_eq!(
        read(Some("template.txt"), "resource-skill-revoked").await?["ok"],
        false
    );
    Ok(())
}

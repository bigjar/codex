#![allow(clippy::unwrap_used)]
use anyhow::Result;
use codex_workbench::{
    Workbench,
    policy::Progress,
    runtime::{Budget, RunContext},
    tools,
    types::RunRequest,
};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    io::{Cursor, Read, Write},
    sync::Arc,
    time::Instant,
};
use tokio::sync::Mutex;
use tokio_util::sync::CancellationToken;

fn document(text: &str) -> Result<Vec<u8>> {
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for (name, content) in [
        ("[Content_Types].xml", "<Types/>".to_string()),
        (
            "word/document.xml",
            format!(
                "<w:document xmlns:w='urn:w'><w:p><w:r><w:t>{text}</w:t></w:r></w:p></w:document>"
            ),
        ),
        ("word/media/kept.bin", "unchanged binary member".to_string()),
    ] {
        zip.start_file(name, zip::write::SimpleFileOptions::default())?;
        zip.write_all(content.as_bytes())?;
    }
    Ok(zip.finish()?.into_inner())
}
async fn context(app: Arc<Workbench>, thread: &str, mode: &str) -> Result<Arc<RunContext>> {
    let request: RunRequest = serde_json::from_value(
        json!({"thread_id":thread,"prompt":"typed artifact fixture","workspace":app.default_workspace,"workspace_source":app.default_workspace,"permission_mode":mode,"execution_mode":"native","budget_seconds":60,"budget_tokens":20000}),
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
async fn automatic_local_tool(
    ctx: Arc<RunContext>,
    name: &str,
    args: Value,
    call: &str,
) -> Result<Value> {
    let result = tools::dispatch(ctx.clone(), name, args, call, None).await?;
    assert!(
        !ctx.app
            .store
            .entities("interaction")?
            .iter()
            .any(|i| i["status"] == "pending")
    );
    Ok(result)
}
#[tokio::test]
async fn office_delivery_verifies_actual_text_and_rejects_unchecked_content() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let root = temp.path().join("workspace");
    std::fs::create_dir(&root)?;
    let app = Workbench::open(temp.path().join("data"), root.clone())?;
    let ctx = context(app, "verified-doc", "workspace-write").await?;
    let bytes = document("Serial 0017")?;
    std::fs::write(root.join("doc.docx"), &bytes)?;
    for (id, contains, ok) in [
        ("missing", json!(["0031"]), false),
        ("empty", json!([]), false),
        ("read-back", json!(["Serial", "0017"]), true),
    ] {
        let result = automatic_local_tool(
            ctx.clone(),
            "artifact_open",
            json!({"path":"doc.docx","delivery_check":{"contains":contains}}),
            id,
        )
        .await?;
        assert_eq!(result["ok"], ok, "{result}");
        if ok {
            assert_eq!(
                result["verified_files"]["doc.docx"],
                codex_workbench::types::sha(&bytes)
            );
            assert!(!ctx.progress.lock().await.blocked());
        }
    }
    Ok(())
}

#[tokio::test]
async fn unreadable_native_cells_cannot_receive_office_or_command_delivery_receipts() -> Result<()>
{
    use codex_workbench::artifacts::{edited, objects, parse};

    let temp = tempfile::tempdir()?;
    let root = temp.path().join("workspace");
    std::fs::create_dir(&root)?;
    let app = Workbench::open(temp.path().join("data"), root.clone())?;
    let ctx = context(app, "contrast", "workspace-write").await?;
    let path = "table.pptx";
    let generated = objects::create_presentation(
        &json!([{"title":"销量","body":"","table":[["地区"],["华东"]]}]),
    )?;
    let view = parse(path, &generated)?;
    let cell = view["parts"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["text"] == "华东")
        .unwrap();
    let unreadable = edited(
        path,
        &generated,
        &json!({
            "parts":[], "style_edits":[{"id":cell["id"],"style":{"color":"#FFFFFF"}}]
        }),
    )?;
    std::fs::write(root.join(path), &unreadable)?;
    for (tool, args) in [
        (
            "artifact_open",
            json!({"path":path,"delivery_check":{"contains":["华东"]}}),
        ),
        (
            "run_command",
            json!({"command":"wc -c < table.pptx","delivery_check":{
                "paths":[path],"expected_last_line":unreadable.len().to_string()
            }}),
        ),
    ] {
        let result = automatic_local_tool(ctx.clone(), tool, args, tool).await?;
        assert_eq!(result["ok"], false, "{result}");
        assert!(result["verified_files"].is_null(), "{result}");
        assert!(result.to_string().contains("第 2 行第 1 列"), "{result}");
    }
    Ok(())
}

#[tokio::test]
async fn create_presentation_delivers_editable_slides_without_overwriting() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let root = temp.path().join("workspace");
    std::fs::create_dir(&root)?;
    let app = Workbench::open(temp.path().join("data"), root.clone())?;
    let ctx = context(app.clone(), "deck", "workspace-write").await?;
    let args = json!({"path":"销售.pptx","slides":[{"title":"收入 & 进度","body":"10月 80 万元\n11月 <100> 万元"},{"title":"环比","body":"25%","table":[["城市","销售"],["杭州","80 万元"]]}]});
    let created =
        automatic_local_tool(ctx.clone(), "create_presentation", args.clone(), "create").await?;
    assert_eq!(created["ok"], true, "{created}");
    let path = root.join("销售.pptx");
    let before = std::fs::read(&path)?;
    let view = codex_workbench::artifacts::parse("销售.pptx", &before)?;
    assert_eq!(
        view["structure"]["sections"].as_array().map(Vec::len),
        Some(2)
    );
    let text: Vec<_> = view["parts"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|p| p["text"].as_str())
        .collect();
    for part in [
        "收入 & 进度",
        "10月 80 万元",
        "11月 <100> 万元",
        "环比",
        "25%",
    ] {
        assert!(text.contains(&part), "{text:?}");
    }
    let checked = automatic_local_tool(
        ctx.clone(),
        "artifact_open",
        json!({"path":"销售.pptx","delivery_check":{"contains":["环比","城市","杭州","80 万元"]}}),
        "table-check",
    )
    .await?;
    assert_eq!(checked["ok"], true, "{checked}");
    let mut archive = zip::ZipArchive::new(Cursor::new(&before))?;
    let mut slide = String::new();
    archive
        .by_name("ppt/slides/slide2.xml")?
        .read_to_string(&mut slide)?;
    let tree = codex_workbench::artifacts::xml::parse(&slide)?;
    let mut tables = Vec::new();
    tree.descendants("tbl", &mut tables);
    assert_eq!(tables.len(), 1);
    let mut cells = Vec::new();
    tables[0].descendants("tc", &mut cells);
    assert_eq!(cells.len(), 4);
    for cell in cells {
        assert!(
            cell.child("tcPr")
                .and_then(|p| p.child("solidFill"))
                .is_some()
        );
    }
    assert!(
        codex_workbench::artifacts::objects::create_presentation(
            &json!([{"title":"错表","body":"","table":[["第一列","第二列"],["缺少一格"]]}])
        )
        .is_err()
    );
    let duplicate =
        automatic_local_tool(ctx.clone(), "create_presentation", args, "duplicate").await?;
    assert_eq!(duplicate["ok"], false);
    assert_eq!(std::fs::read(&path)?, before);
    let receipt = json!({"edit_id":created["result"]["edit_id"]});
    let restored = automatic_local_tool(ctx, "edit_restore", receipt, "undo").await?;
    assert_eq!(restored["ok"], true, "{restored}");
    assert!(!path.exists());
    let readonly = context(app, "deck-readonly", "read-only").await?;
    assert!(
        !tools::catalog(&readonly)
            .await?
            .iter()
            .any(|s| s["name"] == "create_presentation")
    );
    Ok(())
}

#[tokio::test]
async fn typed_binary_edit_uses_automatic_dispatch_versions_and_reversible_evidence() -> Result<()>
{
    let temp = tempfile::tempdir()?;
    let root = temp.path().join("root");
    std::fs::create_dir(&root)?;
    let before = document("Before")?;
    std::fs::write(root.join("report.docx"), &before)?;
    let app = Workbench::open(temp.path().join("data"), root.clone())?;
    let ctx = context(app.clone(), "artifact-model", "workspace-write").await?;
    assert!(app.store.busy()?);
    let opened = tools::dispatch(
        ctx.clone(),
        "artifact_open",
        json!({"path":"report.docx"}),
        "open",
        None,
    )
    .await?;
    assert_eq!(opened["ok"], true, "{opened}");
    assert!(opened["result"].get("data").is_none());
    let version = opened["result"]["version"].clone();
    let id = opened["result"]["parts"][0]["id"].clone();
    let args = json!({"path":"report.docx","version":version,"parts":[{"id":id,"text":"After"}],"style_edits":[{"id":id,"style":{"bold":true,"font_size":18}}]});
    let mut unobserved = args.clone();
    unobserved["version"] = json!("not-the-observed-version");
    let denied =
        automatic_local_tool(ctx.clone(), "artifact_edit", unobserved, "unobserved").await?;
    assert_eq!(denied["ok"], false);
    assert_eq!(std::fs::read(root.join("report.docx"))?, before);
    let changed =
        automatic_local_tool(ctx.clone(), "artifact_edit", args.clone(), "changed").await?;
    assert_eq!(changed["ok"], true, "{changed}");
    assert_eq!(changed["result"]["artifact"]["parts"][0]["text"], "After");
    assert!(ctx.progress.lock().await.files.contains("report.docx"));
    let after = std::fs::read(root.join("report.docx"))?;
    let mut zip = zip::ZipArchive::new(Cursor::new(&after))?;
    let mut resource = String::new();
    zip.by_name("word/media/kept.bin")?
        .read_to_string(&mut resource)?;
    assert_eq!(resource, "unchanged binary member");
    let edit_id = changed["result"]["edit_id"].clone();
    let restored = automatic_local_tool(
        ctx.clone(),
        "edit_restore",
        json!({"edit_id":edit_id}),
        "restore",
    )
    .await?;
    assert_eq!(restored["ok"], true, "{restored}");
    assert_eq!(std::fs::read(root.join("report.docx"))?, before);
    std::fs::write(root.join("report.docx"), document("External")?)?;
    let stale = automatic_local_tool(ctx.clone(), "artifact_edit", args, "stale").await?;
    assert_eq!(stale["ok"], false);
    assert!(stale["error"].as_str().unwrap().contains("版本"));
    assert_eq!(
        codex_workbench::artifacts::parse(
            "report.docx",
            &std::fs::read(root.join("report.docx"))?
        )?["parts"][0]["text"],
        "External"
    );
    assert!(
        app.store
            .calls(&ctx.rid)?
            .iter()
            .any(|call| call["name"] == "artifact_edit" && call["phase"] == "finished")
    );
    let foreign = context(app.clone(), "artifact-foreign", "read-only").await?;
    assert!(
        !tools::catalog(&foreign)
            .await?
            .iter()
            .any(|schema| schema["name"] == "artifact_edit")
    );
    assert!(
        tools::dispatch(
            foreign.clone(),
            "artifact_edit",
            json!({"path":"report.docx","version":"forged"}),
            "readonly",
            None
        )
        .await
        .is_err()
    );
    let escaped = tools::dispatch(
        foreign,
        "artifact_open",
        json!({"path":"../outside.tex"}),
        "escape",
        None,
    )
    .await?;
    assert_eq!(escaped["ok"], false);
    Ok(())
}
#[test]
fn large_artifact_projection_preserves_editable_identity_and_marks_partial_text() {
    let original = json!({"ok":true,"result":{"kind":"document","version":"expected-version","path":"report.docx","editable":true,"start_part":0,"total_parts":1,"parts":[{"id":"word/document.xml#0","label":"段落1","text":"长段落".repeat(5000)}]}});
    let projected = tools::model_projection("run", "call", &original);
    assert_eq!(projected["result"]["version"], "expected-version");
    assert_eq!(projected["result"]["parts"][0]["id"], "word/document.xml#0");
    assert_eq!(projected["result"]["parts"][0]["text_truncated"], true);
    assert!(projected.to_string().len() < 8000);
    assert_eq!(projected["offloaded"], true);
}
#[tokio::test]
async fn model_image_objects_bind_current_scope_immutable_attachments_without_base64_arguments()
-> Result<()> {
    use base64::Engine;
    let temp = tempfile::tempdir()?;
    let root = temp.path().join("root");
    std::fs::create_dir(&root)?;
    std::fs::write(root.join("images.docx"), document("Image fixture")?)?;
    let app = Workbench::open(temp.path().join("data"), root.clone())?;
    let ctx = context(app.clone(), "image-owner", "workspace-write").await?;
    let scope = codex_workbench::workspace::Scope::resolve(&app, "default", "image-owner")?;
    let mut png = Cursor::new(Vec::new());
    image::DynamicImage::new_rgb8(2, 2).write_to(&mut png, image::ImageFormat::Png)?;
    let created=codex_workbench::attachments::create(&app,&scope,&json!({"files":[{"name":"generated.png","data":base64::engine::general_purpose::STANDARD.encode(png.into_inner())}]})).await?;
    let attachment = created["attachments"][0]["id"].clone();
    let opened = tools::dispatch(
        ctx.clone(),
        "artifact_open",
        json!({"path":"images.docx"}),
        "image-open",
        None,
    )
    .await?;
    assert_eq!(opened["ok"], true, "{opened}");
    let args = json!({"path":"images.docx","version":opened["result"]["version"],"operations":[{"kind":"insert_image","attachment_id":attachment,"bbox":{"width":100,"height":100}}]});
    let mut foreign = app
        .store
        .entity("attachment", attachment.as_str().unwrap())?
        .unwrap();
    foreign["thread"] = json!("other-thread");
    app.store
        .put("attachment", attachment.as_str().unwrap(), foreign.clone())?;
    let denied =
        automatic_local_tool(ctx.clone(), "artifact_edit", args.clone(), "foreign-image").await?;
    assert_eq!(denied["ok"], false);
    foreign["thread"] = json!("image-owner");
    app.store
        .put("attachment", attachment.as_str().unwrap(), foreign)?;
    let changed = automatic_local_tool(ctx.clone(), "artifact_edit", args, "bound-image").await?;
    assert_eq!(changed["ok"], true, "{changed}");
    let bytes = std::fs::read(scope.root.join("images.docx"))?;
    let mut zip = zip::ZipArchive::new(Cursor::new(bytes))?;
    assert!((0..zip.len()).any(|i| {
        zip.by_index(i)
            .unwrap()
            .name()
            .unwrap()
            .starts_with("word/media/imageWB")
    }));
    let calls = app.store.calls(&ctx.rid)?;
    let call = calls
        .iter()
        .find(|c| c["call_id"] == "bound-image")
        .unwrap();
    assert!(call["arguments"]["operations"][0].get("data").is_none());
    assert_eq!(
        call["arguments"]["operations"][0]["attachment_id"],
        attachment
    );
    Ok(())
}
#[tokio::test]
async fn typed_source_pages_reconstruct_unicode_without_skips() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let root = temp.path().join("root");
    std::fs::create_dir(&root)?;
    let original = "汉字🦀abc\n".repeat(1100);
    std::fs::write(root.join("source.tex"), &original)?;
    let app = Workbench::open(temp.path().join("data"), root)?;
    let ctx = context(app, "source-pages", "read-only").await?;
    let mut offset = 0u64;
    let mut reconstructed = String::new();
    loop {
        let page = tools::dispatch(
            ctx.clone(),
            "artifact_open",
            json!({"path":"source.tex","content_offset":offset,"content_limit":777}),
            &format!("page-{offset}"),
            None,
        )
        .await?;
        assert_eq!(page["ok"], true, "{page}");
        let view = &page["result"];
        assert_eq!(view["content_offset"], offset);
        reconstructed.push_str(view["content"].as_str().unwrap());
        if let Some(next) = view["next_content_offset"].as_u64() {
            assert!(next > offset);
            offset = next
        } else {
            break;
        }
    }
    assert_eq!(reconstructed, original);
    let raw = json!({"ok":true,"result":{"version":"v","kind":"latex","parts":[],"content":original,"content_offset":0,"total_content_chars":7700,"next_content_offset":4000}});
    let projected = tools::model_projection("r", "c", &raw);
    assert_eq!(projected["result"]["next_content_offset"], 500);
    Ok(())
}

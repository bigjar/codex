#![allow(clippy::unwrap_used)]
use anyhow::Result;
use base64::{Engine, engine::general_purpose::STANDARD};
use codex_workbench::{
    Workbench,
    artifacts::{self, sessions},
    types::sha,
    workspace::Scope,
};
use serde_json::{Value, json};
use std::io::{Cursor, Write};
use yrs::updates::decoder::Decode;
use yrs::{Doc, Map, OffsetKind, Options, Text, Transact, Update};
fn fixture() -> Result<(tempfile::TempDir, std::sync::Arc<Workbench>, Scope, Scope)> {
    let temp = tempfile::tempdir()?;
    let root = temp.path().join("root");
    std::fs::create_dir(&root)?;
    let app = Workbench::open(temp.path().join("data"), root)?;
    for id in ["a", "b"] {
        app.store
            .put("thread", id, json!({"id":id,"workspace_id":"default"}))?;
    }
    let a = Scope::resolve(&app, "default", "a")?;
    let b = Scope::resolve(&app, "default", "b")?;
    Ok((temp, app, a, b))
}
fn request(app: &Workbench, scope: &Scope, parts: &[&str], body: Value) -> Result<Value> {
    let mut body = body;
    body["root"] = json!(scope.root);
    sessions::handle(app, scope, "POST", parts, &body)
}
fn join(app: &Workbench, scope: &Scope, path: &str) -> Result<Value> {
    let artifact = artifacts::view(app, scope, path)?;
    request(
        app,
        scope,
        &[],
        json!({"path":path,"version":artifact["version"],"reviewed":true,"personal_dirty":false}),
    )
}
fn client(join: &Value) -> Result<Doc> {
    let doc = Doc::with_options(Options {
        client_id: yrs::block::ClientID::new(join["client_id"].as_u64().unwrap()),
        offset_kind: OffsetKind::Utf16,
        ..Options::default()
    });
    doc.get_or_insert_text("content");
    doc.transact_mut().apply_update(Update::decode_v1(
        &STANDARD.decode(join["state"].as_str().unwrap())?,
    )?)?;
    Ok(doc)
}
fn insert(doc: &Doc, key: &str, index: u32, value: &str) -> Vec<u8> {
    let text = doc.get_or_insert_text(key);
    let mut txn = doc.transact_mut();
    text.insert(&mut txn, index, value);
    txn.encode_update_v1()
}
fn sync(app: &Workbench, scope: &Scope, joined: &Value, updates: Vec<Vec<u8>>) -> Result<Value> {
    request(
        app,
        scope,
        &[joined["id"].as_str().unwrap(), "sync"],
        json!({"token":joined["token"],"updates":updates.iter().map(|v|STANDARD.encode(v)).collect::<Vec<_>>()}),
    )
}
fn commit(app: &Workbench, scope: &Scope, joined: &Value, revision: &Value) -> Result<Value> {
    request(
        app,
        scope,
        &[joined["id"].as_str().unwrap(), "commit"],
        json!({"token":joined["token"],"version":joined["base_version"],"revision":revision,"reviewed":true}),
    )
}
#[test]
fn crdt_concurrent_text_is_durable_deduplicated_and_malformed_updates_are_atomic() -> Result<()> {
    let (temp, app, a, b) = fixture()?;
    std::fs::write(a.root.join("shared.tex"), "Hello 🌍")?;
    let ja = join(&app, &a, "shared.tex")?;
    let jb = join(&app, &b, "shared.tex")?;
    assert_eq!(ja["id"], jb["id"]);
    assert_ne!(ja["client_id"], jb["client_id"]);
    let da = client(&ja)?;
    let db = client(&jb)?;
    let ua = insert(&da, "content", 6, "A");
    let ub = insert(&db, "content", 6, "B");
    sync(&app, &a, &ja, vec![ua.clone()])?;
    let merged = sync(&app, &b, &jb, vec![ub])?;
    let text = merged["values"]["content"].as_str().unwrap();
    assert!(text.contains('A') && text.contains('B') && text.contains('🌍'));
    assert_eq!(
        std::fs::read_to_string(a.root.join("shared.tex"))?,
        "Hello 🌍"
    );
    let duplicate = sync(&app, &a, &ja, vec![ua.clone()])?;
    assert_eq!(duplicate["revision"], merged["revision"]);
    let id = ja["id"].as_str().unwrap();
    let before = app.store.entity("artifact_shared_session", id)?.unwrap();
    assert!(
        sync(&app, &b, &jb, vec![ua]).is_err(),
        "foreign client id must be rejected even when its bytes were already applied"
    );
    for malformed in [
        vec![1, 255, 255, 255, 255, 15],
        vec![255, 255, 255, 255, 15],
        vec![0; 128001],
    ] {
        assert!(sync(&app, &a, &ja, vec![malformed]).is_err());
        assert_eq!(
            app.store.entity("artifact_shared_session", id)?.unwrap(),
            before
        );
    }
    let unknown = insert(&da, "not-a-known-field", 0, "escape");
    assert!(sync(&app, &a, &ja, vec![unknown]).is_err());
    let map = da.get_or_insert_map("content");
    let invalid = {
        let mut txn = da.transact_mut();
        map.insert(&mut txn, "key", "value");
        txn.encode_update_v1()
    };
    assert!(sync(&app, &a, &ja, vec![invalid]).is_err());
    assert_eq!(
        app.store.entity("artifact_shared_session", id)?.unwrap(),
        before
    );
    let jc = join(&app, &a, "shared.tex")?;
    let dc = client(&jc)?;
    let first = insert(&dc, "content", 0, "1");
    let second = insert(&dc, "content", 0, "2");
    assert!(sync(&app, &a, &jc, vec![second.clone()]).is_err());
    sync(&app, &a, &jc, vec![first])?;
    let latest = sync(&app, &a, &jc, vec![second])?;
    assert!(
        latest["values"]["content"]
            .as_str()
            .unwrap()
            .starts_with("21")
    );
    let data = app.data.clone();
    let root = a.root;
    drop(app);
    let cold = Workbench::open(data, root)?;
    let a = Scope::resolve(&cold, "default", "a")?;
    let recovered = sync(&cold, &a, &jc, vec![])?;
    assert_eq!(recovered["values"], latest["values"]);
    let saved = commit(&cold, &a, &jc, &recovered["revision"])?;
    assert_eq!(saved["status"], "committed");
    assert_eq!(saved["artifact"]["content"], recovered["values"]["content"]);
    assert_eq!(
        sha(&std::fs::read(a.root.join("shared.tex"))?),
        saved["artifact"]["version"]
    );
    assert!(sync(&cold, &a, &jc, vec![insert(&dc, "content", 0, "late")]).is_err());
    let next = join(&cold, &a, "shared.tex")?;
    assert_ne!(next["id"], jc["id"]);
    drop(cold);
    drop(temp);
    Ok(())
}
#[test]
fn spreadsheet_cell_multi_values_require_explicit_resolution_and_version_checked_commit()
-> Result<()> {
    let (_temp, app, a, b) = fixture()?;
    std::fs::write(a.root.join("shared.csv"), "name,value\none,2\n")?;
    let ja = join(&app, &a, "shared.csv")?;
    let jb = join(&app, &b, "shared.csv")?;
    let id = ja["id"].as_str().unwrap();
    let initial = ja["cells"]["csv#A2"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v["id"].clone())
        .collect::<Vec<_>>();
    let cell = |name: &str, input: &str, seen: &[Value]| json!({"id":name,"sheet":"csv","address":"A2","input":input,"seen":seen});
    let aop = cell("a-op", "left", &initial);
    let bop = cell("b-op", "right", &initial);
    let push = |scope: &Scope, peer: &Value, op: Value| {
        request(
            &app,
            scope,
            &[id, "sync"],
            json!({"token":peer["token"],"cells":[op]}),
        )
    };
    push(&a, &ja, aop.clone())?;
    let conflict = push(&b, &jb, bop)?;
    assert_eq!(conflict["cells"]["csv#A2"].as_array().unwrap().len(), 2);
    assert!(commit(&app, &a, &ja, &conflict["revision"]).is_err());
    assert_eq!(
        std::fs::read_to_string(a.root.join("shared.csv"))?,
        "name,value\none,2\n"
    );
    let duplicate = push(&a, &ja, aop)?;
    assert_eq!(duplicate["revision"], conflict["revision"]);
    let all = conflict["cells"]["csv#A2"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v["id"].clone())
        .collect::<Vec<_>>();
    let resolved = push(&b, &jb, cell("resolve", "merged", &all))?;
    assert_eq!(resolved["cells"]["csv#A2"].as_array().unwrap().len(), 1);
    assert!(commit(&app, &a, &ja, &conflict["revision"]).is_err());
    let done = commit(&app, &b, &jb, &resolved["revision"])?;
    assert_eq!(done["status"], "committed");
    assert!(std::fs::read_to_string(a.root.join("shared.csv"))?.contains("merged,2"));
    Ok(())
}
#[test]
fn shared_scope_revocation_stale_source_and_cold_commit_never_replay_file_writes() -> Result<()> {
    let (temp, app, a, b) = fixture()?;
    std::fs::write(a.root.join("scope.tex"), "original")?;
    let artifact = artifacts::view(&app, &a, "scope.tex")?;
    assert!(request(&app,&a,&[],json!({"path":"scope.tex","version":artifact["version"],"reviewed":true,"personal_dirty":true})).is_err());
    let ja = join(&app, &a, "scope.tex")?;
    let jb = join(&app, &b, "scope.tex")?;
    let id = ja["id"].as_str().unwrap();
    assert!(request(&app, &b, &[id, "sync"], json!({"token":ja["token"]})).is_err());
    let mut wrong = a.clone();
    wrong.root = temp.path().canonicalize()?;
    assert!(sync(&app, &wrong, &ja, vec![]).is_err());
    let da = client(&ja)?;
    let update = insert(&da, "content", 0, "shared ");
    let snapshot = sync(&app, &a, &ja, vec![update.clone()])?;
    let mut pending = app.store.entity("artifact_shared_session", id)?.unwrap();
    pending["status"] = json!("committing");
    pending["commit"] = json!({"output_sha":"unwritten-output","revision":snapshot["revision"]});
    app.store.put("artifact_shared_session", id, pending)?;
    let unknown = sync(&app, &a, &ja, vec![])?;
    assert_eq!(unknown["status"], "commit_unknown");
    assert_eq!(
        std::fs::read_to_string(a.root.join("scope.tex"))?,
        "original"
    );
    let reconciled = request(
        &app,
        &a,
        &[id, "reconcile"],
        json!({"token":ja["token"],"reviewed":true}),
    )?;
    assert_eq!(reconciled["status"], "open");
    std::fs::write(a.root.join("scope.tex"), "external source")?;
    let stale = sync(&app, &a, &ja, vec![])?;
    assert_eq!(stale["stale"], true);
    assert!(sync(&app, &a, &ja, vec![update]).is_err());
    assert!(commit(&app, &a, &ja, &snapshot["revision"]).is_err());
    assert_eq!(
        std::fs::read_to_string(a.root.join("scope.tex"))?,
        "external source"
    );
    request(&app, &a, &[id, "leave"], json!({"token":ja["token"]}))?;
    assert!(sync(&app, &a, &ja, vec![]).is_err());
    assert!(sync(&app, &b, &jb, vec![]).is_ok());
    let mut project = app.store.entity("project", "default")?.unwrap();
    project["closed"] = json!(true);
    app.store.put("project", "default", project)?;
    assert!(sync(&app, &b, &jb, vec![]).is_err());
    Ok(())
}

fn shared_package(files: &[(&str, &str)]) -> Result<Vec<u8>> {
    let mut z = zip::ZipWriter::new(Cursor::new(Vec::new()));
    z.start_file(
        "[Content_Types].xml",
        zip::write::SimpleFileOptions::default(),
    )?;
    z.write_all(
        b"<Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\"/>",
    )?;
    for (n, s) in files {
        z.start_file(*n, zip::write::SimpleFileOptions::default())?;
        z.write_all(s.as_bytes())?;
    }
    Ok(z.finish()?.into_inner())
}
fn shared_workbook() -> Result<Vec<u8>> {
    shared_package(&[
        (
            "xl/workbook.xml",
            r#"<workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><sheets><sheet name="Data" sheetId="1" r:id="r1"/><sheet name="Summary" sheetId="2" r:id="r2"/></sheets></workbook>"#,
        ),
        (
            "xl/_rels/workbook.xml.rels",
            r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="r1" Target="worksheets/sheet1.xml"/><Relationship Id="r2" Target="worksheets/sheet2.xml"/></Relationships>"#,
        ),
        (
            "xl/worksheets/sheet1.xml",
            r#"<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData><row r="1"><c r="A1" t="inlineStr"><is><t>Month</t></is></c><c r="B1" t="inlineStr"><is><t>Sales</t></is></c></row><row r="2"><c r="A2" t="inlineStr"><is><t>January</t></is></c><c r="B2"><v>12</v></c></row><row r="3"><c r="A3" t="inlineStr"><is><t>February</t></is></c><c r="B3"><v>18</v></c></row></sheetData></worksheet>"#,
        ),
        (
            "xl/worksheets/sheet2.xml",
            r#"<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData><row r="1"><c r="A1"><f>Data!B2</f><v>12</v></c></row></sheetData></worksheet>"#,
        ),
        ("media/keep.bin", "unchanged-resource"),
    ])
}

fn objects_sync(
    app: &Workbench,
    scope: &Scope,
    joined: &Value,
    known: &Value,
    objects: Value,
) -> Result<Value> {
    request(
        app,
        scope,
        &[joined["id"].as_str().unwrap(), "sync"],
        json!({"token":joined["token"],"known_revision":known,"objects":objects}),
    )
}
#[test]
fn native_object_journal_preserves_parallel_branches_merges_and_previews_without_writing()
-> Result<()> {
    let (_temp, app, a, b) = fixture()?;
    let original = shared_workbook()?;
    std::fs::write(a.root.join("shared.xlsx"), &original)?;
    let ja = join(&app, &a, "shared.xlsx")?;
    let jb = join(&app, &b, "shared.xlsx")?;
    let key = "sheet-format:xl/worksheets/sheet1.xml";
    let one = objects_sync(
        &app,
        &a,
        &ja,
        &json!(0),
        json!([{"id":"format-a","seen":[],"operation":{"kind":"format_range","sheet":"xl/worksheets/sheet1.xml","range":"A1:B3","style":{"bold":true}}}]),
    )?;
    let two = objects_sync(
        &app,
        &b,
        &jb,
        &json!(0),
        json!([{"id":"format-b","seen":[],"operation":{"kind":"format_range","sheet":"xl/worksheets/sheet1.xml","range":"A1:B3","style":{"fill":"#DDEEFF"}}}]),
    )?;
    assert_eq!(
        two["objects"]["registers"][key].as_array().unwrap().len(),
        2
    );
    assert!(commit(&app, &a, &ja, &two["revision"]).is_err());
    assert_eq!(std::fs::read(a.root.join("shared.xlsx"))?, original);
    let merged = objects_sync(
        &app,
        &a,
        &ja,
        &two["revision"],
        json!([{"id":"merge-formats","key":key,"seen":two["objects"]["registers"][key],"action":"merge"}]),
    )?;
    let id = ja["id"].as_str().unwrap();
    let preview = request(
        &app,
        &a,
        &[id, "preview"],
        json!({"token":ja["token"],"revision":merged["revision"]}),
    )?;
    assert_eq!(preview["source_written"], false);
    assert_eq!(
        preview["draft_artifact"]["sheets"][0]["cells"][0]["style"]["bold"],
        true
    );
    assert_eq!(
        preview["draft_artifact"]["sheets"][0]["cells"][0]["style"]["fill"],
        "#DDEEFF"
    );
    assert_eq!(std::fs::read(a.root.join("shared.xlsx"))?, original);
    let mut final_state = merged;
    for (scope, peer, name) in [(&a, &ja, "a"), (&b, &jb, "b")] {
        final_state = objects_sync(
            &app,
            scope,
            peer,
            &final_state["revision"],
            json!([{"id":format!("chart-{name}"),"seen":[],"operation":{"kind":"add_chart","sheet":"xl/worksheets/sheet1.xml","range":"A1:B3","title":format!("Parallel {name}"),"chart_type":"bar"}}]),
        )?;
    }
    let state = sync(&app, &a, &ja, vec![])?;
    assert_eq!(state["objects"], final_state["objects"]);
    let done = commit(&app, &a, &ja, &final_state["revision"])?;
    assert_eq!(done["status"], "committed");
    let reopened = artifacts::view(&app, &a, "shared.xlsx")?;
    assert_eq!(reopened["sheets"][0]["charts"].as_array().unwrap().len(), 2);
    assert_eq!(reopened["sheets"][0]["cells"][0]["style"]["bold"], true);
    assert_ne!(one["revision"], done["revision"]);
    Ok(())
}
#[test]
fn destructive_object_changes_require_reinspection_after_new_content_and_invalid_journal_is_atomic()
-> Result<()> {
    let (_temp, app, a, b) = fixture()?;
    let original = shared_workbook()?;
    std::fs::write(a.root.join("shared.xlsx"), &original)?;
    let ja = join(&app, &a, "shared.xlsx")?;
    let jb = join(&app, &b, "shared.xlsx")?;
    let id = ja["id"].as_str().unwrap();
    let deleted = objects_sync(
        &app,
        &a,
        &ja,
        &json!(0),
        json!([{"id":"delete-summary","seen":[],"operation":{"kind":"delete_sheet","sheet":"xl/worksheets/sheet2.xml"}}]),
    )?;
    let updated = request(
        &app,
        &b,
        &[id, "sync"],
        json!({"token":jb["token"],"cells":[{"id":"content-after-delete","sheet":"xl/worksheets/sheet2.xml","address":"A1","input":"99","seen":jb["cells"]["xl/worksheets/sheet2.xml#A1"].as_array().unwrap().iter().map(|v|v["id"].clone()).collect::<Vec<_>>()}]}),
    )?;
    let candidate = updated["objects"]["registers"]["workbook-structure"][0]
        .as_str()
        .unwrap();
    assert_eq!(
        updated["objects"]["candidates"][candidate]["needs_review"],
        true
    );
    assert!(commit(&app, &a, &ja, &updated["revision"]).is_err());
    let before = app.store.entity("artifact_shared_session", id)?.unwrap();
    for bad in [
        json!([{"id":"forged","seen":["other-client:unknown"],"operation":{"kind":"add_sheet","name":"forged"}}]),
        json!([{"id":"unknown","seen":[],"operation":{"kind":"run_script","script":"escape"}}]),
    ] {
        assert!(objects_sync(&app, &b, &jb, &updated["revision"], bad).is_err());
        assert_eq!(
            app.store.entity("artifact_shared_session", id)?.unwrap(),
            before
        )
    }
    let rechecked = objects_sync(
        &app,
        &a,
        &ja,
        &updated["revision"],
        json!([{"id":"rechecked-delete","key":"workbook-structure","seen":updated["objects"]["registers"]["workbook-structure"],"action":"adopt","candidate":candidate}]),
    )?;
    let done = commit(&app, &a, &ja, &rechecked["revision"])?;
    assert_eq!(done["artifact"]["sheets"].as_array().unwrap().len(), 1);
    assert_ne!(deleted["revision"], rechecked["revision"]);
    Ok(())
}

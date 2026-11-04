#![allow(clippy::unwrap_used)]
use anyhow::Result;
use base64::{Engine, engine::general_purpose::STANDARD};
use codex_workbench::{Workbench, artifacts, attachments, workspace::Scope};
use serde_json::{Value, json};
use std::{
    io::{Cursor, Read, Write},
    sync::Arc,
};
fn fixture() -> Result<(tempfile::TempDir, Arc<Workbench>, Scope)> {
    let t = tempfile::tempdir()?;
    let root = t.path().join("root");
    std::fs::create_dir(&root)?;
    let app = Workbench::open(t.path().join("data"), root)?;
    let scope = Scope::resolve(&app, "default", "")?;
    Ok((t, app, scope))
}
fn office(member: &str, xml: &str) -> Result<Vec<u8>> {
    let mut z = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for (name, content) in [
        (
            "[Content_Types].xml",
            "<Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\"/>",
        ),
        (member, xml),
        ("media/resource.bin", "unchanged resource"),
    ] {
        z.start_file(name, zip::write::SimpleFileOptions::default())?;
        z.write_all(content.as_bytes())?;
    }
    Ok(z.finish()?.into_inner())
}
fn read_member(data: &[u8], name: &str) -> Result<Vec<u8>> {
    let mut zip = zip::ZipArchive::new(Cursor::new(data))?;
    let mut b = Vec::new();
    zip.by_name(name)?.read_to_end(&mut b)?;
    Ok(b)
}
fn pdf() -> Vec<u8> {
    let stream = "BT /F1 12 Tf 72 720 Td (Hello PDF fixture) Tj ET";
    let objects=["<< /Type /Catalog /Pages 2 0 R >>".into(),"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".into(),"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /Font << /F1 4 0 R >> >> /Contents 5 0 R >>".into(),"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".into(),format!("<< /Length {} >>\nstream\n{stream}\nendstream",stream.len())];
    let mut s = String::from("%PDF-1.4\n");
    let mut offsets = Vec::new();
    for (n, obj) in objects.iter().enumerate() {
        offsets.push(s.len());
        s.push_str(&format!("{} 0 obj\n{obj}\nendobj\n", n + 1));
    }
    let xref = s.len();
    s.push_str("xref\n0 6\n0000000000 65535 f \n");
    for offset in offsets {
        s.push_str(&format!("{offset:010} 00000 n \n"));
    }
    s.push_str(&format!(
        "trailer\n<< /Size 6 /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n"
    ));
    s.into_bytes()
}
#[test]
fn csv_pdf_and_notebook_are_typed_without_evaluating_content() -> Result<()> {
    let csv = artifacts::parse("表.csv", b"a,b\r\n\"x,y\",\"line1\nline2\"\r\n")?;
    assert_eq!(csv["rows"][1][0], "x,y");
    assert_eq!(csv["rows"][1][1], "line1\nline2");
    assert!(artifacts::parse("bad.csv", b"\"unclosed").is_err());
    let pdf = artifacts::parse("sample.pdf", &pdf())?;
    assert_eq!(pdf["kind"], "pdf");
    assert_eq!(pdf["editable"], false);
    assert!(
        pdf["parts"][0]["text"]
            .as_str()
            .unwrap()
            .contains("Hello PDF fixture")
    );
    assert!(artifacts::parse("bad.pdf", b"%PDF-1.4 invalid").is_err());
    let notebook = json!({"nbformat":4,"cells":[{"cell_type":"code","source":["print('do not execute')"],"outputs":[{"data":{"text/html":"<script>bad()</script>"}}],"execution_count":3}]});
    let view = artifacts::parse("a.ipynb", &serde_json::to_vec(&notebook)?)?;
    assert_eq!(view["parts"][0]["text"], "print('do not execute')");
    assert!(view.get("outputs").is_none());
    Ok(())
}
#[test]
fn office_edits_preserve_other_package_members_and_reject_stale_versions() -> Result<()> {
    let (_t, app, scope) = fixture()?;
    let xml = "<w:document xmlns:w=\"urn:w\"><w:p><w:r><w:t>原文 &amp; text</w:t></w:r></w:p></w:document>";
    let data = office("word/document.xml", xml)?;
    std::fs::write(scope.root.join("a.docx"), &data)?;
    let before = artifacts::view(&app, &scope, "a.docx")?;
    assert_eq!(before["parts"][0]["text"], "原文 & text");
    let change = json!({"root":scope.root,"path":"a.docx","version":before["version"],"parts":[{"id":"word/document.xml#0","text":"修改 <文字> & more"}]});
    let after = artifacts::save(&app, &scope, &change)?;
    assert_eq!(after["parts"][0]["text"], "修改 <文字> & more");
    assert_eq!(
        read_member(
            &std::fs::read(scope.root.join("a.docx"))?,
            "media/resource.bin"
        )?,
        b"unchanged resource"
    );
    assert!(artifacts::save(&app, &scope, &change).is_err());
    let exported = artifacts::export(
        &app,
        &scope,
        &json!({"root":scope.root,"path":"a.docx","version":after["version"],"target":"a.md"}),
    )?;
    assert_eq!(exported["path"], "a.md");
    assert!(std::fs::read_to_string(scope.root.join("a.md"))?.contains("修改 <文字>"));
    assert!(
        artifacts::export(
            &app,
            &scope,
            &json!({"root":scope.root,"path":"a.docx","version":after["version"],"target":"a.md"})
        )
        .is_err()
    );
    Ok(())
}
#[test]
fn spreadsheet_edits_preserve_formulas_in_other_cells_and_notebook_edits_clear_outputs()
-> Result<()> {
    let (_t, app, scope) = fixture()?;
    let xml = "<worksheet><sheetData><row r=\"1\"><c r=\"A1\" t=\"inlineStr\" s=\"2\"><is><t>Hello &amp; world</t></is></c><c r=\"B1\"><f>1+2</f><v>3</v></c></row></sheetData></worksheet>";
    std::fs::write(
        scope.root.join("a.xlsx"),
        office("xl/worksheets/sheet1.xml", xml)?,
    )?;
    let before = artifacts::view(&app, &scope, "a.xlsx")?;
    assert_eq!(before["parts"][0]["text"], "Hello & world");
    let after = artifacts::save(
        &app,
        &scope,
        &json!({"root":scope.root,"path":"a.xlsx","version":before["version"],"parts":[{"id":"xl/worksheets/sheet1.xml#A1","text":"new 中文"}]}),
    )?;
    assert_eq!(after["parts"][0]["text"], "new 中文");
    let saved = String::from_utf8(read_member(
        &std::fs::read(scope.root.join("a.xlsx"))?,
        "xl/worksheets/sheet1.xml",
    )?)?;
    assert!(saved.contains("<f>1+2</f>"));
    assert!(saved.contains("s=\"2\""));
    let notebook = json!({"nbformat":4,"metadata":{"custom":1},"cells":[{"cell_type":"code","source":["1"],"outputs":[{"text":"old"}],"execution_count":3}]});
    std::fs::write(scope.root.join("n.ipynb"), serde_json::to_vec(&notebook)?)?;
    let before = artifacts::view(&app, &scope, "n.ipynb")?;
    artifacts::save(
        &app,
        &scope,
        &json!({"root":scope.root,"path":"n.ipynb","version":before["version"],"parts":[{"id":"cell:0","text":"2"}]}),
    )?;
    let n: Value = serde_json::from_slice(&std::fs::read(scope.root.join("n.ipynb"))?)?;
    assert_eq!(n["metadata"]["custom"], 1);
    assert_eq!(n["cells"][0]["outputs"], json!([]));
    assert!(n["cells"][0]["execution_count"].is_null());
    Ok(())
}
#[tokio::test]
async fn document_attachments_and_verified_selections_are_immutable_and_scoped() -> Result<()> {
    let (_t, app, scope) = fixture()?;
    let result = attachments::create(
        &app,
        &scope,
        &json!({"files":[{"name":"sample.pdf","data":STANDARD.encode(pdf())}]}),
    )
    .await?;
    let id = result["attachments"][0]["id"].as_str().unwrap();
    let preview = attachments::preview(&app, &scope, id)?;
    assert_eq!(preview["attachment"]["kind"], "document");
    assert_eq!(preview["artifact"]["kind"], "pdf");
    std::fs::write(scope.root.join("code.txt"), "first\n选中这一行\nlast\n")?;
    let version = codex_workbench::types::sha(&std::fs::read(scope.root.join("code.txt"))?);
    let selection = attachments::selection(
        &app,
        &scope,
        &json!({"path":"code.txt","version":version,"start_line":2,"end_line":2}),
    )
    .await?;
    let selected = selection["attachments"][0]["id"].as_str().unwrap();
    std::fs::write(scope.root.join("code.txt"), "later")?;
    assert_eq!(
        attachments::preview(&app, &scope, selected)?["content"],
        "选中这一行\n"
    );
    assert_eq!(selection["attachments"][0]["source"]["start_line"], 2);
    assert!(
        attachments::selection(
            &app,
            &scope,
            &json!({"path":"code.txt","version":version,"start_line":1,"end_line":1})
        )
        .await
        .is_err()
    );
    let other = Scope {
        project: "other".into(),
        ..scope.clone()
    };
    assert!(attachments::preview(&app, &other, id).is_err());
    Ok(())
}
#[tokio::test]
async fn cleanup_preserves_claimed_draft_and_queued_evidence_and_requires_confirmation()
-> Result<()> {
    let (_t, app, scope) = fixture()?;
    let mut ids = Vec::new();
    for n in 0..4 {
        let uploaded = attachments::create(
            &app,
            &scope,
            &json!({"files":[{"name":format!("{n}.txt"),"data":STANDARD.encode("old")}]}),
        )
        .await?;
        let mut item = uploaded["attachments"][0].clone();
        item["created_at"] = json!("2020-01-01T00:00:00Z");
        let id = item["id"].as_str().unwrap().to_owned();
        app.store.put("attachment", &id, item)?;
        ids.push(id);
    }
    app.store
        .put("attachment_claim", &ids[0], json!({"thread_id":"old"}))?;
    app.store.put(
        "draft",
        "draft",
        json!({"data":{"attachments":[{"id":ids[1]}]}}),
    )?;
    app.store.put(
        "user_input",
        "input",
        json!({"attachments":[{"id":ids[2]}]}),
    )?;
    let preview = attachments::cleanup(&app, &scope, &json!({"root":scope.root}))?;
    assert_eq!(preview["candidates"], json!([ids[3]]));
    assert!(app.store.entity("attachment", &ids[3])?.is_some());
    attachments::cleanup(&app, &scope, &json!({"root":scope.root,"confirm":true}))?;
    assert!(app.store.entity("attachment", &ids[3])?.is_none());
    for id in &ids[..3] {
        assert!(app.store.entity("attachment", id)?.is_some());
    }
    Ok(())
}
#[test]
fn protected_paths_links_dtd_and_running_models_are_rejected() -> Result<()> {
    let (_t, app, scope) = fixture()?;
    for path in ["../outside.pdf", ".env", "auth.json"] {
        assert!(artifacts::view(&app, &scope, path).is_err());
    }
    let dtd = "<!DOCTYPE doc [<!ENTITY x SYSTEM 'file:///private'>]><w:document><w:t>&x;</w:t></w:document>";
    assert!(artifacts::parse("a.docx", &office("word/document.xml", dtd)?).is_err());
    std::fs::write(scope.root.join("a.csv"), "a,b\n1,2")?;
    let before = artifacts::view(&app, &scope, "a.csv")?;
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(scope.root.join("a.csv"), scope.root.join("link.csv"))?;
        let link = artifacts::view(&app, &scope, "link.csv")?;
        assert!(artifacts::save(&app,&scope,&json!({"root":scope.root,"path":"link.csv","version":link["version"],"content":"c,d"})).is_err());
    }
    let request: codex_workbench::types::RunRequest = serde_json::from_value(
        json!({"prompt":"busy","thread_id":"busy","workspace_id":"default"}),
    )?;
    app.store.create_run(&request, None)?;
    assert!(
        artifacts::save(
            &app,
            &scope,
            &json!({"root":scope.root,"path":"a.csv","version":before["version"],"content":"c,d"})
        )
        .is_err()
    );
    assert_eq!(
        std::fs::read_to_string(scope.root.join("a.csv"))?,
        "a,b\n1,2"
    );
    Ok(())
}

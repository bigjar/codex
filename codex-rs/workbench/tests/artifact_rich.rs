#![allow(clippy::unwrap_used)]
use anyhow::Result;
use codex_workbench::{Workbench, artifacts, workspace::Scope};
use serde_json::{Value, json};
use std::io::{Cursor, Read, Write};
fn package(files: &[(&str, &str)]) -> Result<Vec<u8>> {
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    zip.start_file(
        "[Content_Types].xml",
        zip::write::SimpleFileOptions::default(),
    )?;
    zip.write_all(
        b"<Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\"/>",
    )?;
    for (name, content) in files {
        zip.start_file(*name, zip::write::SimpleFileOptions::default())?;
        zip.write_all(content.as_bytes())?;
    }
    Ok(zip.finish()?.into_inner())
}
fn member(bytes: &[u8], name: &str) -> Result<String> {
    let mut zip = zip::ZipArchive::new(Cursor::new(bytes))?;
    let mut text = String::new();
    zip.by_name(name)?.read_to_string(&mut text)?;
    Ok(text)
}
fn cell<'a>(view: &'a Value, sheet: usize, address: &str) -> &'a Value {
    view["sheets"][sheet]["cells"]
        .as_array()
        .unwrap()
        .iter()
        .find(|cell| cell["address"] == address)
        .unwrap()
}
#[test]
fn native_spreadsheet_formulas_cross_sheets_new_cells_errors_and_preserving_save() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let root = temp.path().join("root");
    std::fs::create_dir(&root)?;
    let app = Workbench::open(temp.path().join("data"), root)?;
    let scope = Scope::resolve(&app, "default", "")?;
    let bytes = package(&[
        (
            "xl/workbook.xml",
            r#"<workbook xmlns:r="urn:r"><sheets><sheet name="Data" r:id="r1"/><sheet name="Summary" r:id="r2"/></sheets></workbook>"#,
        ),
        (
            "xl/_rels/workbook.xml.rels",
            r#"<Relationships><Relationship Id="r1" Target="worksheets/sheet1.xml"/><Relationship Id="r2" Target="worksheets/sheet2.xml"/></Relationships>"#,
        ),
        (
            "xl/worksheets/sheet1.xml",
            r#"<worksheet><sheetData><row r="1"><c r="A1" s="5"><v>2</v></c><c r="B1"><f>SUM(A1:A2)</f><v>99</v></c></row><row r="2"><c r="A2"><v>3</v></c><c r="B2"><f>B1*2</f><v>99</v></c></row></sheetData></worksheet>"#,
        ),
        (
            "xl/worksheets/sheet2.xml",
            r#"<worksheet><sheetData><row r="1"><c r="A1"><f>Data!B1+5</f><v>99</v></c><c r="B1"><f>B1</f><v>0</v></c><c r="C1"><f>WEBSERVICE("https://must-not-fetch.invalid")</f><v>0</v></c></row></sheetData></worksheet>"#,
        ),
        ("media/keep.bin", "opaque retained"),
    ])?;
    std::fs::write(scope.root.join("book.xlsx"), &bytes)?;
    let before = artifacts::view(&app, &scope, "book.xlsx")?;
    assert_eq!(cell(&before, 0, "B1")["value"], 5.0);
    assert_eq!(cell(&before, 1, "A1")["value"], 10.0);
    assert!(!cell(&before, 1, "B1")["error"].is_null());
    assert!(
        cell(&before, 1, "C1")["error"]
            .as_str()
            .unwrap()
            .contains("WEBSERVICE")
    );
    let mut parts = before["parts"].as_array().unwrap().clone();
    parts
        .iter_mut()
        .find(|part| part["id"] == "xl/worksheets/sheet1.xml#A1")
        .unwrap()["text"] = json!("7");
    parts.push(json!({"id":"xl/worksheets/sheet1.xml#C3","text":"=SUM(A1:A2)"}));
    let body =
        json!({"path":"book.xlsx","root":scope.root,"version":before["version"],"parts":parts});
    let draft = artifacts::calculate(&app, &scope, &body)?;
    assert_eq!(draft["version"], before["version"]);
    assert_eq!(std::fs::read(scope.root.join("book.xlsx"))?, bytes);
    assert_eq!(cell(&draft, 0, "C3")["value"], 10.0);
    assert_eq!(cell(&draft, 1, "A1")["value"], 15.0);
    let after = artifacts::save(&app, &scope, &body)?;
    assert_eq!(cell(&after, 0, "B2")["value"], 20.0);
    let saved = std::fs::read(scope.root.join("book.xlsx"))?;
    let sheet = member(&saved, "xl/worksheets/sheet1.xml")?;
    assert!(sheet.contains("s=\"5\""));
    assert!(sheet.contains("<f>SUM(A1:A2)</f>"));
    assert!(sheet.contains("r=\"C3\""));
    assert_eq!(member(&saved, "media/keep.bin")?, "opaque retained");
    assert!(artifacts::save(&app, &scope, &body).is_err());
    let csv = artifacts::parse("values.csv", b"2,=A1*3\n3,=SUM(A1:A2)\n")?;
    assert_eq!(cell(&csv, 0, "B1")["value"], 6.0);
    assert_eq!(cell(&csv, 0, "B2")["value"], 5.0);
    let bounded = artifacts::parse("bounded.csv", b"=SUM(A1:A1048576),=SEQUENCE(1000000)\n")?;
    assert!(!cell(&bounded, 0, "A1")["error"].is_null());
    assert!(!cell(&bounded, 0, "B1")["error"].is_null());
    Ok(())
}
#[test]
fn word_and_slides_render_structure_and_save_real_run_styles_without_losing_resources() -> Result<()>
{
    let temp = tempfile::tempdir()?;
    let root = temp.path().join("root");
    std::fs::create_dir(&root)?;
    let app = Workbench::open(temp.path().join("data"), root)?;
    let scope = Scope::resolve(&app, "default", "")?;
    for (ext, files) in [
        (
            "docx",
            vec![
                (
                    "word/document.xml",
                    r#"<w:document xmlns:w="urn:w"><w:body><w:p><w:pPr><w:pStyle w:val="Title"/></w:pPr><w:r><w:t>Styled heading</w:t></w:r></w:p><w:tbl><w:tr><w:tc><w:p><w:r><w:t>Table cell</w:t></w:r></w:p></w:tc></w:tr></w:tbl></w:body></w:document>"#,
                ),
                (
                    "word/styles.xml",
                    r#"<w:styles xmlns:w="urn:w"><w:style w:styleId="Title"><w:rPr><w:b/><w:sz w:val="48"/></w:rPr></w:style></w:styles>"#,
                ),
            ],
        ),
        (
            "pptx",
            vec![(
                "ppt/slides/slide1.xml",
                r#"<p:sld xmlns:p="urn:p" xmlns:a="urn:a"><p:cSld><p:spTree><p:sp><p:spPr><a:xfrm><a:off x="95250" y="190500"/><a:ext cx="3810000" cy="1905000"/></a:xfrm></p:spPr><p:txBody><a:p><a:r><a:rPr b="1" sz="2400"/><a:t>Slide text</a:t></a:r></a:p></p:txBody></p:sp></p:spTree></p:cSld></p:sld>"#,
            )],
        ),
    ] {
        let mut members = files.clone();
        members.push(("media/keep.bin", "unchanged"));
        let bytes = package(&members)?;
        let path = format!("a.{ext}");
        std::fs::write(scope.root.join(&path), bytes)?;
        let before = artifacts::view(&app, &scope, &path)?;
        assert!(
            before["structure"]["sections"][0]["blocks"][0]["paragraphs"][0]["runs"][0]["style"]["bold"]
                == true
        );
        if ext == "docx" {
            assert_eq!(
                before["structure"]["sections"][0]["blocks"][1]["kind"],
                "table"
            );
        } else {
            assert_eq!(
                before["structure"]["sections"][0]["blocks"][0]["bbox"]["x"],
                10.0
            );
        }
        let changed = artifacts::save(
            &app,
            &scope,
            &json!({"path":path,"root":scope.root,"version":before["version"],"parts":before["parts"],"style_edits":[{"id":before["parts"][0]["id"],"style":{"bold":false,"italic":true,"underline":true,"font_size":18,"color":"#336699","align":"center"}}]}),
        )?;
        let style =
            &changed["structure"]["sections"][0]["blocks"][0]["paragraphs"][0]["runs"][0]["style"];
        assert_eq!(style["bold"], false);
        assert_eq!(style["italic"], true);
        assert_eq!(style["font_size"], 18.0);
        assert_eq!(style["color"], "#336699");
        assert_eq!(style["align"], "center");
        assert_eq!(
            member(&std::fs::read(scope.root.join(path))?, "media/keep.bin")?,
            "unchanged"
        );
    }
    Ok(())
}

#[test]
fn local_versions_restore_share_project_scope_and_never_overwrite_stale_sources() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let root = temp.path().join("root");
    std::fs::create_dir(&root)?;
    let app = Workbench::open(temp.path().join("data"), root)?;
    for id in ["chat-a", "chat-b"] {
        app.store
            .put("thread", id, json!({"id":id,"workspace_id":"default"}))?;
    }
    let a = Scope::resolve(&app, "default", "chat-a")?;
    let b = Scope::resolve(&app, "default", "chat-b")?;
    std::fs::write(a.root.join("same.csv"), "old,1\n")?;
    let before = artifacts::view(&app, &a, "same.csv")?;
    let after = artifacts::save(
        &app,
        &a,
        &json!({"root":a.root,"path":"same.csv","version":before["version"],"content":"new,2\n"}),
    )?;
    let history = artifacts::revisions::handle(&app, &b, "GET", &[], &json!({"path":"same.csv"}))?;
    assert_eq!(history["revisions"].as_array().unwrap().len(), 2);
    let old = history["revisions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|record| record["version"] == before["version"])
        .unwrap();
    assert_eq!(old["actor_thread"], "chat-a");
    let id = old["id"].as_str().unwrap();
    let frozen = artifacts::revisions::handle(&app, &b, "GET", &[id], &json!({"path":"same.csv"}))?;
    assert_eq!(frozen["content"], "old,1\n");
    std::fs::write(a.root.join("same.csv"), "external,3\n")?;
    let body = json!({"root":b.root,"path":"same.csv","version":after["version"],"reviewed":true});
    assert!(artifacts::revisions::handle(&app, &b, "POST", &[id, "restore"], &body).is_err());
    assert_eq!(
        std::fs::read_to_string(a.root.join("same.csv"))?,
        "external,3\n"
    );
    let current = artifacts::view(&app, &b, "same.csv")?;
    let restored = artifacts::revisions::handle(
        &app,
        &b,
        "POST",
        &[id, "restore"],
        &json!({"root":b.root,"path":"same.csv","version":current["version"],"reviewed":true}),
    )?;
    assert_eq!(restored["version"], before["version"]);
    assert_eq!(std::fs::read_to_string(a.root.join("same.csv"))?, "old,1\n");
    std::fs::write(a.root.join("other.csv"), "other\n")?;
    assert!(
        artifacts::revisions::handle(&app, &b, "GET", &[id], &json!({"path":"other.csv"})).is_err()
    );
    let mut other = b.clone();
    other.root = temp.path().canonicalize()?;
    assert!(
        artifacts::revisions::handle(&app, &other, "GET", &[id], &json!({"path":"same.csv"}))
            .is_err()
    );
    std::fs::write(app.data.join("artifact-revisions").join(id), "tampered")?;
    assert!(
        artifacts::revisions::handle(&app, &b, "GET", &[id], &json!({"path":"same.csv"})).is_err()
    );
    Ok(())
}

#![allow(clippy::unwrap_used)]
use anyhow::Result;
use base64::{Engine, engine::general_purpose::STANDARD};
use codex_workbench::{Workbench, artifacts, workspace::Scope};
use serde_json::{Value, json};
use std::io::{Cursor, Read, Write};
fn package(files: &[(&str, &str)]) -> Result<Vec<u8>> {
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
fn read(bytes: &[u8], name: &str) -> Result<String> {
    let mut z = zip::ZipArchive::new(Cursor::new(bytes))?;
    let mut s = String::new();
    z.by_name(name)?.read_to_string(&mut s)?;
    Ok(s)
}
fn operation(app: &Workbench, scope: &Scope, path: &str, ops: Value) -> Result<Value> {
    let before = artifacts::view(app, scope, path)?;
    artifacts::save(
        app,
        scope,
        &json!({"root":scope.root,"path":path,"version":before["version"],"parts":[],"operations":ops}),
    )
}
fn workbook() -> Result<Vec<u8>> {
    package(&[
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
#[test]
fn workbook_native_charts_structure_formats_references_and_atomic_failure() -> Result<()> {
    let t = tempfile::tempdir()?;
    let root = t.path().join("root");
    std::fs::create_dir(&root)?;
    let app = Workbench::open(t.path().join("data"), root)?;
    let scope = Scope::resolve(&app, "default", "")?;
    let path = "report.xlsx";
    std::fs::write(scope.root.join(path), workbook()?)?;
    let after = operation(
        &app,
        &scope,
        path,
        json!([{"kind":"add_chart","sheet":"xl/worksheets/sheet1.xml","range":"A1:B3","title":"Revenue","chart_type":"bar"}]),
    )?;
    assert_eq!(
        after["sheets"][0]["charts"][0]["series"][0]["values"],
        json!(["12", "18"])
    );
    let bytes = std::fs::read(scope.root.join(path))?;
    assert!(read(&bytes, "xl/charts/chart1.xml")?.contains("<c:barChart>"));
    let drawing_rels = read(&bytes, "xl/worksheets/_rels/sheet1.xml.rels")?;
    assert!(drawing_rels.contains("/drawing"));
    assert!(
        drawing_rels
            .contains("xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\""),
        "drawing relationship must retain the package namespace for real Office consumers"
    );
    assert_eq!(read(&bytes, "media/keep.bin")?, "unchanged-resource");
    operation(
        &app,
        &scope,
        path,
        json!([{"kind":"rename_sheet","sheet":"xl/worksheets/sheet1.xml","name":"销售 数据"},{"kind":"add_sheet","name":"New"},{"kind":"format_range","sheet":"xl/worksheets/sheet1.xml","range":"A1:B3","style":{"bold":true,"font_family":"Arial","font_size":18,"color":"#112233","fill":"#DDEEFF","align":"center"}}]),
    )?;
    let before = artifacts::view(&app, &scope, path)?;
    assert_eq!(before["sheets"][0]["name"], "销售 数据");
    assert_eq!(before["sheets"][0]["cells"][0]["style"]["bold"], true);
    assert_eq!(before["sheets"][0]["cells"][0]["style"]["fill"], "#DDEEFF");
    let bytes = std::fs::read(scope.root.join(path))?;
    assert_eq!(before["sheets"][1]["cells"][0]["input"], "='销售 数据'!B2");
    assert!(read(&bytes, "xl/worksheets/sheet2.xml")?.contains("销售 数据"));
    assert!(
        before["sheets"][0]["charts"][0]["formulas"]
            .as_array()
            .unwrap()
            .iter()
            .all(|v| v.as_str().is_some_and(|f| f.starts_with("'销售 数据'!")))
    );
    let after = artifacts::save(
        &app,
        &scope,
        &json!({"path":path,"root":scope.root,"version":before["version"],"parts":[{"id":"xl/worksheets/sheet1.xml#B2","text":"=40+59"},{"id":"xl/worksheets/sheet1.xml#A2","text":"Updated category"},{"id":"xl/worksheets/sheet1.xml#B1","text":"Updated Sales"}]}),
    )?;
    assert_eq!(
        after["sheets"][0]["charts"][0]["series"][0]["values"][0],
        "99"
    );
    assert_eq!(
        after["sheets"][0]["charts"][0]["series"][0]["labels"][0],
        "Updated category"
    );
    assert_eq!(
        after["sheets"][0]["charts"][0]["series"][0]["name"],
        "Updated Sales"
    );
    let after = operation(
        &app,
        &scope,
        path,
        json!([{"kind":"format_range","sheet":"xl/worksheets/sheet1.xml","range":"A1:B3","style":{"italic":true}}]),
    )?;
    assert_eq!(
        after["sheets"][0]["charts"][0]["series"][0]["values"][0],
        "99"
    );
    let cache = read(
        &std::fs::read(scope.root.join(path))?,
        "xl/charts/chart1.xml",
    )?;
    assert!(cache.contains("<c:v>99</c:v>"));
    assert!(cache.contains("<c:v>Updated category</c:v>"));
    assert!(cache.contains("<c:v>Updated Sales</c:v>"));
    let before = std::fs::read(scope.root.join(path))?;
    assert!(operation(&app,&scope,path,json!([{"kind":"add_sheet","name":"DoNotCommit"},{"kind":"rename_sheet","sheet":"xl/worksheets/sheet99.xml","name":"Bad"}])).is_err());
    assert_eq!(std::fs::read(scope.root.join(path))?, before);
    let after = operation(
        &app,
        &scope,
        path,
        json!([{"kind":"delete_chart","sheet":"xl/worksheets/sheet1.xml","chart":"xl/charts/chart1.xml"},{"kind":"delete_sheet","sheet":"xl/worksheets/sheet1.xml"}]),
    )?;
    assert_eq!(after["sheets"].as_array().unwrap().len(), 2);
    assert!(
        after["sheets"][0]["cells"][0]["input"]
            .as_str()
            .unwrap()
            .contains("#REF!")
    );
    Ok(())
}
fn ppt() -> Result<Vec<u8>> {
    package(&[
        (
            "ppt/presentation.xml",
            r#"<p:presentation xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><p:sldIdLst><p:sldId id="256" r:id="r1"/></p:sldIdLst><p:sldSz cx="9144000" cy="5143500"/></p:presentation>"#,
        ),
        (
            "ppt/_rels/presentation.xml.rels",
            r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="r1" Target="slides/slide1.xml"/></Relationships>"#,
        ),
        (
            "ppt/slides/slide1.xml",
            concat!(
                "\u{feff}",
                r#"<p:sld xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><p:cSld><p:spTree><p:nvGrpSpPr><p:cNvPr id="1" name=""/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr/><p:sp><p:nvSpPr><p:cNvPr id="2" name="Text"/><p:cNvSpPr/><p:nvPr/></p:nvSpPr><p:spPr/><p:txBody><a:bodyPr/><a:lstStyle/><a:p><a:r><a:t>Original</a:t></a:r></a:p></p:txBody></p:sp></p:spTree></p:cSld></p:sld>"#
            ),
        ),
        ("media/keep.bin", "keep"),
    ])
}
#[test]
fn presentation_native_objects_order_templates_notes_and_word_rich_objects() -> Result<()> {
    let t = tempfile::tempdir()?;
    let root = t.path().join("root");
    std::fs::create_dir(&root)?;
    let app = Workbench::open(t.path().join("data"), root)?;
    let scope = Scope::resolve(&app, "default", "")?;
    std::fs::write(scope.root.join("deck.pptx"), ppt()?)?;
    let after = operation(
        &app,
        &scope,
        "deck.pptx",
        json!([{"kind":"add_slide","template":"two-column","title":"New slide"},{"kind":"move_slide","slide":"ppt/slides/slide2.xml","index":0}]),
    )?;
    assert_eq!(
        after["structure"]["sections"][0]["id"],
        "ppt/slides/slide2.xml"
    );
    assert_eq!(
        after["structure"]["sections"][0]["blocks"]
            .as_array()
            .unwrap()
            .len(),
        3
    );
    let mut image = Cursor::new(Vec::new());
    image::DynamicImage::new_rgb8(2, 2).write_to(&mut image, image::ImageFormat::Png)?;
    let encoded = STANDARD.encode(image.into_inner());
    let chart = json!({"kind":"insert_chart","slide":"ppt/slides/slide2.xml","chart_type":"line","title":"Local chart","labels":["A","B"],"series":[{"name":"Sales","values":[10,15]}],"bbox":{"x":100,"y":200,"width":400,"height":200}});
    let after = operation(
        &app,
        &scope,
        "deck.pptx",
        json!([{"kind":"set_object_frame","slide":"ppt/slides/slide2.xml","object_id":"2","bbox":{"x":12,"y":34,"width":500,"height":60}},{"kind":"set_speaker_notes","slide":"ppt/slides/slide2.xml","text":"Presenter notes\nSecond line"},{"kind":"insert_image","slide":"ppt/slides/slide2.xml","data":encoded,"name":"local.png"},chart]),
    )?;
    assert_eq!(
        after["structure"]["sections"][0]["blocks"][0]["bbox"]["x"],
        12.0
    );
    assert_eq!(
        after["structure"]["sections"][0]["speaker_notes"],
        "Presenter notes\nSecond line"
    );
    let blocks = after["structure"]["sections"][0]["blocks"]
        .as_array()
        .unwrap();
    assert!(blocks.iter().any(|b| b["kind"] == "image"));
    assert!(
        blocks
            .iter()
            .any(|b| b["kind"] == "chart"
                && b["chart"]["series"][0]["values"] == json!(["10", "15"]))
    );
    assert_eq!(
        read(
            &std::fs::read(scope.root.join("deck.pptx"))?,
            "media/keep.bin"
        )?,
        "keep"
    );
    let after = operation(
        &app,
        &scope,
        "deck.pptx",
        json!([{"kind":"delete_slide","slide":"ppt/slides/slide1.xml"}]),
    )?;
    assert_eq!(after["structure"]["sections"].as_array().unwrap().len(), 1);
    assert!(
        operation(
            &app,
            &scope,
            "deck.pptx",
            json!([{"kind":"delete_slide","slide":"ppt/slides/slide2.xml"}])
        )
        .is_err()
    );
    let imported = operation(
        &app,
        &scope,
        "deck.pptx",
        json!([{"kind":"import_slides","data":STANDARD.encode(ppt()?)}]),
    )?;
    assert_eq!(
        imported["structure"]["sections"].as_array().unwrap().len(),
        2
    );
    assert!(
        imported["parts"]
            .as_array()
            .unwrap()
            .iter()
            .any(|p| p["text"] == "Original")
    );
    std::fs::write(
        scope.root.join("report.docx"),
        package(&[(
            "word/document.xml",
            r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:p><w:r><w:t>Original</w:t></w:r></w:p><w:sectPr/></w:body></w:document>"#,
        )])?,
    )?;
    let before = artifacts::view(&app, &scope, "report.docx")?;
    let after = artifacts::save(
        &app,
        &scope,
        &json!({"path":"report.docx","root":scope.root,"version":before["version"],"parts":[],"style_edits":[{"id":"word/document.xml#0","style":{"font_family":"Arial"}}],"operations":[{"kind":"add_paragraph","text":"Added paragraph"},{"kind":"insert_image","data":encoded,"name":"local.png"},{"kind":"insert_chart","chart_type":"pie","labels":["A","B"],"series":[{"name":"Mix","values":[3,7]}]}]}),
    )?;
    assert!(
        after["parts"]
            .as_array()
            .unwrap()
            .iter()
            .any(|p| p["text"] == "Added paragraph")
    );
    let blocks = after["structure"]["sections"][0]["blocks"]
        .as_array()
        .unwrap();
    assert!(blocks.iter().any(|b| b["kind"] == "image"));
    assert!(blocks.iter().any(|b| b["kind"] == "chart"));
    assert!(
        read(
            &std::fs::read(scope.root.join("report.docx"))?,
            "word/document.xml"
        )?
        .contains("w:ascii=\"Arial\"")
    );
    Ok(())
}
#[test]
fn notebook_saved_outputs_and_version_bound_isolated_html() -> Result<()> {
    let t = tempfile::tempdir()?;
    let root = t.path().join("root");
    std::fs::create_dir(&root)?;
    let app = Workbench::open(t.path().join("data"), root)?;
    let scope = Scope::resolve(&app, "default", "")?;
    let source = json!({"nbformat":4,"cells":[{"cell_type":"code","source":["print('saved')"],"execution_count":7,"outputs":[{"output_type":"display_data","data":{"text/html":["<button onclick=\"this.textContent='changed'\">Local</button>"],"text/plain":["Local"]}},{"output_type":"error","ename":"ValueError","evalue":"saved error","traceback":["Trace line"]}]}]});
    std::fs::write(scope.root.join("saved.ipynb"), serde_json::to_vec(&source)?)?;
    let view = artifacts::view(&app, &scope, "saved.ipynb")?;
    assert_eq!(view["cells"][0]["execution_count"], 7);
    assert_eq!(
        view["cells"][0]["outputs"][0]["representations"][0]["mime"],
        "text/html"
    );
    assert!(
        view["cells"][0]["outputs"][1]["representations"][0]["text"]
            .as_str()
            .unwrap()
            .contains("ValueError")
    );
    let (html, csp) = artifacts::html_preview(
        &app,
        &scope,
        &json!({"path":"saved.ipynb","version":view["version"],"cell":"0","output":"0"}),
    )?;
    assert!(html.contains("onclick"));
    assert!(csp.contains("connect-src 'none'"));
    assert!(csp.contains("sandbox allow-scripts"));
    assert!(
        artifacts::html_preview(
            &app,
            &scope,
            &json!({"path":"saved.ipynb","version":"stale","cell":"0","output":"0"})
        )
        .is_err()
    );
    let after = artifacts::save(
        &app,
        &scope,
        &json!({"root":scope.root,"path":"saved.ipynb","version":view["version"],"parts":[{"id":"cell:0","text":"print('new')"}]}),
    )?;
    assert!(after["cells"][0]["outputs"].as_array().unwrap().is_empty());
    assert!(after["cells"][0]["execution_count"].is_null());
    std::fs::write(
        scope.root.join("local.html"),
        "<h1>Saved HTML</h1><script>window.localOnly=1</script>",
    )?;
    let view = artifacts::view(&app, &scope, "local.html")?;
    assert_eq!(view["kind"], "html");
    let (html, _) = artifacts::html_preview(
        &app,
        &scope,
        &json!({"path":"local.html","version":view["version"]}),
    )?;
    assert!(html.contains("localOnly"));
    assert!(
        artifacts::html_preview(
            &app,
            &scope,
            &json!({"path":"../outside.html","version":view["version"]})
        )
        .is_err()
    );
    Ok(())
}
#[tokio::test]
async fn additional_root_artifact_save_shared_and_latex_keep_grant_and_link_boundaries()
-> Result<()> {
    let t = tempfile::tempdir()?;
    let root = t.path().join("root");
    let extra = t.path().join("extra");
    std::fs::create_dir(&root)?;
    std::fs::create_dir(&extra)?;
    let app = Workbench::open(t.path().join("data"), root)?;
    let mut project = app.store.entity("project", "default")?.unwrap();
    project["folders"] = json!([{"id":"primary","path":project["path"]},{"id":"extra","path":extra.canonicalize()?}]);
    app.store.put("project", "default", project.clone())?;
    let scope = Scope::resolve(&app, "default", "")?;
    std::fs::write(extra.join("data.csv"), "value\n1\n")?;
    let raw = "@root/extra/data.csv";
    let before = artifacts::view(&app, &scope, raw)?;
    let after = artifacts::save(
        &app,
        &scope,
        &json!({"path":raw,"root":scope.root,"version":before["version"],"content":"value\n2\n"}),
    )?;
    assert_eq!(
        std::fs::read_to_string(extra.join("data.csv"))?,
        "value\n2\n"
    );
    let shared = artifacts::sessions::handle(
        &app,
        &scope,
        "POST",
        &[],
        &json!({"root":scope.root,"path":raw,"version":after["version"],"reviewed":true,"personal_dirty":false}),
    )?;
    assert_eq!(shared["path"], raw);
    let tex = artifacts::latex::handle(
        app.clone(),
        &scope,
        "POST",
        &["create"],
        &json!({"root":scope.root,"project":"@root/extra/paper"}),
    )
    .await?;
    assert_eq!(tex["main"], "main.tex");
    assert!(extra.join("paper/main.tex").is_file());
    assert!(!scope.root.join("paper").exists());
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(extra.join("data.csv"), extra.join("linked.csv"))?;
        assert!(artifacts::save(&app,&scope,&json!({"path":"@root/extra/linked.csv","root":scope.root,"version":after["version"],"content":"bad"})).is_err());
    }
    project["folders"] = json!([{"id":"primary","path":project["path"]}]);
    app.store.put("project", "default", project)?;
    assert!(artifacts::view(&app, &scope, raw).is_err());
    assert!(
        artifacts::latex::handle(
            app.clone(),
            &scope,
            "GET",
            &["project"],
            &json!({"project":"@root/extra/paper"})
        )
        .await
        .is_err()
    );
    Ok(())
}

fn grouped_ppt() -> Result<Vec<u8>> {
    fn shape(id: &str, x: i64, y: i64, w: i64, h: i64, attrs: &str) -> String {
        format!(
            r#"<p:sp><p:nvSpPr><p:cNvPr id="{id}" name="shape-{id}"/><p:cNvSpPr/><p:nvPr/></p:nvSpPr><p:spPr><a:xfrm {attrs}><a:off x="{}" y="{}"/><a:ext cx="{}" cy="{}"/></a:xfrm></p:spPr><p:txBody><a:bodyPr/><a:lstStyle/><a:p><a:r><a:t>Grouped {id}</a:t></a:r></a:p></p:txBody></p:sp>"#,
            x * 9525,
            y * 9525,
            w * 9525,
            h * 9525
        )
    }
    let child = shape("2", 20, 30, 50, 20, "");
    let nested = shape("3", 5, 10, 10, 5, r#"flipH="1""#);
    let diagonal = shape("4", 30, 65, 20, 15, r#"rot="2700000""#);
    let slide = format!(
        r#"<p:sld xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><p:cSld><p:spTree><p:nvGrpSpPr><p:cNvPr id="1" name=""/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr/><p:grpSp><p:nvGrpSpPr><p:cNvPr id="10" name="Outer"/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr><a:xfrm><a:off x="952500" y="762000"/><a:ext cx="3810000" cy="2286000"/><a:chOff x="95250" y="190500"/><a:chExt cx="1905000" cy="1143000"/></a:xfrm></p:grpSpPr>{child}<p:grpSp><p:nvGrpSpPr><p:cNvPr id="11" name="Nested"/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr><a:xfrm rot="5400000"><a:off x="762000" y="285750"/><a:ext cx="762000" cy="762000"/><a:chOff x="0" y="0"/><a:chExt cx="381000" cy="381000"/></a:xfrm></p:grpSpPr>{nested}</p:grpSp>{diagonal}</p:grpSp></p:spTree></p:cSld></p:sld>"#
    );
    package(&[
        (
            "ppt/presentation.xml",
            r#"<p:presentation xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><p:sldIdLst><p:sldId id="256" r:id="r1"/></p:sldIdLst><p:sldSz cx="9144000" cy="5143500"/></p:presentation>"#,
        ),
        (
            "ppt/_rels/presentation.xml.rels",
            r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="r1" Target="slides/slide1.xml"/></Relationships>"#,
        ),
        ("ppt/slides/slide1.xml", &slide),
        ("media/keep.bin", "grouped-resource-is-preserved"),
    ])
}
fn ppt_block(view: &Value, id: &str) -> Value {
    view["structure"]["sections"][0]["blocks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|v| v["object_id"] == id)
        .unwrap()
        .clone()
}
#[test]
fn grouped_presentation_scene_coordinates_inverse_edit_layers_reopen_and_readonly_singularity()
-> Result<()> {
    let t = tempfile::tempdir()?;
    let root = t.path().join("root");
    std::fs::create_dir(&root)?;
    let app = Workbench::open(t.path().join("data"), root.clone())?;
    let scope = Scope::resolve(&app, "default", "")?;
    let path = "grouped.pptx";
    let original = grouped_ppt()?;
    std::fs::write(root.join(path), &original)?;
    let before = artifacts::view(&app, &scope, path)?;
    let child = ppt_block(&before, "2");
    assert_eq!(
        child["bbox"],
        json!({"x":120.0,"y":100.0,"width":100.0,"height":40.0})
    );
    assert_eq!(child["group_path"], json!(["10"]));
    assert_eq!(child["layer_count"], 3);
    assert_eq!(
        child["render_transform"],
        json!([2.0, 0.0, 0.0, 2.0, 120.0, 100.0])
    );
    let nested = ppt_block(&before, "3");
    assert_eq!(nested["group_path"], json!(["10", "11"]));
    assert_eq!(
        nested["bbox"],
        json!({"x":340.0,"y":120.0,"width":20.0,"height":40.0})
    );
    assert_eq!(
        nested["render_transform"],
        json!([0.0, -4.0, -4.0, 0.0, 360.0, 160.0])
    );
    assert_eq!(nested["frame_editable"], true);
    let diagonal = ppt_block(&before, "4");
    assert_eq!(diagonal["geometry_valid"], true);
    assert_eq!(diagonal["frame_editable"], false);
    assert!(
        diagonal["geometry_notice"]
            .as_str()
            .unwrap()
            .contains("无法唯一反解")
    );
    assert!(operation(&app,&scope,path,json!([{"kind":"set_object_frame","slide":"ppt/slides/slide1.xml","object_id":"4","bbox":{"x":10,"y":10,"width":100,"height":100}}])).is_err());
    assert_eq!(
        std::fs::read(root.join(path))?,
        original,
        "ambiguous rotated frame does not touch the source"
    );
    let changed = operation(
        &app,
        &scope,
        path,
        json!([
            {"kind":"set_object_frame","slide":"ppt/slides/slide1.xml","object_id":"2","bbox":{"x":140,"y":120,"width":120,"height":60}},
            {"kind":"set_object_frame","slide":"ppt/slides/slide1.xml","object_id":"3","bbox":{"x":300,"y":160,"width":40,"height":80}},
            {"kind":"set_object_fill","slide":"ppt/slides/slide1.xml","object_id":"3","color":"#123456"},
            {"kind":"move_object","slide":"ppt/slides/slide1.xml","object_id":"2","index":2}
        ]),
    )?;
    assert_eq!(
        ppt_block(&changed, "2")["bbox"],
        json!({"x":140.0,"y":120.0,"width":120.0,"height":60.0})
    );
    assert_eq!(ppt_block(&changed, "2")["layer_index"], 2);
    assert_eq!(
        ppt_block(&changed, "3")["bbox"],
        json!({"x":300.0,"y":160.0,"width":40.0,"height":80.0})
    );
    assert_eq!(ppt_block(&changed, "3")["fill"], "#123456");
    assert_ne!(before["version"], changed["version"]);
    let saved = std::fs::read(root.join(path))?;
    let xml = read(&saved, "ppt/slides/slide1.xml")?;
    assert!(xml.contains("rot=\"5400000\""));
    assert!(xml.contains("flipH=\"1\""));
    assert!(
        xml.contains("<a:off x=\"142875\" y=\"142875\""),
        "scene edit must inverse map to 15,15 local pixels: {xml}"
    );
    assert!(xml.contains("cx=\"190500\" cy=\"95250\""));
    assert_eq!(
        read(&saved, "media/keep.bin")?,
        "grouped-resource-is-preserved"
    );
    assert!(artifacts::save(&app,&scope,&json!({"root":scope.root,"path":path,"version":before["version"],"parts":[],"operations":[{"kind":"delete_object","slide":"ppt/slides/slide1.xml","object_id":"3"}]})).is_err());
    assert_eq!(std::fs::read(root.join(path))?, saved);
    let reopened = Workbench::open(t.path().join("data"), root.clone())?;
    let reopen_scope = Scope::resolve(&reopened, "default", "")?;
    assert_eq!(
        ppt_block(&artifacts::view(&reopened, &reopen_scope, path)?, "3"),
        ppt_block(&changed, "3")
    );
    let removed = operation(
        &app,
        &scope,
        path,
        json!([{"kind":"delete_object","slide":"ppt/slides/slide1.xml","object_id":"3"}]),
    )?;
    assert!(
        !removed["structure"]["sections"][0]["blocks"]
            .as_array()
            .unwrap()
            .iter()
            .any(|v| v["object_id"] == "3")
    );
    let saved = std::fs::read(root.join(path))?;
    assert!(
        read(&saved, "ppt/slides/slide1.xml")?.contains("name=\"Nested\""),
        "deleting a child preserves its parent group"
    );
    assert_eq!(
        read(&saved, "media/keep.bin")?,
        "grouped-resource-is-preserved"
    );
    Ok(())
}
#[test]
fn grouped_presentation_invalid_transform_and_duplicate_ids_are_readonly_without_write()
-> Result<()> {
    let t = tempfile::tempdir()?;
    let root = t.path().join("root");
    std::fs::create_dir(&root)?;
    let app = Workbench::open(t.path().join("data"), root.clone())?;
    let scope = Scope::resolve(&app, "default", "")?;
    let bytes = grouped_ppt()?;
    let mut files = Vec::new();
    let mut archive = zip::ZipArchive::new(Cursor::new(&bytes))?;
    for i in 0..archive.len() {
        let mut file = archive.by_index(i)?;
        let mut content = String::new();
        file.read_to_string(&mut content)?;
        files.push((file.name()?.into_owned(), content));
    }
    for (name, variant) in [("invalid.pptx", "invalid"), ("duplicate.pptx", "duplicate")] {
        let mut values = files.clone();
        values.retain(|(n, _)| n != "[Content_Types].xml");
        let slide = values
            .iter_mut()
            .find(|(n, _)| n == "ppt/slides/slide1.xml")
            .unwrap();
        slide.1 = if variant == "invalid" {
            slide
                .1
                .replacen("<a:chExt cx=\"1905000\"", "<a:chExt cx=\"0\"", 1)
        } else {
            slide.1.replacen("id=\"4\"", "id=\"2\"", 1)
        };
        let original = package(
            &values
                .iter()
                .map(|(n, s)| (n.as_str(), s.as_str()))
                .collect::<Vec<_>>(),
        )?;
        std::fs::write(root.join(name), &original)?;
        let view = artifacts::view(&app, &scope, name)?;
        assert_eq!(ppt_block(&view, "2")["frame_editable"], false);
        if variant == "invalid" {
            assert_eq!(ppt_block(&view, "2")["geometry_valid"], false)
        } else {
            assert_eq!(ppt_block(&view, "2")["object_editable"], false)
        }
        let mut operations = vec![
            json!({"kind":"set_object_frame","slide":"ppt/slides/slide1.xml","object_id":"2","bbox":{"x":100,"y":100,"width":200,"height":100}}),
        ];
        if variant == "duplicate" {
            operations.push(json!({"kind":"set_object_fill","slide":"ppt/slides/slide1.xml","object_id":"2","color":"#000000"}));
            operations.push(
                json!({"kind":"delete_object","slide":"ppt/slides/slide1.xml","object_id":"2"}),
            );
        }
        for op in operations {
            assert!(operation(&app, &scope, name, json!([op])).is_err());
            assert_eq!(std::fs::read(root.join(name))?, original);
        }
    }
    Ok(())
}

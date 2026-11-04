//! Narrow eligibility check for passive native chart containers in frozen OOXML snapshots.
//! Any unknown part, active construct, external relationship, field, or embedded package
//! retains the renderer's normal DisableActiveContent policy. This never authorizes I/O.
use super::xml::Node;
use anyhow::{Result, ensure};
use std::{
    collections::BTreeMap,
    io::{Cursor, Read},
};
const REL: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships/";
const ALLOWED_REL: &[&str] = &[
    "officeDocument",
    "styles",
    "settings",
    "webSettings",
    "fontTable",
    "theme",
    "numbering",
    "header",
    "footer",
    "footnotes",
    "endnotes",
    "comments",
    "slide",
    "slideLayout",
    "slideMaster",
    "notesSlide",
    "notesMaster",
    "presProps",
    "viewProps",
    "tableStyles",
    "worksheet",
    "sharedStrings",
    "calcChain",
    "drawing",
    "chart",
    "chartStyle",
    "chartColorStyle",
    "image",
    "printerSettings",
    "extended-properties",
    "custom-properties",
    "metadata/core-properties",
];
fn inspect_node(node: &Node) -> bool {
    if node.children.iter().any(|item| {
        matches!(
            item,
            super::xml::Item::Other(quick_xml::events::Event::PI(_))
        )
    }) {
        return false;
    }
    let name = node.local().to_ascii_lowercase();
    if [
        "oleobject",
        "object",
        "control",
        "controls",
        "instrtext",
        "fldsimple",
        "fldchar",
        "fld",
        "ddelink",
        "ddelinks",
        "ddefield",
        "ddeitem",
        "externaldata",
        "externallink",
        "externallinks",
        "attachedtemplate",
        "altchunk",
        "script",
        "customui",
        "hlinkclick",
        "hlinkmouseover",
        "webextension",
        "webextensions",
    ]
    .contains(&name.as_str())
        || name.starts_with("dde")
    {
        return false;
    }
    if node.attrs.iter().any(|(k, v)| {
        let key = k.rsplit(':').next().unwrap_or(k).to_ascii_lowercase();
        matches!(key.as_str(), "href" | "src" | "codebase" | "action") && !v.is_empty()
    }) {
        return false;
    }
    // Spreadsheet formulas can invoke DDE/external books without a relationship.
    if name == "f" {
        let text = node.text().to_ascii_uppercase();
        if text.contains(['|', '[', ']'])
            || [
                "DDE(",
                "WEBSERVICE(",
                "HYPERLINK(",
                "RTD(",
                "CALL(",
                "REGISTER(",
                "EXEC(",
                "FILTERXML(",
            ]
            .iter()
            .any(|s| text.contains(s))
        {
            return false;
        }
    }
    node.children().all(inspect_node)
}
pub(super) fn passive_native_charts(bytes: &[u8]) -> Result<bool> {
    let mut zip = zip::ZipArchive::new(Cursor::new(bytes))?;
    ensure!(zip.len() <= 3000, "Office快照成员过多");
    let mut members = BTreeMap::new();
    let mut expanded = 0u64;
    for n in 0..zip.len() {
        let mut file = zip.by_index(n)?;
        if file.is_dir() {
            continue;
        }
        let name = file.name()?.into_owned();
        if name.contains(['\\', '\0', '%', ':'])
            || name.split('/').any(|v| v == ".." || v == ".")
            || members.contains_key(&name)
        {
            return Ok(false);
        }
        expanded = expanded.saturating_add(file.size());
        ensure!(expanded <= 64_000_000, "Office展开内容过大");
        let mut data = Vec::new();
        file.read_to_end(&mut data)?;
        members.insert(name, data);
    }
    let mut chart = false;
    let mut chart_relationship = false;
    for (name, data) in &members {
        let lower = name.to_ascii_lowercase();
        // Embedded workbooks are intentionally excluded too: recursive subpackages cannot
        // obtain chart-container privileges merely by containing an otherwise safe chart.
        if lower.contains("/embeddings/")
            || lower.contains("/activex/")
            || lower.contains("vbaproject")
            || lower.contains("customui")
            || lower.ends_with(".vml")
        {
            return Ok(false);
        }
        if lower.ends_with(".png") || lower.ends_with(".jpg") || lower.ends_with(".jpeg") {
            if !lower.contains("/media/") {
                return Ok(false);
            }
            let expected = if lower.ends_with(".png") {
                image::ImageFormat::Png
            } else {
                image::ImageFormat::Jpeg
            };
            if image::guess_format(data).ok() != Some(expected) {
                return Ok(false);
            }
            continue;
        }
        // No opaque binary, script, SVG, embedded font or unknown payload receives the
        // reduced restriction, regardless of its content-type declaration.
        if !lower.ends_with(".xml") && !lower.ends_with(".rels") {
            return Ok(false);
        }
        if name != "[Content_Types].xml"
            && !["_rels/", "docProps/", "word/", "ppt/", "xl/"]
                .iter()
                .any(|p| name.starts_with(p))
        {
            return Ok(false);
        }
        let Ok(text) = std::str::from_utf8(data) else {
            return Ok(false);
        };
        let Ok(tree) = super::xml::parse(text) else {
            return Ok(false);
        };
        if !inspect_node(&tree) {
            return Ok(false);
        }
        if tree.children().count() != 1 {
            return Ok(false);
        }
        if lower.ends_with(".rels")
            && !tree.child("Relationships").is_some_and(|n| {
                n.attr("xmlns") == "http://schemas.openxmlformats.org/package/2006/relationships"
            })
        {
            return Ok(false);
        }
        if name == "[Content_Types].xml" {
            let lower = text.to_ascii_lowercase();
            if [
                "macroenabled",
                "vba",
                "activex",
                "oleobject",
                "ms-office.vml",
                "external",
                "embedded",
            ]
            .iter()
            .any(|s| lower.contains(s))
            {
                return Ok(false);
            }
        }
        if (lower.starts_with("word/charts/")
            || lower.starts_with("ppt/charts/")
            || lower.starts_with("xl/charts/"))
            && tree.child("chartSpace").is_some_and(|n| {
                n.attrs
                    .values()
                    .any(|v| v == "http://schemas.openxmlformats.org/drawingml/2006/chart")
            })
        {
            chart = true
        }
        if lower.ends_with(".rels") {
            let owner = if name == "_rels/.rels" {
                String::new()
            } else {
                let Some((dir, file)) = name.rsplit_once("/_rels/") else {
                    return Ok(false);
                };
                let Some(file) = file.strip_suffix(".rels") else {
                    return Ok(false);
                };
                format!("{dir}/{file}")
            };
            let mut rels = Vec::new();
            tree.descendants("Relationship", &mut rels);
            for rel in rels {
                if !rel.attr("TargetMode").is_empty() && rel.attr("TargetMode") != "Internal" {
                    return Ok(false);
                }
                let kind = rel.attr("Type");
                let allowed = kind
                    .strip_prefix(REL)
                    .is_some_and(|s| ALLOWED_REL.contains(&s))
                    || kind
                        == "http://schemas.openxmlformats.org/package/2006/relationships/metadata/core-properties";
                if !allowed || rel.attr("Target").contains('%') {
                    return Ok(false);
                }
                let Ok(target) = super::objects::target(&owner, rel.attr("Target")) else {
                    return Ok(false);
                };
                if !members.contains_key(&target) {
                    return Ok(false);
                }
                if kind == format!("{REL}chart") && target.contains("/charts/") {
                    chart_relationship = true
                }
            }
        }
    }
    Ok(chart && chart_relationship)
}
/// Replace only two observed inert display fields in the private render snapshot.
/// No field evaluation, source mutation, embedded object loading or relationship access.
/// The complete transformed package must still pass passive_native_charts afterwards.
pub(super) fn freeze_presentation_fields(bytes: &[u8]) -> Result<(Vec<u8>, usize)> {
    use std::io::Write;
    fn freeze(node: &mut Node, inherited: &BTreeMap<String, String>, count: &mut usize) {
        let mut namespaces = inherited.clone();
        for (key, value) in &node.attrs {
            if key == "xmlns" {
                namespaces.insert(String::new(), value.clone());
            } else if let Some(prefix) = key.strip_prefix("xmlns:") {
                namespaces.insert(prefix.into(), value.clone());
            }
        }
        let prefix = node.name.split_once(':').map(|v| v.0).unwrap_or("");
        if node.local() == "fld"
            && namespaces
                .get(prefix)
                .is_some_and(|uri| uri == "http://schemas.openxmlformats.org/drawingml/2006/main")
            && matches!(node.attr("type"), "slidenum" | "datetimeFigureOut")
            && uuid::Uuid::parse_str(node.attr("id").trim_matches(['{', '}'])).is_ok()
            && node.attrs.keys().all(|key| {
                matches!(key.as_str(), "id" | "type" | "xmlns") || key.starts_with("xmlns:")
            })
            && node.children().filter(|n| n.local() == "t").count() == 1
            && node.children().filter(|n| n.local() == "rPr").count() <= 1
            && node.children().all(|n| {
                let child_prefix = n.name.split_once(':').map(|v| v.0).unwrap_or("");
                let declaration = if prefix.is_empty() {
                    "xmlns".into()
                } else {
                    format!("xmlns:{prefix}")
                };
                child_prefix == prefix
                    && matches!(n.local(), "t" | "rPr")
                    && n.attrs.get(&declaration).is_none_or(|uri| {
                        uri == "http://schemas.openxmlformats.org/drawingml/2006/main"
                    })
            })
            && node.children.iter().all(|item| {
                matches!(item, super::xml::Item::Element(_))
                    || matches!(item,super::xml::Item::Text(value) if value.trim().is_empty())
            })
            && node.child("t").is_some_and(|n| {
                n.children().next().is_none()
                    && !n.text().trim().is_empty()
                    && n.text().len() <= 16000
            })
        {
            let mut inert = node.clone();
            inert.name = if prefix.is_empty() {
                "r".into()
            } else {
                format!("{prefix}:r")
            };
            inert
                .attrs
                .retain(|key, _| key == "xmlns" || key.starts_with("xmlns:"));
            // A malformed/active child must never gain eligibility by being wrapped in a run.
            if inspect_node(&inert) {
                *node = inert;
                *count += 1;
            }
        }
        for child in node.children_mut() {
            freeze(child, &namespaces, count)
        }
    }
    let mut input = super::archive(bytes)?;
    let mut output = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let mut total = 0;
    for index in 0..input.len() {
        let name = input.by_index(index)?.name()?.into_owned();
        if name.starts_with("ppt/") && name.ends_with(".xml") {
            let source = super::zip_text(&mut input, &name)?;
            let mut tree = super::xml::parse(&source)?;
            let before = total;
            freeze(&mut tree, &BTreeMap::new(), &mut total);
            if total > before {
                output.start_file(
                    name,
                    zip::write::SimpleFileOptions::default()
                        .compression_method(zip::CompressionMethod::Deflated),
                )?;
                output.write_all(super::xml::render(&tree)?.as_bytes())?;
                continue;
            }
        }
        output.raw_copy_file(input.by_index(index)?)?;
    }
    if total == 0 {
        return Ok((bytes.to_vec(), 0));
    }
    let frozen = output.finish()?.into_inner();
    ensure!(frozen.len() <= super::FILE_LIMIT, "Office冻结快照超过5MB");
    Ok((frozen, total))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    fn package(extra: Vec<(&str, Vec<u8>)>) -> Vec<u8> {
        let mut z = zip::ZipWriter::new(Cursor::new(Vec::new()));
        let mut parts=vec![("[Content_Types].xml",br#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"/>"#.to_vec()),("word/document.xml",b"<document/>".to_vec()),("word/charts/chart1.xml",br#"<c:chartSpace xmlns:c="http://schemas.openxmlformats.org/drawingml/2006/chart"><c:chart/></c:chartSpace>"#.to_vec()),("word/_rels/document.xml.rels",format!(r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Type="{REL}chart" Target="charts/chart1.xml"/></Relationships>"#).into_bytes())];
        parts.extend(extra);
        for (n, b) in parts {
            z.start_file(n, zip::write::SimpleFileOptions::default())
                .unwrap();
            z.write_all(&b).unwrap()
        }
        z.finish().unwrap().into_inner()
    }
    #[test]
    fn passive_chart_policy_rejects_active_content_even_beside_chart() {
        assert!(passive_native_charts(&package(vec![])).unwrap());
        for(n,b)in [
("word/processing.xml", b"<?xml-stylesheet href='file:///tmp/external.xsl'?><document/>".to_vec()),
            ("word/active.xml",b"<w:document><w:instrText>DDEAUTO file</w:instrText></w:document>".to_vec()),("word/simple.xml",b"<w:fldSimple w:instr='PAGE'/>".to_vec()),("word/ole.xml",b"<o:OLEObject/>".to_vec()),("word/dde.xml",b"<ddeLink/>".to_vec()),("word/control.xml",b"<w:control/>".to_vec()),("word/activeX/active.xml",b"<control/>".to_vec()),("word/vbaProject.bin",vec![1]),("word/embeddings/innocent.xlsx",package(vec![])),("word/embeddings/macro.xlsx",package(vec![("xl/vbaProject.bin",vec![2])])),("word/extra/_rels/item.xml.rels",format!(r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Type="{REL}image" Target="https://example.test/a.png" TargetMode="External"/></Relationships>"#).into_bytes()),("xl/sheet.xml",b"<worksheet><f>WEBSERVICE(\"https://example.test\")</f></worksheet>".to_vec()),("word/opaque.bin",vec![2]),("word/media/payload.svg",b"<svg/>".to_vec())]{assert!(!passive_native_charts(&package(vec![(n,b)])).unwrap(),"accepted {n}")}
    }
    #[test]
    fn presentation_field_snapshot_is_static_and_keeps_active_or_unknown_fields_ineligible() {
        let saved = |kind: &str, body: &str| {
            format!(r#"<p:notes xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><a:p><a:fld id="{{5282F153-3F37-0F45-9E97-73ACFA13230C}}" type="{kind}">{body}</a:fld></a:p></p:notes>"#).into_bytes()
        };
        for kind in ["slidenum", "datetimeFigureOut"] {
            let original = package(vec![(
                "ppt/notesSlides/notesSlide1.xml",
                saved(kind, "<a:rPr lang=\"en-US\"/><a:t>Saved display</a:t>"),
            )]);
            assert!(!passive_native_charts(&original).unwrap());
            let (frozen, count) = freeze_presentation_fields(&original).unwrap();
            assert_eq!(count, 1);
            assert_ne!(frozen, original);
            assert!(passive_native_charts(&frozen).unwrap());
            let mut zip = zip::ZipArchive::new(Cursor::new(frozen)).unwrap();
            let mut xml = String::new();
            zip.by_name("ppt/notesSlides/notesSlide1.xml")
                .unwrap()
                .read_to_string(&mut xml)
                .unwrap();
            assert!(
                xml.contains("Saved display") && xml.contains("<a:r>") && !xml.contains(":fld")
            );
        }
        for (kind, body) in [
            ("unknownField", "<a:t>cached</a:t>"),
            ("slidenum", "<a:t/>"),
            ("slidenum", "<a:t>  </a:t>"),
            ("slidenum", "<a:t>1</a:t><a:t>2</a:t>"),
            (
                "slidenum",
                "<a:rPr><a:hlinkClick action=\"ppaction://program\"/></a:rPr><a:t>1</a:t>",
            ),
            (
                "slidenum",
                "<a:rPr><a:other action=\"external\"/></a:rPr><a:t>1</a:t>",
            ),
            ("slidenum", "<a:t xmlns:a=\"urn:foreign\">1</a:t>"),
        ] {
            let original = package(vec![("ppt/notesSlides/notesSlide1.xml", saved(kind, body))]);
            let (frozen, count) = freeze_presentation_fields(&original).unwrap();
            assert_eq!(count, 0, "{kind} {body}");
            assert_eq!(frozen, original);
            assert!(!passive_native_charts(&frozen).unwrap());
        }
        let original = package(vec![(
            "word/field.xml",
            b"<w:fldSimple w:instr='PAGE'><w:r><w:t>1</w:t></w:r></w:fldSimple>".to_vec(),
        )]);
        assert_eq!(freeze_presentation_fields(&original).unwrap().1, 0);
        assert!(!passive_native_charts(&original).unwrap());
    }
}

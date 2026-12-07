//! Pure document, Office, spreadsheet, presentation, PDF, Notebook, XML, and CRDT
//! parsing and editing engines for the workbench.
//!
//! Host filesystem authorization, revisions, LaTeX compilation, and LibreOffice
//! rendering stay in `codex-workbench::artifacts`.

use anyhow::{Result, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use codex_workbench_types::sha;
use quick_xml::{
    Reader, Writer,
    events::{BytesText, Event},
};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    io::{Cursor, Read, Write},
    path::Path,
};

pub mod notebook;
pub mod objects;
pub mod office;
pub mod office_policy;
pub mod office_table_check;
pub mod shared_objects;
pub mod spreadsheet;
pub mod xml;

pub const FILE_LIMIT: usize = 5_000_000;
pub const TEXT_LIMIT: usize = 1_000_000;
const XML_LIMIT: usize = 8_000_000;
const PART_LIMIT: usize = 10_000;

pub fn supported(name: &str) -> bool {
    matches!(
        extension(name).as_str(),
        "pdf" | "docx" | "pptx" | "xlsx" | "csv" | "tsv" | "ipynb" | "tex" | "html" | "htm"
    )
}
pub fn extension(name: &str) -> String {
    Path::new(name)
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase()
}
pub fn mime(name: &str) -> &'static str {
    match extension(name).as_str() {
        "pdf" => "application/pdf",
        "docx" => "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
        "pptx" => "application/vnd.openxmlformats-officedocument.presentationml.presentation",
        "xlsx" => "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        "csv" => "text/csv",
        "tsv" => "text/tab-separated-values",
        "ipynb" => "application/x-ipynb+json",
        "html" | "htm" => "text/html",
        _ => "text/plain",
    }
}
pub fn text(bytes: &[u8]) -> Result<&str> {
    ensure!(bytes.len() <= TEXT_LIMIT, "提取文本超过1 MB");
    let s = std::str::from_utf8(bytes)?;
    ensure!(!s.contains('\0'), "文档含无效字符");
    Ok(s)
}
fn bound_parts(parts: &[Value]) -> Result<()> {
    ensure!(parts.len() <= PART_LIMIT, "文档超过10000个文本单元");
    ensure!(
        parts
            .iter()
            .map(|p| p["text"].as_str().unwrap_or("").len())
            .sum::<usize>()
            <= TEXT_LIMIT,
        "提取文本超过1 MB"
    );
    Ok(())
}
fn part(id: String, label: String, text: String) -> Value {
    json!({"id":id,"label":label,"text":text})
}

pub fn parse(name: &str, bytes: &[u8]) -> Result<Value> {
    ensure!(bytes.len() <= FILE_LIMIT, "产物上限5 MB");
    let ext = extension(name);
    let mut view = match ext.as_str() {
        "pdf" => {
            ensure!(bytes.starts_with(b"%PDF-"), "不是有效PDF文档");
            let doc = pdf_extract::Document::load_mem(bytes)?;
            ensure!(doc.get_pages().len() <= 200, "PDF预览最多200页");
            let pages =
                std::panic::catch_unwind(|| pdf_extract::extract_text_from_mem_by_pages(bytes))
                    .map_err(|_| anyhow::anyhow!("PDF文本解析失败"))??;
            let parts = pages
                .into_iter()
                .enumerate()
                .map(|(n, t)| part(format!("page:{n}"), format!("第{}页", n + 1), t))
                .collect::<Vec<_>>();
            bound_parts(&parts)?;
            json!({"kind":"pdf","parts":parts,"editable":false,"data":STANDARD.encode(bytes),"notice":"页面由PDF.js绘制；扫描件没有OCR文本，文本提取不等于视觉阅读。"})
        }
        "csv" | "tsv" => {
            let rows = csv_rows(text(bytes)?, if ext == "tsv" { '\t' } else { ',' })?;
            json!({"kind":"spreadsheet","format":ext,"rows":rows,"sheets":spreadsheet::csv_view(text(bytes)?,if ext=="tsv"{'\t'}else{','})?,"content":text(bytes)?,"editable":true,"parts":[],"notice":"本地单元格编辑与IronCalc公式求值；CSV保存保留输入公式。最多10000单元/1000公式；不访问外部工作簿或执行宏。"})
        }
        "tex" => {
            json!({"kind":"latex","content":text(bytes)?,"editable":true,"parts":[],"notice":"LaTeX源文件编辑；下方可显式创建/选择项目主文件并使用隔离的本地编译器生成PDF。"})
        }
        "ipynb" => notebook::parse(bytes)?,
        "html" | "htm" => {
            json!({"kind":"html","content":text(bytes)?,"parts":[],"editable":true,"notice":"HTML互动预览在无网络、无宿主权限的独立沙箱运行；远程资源、表单与弹窗被阻止。编辑后保存更新预览。"})
        }
        "docx" | "pptx" | "xlsx" => office_view(bytes, &ext)?,
        _ => anyhow::bail!("不支持此产物类型"),
    };
    if matches!(ext.as_str(), "docx" | "pptx" | "xlsx") {
        objects::enrich(bytes, &ext, &mut view)?;
    }
    view["name"] = json!(name);
    view["version"] = json!(sha(bytes));
    view["mime_type"] = json!(mime(name));
    view["size"] = json!(bytes.len());
    Ok(view)
}
fn source_text(value: &Value) -> Result<String> {
    if let Some(s) = value.as_str() {
        return Ok(s.into());
    }
    let items = value
        .as_array()
        .ok_or_else(|| anyhow::anyhow!("Notebook source必须是文本"))?;
    let mut s = String::new();
    for item in items {
        s.push_str(
            item.as_str()
                .ok_or_else(|| anyhow::anyhow!("Notebook source无效"))?,
        );
    }
    ensure!(s.len() <= TEXT_LIMIT, "Notebook单元过大");
    Ok(s)
}

pub fn csv_rows(source: &str, separator: char) -> Result<Vec<Vec<String>>> {
    let mut rows = Vec::new();
    let mut row = Vec::new();
    let mut value = String::new();
    let mut quoted = false;
    let mut closed = false;
    let mut chars = source.chars().peekable();
    while let Some(c) = chars.next() {
        if quoted {
            if c == '"' {
                if chars.peek() == Some(&'"') {
                    chars.next();
                    value.push('"')
                } else {
                    quoted = false;
                    closed = true
                }
            } else {
                value.push(c)
            }
        } else if c == '"' && value.is_empty() && !closed {
            quoted = true
        } else if c == separator {
            row.push(std::mem::take(&mut value));
            closed = false
        } else if c == '\n' || c == '\r' {
            if c == '\r' && chars.peek() == Some(&'\n') {
                chars.next();
            }
            row.push(std::mem::take(&mut value));
            rows.push(std::mem::take(&mut row));
            closed = false
        } else {
            ensure!(!closed, "CSV引号后有无效字符");
            ensure!(c != '"', "CSV文本内引号须转义");
            value.push(c)
        }
        ensure!(
            rows.len() <= 5000 && row.len() < 256,
            "表格最多5000行、256列"
        );
    }
    ensure!(!quoted, "CSV引号未闭合");
    if !value.is_empty() || !row.is_empty() || closed {
        row.push(value);
        rows.push(row);
    }
    Ok(rows)
}
fn archive(bytes: &[u8]) -> Result<zip::ZipArchive<Cursor<&[u8]>>> {
    let mut z = zip::ZipArchive::new(Cursor::new(bytes))?;
    ensure!(z.len() <= 3000, "Office包成员过多");
    let mut total = 0u64;
    for n in 0..z.len() {
        let f = z.by_index(n)?;
        ensure!(
            !f.name()?.starts_with("_xmlsignatures/"),
            "签名Office文件仅可在原应用处理"
        );
        total = total.saturating_add(f.size());
        ensure!(
            f.size() <= 32_000_000 && total <= 64_000_000,
            "Office解压大小超限"
        );
    }
    Ok(z)
}
fn zip_text(z: &mut zip::ZipArchive<Cursor<&[u8]>>, name: &str) -> Result<String> {
    let f = z.by_name(name)?;
    ensure!(f.size() <= XML_LIMIT as u64, "Office XML过大");
    let mut b = Vec::new();
    f.take(XML_LIMIT as u64 + 1).read_to_end(&mut b)?;
    ensure!(b.len() <= XML_LIMIT, "Office XML过大");
    Ok(String::from_utf8(b)?)
}
fn xml_texts(xml: &str, tag: &str) -> Result<Vec<String>> {
    let mut reader = Reader::from_str(xml);
    let mut result = Vec::new();
    let mut inside = false;
    let mut value = String::new();
    loop {
        match reader.read_event()? {
            Event::Start(e) if e.name().as_ref() == tag.as_bytes() => {
                inside = true;
                value.clear()
            }
            Event::Text(e) if inside => value.push_str(&quick_xml::escape::unescape(&e.decode()?)?),
            Event::CData(e) if inside => value.push_str(&e.decode()?),
            Event::GeneralRef(e) if inside => value.push_str(&quick_xml::escape::unescape(
                &format!("&{};", std::str::from_utf8(e.as_ref())?),
            )?),
            Event::End(e) if inside && e.name().as_ref() == tag.as_bytes() => {
                inside = false;
                result.push(std::mem::take(&mut value));
                ensure!(result.len() <= PART_LIMIT, "Office文本单元过多")
            }
            Event::DocType(_) => anyhow::bail!("Office XML不接受DTD"),
            Event::Eof => break,
            _ => {}
        }
    }
    Ok(result)
}
fn selected_members(z: &mut zip::ZipArchive<Cursor<&[u8]>>, ext: &str) -> Result<Vec<String>> {
    let mut names = z
        .file_names()
        .collect::<std::result::Result<Vec<_>, _>>()?
        .into_iter()
        .filter(|n| match ext {
            "docx" => n == "word/document.xml",
            "pptx" => {
                n.starts_with("ppt/slides/slide") && n.ends_with(".xml") && !n.contains("/_rels/")
            }
            "xlsx" => {
                n.starts_with("xl/worksheets/sheet")
                    && n.ends_with(".xml")
                    && !n.contains("/_rels/")
            }
            _ => false,
        })
        .map(std::borrow::Cow::into_owned)
        .collect::<Vec<_>>();
    names.sort_by_key(|s| {
        let num = s
            .rsplit('/')
            .next()
            .unwrap_or("")
            .chars()
            .filter(char::is_ascii_digit)
            .collect::<String>()
            .parse::<u32>()
            .unwrap_or(0);
        (num, s.clone())
    });
    objects::ordered_members(z, ext, names)
}
fn shared_strings(z: &mut zip::ZipArchive<Cursor<&[u8]>>) -> Result<Vec<String>> {
    if !z
        .file_names()
        .any(|n| n.is_ok_and(|s| s == "xl/sharedStrings.xml"))
    {
        return Ok(Vec::new());
    }
    let xml = zip_text(z, "xl/sharedStrings.xml")?;
    let mut reader = Reader::from_str(&xml);
    let mut strings = Vec::new();
    let mut item = String::new();
    let mut inside = false;
    loop {
        match reader.read_event()? {
            Event::Start(e) if e.name().as_ref() == b"si" => {
                item.clear();
                inside = true
            }
            Event::Text(e) if inside => item.push_str(&quick_xml::escape::unescape(&e.decode()?)?),
            Event::GeneralRef(e) if inside => item.push_str(&quick_xml::escape::unescape(
                &format!("&{};", std::str::from_utf8(e.as_ref())?),
            )?),
            Event::End(e) if e.name().as_ref() == b"si" => {
                strings.push(std::mem::take(&mut item));
                inside = false
            }
            Event::DocType(_) => anyhow::bail!("Office XML不接受DTD"),
            Event::Eof => break,
            _ => {}
        }
    }
    Ok(strings)
}
fn cells(xml: &str, shared: &[String]) -> Result<Vec<(String, String)>> {
    let mut reader = Reader::from_str(xml);
    let mut values = Vec::new();
    let mut reference = String::new();
    let mut kind = String::new();
    let mut raw = String::new();
    let mut field = false;
    loop {
        match reader.read_event()? {
            Event::Start(e) if e.name().as_ref() == b"c" => {
                reference.clear();
                kind.clear();
                raw.clear();
                for a in e.attributes() {
                    let a = a?;
                    match a.key.as_ref() {
                        b"r" => {
                            reference = a
                                .normalized_value(quick_xml::XmlVersion::Implicit1_0)?
                                .into_owned()
                        }
                        b"t" => {
                            kind = a
                                .normalized_value(quick_xml::XmlVersion::Implicit1_0)?
                                .into_owned()
                        }
                        _ => {}
                    }
                }
            }
            Event::Start(e) if e.name().as_ref() == b"v" || e.name().as_ref() == b"t" => {
                field = true
            }
            Event::Text(e) if field => raw.push_str(&quick_xml::escape::unescape(&e.decode()?)?),
            Event::GeneralRef(e) if field => raw.push_str(&quick_xml::escape::unescape(&format!(
                "&{};",
                std::str::from_utf8(e.as_ref())?
            ))?),
            Event::End(e) if e.name().as_ref() == b"v" || e.name().as_ref() == b"t" => {
                field = false
            }
            Event::End(e) if e.name().as_ref() == b"c" => {
                ensure!(
                    !reference.is_empty()
                        && reference.len() <= 16
                        && reference
                            .chars()
                            .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit()),
                    "工作表单元地址无效"
                );
                let value = if kind == "s" {
                    shared
                        .get(raw.parse::<usize>()?)
                        .ok_or_else(|| anyhow::anyhow!("共享文本索引无效"))?
                        .clone()
                } else {
                    raw.clone()
                };
                values.push((reference.clone(), value));
                ensure!(values.len() <= PART_LIMIT, "工作表单元过多")
            }
            Event::DocType(_) => anyhow::bail!("Office XML不接受DTD"),
            Event::Eof => break,
            _ => {}
        }
    }
    Ok(values)
}
fn office_view(bytes: &[u8], ext: &str) -> Result<Value> {
    if ext == "xlsx" {
        let sheets = spreadsheet::xlsx_view(bytes)?;
        let mut parts = Vec::new();
        let mut sections = Vec::new();
        for sheet in &sheets {
            let start = parts.len();
            for cell in sheet["cells"].as_array().into_iter().flatten() {
                parts.push(part(
                    format!(
                        "{}#{}",
                        sheet["id"].as_str().unwrap_or(""),
                        cell["address"].as_str().unwrap_or("")
                    ),
                    cell["address"].as_str().unwrap_or("").into(),
                    cell["input"].as_str().unwrap_or("").into(),
                ))
            }
            sections.push(
                json!({"id":sheet["id"],"label":sheet["name"],"start":start,"end":parts.len()}),
            );
        }
        bound_parts(&parts)?;
        return Ok(
            json!({"kind":"spreadsheet","format":"xlsx","parts":parts,"sections":sections,"sheets":sheets,"editable":true,"notice":"本地单元格编辑与IronCalc受限公式求值；保留原包样式/资源，不执行宏或外部数据连接。最多10000单元/1000公式；不支持的函数和共享/数组公式明确标错并保留原结构。"}),
        );
    }
    let mut z = archive(bytes)?;
    ensure!(
        z.file_names()
            .any(|n| n.is_ok_and(|s| s == "[Content_Types].xml")),
        "不是Office Open XML包"
    );
    let members = selected_members(&mut z, ext)?;
    ensure!(!members.is_empty(), "Office包没有正文");
    let shared = if ext == "xlsx" {
        shared_strings(&mut z)?
    } else {
        Vec::new()
    };
    let mut parts = Vec::new();
    let mut sections = Vec::new();
    for (section, name) in members.iter().enumerate() {
        let xml = zip_text(&mut z, name)?;
        let start = parts.len();
        if ext == "xlsx" {
            for (address, value) in cells(&xml, &shared)? {
                parts.push(part(format!("{name}#{address}"), address, value));
            }
        } else {
            for (n, value) in xml_texts(&xml, if ext == "docx" { "w:t" } else { "a:t" })?
                .into_iter()
                .enumerate()
            {
                parts.push(part(
                    format!("{name}#{n}"),
                    format!("文本 {}", n + 1),
                    value,
                ));
            }
        }
        sections.push(json!({"id":name,"label":format!("{} {}",if ext=="pptx"{"幻灯片"}else if ext=="xlsx"{"工作表"}else{"文档"},section+1),"start":start,"end":parts.len()}));
        bound_parts(&parts)?;
    }
    Ok(
        json!({"kind":if ext=="pptx"{"presentation"}else{"document"},"format":ext,"parts":parts,"sections":sections,"structure":office::view(bytes,ext)?,"style_edits":[],"editable":true,"notice":"本地段落/表格/文本框结构与文字样式编辑；保留原包资源。不执行宏。精确分页/母版/浮动对象请使用本地Office转PDF预览。"}),
    )
}

pub fn edited(name: &str, original: &[u8], body: &Value) -> Result<Vec<u8>> {
    let ext = extension(name);
    if let Some(operations) = body.get("operations") {
        ensure!(
            operations.as_array().is_some_and(|v| v.len() <= 64),
            "对象操作须为最多64项的数组"
        );
        ensure!(
            matches!(ext.as_str(), "docx" | "pptx" | "xlsx"),
            "此格式不支持对象操作"
        );
    }
    let before = parse(name, original)?;
    ensure!(
        before["editable"] == true,
        "此产物不能直接保存；可导出提取文本"
    );
    if matches!(ext.as_str(), "csv" | "tsv" | "tex" | "html" | "htm") {
        let source = body["content"]
            .as_str()
            .ok_or_else(|| anyhow::anyhow!("缺少产物正文"))?;
        ensure!(
            source.len() <= TEXT_LIMIT && !source.contains('\0'),
            "产物正文无效或过大"
        );
        return Ok(source.as_bytes().to_vec());
    }
    let changes = body["parts"].as_array().cloned().unwrap_or_default();
    ensure!(changes.len() <= PART_LIMIT, "文本单元过多");
    let known = before["parts"]
        .as_array()
        .ok_or_else(|| anyhow::anyhow!("产物没有文本单元"))?;
    let mut replacements = HashMap::new();
    let mut seen = std::collections::HashSet::new();
    for c in &changes {
        let id = c["id"]
            .as_str()
            .ok_or_else(|| anyhow::anyhow!("文本单元缺少ID"))?;
        let value = c["text"]
            .as_str()
            .filter(|s| s.len() <= 100_000 && !s.contains('\0'))
            .ok_or_else(|| anyhow::anyhow!("文本单元无效"))?;
        let old = known.iter().find(|p| p["id"] == id);
        if old.is_none() {
            ensure!(ext == "xlsx", "文本单元不存在");
            let (member, address) = id
                .rsplit_once('#')
                .ok_or_else(|| anyhow::anyhow!("单元格身份无效"))?;
            ensure!(
                before["sheets"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .any(|sheet| sheet["id"] == member),
                "工作表不属于此产物"
            );
            spreadsheet::coordinate(address)?;
        }
        ensure!(seen.insert(id), "重复文本单元");
        if old.is_none_or(|old| old["text"] != value) {
            replacements.insert(id.to_owned(), value.to_owned());
        }
    }
    ensure!(
        replacements.values().map(String::len).sum::<usize>() <= TEXT_LIMIT,
        "修改文本过大"
    );
    if ext == "ipynb" {
        let mut n: Value = serde_json::from_slice(original)?;
        for (id, value) in replacements {
            let i = id
                .strip_prefix("cell:")
                .ok_or_else(|| anyhow::anyhow!("单元ID无效"))?
                .parse::<usize>()?;
            let cell = &mut n["cells"][i];
            cell["source"] = json!([value]);
            if cell["cell_type"] == "code" {
                cell["outputs"] = json!([]);
                cell["execution_count"] = Value::Null;
            }
        }
        return Ok(serde_json::to_vec_pretty(&n)?);
    }
    let style_edits = body["style_edits"].as_array().cloned().unwrap_or_default();
    ensure!(style_edits.len() <= 1000, "单次最多1000项样式修改");
    if !style_edits.is_empty() {
        ensure!(
            matches!(ext.as_str(), "docx" | "pptx"),
            "此格式不支持文字run样式修改"
        );
        for change in &style_edits {
            ensure!(
                known.iter().any(|part| part["id"] == change["id"]),
                "样式文本身份不属于此产物"
            );
        }
    }
    let computed = if ext == "xlsx" && !replacements.is_empty() {
        spreadsheet::changed_view(original, &replacements)?
    } else {
        Vec::new()
    };
    let mut zip = archive(original)?;
    let mut output = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let members = selected_members(&mut zip, &ext)?;
    for n in 0..zip.len() {
        let name = zip.by_index(n)?.name()?.into_owned();
        if members.contains(&name)
            && (ext == "xlsx" && !computed.is_empty()
                || style_edits.iter().any(|change| {
                    change["id"]
                        .as_str()
                        .is_some_and(|id| id.starts_with(&format!("{name}#")))
                })
                || replacements
                    .keys()
                    .any(|id| id.starts_with(&format!("{name}#"))))
        {
            let xml = zip_text(&mut zip, &name)?;
            let mut changed = if ext == "xlsx" {
                spreadsheet::rewrite(
                    &xml,
                    &name,
                    &replacements,
                    computed
                        .iter()
                        .find(|sheet| sheet["id"] == name)
                        .and_then(|sheet| sheet["cells"].as_array())
                        .map(Vec::as_slice)
                        .unwrap_or(&[]),
                )?
            } else {
                replace_text_nodes(
                    &xml,
                    &name,
                    if ext == "docx" { "w:t" } else { "a:t" },
                    &replacements,
                )?
            };
            if !style_edits.is_empty() {
                changed = office::styles(&changed, &name, &ext, &style_edits)?;
            }
            output.start_file(
                name,
                zip::write::SimpleFileOptions::default()
                    .compression_method(zip::CompressionMethod::Deflated),
            )?;
            output.write_all(changed.as_bytes())?;
        } else {
            output.raw_copy_file(zip.by_index(n)?)?;
        }
    }
    let bytes = output.finish()?.into_inner();
    if let Some(operations) = body["operations"].as_array() {
        objects::apply(&bytes, &ext, operations)
    } else if ext == "xlsx" {
        objects::apply(&bytes, &ext, &[])
    } else {
        Ok(bytes)
    }
}
fn replace_text_nodes(
    xml: &str,
    member: &str,
    tag: &str,
    changes: &HashMap<String, String>,
) -> Result<String> {
    let mut reader = Reader::from_str(xml);
    let mut writer = Writer::new(Vec::new());
    let mut index = 0;
    let mut inside = false;
    let mut replacement = None;
    loop {
        let event = reader.read_event()?;
        match &event {
            Event::Start(e) if e.name().as_ref() == tag.as_bytes() => {
                inside = true;
                replacement = changes.get(&format!("{member}#{index}"));
                index += 1;
                if replacement.is_some() {
                    let attributes = e.attributes().collect::<std::result::Result<Vec<_>, _>>()?;
                    let mut start = e.to_owned();
                    start.clear_attributes();
                    for attribute in attributes {
                        if attribute.key.as_ref() != b"xml:space" {
                            start.push_attribute(attribute);
                        }
                    }
                    start.push_attribute(("xml:space", "preserve"));
                    writer.write_event(Event::Start(start))?;
                } else {
                    writer.write_event(event)?;
                }
                if let Some(s) = replacement {
                    writer.write_event(Event::Text(BytesText::new(s)))?;
                }
            }
            Event::End(e) if inside && e.name().as_ref() == tag.as_bytes() => {
                inside = false;
                replacement = None;
                writer.write_event(event)?;
            }
            Event::Text(_) | Event::CData(_) | Event::GeneralRef(_)
                if inside && replacement.is_some() => {}
            Event::DocType(_) => anyhow::bail!("Office XML不接受DTD"),
            Event::Eof => break,
            _ => writer.write_event(event)?,
        }
    }
    Ok(String::from_utf8(writer.into_inner())?)
}

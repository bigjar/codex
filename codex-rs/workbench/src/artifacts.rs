//! Scoped, versioned document previews. Package resources are never executed or fetched.
use crate::{Workbench, types::sha, workspace::Scope};
use anyhow::{Result, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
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

pub mod latex;
pub mod model_tools;
mod notebook;
pub mod objects;
mod office;
mod office_policy;
pub mod office_render;
pub mod revisions;
pub mod sessions;
mod shared_objects;
mod spreadsheet;
mod xml;
pub const FILE_LIMIT: usize = 5_000_000;
const TEXT_LIMIT: usize = 1_000_000;
const XML_LIMIT: usize = 8_000_000;
const PART_LIMIT: usize = 10_000;

pub fn supported(name: &str) -> bool {
    matches!(
        extension(name).as_str(),
        "pdf" | "docx" | "pptx" | "xlsx" | "csv" | "tsv" | "ipynb" | "tex" | "html" | "htm"
    )
}
fn extension(name: &str) -> String {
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
fn text(bytes: &[u8]) -> Result<&str> {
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

pub fn view(app: &Workbench, scope: &Scope, raw: &str) -> Result<Value> {
    let path = scope.path(app, raw)?;
    let bytes = read_file(&path)?;
    let mut result = parse(raw, &bytes)?;
    result["data"] = json!(STANDARD.encode(&bytes));
    result["path"] = json!(raw);
    result["root"] = json!(scope.root);
    Ok(result)
}
/// A separate response policy is required: srcDoc would inherit the privileged parent's CSP.
pub fn html_preview(app: &Workbench, scope: &Scope, query: &Value) -> Result<(String, String)> {
    let raw = query["path"]
        .as_str()
        .ok_or_else(|| anyhow::anyhow!("缺少预览路径"))?;
    let bytes = read_file(&scope.path(app, raw)?)?;
    ensure!(
        query["version"] == sha(&bytes),
        "预览来源已变化，请重新读取"
    );
    let source = if matches!(extension(raw).as_str(), "html" | "htm") {
        text(&bytes)?.to_owned()
    } else {
        ensure!(extension(raw) == "ipynb", "此文件没有HTML预览");
        let cell = query["cell"]
            .as_str()
            .and_then(|v| v.parse::<usize>().ok())
            .ok_or_else(|| anyhow::anyhow!("单元编号无效"))?;
        let output = query["output"]
            .as_str()
            .and_then(|v| v.parse::<usize>().ok())
            .ok_or_else(|| anyhow::anyhow!("输出编号无效"))?;
        let view = notebook::parse(&bytes)?;
        view["cells"][cell]["outputs"][output]["representations"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|r| r["mime"] == "text/html")
            .and_then(|r| r["text"].as_str())
            .ok_or_else(|| anyhow::anyhow!("HTML输出不存在"))?
            .to_owned()
    };
    let csp = "default-src 'none'; script-src 'unsafe-inline'; style-src 'unsafe-inline'; img-src data:; font-src data:; connect-src 'none'; frame-src 'none'; object-src 'none'; form-action 'none'; base-uri 'none'; sandbox allow-scripts";
    // Reads only the opaque preview's own DOM; results remain untrusted context.
    let bridge = r#"<script>(()=>{let last=null;document.addEventListener('pointerdown',e=>{if(e.isTrusted&&e.target instanceof Element)last=e.target},true);addEventListener('message',e=>{const d=e.data;if(e.source!==parent||!d||d.type!=='nexus:preview-selection'||typeof d.nonce!=='string'||d.nonce.length>80)return;try{const s=getSelection(),range=s&&s.rangeCount&&!s.isCollapsed?s.getRangeAt(0):null,el=(range?(s.anchorNode.nodeType===1?s.anchorNode:s.anchorNode.parentElement):last||document.activeElement||document.body);if(!el)return;let selector='';if(el.id&&globalThis.CSS&&CSS.escape)selector='#'+CSS.escape(el.id);else{let n=el,parts=[];for(let i=0;n&&n.nodeType===1&&i<8;i++,n=n.parentElement){let count=1,p=n;while((p=p.previousElementSibling))if(p.tagName===n.tagName)count++;parts.unshift(n.tagName.toLowerCase()+':nth-of-type('+count+')')}selector=parts.join(' > ')}const width=Math.max(1,innerWidth),height=Math.max(1,innerHeight),rects=Array.from(range?range.getClientRects():[el.getBoundingClientRect()]).slice(0,100).map(r=>({x:Math.max(0,Math.min(1,r.left/width)),y:Math.max(0,Math.min(1,r.top/height)),width:Math.max(0,Math.min(1,r.width/width)),height:Math.max(0,Math.min(1,r.height/height))}));parent.postMessage({type:'nexus:preview-selection-result',nonce:d.nonce,selection:{tag:el.tagName.toLowerCase().slice(0,32),selector:selector.slice(0,1000),selected_text:String(range?s.toString():el.innerText||el.textContent||'').slice(0,16000),rects,viewport:{width,height}}},'*')}catch{parent.postMessage({type:'nexus:preview-selection-result',nonce:d.nonce,error:'无法读取当前预览选区'},'*')}})})();</script>"#;
    let mut html = source;
    if let Some(index) = html.to_ascii_lowercase().find("</head>") {
        html.insert_str(index, bridge);
    } else {
        html.push_str(bridge);
    }
    Ok((html, csp.into()))
}
fn read_file(path: &Path) -> Result<Vec<u8>> {
    let file = std::fs::File::open(path)?;
    ensure!(
        file.metadata()?.is_file() && file.metadata()?.len() <= FILE_LIMIT as u64,
        "产物须是5 MB以内普通文件"
    );
    let mut b = Vec::new();
    file.take(FILE_LIMIT as u64 + 1).read_to_end(&mut b)?;
    ensure!(b.len() <= FILE_LIMIT, "产物超过5 MB");
    Ok(b)
}
fn reject_links(app: &Workbench, scope: &Scope, raw: &str) -> Result<()> {
    let (mut path, relative) = if let Some(raw) = raw.strip_prefix("@root/") {
        let (id, relative) = raw.split_once('/').unwrap_or((raw, "."));
        let folder = crate::workspace::project_roots::scoped(app, &scope.project, &scope.root)?
            .into_iter()
            .find(|f| f.id == id)
            .ok_or_else(|| anyhow::anyhow!("产物目录授权已变化"))?;
        (folder.path, relative)
    } else {
        (scope.root.clone(), raw)
    };
    for component in Path::new(relative).components() {
        path.push(component);
        ensure!(
            !std::fs::symlink_metadata(&path)?.is_symlink(),
            "产物保存不接受软链接"
        );
    }
    Ok(())
}
pub fn save(app: &Workbench, scope: &Scope, body: &Value) -> Result<Value> {
    scope.writable(app, body)?;
    let raw = body["path"]
        .as_str()
        .ok_or_else(|| anyhow::anyhow!("缺少产物路径"))?;
    let path = scope.path(app, raw)?;
    reject_links(app, scope, raw)?;
    let original = read_file(&path)?;
    ensure!(
        body["version"] == sha(&original),
        "产物已变化；保留草稿，重新读取后合并"
    );
    let bytes = edited(raw, &original, body)?;
    commit_bytes(app, scope, raw, &original, &bytes)?;
    view(app, scope, raw)
}
pub(super) fn commit_bytes(
    app: &Workbench,
    scope: &Scope,
    raw: &str,
    original: &[u8],
    bytes: &[u8],
) -> Result<()> {
    let path = scope.path(app, raw)?;
    reject_links(app, scope, raw)?;
    ensure!(bytes.len() <= FILE_LIMIT, "保存后的产物超过5 MB");
    let _ = parse(raw, bytes)?;
    revisions::remember(app, scope, raw, original, "before_save")?;
    revisions::remember(app, scope, raw, bytes, "prepared")?;
    let temp = path.with_file_name(format!(".workbench-artifact-{}", uuid::Uuid::new_v4()));
    let result = (|| -> Result<()> {
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temp)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        std::fs::set_permissions(&temp, std::fs::metadata(&path)?.permissions())?;
        ensure!(scope.path(app, raw)? == path, "产物路径变化");
        reject_links(app, scope, raw)?;
        ensure!(read_file(&path)? == original, "产物已变化；未覆盖外部修改");
        std::fs::rename(&temp, &path)?;
        Ok(())
    })();
    let _ = std::fs::remove_file(temp);
    result?;
    revisions::remember(app, scope, raw, bytes, "saved").map_err(|error| {
        anyhow::anyhow!("产物已写入，但版本回执未完成；请重新读取确认：{error}")
    })?;
    Ok(())
}
fn edited(name: &str, original: &[u8], body: &Value) -> Result<Vec<u8>> {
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
pub fn export(app: &Workbench, scope: &Scope, body: &Value) -> Result<Value> {
    scope.writable(app, body)?;
    let raw = body["path"]
        .as_str()
        .ok_or_else(|| anyhow::anyhow!("缺少产物路径"))?;
    let source = view(app, scope, raw)?;
    ensure!(
        source["version"] == body["version"],
        "产物已变化，请重新读取"
    );
    let target = body["target"]
        .as_str()
        .ok_or_else(|| anyhow::anyhow!("缺少导出路径"))?;
    ensure!(
        target.ends_with(".txt") || target.ends_with(".md"),
        "提取文本请导出为.txt或.md"
    );
    let path = scope.path(app, target)?;
    ensure!(
        !path.exists() && path.parent().is_some_and(Path::is_dir),
        "导出目标已存在或父目录不存在"
    );
    let mut text = source["content"].as_str().unwrap_or("").to_owned();
    if let Some(parts) = source["parts"].as_array() {
        for part in parts {
            text.push_str(part["label"].as_str().unwrap_or(""));
            text.push('\n');
            text.push_str(part["text"].as_str().unwrap_or(""));
            text.push_str("\n\n");
        }
    }
    ensure!(text.len() <= TEXT_LIMIT, "导出文本过大");
    let mut options = std::fs::OpenOptions::new();
    options.create_new(true).write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(&path)?;
    file.write_all(text.as_bytes())?;
    file.sync_all()?;
    Ok(json!({"path":target,"root":scope.root,"version":sha(text.as_bytes()),"bytes":text.len()}))
}

/// Recalculate a draft without writing the project. Its optimistic source version stays unchanged.
pub fn calculate(app: &Workbench, scope: &Scope, body: &Value) -> Result<Value> {
    ensure!(body["root"] == json!(scope.root), "工作目录已变化");
    let raw = body["path"]
        .as_str()
        .ok_or_else(|| anyhow::anyhow!("缺少表格路径"))?;
    ensure!(
        matches!(extension(raw).as_str(), "xlsx" | "csv" | "tsv"),
        "仅表格可计算公式"
    );
    let original = read_file(&scope.path(app, raw)?)?;
    ensure!(
        body["version"] == sha(&original),
        "表格来源已变化；保留草稿后重新核对"
    );
    let bytes = edited(raw, &original, body)?;
    let mut result = parse(raw, &bytes)?;
    result["version"] = json!(sha(&original));
    result["path"] = json!(raw);
    result["root"] = json!(scope.root);
    result["data"] = json!(STANDARD.encode(&original));
    Ok(result)
}

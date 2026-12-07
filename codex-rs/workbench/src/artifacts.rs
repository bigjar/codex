//! Scoped, versioned document previews and host filesystem adapters.
//!
//! Pure format parsing/editing engines live in `codex-workbench-artifacts`.
use crate::{Workbench, types::sha, workspace::Scope};
use anyhow::{Result, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde_json::{Value, json};
use std::{
    io::{Read, Write},
    path::Path,
};

pub use codex_workbench_artifacts::{
    FILE_LIMIT, TEXT_LIMIT, csv_rows, edited, extension, mime, notebook, objects, office,
    office_policy, office_table_check, parse, shared_objects, spreadsheet, supported, text, xml,
};

pub mod latex;
pub mod model_tools;
pub mod office_render;
pub mod revisions;
pub mod sessions;
pub(crate) mod verification;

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

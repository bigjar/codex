//! Version-bound OOXML operations. Only package-local resources are read or written.
use super::{
    archive, spreadsheet,
    xml::{self, Item, Node},
    zip_text,
};
use anyhow::{Result, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    io::{Cursor, Read, Write},
    path::Path,
};
const REL: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships/";
const PKG_REL: &str = "http://schemas.openxmlformats.org/package/2006/relationships";
const A: &str = "http://schemas.openxmlformats.org/drawingml/2006/main";
const P: &str = "http://schemas.openxmlformats.org/presentationml/2006/main";
const S: &str = "http://schemas.openxmlformats.org/spreadsheetml/2006/main";
const C: &str = "http://schemas.openxmlformats.org/drawingml/2006/chart";
mod ppt_geometry;
mod ppt_table;
type Package = BTreeMap<String, Vec<u8>>;
fn node(name: &str, attrs: &[(&str, String)]) -> Node {
    let mut n = Node::new(name);
    for (k, v) in attrs {
        n.attrs.insert((*k).into(), v.clone());
    }
    n
}
fn push(parent: &mut Node, child: Node) {
    parent.children.push(Item::Element(child));
}
fn text_node(name: &str, text: &str) -> Node {
    let mut n = Node::new(name);
    n.set_text(text.into());
    n
}
fn root_mut<'a>(doc: &'a mut Node, name: &str) -> Result<&'a mut Node> {
    doc.child_mut(name)
        .ok_or_else(|| anyhow::anyhow!("Office缺少{name}"))
}
fn read(pkg: &Package, name: &str) -> Result<Node> {
    let bytes = pkg
        .get(name)
        .ok_or_else(|| anyhow::anyhow!("Office成员不存在: {name}"))?;
    ensure!(bytes.len() <= super::XML_LIMIT, "XML过大");
    xml::parse(std::str::from_utf8(bytes)?)
}
fn write(pkg: &mut Package, name: &str, tree: &Node) -> Result<()> {
    let mut tree = tree.clone();
    if let Some(root) = tree.children_mut().next() {
        if name == "xl/workbook.xml"
            || name == "xl/styles.xml"
            || (name.starts_with("xl/worksheets/") && name.ends_with(".xml"))
        {
            root.attrs.insert("xmlns".into(), S.into());
        }
        if name.starts_with("ppt/slides/")
            || name.starts_with("ppt/notesSlides/")
            || name == "ppt/presentation.xml"
        {
            root.attrs.insert("xmlns:p".into(), P.into());
            root.attrs.insert("xmlns:a".into(), A.into());
            root.attrs
                .insert("xmlns:r".into(), REL.trim_end_matches('/').into());
        }
        if name == "word/document.xml" {
            root.attrs.insert(
                "xmlns:w".into(),
                "http://schemas.openxmlformats.org/wordprocessingml/2006/main".into(),
            );
        }
    }
    pkg.insert(name.into(), xml::render(&tree)?.into_bytes());
    Ok(())
}
fn remove_content_type(pkg: &mut Package, member: &str) -> Result<()> {
    let mut t = read(pkg, "[Content_Types].xml")?;
    let name = format!("/{member}");
    root_mut(&mut t, "Types")?
        .children
        .retain(|n| !matches!(n,Item::Element(n)if n.attr("PartName")==name));
    write(pkg, "[Content_Types].xml", &t)
}
fn load(bytes: &[u8]) -> Result<Package> {
    let mut z = archive(bytes)?;
    let mut p = Package::new();
    for i in 0..z.len() {
        let mut f = z.by_index(i)?;
        let name = f.name()?.into_owned();
        if name.ends_with('/') {
            continue;
        }
        ensure!(!p.contains_key(&name), "Office成员重名");
        let mut b = Vec::new();
        f.read_to_end(&mut b)?;
        p.insert(name, b);
    }
    Ok(p)
}
fn finish(pkg: Package) -> Result<Vec<u8>> {
    ensure!(pkg.len() <= 3000, "Office成员过多");
    let mut z = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for (n, b) in pkg {
        z.start_file(
            n,
            zip::write::SimpleFileOptions::default()
                .compression_method(zip::CompressionMethod::Deflated),
        )?;
        z.write_all(&b)?;
    }
    let bytes = z.finish()?.into_inner();
    ensure!(bytes.len() <= super::FILE_LIMIT, "保存后的产物超过5 MB");
    Ok(bytes)
}
fn rel_path(owner: &str) -> String {
    let (dir, file) = owner.rsplit_once('/').unwrap_or(("", owner));
    format!("{dir}/_rels/{file}.rels")
}
fn rels(pkg: &Package, owner: &str) -> Result<Node> {
    if pkg.contains_key(&rel_path(owner)) {
        read(pkg, &rel_path(owner))
    } else {
        xml::parse(&format!("<Relationships xmlns=\"{PKG_REL}\"/>"))
    }
}
pub(super) fn target(owner: &str, raw: &str) -> Result<String> {
    ensure!(
        !raw.contains(['\\', '\0', ':', '?', '#']),
        "Office资源路径无效"
    );
    let joined = if raw.starts_with('/') {
        raw.trim_start_matches('/').into()
    } else {
        format!(
            "{}/{}",
            owner.rsplit_once('/').map(|v| v.0).unwrap_or(""),
            raw
        )
    };
    let mut parts = Vec::new();
    for p in joined.split('/') {
        match p {
            "" | "." => {}
            ".." => {
                ensure!(parts.pop().is_some(), "Office资源越界");
            }
            v => parts.push(v),
        }
    }
    Ok(parts.join("/"))
}
fn relationship(pkg: &Package, owner: &str, rid: &str) -> Result<String> {
    let t = rels(pkg, owner)?;
    let mut entries = Vec::new();
    t.descendants("Relationship", &mut entries);
    let r = entries
        .iter()
        .find(|r| r.attr("Id") == rid && r.attr("TargetMode") != "External")
        .ok_or_else(|| anyhow::anyhow!("缺少本地资源关系"))?;
    target(owner, r.attr("Target"))
}
fn add_rel(pkg: &mut Package, owner: &str, kind: &str, raw: &str) -> Result<String> {
    let mut t = rels(pkg, owner)?;
    let r = root_mut(&mut t, "Relationships")?;
    let mut n = 1;
    while r.children().any(|e| e.attr("Id") == format!("rIdWB{n}")) {
        n += 1;
    }
    let id = format!("rIdWB{n}");
    push(
        r,
        node(
            "Relationship",
            &[
                ("Id", id.clone()),
                ("Type", format!("{REL}{kind}")),
                ("Target", raw.into()),
            ],
        ),
    );
    write(pkg, &rel_path(owner), &t)?;
    Ok(id)
}
fn remove_rel(pkg: &mut Package, owner: &str, rid: &str) -> Result<()> {
    let mut t = rels(pkg, owner)?;
    root_mut(&mut t, "Relationships")?
        .children
        .retain(|v| !matches!(v,Item::Element(n)if n.attr("Id")==rid));
    write(pkg, &rel_path(owner), &t)
}
fn content_type(pkg: &mut Package, member: &str, kind: &str) -> Result<()> {
    let mut t = read(pkg, "[Content_Types].xml")?;
    let r = root_mut(&mut t, "Types")?;
    let name = format!("/{member}");
    if !r.children().any(|n| n.attr("PartName") == name) {
        push(
            r,
            node(
                "Override",
                &[("PartName", name), ("ContentType", kind.into())],
            ),
        );
    }
    write(pkg, "[Content_Types].xml", &t)
}
fn next_member(pkg: &Package, prefix: &str, suffix: &str) -> String {
    let mut n = 1;
    loop {
        let name = format!("{prefix}{n}{suffix}");
        if !pkg.contains_key(&name) {
            return name;
        }
        n += 1;
    }
}
fn field<'a>(v: &'a Value, key: &str) -> Result<&'a str> {
    v[key]
        .as_str()
        .filter(|s| !s.contains('\0') && s.len() <= 3_000_000)
        .ok_or_else(|| anyhow::anyhow!("操作缺少有效{key}"))
}
fn member<'a>(op: &'a Value, key: &str, prefix: &str) -> Result<&'a str> {
    let n = field(op, key)?;
    ensure!(
        n.starts_with(prefix) && n.ends_with(".xml") && !n.contains("..") && !n.contains("/_rels/"),
        "对象成员身份无效"
    );
    Ok(n)
}
fn sheet_name(value: &str) -> Result<()> {
    ensure!(
        !value.is_empty()
            && value.trim() == value
            && value.chars().count() <= 31
            && !value.contains(['[', ']', ':', '*', '?', '/', '\\'])
            && !value.starts_with('\'')
            && !value.ends_with('\''),
        "工作表名称无效（1–31字符，不能含[]:*?/\\）"
    );
    Ok(())
}
fn quoted_sheet(name: &str) -> String {
    format!("'{}'!", name.replace('\'', "''"))
}
fn map_references(formula: &str, old: &str, new: Option<&str>) -> String {
    let chars = formula.chars().collect::<Vec<_>>();
    let mut out = String::new();
    let mut i = 0;
    while i < chars.len() {
        if chars[i] == '"' {
            out.push(chars[i]);
            i += 1;
            while i < chars.len() {
                let c = chars[i];
                out.push(c);
                i += 1;
                if c == '"' {
                    if i < chars.len() && chars[i] == '"' {
                        out.push('"');
                        i += 1;
                    } else {
                        break;
                    }
                }
            }
            continue;
        }
        let start = i;
        let mut name = String::new();
        if chars[i] == '\'' {
            i += 1;
            while i < chars.len() {
                let c = chars[i];
                i += 1;
                if c == '\'' {
                    if i < chars.len() && chars[i] == '\'' {
                        name.push('\'');
                        i += 1;
                    } else {
                        break;
                    }
                } else {
                    name.push(c)
                }
            }
        } else if chars[i].is_alphabetic() || chars[i] == '_' {
            while i < chars.len() && (chars[i].is_alphanumeric() || matches!(chars[i], '_' | '.')) {
                name.push(chars[i]);
                i += 1;
            }
        } else {
            out.push(chars[i]);
            i += 1;
            continue;
        }
        if i < chars.len() && chars[i] == '!' && name.to_lowercase() == old.to_lowercase() {
            out.push_str(&new.map(quoted_sheet).unwrap_or_else(|| "#REF!".into()));
            i += 1;
        } else {
            out.extend(chars[start..i].iter());
        }
    }
    out
}
fn update_references(pkg: &mut Package, old: &str, new: Option<&str>) -> Result<()> {
    let names = pkg
        .keys()
        .filter(|n| n.starts_with("xl/") && n.ends_with(".xml"))
        .cloned()
        .collect::<Vec<_>>();
    for name in names {
        let mut tree = read(pkg, &name)?;
        fn walk(n: &mut Node, old: &str, new: Option<&str>) {
            if matches!(n.local(), "f" | "definedName") {
                n.set_text(map_references(&n.text(), old, new));
            } else {
                for c in n.children_mut() {
                    walk(c, old, new)
                }
            }
        }
        walk(&mut tree, old, new);
        write(pkg, &name, &tree)?;
    }
    Ok(())
}
fn xlsx_sheet(pkg: &mut Package, op: &Value) -> Result<()> {
    let kind = field(op, "kind")?;
    let owner = "xl/workbook.xml";
    let mut book = read(pkg, owner)?;
    let sheets = root_mut(&mut book, "workbook")?.ensure_child("sheets")?;
    if kind == "add_sheet" {
        let name = field(op, "name")?;
        sheet_name(name)?;
        ensure!(
            !sheets
                .children()
                .any(|s| s.attr("name").to_lowercase() == name.to_lowercase()),
            "工作表名称重复"
        );
        ensure!(sheets.children().count() < 50, "工作簿最多50张工作表");
        let file = next_member(pkg, "xl/worksheets/sheet", ".xml");
        let rid = add_rel(
            pkg,
            owner,
            "worksheet",
            file.strip_prefix("xl/").unwrap_or(&file),
        )?;
        let id = sheets
            .children()
            .filter_map(|s| s.attr("sheetId").parse::<u32>().ok())
            .max()
            .unwrap_or(0)
            .checked_add(1)
            .ok_or_else(|| anyhow::anyhow!("工作表ID已耗尽"))?;
        push(
            sheets,
            node(
                "sheet",
                &[
                    ("name", name.into()),
                    ("sheetId", id.to_string()),
                    ("r:id", rid),
                ],
            ),
        );
        pkg.insert(
            file.clone(),
            format!("<worksheet xmlns=\"{S}\"><sheetData/></worksheet>").into_bytes(),
        );
        content_type(
            pkg,
            &file,
            "application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml",
        )?;
    } else {
        let id = member(op, "sheet", "xl/worksheets/sheet")?;
        let entry = sheets
            .children()
            .find(|s| relationship(pkg, owner, s.attr("r:id")).is_ok_and(|p| p == id))
            .cloned()
            .ok_or_else(|| anyhow::anyhow!("工作表不存在"))?;
        let rid = entry.attr("r:id").to_owned();
        let old = entry.attr("name").to_owned();
        if kind == "rename_sheet" {
            let name = field(op, "name")?;
            sheet_name(name)?;
            ensure!(
                !sheets.children().any(|s| s.attr("r:id") != rid
                    && s.attr("name").to_lowercase() == name.to_lowercase()),
                "工作表名称重复"
            );
            for s in sheets.children_mut() {
                if s.attr("r:id") == rid {
                    s.attrs.insert("name".into(), name.into());
                }
            }
            write(pkg, owner, &book)?;
            update_references(pkg, &old, Some(name))?;
            return Ok(());
        }
        if kind == "delete_sheet" {
            ensure!(sheets.children().count() > 1, "至少保留一张工作表");
            sheets
                .children
                .retain(|v| !matches!(v,Item::Element(n)if n.attr("r:id")==rid));
            remove_rel(pkg, owner, &rid)?;
            pkg.remove(id);
            pkg.remove(&rel_path(id));
            remove_content_type(pkg, id)?;
            write(pkg, owner, &book)?;
            update_references(pkg, &old, None)?;
            return Ok(());
        }
        anyhow::bail!("未知工作表操作");
    }
    root_mut(&mut book, "workbook")?
        .attrs
        .insert("xmlns:r".into(), REL.trim_end_matches('/').into());
    write(pkg, owner, &book)
}
fn valid_color(value: &str) -> Result<String> {
    let v = value.trim_start_matches('#');
    ensure!(
        v.len() == 6 && v.bytes().all(|v| v.is_ascii_hexdigit()),
        "颜色须为RGB"
    );
    Ok(v.to_ascii_uppercase())
}
fn range(value: &str) -> Result<(i32, i32, i32, i32)> {
    let (a, b) = value.split_once(':').unwrap_or((value, value));
    let (a, b) = (spreadsheet::coordinate(a)?, spreadsheet::coordinate(b)?);
    ensure!(
        a.0 <= b.0 && a.1 <= b.1 && (b.0 - a.0 + 1) * (b.1 - a.1 + 1) <= 10_000,
        "范围无效或超过10000格"
    );
    Ok((a.0, a.1, b.0, b.1))
}
fn cell_style(pkg: &mut Package, op: &Value) -> Result<()> {
    let file = member(op, "sheet", "xl/worksheets/sheet")?;
    let (r1, c1, r2, c2) = range(field(op, "range")?)?;
    let style = op["style"]
        .as_object()
        .ok_or_else(|| anyhow::anyhow!("缺少样式"))?;
    ensure!(style.len() <= 8, "样式过多");
    for (k, v) in style {
        match k.as_str() {
            "bold" | "italic" | "underline" => ensure!(v.is_boolean(), "格式须为布尔"),
            "font_size" => ensure!(
                v.as_f64().is_some_and(|v| (6.0..=100.0).contains(&v)),
                "字号6–100"
            ),
            "font_family" => ensure!(
                v.as_str().is_some_and(|s| !s.is_empty()
                    && s.len() <= 100
                    && !s.contains(['\0', '\n', '\r'])),
                "字体无效"
            ),
            "color" | "fill" => {
                valid_color(v.as_str().unwrap_or(""))?;
            }
            "align" => ensure!(
                matches!(v.as_str(), Some("left" | "center" | "right")),
                "对齐无效"
            ),
            _ => anyhow::bail!("未知格式{k}"),
        }
    }
    if !pkg.contains_key("xl/styles.xml") {
        pkg.insert("xl/styles.xml".into(),format!("<styleSheet xmlns=\"{S}\"><fonts count=\"1\"><font><sz val=\"11\"/><name val=\"Calibri\"/></font></fonts><fills count=\"2\"><fill><patternFill patternType=\"none\"/></fill><fill><patternFill patternType=\"gray125\"/></fill></fills><borders count=\"1\"><border/></borders><cellStyleXfs count=\"1\"><xf/></cellStyleXfs><cellXfs count=\"1\"><xf fontId=\"0\" fillId=\"0\" borderId=\"0\" numFmtId=\"0\"/></cellXfs></styleSheet>").into_bytes());
        add_rel(pkg, "xl/workbook.xml", "styles", "styles.xml")?;
        content_type(
            pkg,
            "xl/styles.xml",
            "application/vnd.openxmlformats-officedocument.spreadsheetml.styles+xml",
        )?;
    }
    let mut styles = read(pkg, "xl/styles.xml")?;
    let st = root_mut(&mut styles, "styleSheet")?;
    let mut sheet = read(pkg, file)?;
    let data = root_mut(&mut sheet, "worksheet")?.ensure_child("sheetData")?;
    let mut style_cache = BTreeMap::<usize, usize>::new();
    for row in r1..=r2 {
        if !data
            .children()
            .any(|n| n.local() == "row" && n.attr("r") == row.to_string())
        {
            push(data, node("row", &[("r", row.to_string())]));
        }
        let row_node = data
            .children_mut()
            .find(|n| n.local() == "row" && n.attr("r") == row.to_string())
            .ok_or_else(|| anyhow::anyhow!("行缺失"))?;
        for col in c1..=c2 {
            let address = spreadsheet::address(row, col);
            if !row_node
                .children()
                .any(|n| n.local() == "c" && n.attr("r") == address)
            {
                push(row_node, node("c", &[("r", address.clone())]));
            }
            let cell = row_node
                .children_mut()
                .find(|n| n.local() == "c" && n.attr("r") == address)
                .ok_or_else(|| anyhow::anyhow!("单元格缺失"))?;
            let prior = cell.attr("s").parse::<usize>().unwrap_or(0);
            if let Some(index) = style_cache.get(&prior) {
                cell.attrs.insert("s".into(), index.to_string());
                continue;
            }
            let mut xf = st
                .child("cellXfs")
                .and_then(|n| n.children().nth(prior))
                .cloned()
                .unwrap_or_else(|| Node::new("xf"));
            let mut font = st
                .child("fonts")
                .and_then(|n| n.children().nth(xf.attr("fontId").parse().unwrap_or(0)))
                .cloned()
                .unwrap_or_else(|| Node::new("font"));
            for (k, tag) in [("bold", "b"), ("italic", "i"), ("underline", "u")] {
                if let Some(v) = op["style"][k].as_bool() {
                    font.remove_children(&[tag]);
                    if v {
                        push(&mut font, Node::new(tag));
                    }
                }
            }
            for (k, tag, attr) in [
                ("font_size", "sz", "val"),
                ("font_family", "name", "val"),
                ("color", "color", "rgb"),
            ] {
                if let Some(v) = style.get(k) {
                    font.remove_children(&[tag]);
                    let value = if k == "color" {
                        format!("FF{}", valid_color(v.as_str().unwrap_or(""))?)
                    } else {
                        v.as_str()
                            .map(str::to_owned)
                            .unwrap_or_else(|| v.to_string())
                    };
                    push(&mut font, node(tag, &[(attr, value)]));
                }
            }
            let fonts = st.ensure_child("fonts")?;
            let found = {
                fonts
                    .children()
                    .position(|n| xml::render(n).ok() == xml::render(&font).ok())
            };
            let font_id = if let Some(i) = found {
                i
            } else {
                let i = fonts.children().count();
                push(fonts, font);
                i
            };
            fonts
                .attrs
                .insert("count".into(), fonts.children().count().to_string());
            xf.attrs.insert("fontId".into(), font_id.to_string());
            xf.attrs.insert("applyFont".into(), "1".into());
            if let Some(v) = op["style"]["fill"].as_str() {
                let mut fill = Node::new("fill");
                let mut pattern = node("patternFill", &[("patternType", "solid".into())]);
                push(
                    &mut pattern,
                    node("fgColor", &[("rgb", format!("FF{}", valid_color(v)?))]),
                );
                push(&mut pattern, node("bgColor", &[("indexed", "64".into())]));
                push(&mut fill, pattern);
                let fills = st.ensure_child("fills")?;
                let found = {
                    fills
                        .children()
                        .position(|n| xml::render(n).ok() == xml::render(&fill).ok())
                };
                let i = if let Some(i) = found {
                    i
                } else {
                    let i = fills.children().count();
                    push(fills, fill);
                    i
                };
                fills
                    .attrs
                    .insert("count".into(), fills.children().count().to_string());
                xf.attrs.insert("fillId".into(), i.to_string());
                xf.attrs.insert("applyFill".into(), "1".into());
            }
            if let Some(v) = op["style"]["align"].as_str() {
                xf.ensure_child("alignment")?
                    .attrs
                    .insert("horizontal".into(), v.into());
                xf.attrs.insert("applyAlignment".into(), "1".into());
            }
            let xfs = st.ensure_child("cellXfs")?;
            ensure!(xfs.children().count() < 4096, "工作簿格式超过4096项");
            let found = {
                xfs.children()
                    .position(|n| xml::render(n).ok() == xml::render(&xf).ok())
            };
            let index = if let Some(i) = found {
                i
            } else {
                let i = xfs.children().count();
                push(xfs, xf);
                i
            };
            xfs.attrs
                .insert("count".into(), xfs.children().count().to_string());
            cell.attrs.insert("s".into(), index.to_string());
            style_cache.insert(prior, index);
        }
        row_node.children.sort_by_key(|v| {
            if let Item::Element(n) = v {
                spreadsheet::coordinate(n.attr("r"))
                    .map(|v| v.1)
                    .unwrap_or(0)
            } else {
                0
            }
        });
    }
    data.children.sort_by_key(|v| {
        if let Item::Element(n) = v {
            n.attr("r").parse::<i32>().unwrap_or(0)
        } else {
            0
        }
    });
    write(pkg, "xl/styles.xml", &styles)?;
    write(pkg, file, &sheet)
}
pub fn validate_image(bytes: &[u8]) -> Result<&'static str> {
    ensure!(bytes.len() <= 2_000_000, "图片最多2MB");
    let format = image::guess_format(bytes)?;
    ensure!(
        matches!(format, image::ImageFormat::Png | image::ImageFormat::Jpeg),
        "仅支持PNG/JPEG图片"
    );
    let mut reader = image::ImageReader::with_format(Cursor::new(bytes), format);
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(8192);
    limits.max_image_height = Some(8192);
    limits.max_alloc = Some(64_000_000);
    reader.limits(limits);
    let image = reader.decode()?;
    ensure!(
        u64::from(image.width()) * u64::from(image.height()) <= 16_000_000,
        "图片像素过多"
    );
    Ok(if format == image::ImageFormat::Png {
        "png"
    } else {
        "jpg"
    })
}
fn bbox(op: &Value) -> Result<(i64, i64, i64, i64)> {
    let v = &op["bbox"];
    let mut out = Vec::new();
    for (key, default) in [
        ("x", 40.0),
        ("y", 40.0),
        ("width", 400.0),
        ("height", 240.0),
    ] {
        let n = v[key].as_f64().unwrap_or(default);
        ensure!(
            n.is_finite()
                && (0.0..=10_000.0).contains(&n)
                && (!matches!(key, "width" | "height") || n >= 1.0),
            "对象位置/尺寸无效"
        );
        out.push((n * 9525.0).round() as i64);
    }
    Ok((out[0], out[1], out[2], out[3]))
}
fn transform(op: &Value) -> Result<Node> {
    let (x, y, w, h) = bbox(op)?;
    let mut n = Node::new("a:xfrm");
    push(
        &mut n,
        node("a:off", &[("x", x.to_string()), ("y", y.to_string())]),
    );
    push(
        &mut n,
        node("a:ext", &[("cx", w.to_string()), ("cy", h.to_string())]),
    );
    Ok(n)
}
fn next_object(tree: &Node) -> Result<u32> {
    let mut nodes = Vec::new();
    tree.descendants("cNvPr", &mut nodes);
    tree.descendants("docPr", &mut nodes);
    nodes
        .iter()
        .filter_map(|n| n.attr("id").parse::<u32>().ok())
        .max()
        .unwrap_or(0)
        .checked_add(1)
        .ok_or_else(|| anyhow::anyhow!("对象ID已耗尽"))
}
fn find_object_mut<'a>(tree: &'a mut Node, id: &str) -> Option<&'a mut Node> {
    if matches!(tree.local(), "sp" | "pic" | "graphicFrame") && ppt_geometry::id(tree) == id {
        return Some(tree);
    }
    for c in tree.children_mut() {
        if let Some(n) = find_object_mut(c, id) {
            return Some(n);
        }
    }
    None
}
fn shape_tree(tree: &mut Node) -> Result<&mut Node> {
    root_mut(tree, "sld")?
        .ensure_child("p:cSld")?
        .ensure_child("p:spTree")
}
fn textbox(id: u32, text: &str, op: &Value) -> Result<Node> {
    let mut s = Node::new("p:sp");
    let mut nv = Node::new("p:nvSpPr");
    push(
        &mut nv,
        node(
            "p:cNvPr",
            &[("id", id.to_string()), ("name", format!("Text {id}"))],
        ),
    );
    push(&mut nv, node("p:cNvSpPr", &[("txBox", "1".into())]));
    push(&mut nv, Node::new("p:nvPr"));
    push(&mut s, nv);
    let mut props = Node::new("p:spPr");
    push(&mut props, transform(op)?);
    let mut geom = node("a:prstGeom", &[("prst", "rect".into())]);
    push(&mut geom, Node::new("a:avLst"));
    push(&mut props, geom);
    push(&mut s, props);
    let mut tx = Node::new("p:txBody");
    push(&mut tx, Node::new("a:bodyPr"));
    push(&mut tx, Node::new("a:lstStyle"));
    for line in text.split('\n') {
        let mut p = Node::new("a:p");
        let mut r = Node::new("a:r");
        push(
            &mut r,
            node("a:rPr", &[("lang", "zh-CN".into()), ("sz", "2400".into())]),
        );
        push(&mut r, text_node("a:t", line));
        push(&mut p, r);
        push(&mut tx, p);
    }
    push(&mut s, tx);
    Ok(s)
}
fn graphic_frame(id: u32, name: &str, op: &Value, data: Node) -> Result<Node> {
    let mut gf = Node::new("p:graphicFrame");
    let mut nv = Node::new("p:nvGraphicFramePr");
    push(
        &mut nv,
        node(
            "p:cNvPr",
            &[("id", id.to_string()), ("name", name.to_owned())],
        ),
    );
    push(&mut nv, Node::new("p:cNvGraphicFramePr"));
    push(&mut nv, Node::new("p:nvPr"));
    push(&mut gf, nv);
    let mut xfrm = transform(op)?;
    xfrm.name = "p:xfrm".into();
    push(&mut gf, xfrm);
    let mut graphic = Node::new("a:graphic");
    push(&mut graphic, data);
    push(&mut gf, graphic);
    Ok(gf)
}

fn xml_text_valid(s: &str) -> bool {
    s.chars().all(|c| matches!(c, '\t' | '\n' | '\r' | '\u{20}'..='\u{d7ff}' | '\u{e000}'..='\u{fffd}' | '\u{10000}'..='\u{10ffff}'))
}

/// Build editable slides from a neutral 16:9 master and blank layout. The
/// embedded OOXML package contains no sample slides, media or document metadata.
pub fn create_presentation(slides: &Value) -> Result<Vec<u8>> {
    let slides = slides
        .as_array()
        .filter(|list| (1..=200).contains(&list.len()))
        .ok_or_else(|| anyhow::anyhow!("演示文稿需要 1–200 页"))?;
    let mut pkg = load(include_bytes!("objects/blank-presentation.pptx"))?;
    for slide in slides {
        let title = field(slide, "title")?;
        let body = field(slide, "body")?;
        ensure!(
            title.chars().count() <= 200 && body.chars().count() <= 4000,
            "幻灯片文字过长"
        );
        ensure!(
            xml_text_valid(title) && xml_text_valid(body),
            "幻灯片含非法 XML 字符"
        );
        let mut op = json!({"kind":"add_slide","template":"title-body","title":title,"body":body});
        if let Some(table) = slide.get("table") {
            op["table"] = table.clone();
        }
        ppt_slide(&mut pkg, &op)?;
    }
    finish(pkg)
}

fn ppt_slide(pkg: &mut Package, op: &Value) -> Result<()> {
    let kind = field(op, "kind")?;
    let owner = "ppt/presentation.xml";
    let mut pres = read(pkg, owner)?;
    let list = root_mut(&mut pres, "presentation")?.ensure_child("p:sldIdLst")?;
    if kind == "add_slide" {
        ensure!(list.children().count() < 200, "最多200张幻灯片");
        let file = next_member(pkg, "ppt/slides/slide", ".xml");
        let rid = add_rel(
            pkg,
            owner,
            "slide",
            file.strip_prefix("ppt/").unwrap_or(&file),
        )?;
        let id = list
            .children()
            .filter_map(|n| n.attr("id").parse::<u32>().ok())
            .max()
            .unwrap_or(255)
            .checked_add(1)
            .ok_or_else(|| anyhow::anyhow!("幻灯片ID已耗尽"))?;
        push(
            list,
            node("p:sldId", &[("id", id.to_string()), ("r:id", rid)]),
        );
        let mut tree = xml::parse(&format!(
            "<p:sld xmlns:p=\"{P}\" xmlns:a=\"{A}\" xmlns:r=\"{}\"><p:cSld><p:spTree><p:nvGrpSpPr><p:cNvPr id=\"1\" name=\"\"/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr/></p:spTree></p:cSld><p:clrMapOvr><a:masterClrMapping/></p:clrMapOvr></p:sld>",
            REL.trim_end_matches('/')
        ))?;
        let template = op["template"].as_str().unwrap_or("blank");
        ensure!(
            matches!(template, "blank" | "title" | "title-body" | "two-column"),
            "未知幻灯片版式"
        );
        ensure!(
            op.get("table").is_none() || template == "title-body",
            "原生表格需要标题正文布局"
        );
        if template != "blank" {
            push(
                shape_tree(&mut tree)?,
                textbox(
                    2,
                    op["title"].as_str().unwrap_or("标题"),
                    &json!({"bbox":{"x":40,"y":30,"width":840,"height":80}}),
                )?,
            );
            let table = op.get("table");
            let body = op["body"].as_str().unwrap_or("正文");
            if (template == "title-body" || template == "two-column")
                && (table.is_none() || !body.is_empty())
            {
                push(
                    shape_tree(&mut tree)?,
                    textbox(
                        3,
                        body,
                        &json!({"bbox":{"x":40,"y":if table.is_some(){110}else{140},"width":if template=="two-column"{400}else{840},"height":if table.is_some(){65}else{320}}}),
                    )?,
                );
            }
            if let Some(table) = table {
                let frame = ppt_table::create(table, !body.is_empty())?;
                push(shape_tree(&mut tree)?, frame);
            }
            if template == "two-column" {
                push(
                    shape_tree(&mut tree)?,
                    textbox(
                        4,
                        "正文",
                        &json!({"bbox":{"x":480,"y":140,"width":400,"height":320}}),
                    )?,
                );
            }
        }
        write(pkg, &file, &tree)?;
        if let Some(layout) = pkg
            .keys()
            .find(|n| {
                n.starts_with("ppt/slideLayouts/") && n.ends_with(".xml") && !n.contains("/_rels/")
            })
            .cloned()
        {
            add_rel(
                pkg,
                &file,
                "slideLayout",
                &format!(
                    "../slideLayouts/{}",
                    Path::new(&layout)
                        .file_name()
                        .and_then(|v| v.to_str())
                        .unwrap_or("slideLayout1.xml")
                ),
            )?;
        }
        content_type(
            pkg,
            &file,
            "application/vnd.openxmlformats-officedocument.presentationml.slide+xml",
        )?;
    } else {
        let file = member(op, "slide", "ppt/slides/slide")?;
        let index=list.children.iter().position(|v|matches!(v,Item::Element(n)if relationship(pkg,owner,n.attr("r:id")).is_ok_and(|p|p==file))).ok_or_else(||anyhow::anyhow!("幻灯片不存在"))?;
        if kind == "delete_slide" {
            ensure!(list.children().count() > 1, "至少保留一张幻灯片");
            let rid = if let Item::Element(n) = &list.children[index] {
                n.attr("r:id").to_owned()
            } else {
                String::new()
            };
            list.children.remove(index);
            remove_rel(pkg, owner, &rid)?;
            pkg.remove(file);
            pkg.remove(&rel_path(file));
            remove_content_type(pkg, file)?;
        } else {
            let to = op["index"]
                .as_u64()
                .ok_or_else(|| anyhow::anyhow!("缺少目标index"))? as usize;
            ensure!(to < list.children().count(), "幻灯片位置越界");
            let item = list.children.remove(index);
            let mut elements = list
                .children
                .iter()
                .filter(|v| matches!(v, Item::Element(_)))
                .cloned()
                .collect::<Vec<_>>();
            elements.insert(to, item);
            list.children = elements;
        }
    }
    root_mut(&mut pres, "presentation")?
        .attrs
        .insert("xmlns:r".into(), REL.trim_end_matches('/').into());
    write(pkg, owner, &pres)
}
fn relative(owner: &str, to: &str) -> String {
    let mut from = owner.split('/').collect::<Vec<_>>();
    from.pop();
    let target = to.split('/').collect::<Vec<_>>();
    let common = from.iter().zip(&target).take_while(|(a, b)| a == b).count();
    std::iter::repeat_n("..", from.len() - common)
        .chain(target[common..].iter().copied())
        .collect::<Vec<_>>()
        .join("/")
}
fn import_slides(pkg: &mut Package, op: &Value) -> Result<()> {
    let bytes = STANDARD.decode(field(op, "data")?)?;
    ensure!(bytes.len() <= 2_000_000, "模板文件最多2MB");
    let source = load(&bytes)?;
    ensure!(
        !source
            .keys()
            .any(|n| n.to_ascii_lowercase().ends_with("vbaproject.bin")
                || n.to_ascii_lowercase().contains("/activex/")),
        "不导入宏或ActiveX模板"
    );
    let _ = super::parse("template.pptx", &bytes)?;
    let mut source_zip = archive(&bytes)?;
    let slides = super::selected_members(&mut source_zip, "pptx")?;
    let mut pres = read(pkg, "ppt/presentation.xml")?;
    let source_pres = read(&source, "ppt/presentation.xml")?;
    let size = |tree: &Node| {
        let mut nodes = Vec::new();
        tree.descendants("sldSz", &mut nodes);
        nodes
            .first()
            .map(|n| (n.attr("cx").to_owned(), n.attr("cy").to_owned()))
    };
    ensure!(
        size(&pres) == size(&source_pres),
        "模板画布尺寸与当前演示不同；请先统一尺寸再导入，未改变文件"
    );
    let list = root_mut(&mut pres, "presentation")?.ensure_child("p:sldIdLst")?;
    ensure!(
        list.children().count() + slides.len() <= 200,
        "导入后超过200张幻灯片"
    );
    let mut namespace = 1;
    while pkg
        .keys()
        .any(|n| n.starts_with(&format!("ppt/importWB{namespace}/")))
    {
        namespace += 1;
    }
    let mut mapping = BTreeMap::new();
    for file in source.keys().filter(|n| {
        n.starts_with("ppt/") && !n.contains("/_rels/") && n.as_str() != "ppt/presentation.xml"
    }) {
        let dest = if slides.contains(file) {
            let name = next_member(pkg, "ppt/slides/slide", ".xml");
            pkg.insert(name.clone(), Vec::new());
            name
        } else {
            format!(
                "ppt/importWB{namespace}/{}",
                file.trim_start_matches("ppt/")
            )
        };
        mapping.insert(file.clone(), dest);
    }
    for file in source
        .keys()
        .filter(|n| n.starts_with("ppt/") && n.contains("/_rels/") && n.ends_with(".rels"))
    {
        let Some((dir, name)) = file.rsplit_once("/_rels/") else {
            continue;
        };
        let owner = format!("{dir}/{}", name.trim_end_matches(".rels"));
        if let Some(dest) = mapping.get(&owner).cloned() {
            mapping.insert(file.clone(), rel_path(&dest));
        }
    }
    for (file, dest) in &mapping {
        if file.ends_with(".rels") {
            let mut tree = read(&source, file)?;
            let (dir, name) = file
                .rsplit_once("/_rels/")
                .ok_or_else(|| anyhow::anyhow!("模板资源关系无效"))?;
            let owner = format!("{dir}/{}", name.trim_end_matches(".rels"));
            let dest_owner = mapping
                .get(&owner)
                .ok_or_else(|| anyhow::anyhow!("模板成员无效"))?;
            let relations = root_mut(&mut tree, "Relationships")?;
            for relation in relations.children_mut() {
                if relation.attr("TargetMode") == "External" {
                    ensure!(
                        relation.attr("Type").ends_with("/hyperlink"),
                        "模板含外部资源，未导入"
                    );
                    continue;
                }
                let original = target(&owner, relation.attr("Target"))?;
                let mapped = mapping
                    .get(&original)
                    .ok_or_else(|| anyhow::anyhow!("模板资源不在包内：{original}"))?;
                relation
                    .attrs
                    .insert("Target".into(), relative(dest_owner, mapped));
            }
            write(pkg, dest, &tree)?;
        } else {
            pkg.insert(
                dest.clone(),
                source
                    .get(file)
                    .ok_or_else(|| anyhow::anyhow!("模板资源缺失"))?
                    .clone(),
            );
        }
    }
    let types = read(&source, "[Content_Types].xml")?;
    let mut overrides = Vec::new();
    types.descendants("Override", &mut overrides);
    let mut defaults = Vec::new();
    types.descendants("Default", &mut defaults);
    let mut out = read(pkg, "[Content_Types].xml")?;
    let out_types = root_mut(&mut out, "Types")?;
    for (file, dest) in &mapping {
        if file.ends_with(".rels") {
            continue;
        }
        let content = if slides.contains(file) {
            "application/vnd.openxmlformats-officedocument.presentationml.slide+xml"
        } else {
            overrides
                .iter()
                .find(|n| n.attr("PartName") == format!("/{file}"))
                .map(|n| n.attr("ContentType"))
                .or_else(|| {
                    defaults
                        .iter()
                        .find(|n| {
                            Path::new(file).extension().and_then(|v| v.to_str())
                                == Some(n.attr("Extension"))
                        })
                        .map(|n| n.attr("ContentType"))
                })
                .unwrap_or("application/octet-stream")
        };
        push(
            out_types,
            node(
                "Override",
                &[
                    ("PartName", format!("/{dest}")),
                    ("ContentType", content.into()),
                ],
            ),
        );
    }
    if !out_types.children().any(|n| n.attr("Extension") == "rels") {
        push(
            out_types,
            node(
                "Default",
                &[
                    ("Extension", "rels".into()),
                    (
                        "ContentType",
                        "application/vnd.openxmlformats-package.relationships+xml".into(),
                    ),
                ],
            ),
        );
    }
    write(pkg, "[Content_Types].xml", &out)?;
    for slide in &slides {
        let dest = mapping
            .get(slide)
            .ok_or_else(|| anyhow::anyhow!("模板幻灯片无效"))?;
        let rid = add_rel(
            pkg,
            "ppt/presentation.xml",
            "slide",
            &relative("ppt/presentation.xml", dest),
        )?;
        let id = list
            .children()
            .filter_map(|n| n.attr("id").parse::<u32>().ok())
            .max()
            .unwrap_or(255)
            .checked_add(1)
            .ok_or_else(|| anyhow::anyhow!("幻灯片ID耗尽"))?;
        push(
            list,
            node("p:sldId", &[("id", id.to_string()), ("r:id", rid)]),
        );
    }
    let source_rels = rels(&source, "ppt/presentation.xml")?;
    let mut rs = Vec::new();
    source_rels.descendants("Relationship", &mut rs);
    for r in rs
        .into_iter()
        .filter(|r| r.attr("Type").ends_with("/slideMaster") && r.attr("TargetMode") != "External")
    {
        let target_source = target("ppt/presentation.xml", r.attr("Target"))?;
        if let Some(dest) = mapping.get(&target_source) {
            let rid = add_rel(
                pkg,
                "ppt/presentation.xml",
                "slideMaster",
                &relative("ppt/presentation.xml", dest),
            )?;
            let masters = root_mut(&mut pres, "presentation")?.ensure_child("p:sldMasterIdLst")?;
            let id = masters
                .children()
                .filter_map(|n| n.attr("id").parse::<u32>().ok())
                .max()
                .unwrap_or(2_147_483_647)
                .checked_add(1)
                .ok_or_else(|| anyhow::anyhow!("母版ID耗尽"))?;
            push(
                masters,
                node("p:sldMasterId", &[("id", id.to_string()), ("r:id", rid)]),
            );
        }
    }
    let root = root_mut(&mut pres, "presentation")?;
    root.children.sort_by_key(|n| {
        if let Item::Element(n) = n {
            match n.local() {
                "sldMasterIdLst" => 0,
                "notesMasterIdLst" => 1,
                "handoutMasterIdLst" => 2,
                "sldIdLst" => 3,
                "sldSz" => 4,
                "notesSz" => 5,
                _ => 6,
            }
        } else {
            7
        }
    });
    write(pkg, "ppt/presentation.xml", &pres)
}
fn ppt_object(pkg: &mut Package, op: &Value) -> Result<()> {
    let kind = field(op, "kind")?;
    let file = member(op, "slide", "ppt/slides/slide")?;
    let mut tree = read(pkg, file)?;
    let object = op["object_id"].as_str().unwrap_or("");
    match kind {
        "add_textbox" => {
            let id = next_object(&tree)?;
            push(shape_tree(&mut tree)?, textbox(id, field(op, "text")?, op)?);
        }
        "insert_image" => {
            let b = STANDARD.decode(field(op, "data")?)?;
            let ext = validate_image(&b)?;
            let image = next_member(pkg, "ppt/media/imageWB", &format!(".{ext}"));
            pkg.insert(image.clone(), b);
            content_type(
                pkg,
                &image,
                if ext == "png" {
                    "image/png"
                } else {
                    "image/jpeg"
                },
            )?;
            let rid = add_rel(
                pkg,
                file,
                "image",
                &format!(
                    "../media/{}",
                    Path::new(&image)
                        .file_name()
                        .and_then(|n| n.to_str())
                        .unwrap_or("image.png")
                ),
            )?;
            let id = next_object(&tree)?;
            let mut pic = Node::new("p:pic");
            let mut nv = Node::new("p:nvPicPr");
            push(
                &mut nv,
                node(
                    "p:cNvPr",
                    &[
                        ("id", id.to_string()),
                        (
                            "name",
                            op["name"]
                                .as_str()
                                .unwrap_or("Image")
                                .chars()
                                .take(100)
                                .collect(),
                        ),
                    ],
                ),
            );
            push(&mut nv, Node::new("p:cNvPicPr"));
            push(&mut nv, Node::new("p:nvPr"));
            push(&mut pic, nv);
            let mut fill = Node::new("p:blipFill");
            push(&mut fill, node("a:blip", &[("r:embed", rid)]));
            let mut stretch = Node::new("a:stretch");
            push(&mut stretch, Node::new("a:fillRect"));
            push(&mut fill, stretch);
            push(&mut pic, fill);
            let mut props = Node::new("p:spPr");
            push(&mut props, transform(op)?);
            push(&mut props, node("a:prstGeom", &[("prst", "rect".into())]));
            push(&mut pic, props);
            push(shape_tree(&mut tree)?, pic);
        }
        "set_object_frame" => {
            ppt_geometry::set_frame(&mut tree, object, op)?;
        }
        "set_object_fill" => {
            let color = valid_color(field(op, "color")?)?;
            let _ = ppt_geometry::require_object(&tree, object)?;
            let n =
                find_object_mut(&mut tree, object).ok_or_else(|| anyhow::anyhow!("对象不存在"))?;
            ensure!(
                n.local() != "graphicFrame",
                "图表或嵌入对象不支持此填充操作"
            );
            let props = n.ensure_child("p:spPr")?;
            props.remove_children(&["solidFill", "noFill", "gradFill"]);
            let mut fill = Node::new("a:solidFill");
            push(&mut fill, node("a:srgbClr", &[("val", color)]));
            push(props, fill);
        }
        "delete_object" | "move_object" => {
            let index = if kind == "move_object" {
                Some(
                    op["index"]
                        .as_u64()
                        .ok_or_else(|| anyhow::anyhow!("缺少对象层级"))?
                        as usize,
                )
            } else {
                None
            };
            ppt_geometry::remove_or_move(&mut tree, object, index)?;
        }
        _ => anyhow::bail!("未知对象操作"),
    }
    root_mut(&mut tree, "sld")?
        .attrs
        .insert("xmlns:r".into(), REL.trim_end_matches('/').into());
    write(pkg, file, &tree)
}
fn notes(pkg: &mut Package, op: &Value) -> Result<()> {
    let slide = member(op, "slide", "ppt/slides/slide")?;
    ensure!(pkg.contains_key(slide), "幻灯片不存在");
    let text = field(op, "text")?;
    let r = rels(pkg, slide)?;
    let mut entries = Vec::new();
    r.descendants("Relationship", &mut entries);
    let old = entries
        .iter()
        .find(|n| n.attr("Type").ends_with("/notesSlide") && n.attr("TargetMode") != "External");
    let file = if let Some(old) = old {
        target(slide, old.attr("Target"))?
    } else {
        let name = next_member(pkg, "ppt/notesSlides/notesSlide", ".xml");
        add_rel(
            pkg,
            slide,
            "notesSlide",
            &format!(
                "../notesSlides/{}",
                Path::new(&name)
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("notesSlide1.xml")
            ),
        )?;
        add_rel(
            pkg,
            &name,
            "slide",
            &format!(
                "../slides/{}",
                Path::new(slide)
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("slide1.xml")
            ),
        )?;
        name
    };
    let mut tree = if pkg.contains_key(&file) {
        read(pkg, &file)?
    } else {
        xml::parse(&format!(
            "<p:notes xmlns:p=\"{P}\" xmlns:a=\"{A}\"><p:cSld><p:spTree><p:nvGrpSpPr><p:cNvPr id=\"1\" name=\"\"/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr/></p:spTree></p:cSld><p:clrMapOvr><a:masterClrMapping/></p:clrMapOvr></p:notes>"
        ))?
    };
    let mut shape = textbox(next_object(&tree)?, text, &json!({}))?;
    if let Some(nv) = shape.child_mut("nvSpPr") {
        let mut props = Node::new("p:nvPr");
        push(
            &mut props,
            node("p:ph", &[("type", "body".into()), ("idx", "1".into())]),
        );
        nv.remove_children(&["nvPr"]);
        push(nv, props);
    }
    let shapes = root_mut(&mut tree, "notes")?
        .ensure_child("p:cSld")?
        .ensure_child("p:spTree")?;
    let existing = shapes.children_mut().find(|n| {
        let mut ph = Vec::new();
        n.descendants("ph", &mut ph);
        ph.iter().any(|n| n.attr("type") == "body")
    });
    if let Some(existing) = existing {
        existing.remove_children(&["txBody"]);
        if let Some(tx) = shape.child("txBody") {
            push(existing, tx.clone());
        }
    } else {
        push(shapes, shape);
    }
    write(pkg, &file, &tree)?;
    content_type(
        pkg,
        &file,
        "application/vnd.openxmlformats-officedocument.presentationml.notesSlide+xml",
    )
}
fn cache_ref(kind: &str, formula: &str, values: &[String]) -> Node {
    let mut reference = Node::new(if kind == "str" {
        "c:strRef"
    } else {
        "c:numRef"
    });
    push(&mut reference, text_node("c:f", formula));
    let mut cache = Node::new(if kind == "str" {
        "c:strCache"
    } else {
        "c:numCache"
    });
    if kind != "str" {
        push(&mut cache, text_node("c:formatCode", "General"));
    }
    push(
        &mut cache,
        node("c:ptCount", &[("val", values.len().to_string())]),
    );
    for (i, v) in values.iter().enumerate() {
        let mut pt = node("c:pt", &[("idx", i.to_string())]);
        push(&mut pt, text_node("c:v", v));
        push(&mut cache, pt);
    }
    push(&mut reference, cache);
    reference
}
fn axis(id: &str, cross: &str, category: bool) -> Node {
    let mut axis = Node::new(if category { "c:catAx" } else { "c:valAx" });
    push(&mut axis, node("c:axId", &[("val", id.into())]));
    let mut scaling = Node::new("c:scaling");
    push(
        &mut scaling,
        node("c:orientation", &[("val", "minMax".into())]),
    );
    push(&mut axis, scaling);
    push(&mut axis, node("c:delete", &[("val", "0".into())]));
    push(
        &mut axis,
        node(
            "c:axPos",
            &[("val", if category { "b" } else { "l" }.into())],
        ),
    );
    push(&mut axis, node("c:crossAx", &[("val", cross.into())]));
    push(&mut axis, node("c:crosses", &[("val", "autoZero".into())]));
    if !category {
        push(
            &mut axis,
            node("c:crossBetween", &[("val", "between".into())]),
        );
    }
    axis
}
fn chart(pkg: &mut Package, op: &Value) -> Result<()> {
    let sheet_id = member(op, "sheet", "xl/worksheets/sheet")?;
    let mut worksheet = read(pkg, sheet_id)?;
    let existing = root_mut(&mut worksheet, "worksheet")?
        .child("drawing")
        .map(|n| n.attr("r:id").to_owned());
    let drawing = if let Some(rid) = existing {
        relationship(pkg, sheet_id, &rid)?
    } else {
        ensure!(field(op, "kind")? == "add_chart", "工作表没有图表");
        let name = next_member(pkg, "xl/drawings/drawing", ".xml");
        let rid = add_rel(
            pkg,
            sheet_id,
            "drawing",
            &format!(
                "../drawings/{}",
                Path::new(&name)
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("drawing1.xml")
            ),
        )?;
        let r = root_mut(&mut worksheet, "worksheet")?;
        r.attrs
            .insert("xmlns:r".into(), REL.trim_end_matches('/').into());
        push(r, node("drawing", &[("r:id", rid)]));
        write(pkg, sheet_id, &worksheet)?;
        pkg.insert(name.clone(),format!("<xdr:wsDr xmlns:xdr=\"http://schemas.openxmlformats.org/drawingml/2006/spreadsheetDrawing\" xmlns:a=\"{A}\"/>").into_bytes());
        content_type(
            pkg,
            &name,
            "application/vnd.openxmlformats-officedocument.drawing+xml",
        )?;
        name
    };
    let mut dr = read(pkg, &drawing)?;
    if field(op, "kind")? == "delete_chart" {
        let id = member(op, "chart", "xl/charts/chart")?;
        let relationships = rels(pkg, &drawing)?;
        let mut ns = Vec::new();
        relationships.descendants("Relationship", &mut ns);
        let rid = ns
            .iter()
            .find(|r| target(&drawing, r.attr("Target")).is_ok_and(|n| n == id))
            .map(|n| n.attr("Id").to_owned())
            .ok_or_else(|| anyhow::anyhow!("图表不属于此工作表"))?;
        root_mut(&mut dr, "wsDr")?.children.retain(|v| {
            if let Item::Element(n) = v {
                let mut charts = Vec::new();
                n.descendants("chart", &mut charts);
                !charts.iter().any(|c| c.attr("r:id") == rid)
            } else {
                true
            }
        });
        remove_rel(pkg, &drawing, &rid)?;
        return write(pkg, &drawing, &dr);
    }
    ensure!(
        op["title"].as_str().unwrap_or("").len() <= 200,
        "图表标题过长"
    );
    let kind = op["chart_type"].as_str().unwrap_or("bar");
    ensure!(
        matches!(kind, "bar" | "line" | "pie" | "area" | "scatter"),
        "图表支持bar/line/pie/area/scatter"
    );
    let (r1, c1, r2, c2) = range(field(op, "range")?)?;
    ensure!(
        r2 - r1 >= 1 && r2 - r1 <= 200 && c2 > c1 && c2 - c1 <= 8,
        "图表范围须2–201行、2–9列（首行标题、首列分类）"
    );
    let bytes = finish(pkg.clone())?;
    let sheets = spreadsheet::xlsx_view(&bytes)?;
    let sheet = sheets
        .iter()
        .find(|s| s["id"] == sheet_id)
        .ok_or_else(|| anyhow::anyhow!("工作表不存在"))?;
    let values = sheet["cells"]
        .as_array()
        .ok_or_else(|| anyhow::anyhow!("工作表单元格缺失"))?;
    let cell = |row: i32, col: i32| {
        values
            .iter()
            .find(|v| v["address"] == spreadsheet::address(row, col))
    };
    let name = sheet["name"].as_str().unwrap_or("Sheet1");
    let formula = |col: i32, from: i32, to: i32| {
        format!(
            "{}{}:{}",
            quoted_sheet(name),
            spreadsheet::address(from, col),
            spreadsheet::address(to, col)
        )
    };
    if kind == "scatter" {
        ensure!(
            (r1 + 1..=r2).all(|r| cell(r, c1)
                .and_then(|v| v["value"].as_f64())
                .is_some_and(f64::is_finite)),
            "散点图首列须为数值"
        );
    }
    let labels = (r1 + 1..=r2)
        .map(|r| {
            if kind == "scatter" {
                return cell(r, c1)
                    .and_then(|v| v["value"].as_f64())
                    .unwrap_or(0.0)
                    .to_string();
            }
            cell(r, c1)
                .and_then(|v| v["display"].as_str())
                .unwrap_or("")
                .to_owned()
        })
        .collect::<Vec<_>>();
    let title = op["title"].as_str().unwrap_or("图表");
    ensure!(title.len() <= 200, "图表标题过长");
    let mut cs = node(
        "c:chartSpace",
        &[
            ("xmlns:c", C.into()),
            ("xmlns:a", A.into()),
            ("xmlns:r", REL.trim_end_matches('/').into()),
        ],
    );
    let mut ch = Node::new("c:chart");
    let mut ti = Node::new("c:title");
    let mut tx = Node::new("c:tx");
    let mut rich = Node::new("c:rich");
    push(&mut rich, Node::new("a:bodyPr"));
    push(&mut rich, Node::new("a:lstStyle"));
    let mut p = Node::new("a:p");
    let mut run = Node::new("a:r");
    push(&mut run, text_node("a:t", title));
    push(&mut p, run);
    push(&mut rich, p);
    push(&mut tx, rich);
    push(&mut ti, tx);
    push(&mut ch, ti);
    let mut plot = Node::new("c:plotArea");
    push(&mut plot, Node::new("c:layout"));
    let mut typed = Node::new(&format!("c:{kind}Chart"));
    if kind == "scatter" {
        push(
            &mut typed,
            node("c:scatterStyle", &[("val", "marker".into())]),
        );
    }
    if kind == "bar" {
        push(&mut typed, node("c:barDir", &[("val", "col".into())]));
    }
    if matches!(kind, "bar" | "line" | "area") {
        push(
            &mut typed,
            node(
                "c:grouping",
                &[(
                    "val",
                    if kind == "bar" {
                        "clustered"
                    } else {
                        "standard"
                    }
                    .into(),
                )],
            ),
        );
    }
    for (col, index) in (c1 + 1..=if kind == "pie" { c1 + 1 } else { c2 }).zip(0usize..) {
        let mut ser = Node::new("c:ser");
        push(&mut ser, node("c:idx", &[("val", index.to_string())]));
        push(&mut ser, node("c:order", &[("val", index.to_string())]));
        let mut tx = Node::new("c:tx");
        push(
            &mut tx,
            cache_ref(
                "str",
                &format!("{}{}", quoted_sheet(name), spreadsheet::address(r1, col)),
                &[cell(r1, col)
                    .and_then(|v| v["display"].as_str())
                    .unwrap_or("Series")
                    .into()],
            ),
        );
        push(&mut ser, tx);
        if kind == "scatter" {
            let mut marker = Node::new("c:marker");
            push(&mut marker, node("c:symbol", &[("val", "circle".into())]));
            push(&mut marker, node("c:size", &[("val", "5".into())]));
            push(&mut ser, marker);
        }
        let mut cat = Node::new(if kind == "scatter" { "c:xVal" } else { "c:cat" });
        push(
            &mut cat,
            cache_ref(
                if kind == "scatter" { "num" } else { "str" },
                &formula(c1, r1 + 1, r2),
                &labels,
            ),
        );
        push(&mut ser, cat);
        let numbers = (r1 + 1..=r2)
            .map(|r| {
                cell(r, col)
                    .and_then(|v| v["value"].as_f64())
                    .unwrap_or(0.0)
                    .to_string()
            })
            .collect::<Vec<_>>();
        let mut val = Node::new(if kind == "scatter" { "c:yVal" } else { "c:val" });
        push(
            &mut val,
            cache_ref("num", &formula(col, r1 + 1, r2), &numbers),
        );
        push(&mut ser, val);
        push(&mut typed, ser);
    }
    if kind != "pie" {
        push(&mut typed, node("c:axId", &[("val", "100001".into())]));
        push(&mut typed, node("c:axId", &[("val", "100002".into())]));
    }
    push(&mut plot, typed);
    if kind != "pie" {
        let mut horizontal = axis("100001", "100002", kind != "scatter");
        if kind == "scatter" {
            horizontal
                .ensure_child("c:axPos")?
                .attrs
                .insert("val".into(), "b".into());
        }
        push(&mut plot, horizontal);
        push(&mut plot, axis("100002", "100001", false));
    }
    push(&mut ch, plot);
    push(&mut ch, node("c:plotVisOnly", &[("val", "1".into())]));
    push(&mut cs, ch);
    let chart = next_member(pkg, "xl/charts/chart", ".xml");
    write(pkg, &chart, &cs)?;
    content_type(
        pkg,
        &chart,
        "application/vnd.openxmlformats-officedocument.drawingml.chart+xml",
    )?;
    let rid = add_rel(
        pkg,
        &drawing,
        "chart",
        &format!(
            "../charts/{}",
            Path::new(&chart)
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("chart1.xml")
        ),
    )?;
    let mut anchor = Node::new("xdr:twoCellAnchor");
    for (tag, col, row) in [
        ("xdr:from", c2 + 1, r1),
        ("xdr:to", (c2 + 10).min(255), r1 + 17),
    ] {
        let mut n = Node::new(tag);
        push(&mut n, text_node("xdr:col", &col.to_string()));
        push(&mut n, text_node("xdr:colOff", "0"));
        push(&mut n, text_node("xdr:row", &row.to_string()));
        push(&mut n, text_node("xdr:rowOff", "0"));
        push(&mut anchor, n);
    }
    let id = next_object(&dr)?;
    let mut gf = node("xdr:graphicFrame", &[("macro", String::new())]);
    let mut nv = Node::new("xdr:nvGraphicFramePr");
    push(
        &mut nv,
        node(
            "xdr:cNvPr",
            &[("id", id.to_string()), ("name", title.into())],
        ),
    );
    push(&mut nv, Node::new("xdr:cNvGraphicFramePr"));
    push(&mut gf, nv);
    let mut xfrm = Node::new("xdr:xfrm");
    push(
        &mut xfrm,
        node("a:off", &[("x", "0".into()), ("y", "0".into())]),
    );
    push(
        &mut xfrm,
        node("a:ext", &[("cx", "0".into()), ("cy", "0".into())]),
    );
    push(&mut gf, xfrm);
    let mut graphic = Node::new("a:graphic");
    let mut data = node("a:graphicData", &[("uri", C.into())]);
    push(
        &mut data,
        node(
            "c:chart",
            &[
                ("xmlns:c", C.into()),
                ("xmlns:r", REL.trim_end_matches('/').into()),
                ("r:id", rid),
            ],
        ),
    );
    push(&mut graphic, data);
    push(&mut gf, graphic);
    push(&mut anchor, gf);
    push(&mut anchor, Node::new("xdr:clientData"));
    push(root_mut(&mut dr, "wsDr")?, anchor);
    write(pkg, &drawing, &dr)
}
fn literal_chart(op: &Value) -> Result<Node> {
    let labels = op["labels"]
        .as_array()
        .ok_or_else(|| anyhow::anyhow!("图表缺少labels"))?;
    let series = op["series"]
        .as_array()
        .ok_or_else(|| anyhow::anyhow!("图表缺少series"))?;
    ensure!(
        !labels.is_empty() && labels.len() <= 200 && !series.is_empty() && series.len() <= 8,
        "图表最多200分类/8系列"
    );
    let kind = op["chart_type"].as_str().unwrap_or("bar");
    ensure!(
        matches!(kind, "bar" | "line" | "pie" | "area" | "scatter"),
        "图表类型无效"
    );
    let mut root = node(
        "c:chartSpace",
        &[("xmlns:c", C.into()), ("xmlns:a", A.into())],
    );
    let mut ch = Node::new("c:chart");
    let mut title = Node::new("c:title");
    let mut tx = Node::new("c:tx");
    let mut rich = Node::new("c:rich");
    push(&mut rich, Node::new("a:bodyPr"));
    push(&mut rich, Node::new("a:lstStyle"));
    let mut p = Node::new("a:p");
    let mut r = Node::new("a:r");
    push(
        &mut r,
        text_node("a:t", op["title"].as_str().unwrap_or("图表")),
    );
    push(&mut p, r);
    push(&mut rich, p);
    push(&mut tx, rich);
    push(&mut title, tx);
    push(&mut ch, title);
    let mut plot = Node::new("c:plotArea");
    push(&mut plot, Node::new("c:layout"));
    let mut typed = Node::new(&format!("c:{kind}Chart"));
    if kind == "scatter" {
        push(
            &mut typed,
            node("c:scatterStyle", &[("val", "marker".into())]),
        );
    }
    if kind == "bar" {
        push(&mut typed, node("c:barDir", &[("val", "col".into())]));
    }
    if matches!(kind, "bar" | "line" | "area") {
        push(
            &mut typed,
            node(
                "c:grouping",
                &[(
                    "val",
                    if kind == "bar" {
                        "clustered"
                    } else {
                        "standard"
                    }
                    .into(),
                )],
            ),
        );
    }
    for (i, series) in series
        .iter()
        .take(if kind == "pie" { 1 } else { 8 })
        .enumerate()
    {
        ensure!(
            series["name"].as_str().unwrap_or("").len() <= 100,
            "图表系列名称过长"
        );
        let values = series["values"]
            .as_array()
            .ok_or_else(|| anyhow::anyhow!("系列缺少values"))?;
        ensure!(
            values.len() == labels.len()
                && values
                    .iter()
                    .all(|v| v.as_f64().is_some_and(f64::is_finite)),
            "图表数值须与分类等长且有限"
        );
        let mut ser = Node::new("c:ser");
        push(&mut ser, node("c:idx", &[("val", i.to_string())]));
        push(&mut ser, node("c:order", &[("val", i.to_string())]));
        let mut tx = Node::new("c:tx");
        push(
            &mut tx,
            text_node("c:v", series["name"].as_str().unwrap_or("Series")),
        );
        push(&mut ser, tx);
        if kind == "scatter" {
            let mut marker = Node::new("c:marker");
            push(&mut marker, node("c:symbol", &[("val", "circle".into())]));
            push(&mut marker, node("c:size", &[("val", "5".into())]));
            push(&mut ser, marker);
        }
        let mut cat = Node::new(if kind == "scatter" { "c:xVal" } else { "c:cat" });
        let mut lit = Node::new(if kind == "scatter" {
            "c:numLit"
        } else {
            "c:strLit"
        });
        if kind == "scatter" {
            push(&mut lit, text_node("c:formatCode", "General"));
        }
        push(
            &mut lit,
            node("c:ptCount", &[("val", labels.len().to_string())]),
        );
        for (i, label) in labels.iter().enumerate() {
            let v = label
                .as_str()
                .ok_or_else(|| anyhow::anyhow!("分类须为文本"))?;
            ensure!(v.len() <= 200, "分类过长");
            if kind == "scatter" {
                ensure!(
                    v.parse::<f64>().is_ok_and(f64::is_finite),
                    "散点图分类须为数值文本"
                );
            }
            let mut pt = node("c:pt", &[("idx", i.to_string())]);
            push(&mut pt, text_node("c:v", v));
            push(&mut lit, pt);
        }
        push(&mut cat, lit);
        push(&mut ser, cat);
        let mut val = Node::new(if kind == "scatter" { "c:yVal" } else { "c:val" });
        let mut lit = Node::new("c:numLit");
        push(&mut lit, text_node("c:formatCode", "General"));
        push(
            &mut lit,
            node("c:ptCount", &[("val", values.len().to_string())]),
        );
        for (i, v) in values.iter().enumerate() {
            let mut pt = node("c:pt", &[("idx", i.to_string())]);
            push(&mut pt, text_node("c:v", &v.to_string()));
            push(&mut lit, pt);
        }
        push(&mut val, lit);
        push(&mut ser, val);
        push(&mut typed, ser);
    }
    if kind != "pie" {
        push(&mut typed, node("c:axId", &[("val", "100001".into())]));
        push(&mut typed, node("c:axId", &[("val", "100002".into())]));
    }
    push(&mut plot, typed);
    if kind != "pie" {
        let mut horizontal = axis("100001", "100002", kind != "scatter");
        if kind == "scatter" {
            horizontal
                .ensure_child("c:axPos")?
                .attrs
                .insert("val".into(), "b".into());
        }
        push(&mut plot, horizontal);
        push(&mut plot, axis("100002", "100001", false));
    }
    push(&mut ch, plot);
    push(&mut ch, node("c:plotVisOnly", &[("val", "1".into())]));
    push(&mut root, ch);
    Ok(root)
}
fn insert_office_chart(pkg: &mut Package, ext: &str, op: &Value) -> Result<()> {
    let file = if ext == "pptx" {
        member(op, "slide", "ppt/slides/slide")?
    } else {
        "word/document.xml"
    };
    let prefix = if ext == "pptx" { "ppt" } else { "word" };
    let chart = next_member(pkg, &format!("{prefix}/charts/chart"), ".xml");
    write(pkg, &chart, &literal_chart(op)?)?;
    content_type(
        pkg,
        &chart,
        "application/vnd.openxmlformats-officedocument.drawingml.chart+xml",
    )?;
    let rid = add_rel(
        pkg,
        file,
        "chart",
        &format!(
            "{}charts/{}",
            if ext == "pptx" { "../" } else { "" },
            Path::new(&chart)
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("chart1.xml")
        ),
    )?;
    let mut tree = read(pkg, file)?;
    let id = next_object(&tree)?;
    if ext == "pptx" {
        let mut data = node("a:graphicData", &[("uri", C.into())]);
        push(
            &mut data,
            node(
                "c:chart",
                &[
                    ("xmlns:c", C.into()),
                    ("xmlns:r", REL.trim_end_matches('/').into()),
                    ("r:id", rid),
                ],
            ),
        );
        let gf = graphic_frame(id, &format!("Chart {id}"), op, data)?;
        push(shape_tree(&mut tree)?, gf);
    } else {
        let (_, _, w, h) = bbox(op)?;
        let xml = format!(
            "<w:p xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\"><w:r><w:drawing><wp:inline xmlns:wp=\"http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing\"><wp:extent cx=\"{w}\" cy=\"{h}\"/><wp:docPr id=\"{id}\" name=\"Chart {id}\"/><a:graphic xmlns:a=\"{A}\"><a:graphicData uri=\"{C}\"><c:chart xmlns:c=\"{C}\" xmlns:r=\"{}\" r:id=\"{rid}\"/></a:graphicData></a:graphic></wp:inline></w:drawing></w:r></w:p>",
            REL.trim_end_matches('/')
        );
        let mut doc = xml::parse(&xml)?;
        let p = doc
            .children
            .drain(..)
            .find(|n| matches!(n, Item::Element(_)))
            .ok_or_else(|| anyhow::anyhow!("图表结构无效"))?;
        let body = root_mut(&mut tree, "document")?.ensure_child("w:body")?;
        let index = body
            .children
            .iter()
            .position(|v| matches!(v,Item::Element(n)if n.local()=="sectPr"))
            .unwrap_or(body.children.len());
        body.children.insert(index, p);
    }
    write(pkg, file, &tree)
}
fn word(pkg: &mut Package, op: &Value) -> Result<()> {
    let file = "word/document.xml";
    let mut tree = read(pkg, file)?;
    let kind = field(op, "kind")?;
    if kind == "add_paragraph" {
        let text = field(op, "text")?;
        let mut p = Node::new("w:p");
        let mut r = Node::new("w:r");
        push(&mut r, text_node("w:t", text));
        push(&mut p, r);
        let body = root_mut(&mut tree, "document")?.ensure_child("w:body")?;
        let index = body
            .children
            .iter()
            .position(|v| matches!(v,Item::Element(n)if n.local()=="sectPr"))
            .unwrap_or(body.children.len());
        body.children.insert(index, Item::Element(p));
    } else if kind == "insert_image" {
        let bytes = STANDARD.decode(field(op, "data")?)?;
        let ext = validate_image(&bytes)?;
        let media = next_member(pkg, "word/media/imageWB", &format!(".{ext}"));
        pkg.insert(media.clone(), bytes);
        content_type(
            pkg,
            &media,
            if ext == "png" {
                "image/png"
            } else {
                "image/jpeg"
            },
        )?;
        let rid = add_rel(
            pkg,
            file,
            "image",
            &format!(
                "media/{}",
                Path::new(&media)
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("image.png")
            ),
        )?;
        let (_, _, w, h) = bbox(op)?;
        let id = next_object(&tree)?;
        let image_name =
            quick_xml::escape::escape(op["name"].as_str().unwrap_or("Image")).into_owned();
        let source = format!(
            "<w:p xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\" xmlns:r=\"{}\"><w:r><w:drawing><wp:inline xmlns:wp=\"http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing\"><wp:extent cx=\"{w}\" cy=\"{h}\"/><wp:docPr id=\"{id}\" name=\"{image_name}\"/><a:graphic xmlns:a=\"{A}\"><a:graphicData uri=\"http://schemas.openxmlformats.org/drawingml/2006/picture\"><pic:pic xmlns:pic=\"http://schemas.openxmlformats.org/drawingml/2006/picture\"><pic:nvPicPr><pic:cNvPr id=\"{id}\" name=\"{image_name}\"/><pic:cNvPicPr/></pic:nvPicPr><pic:blipFill><a:blip r:embed=\"{rid}\"/><a:stretch><a:fillRect/></a:stretch></pic:blipFill><pic:spPr><a:xfrm><a:off x=\"0\" y=\"0\"/><a:ext cx=\"{w}\" cy=\"{h}\"/></a:xfrm><a:prstGeom prst=\"rect\"><a:avLst/></a:prstGeom></pic:spPr></pic:pic></a:graphicData></a:graphic></wp:inline></w:drawing></w:r></w:p>",
            REL.trim_end_matches('/')
        );
        let mut image = xml::parse(&source)?;
        let p = image
            .children
            .drain(..)
            .find(|n| matches!(n, Item::Element(_)))
            .ok_or_else(|| anyhow::anyhow!("图片结构无效"))?;
        let body = root_mut(&mut tree, "document")?.ensure_child("w:body")?;
        let index = body
            .children
            .iter()
            .position(|v| matches!(v,Item::Element(n)if n.local()=="sectPr"))
            .unwrap_or(body.children.len());
        body.children.insert(index, p);
    } else {
        anyhow::bail!("未知Word结构操作")
    }
    write(pkg, file, &tree)
}
pub fn apply(bytes: &[u8], ext: &str, operations: &[Value]) -> Result<Vec<u8>> {
    ensure!(operations.len() <= 64, "单次最多64项对象操作");
    let mut pkg = load(bytes)?;
    let mut format_cost = 0i32;
    for op in operations {
        if ext == "xlsx" && op["kind"] == "format_range" {
            let (r1, c1, r2, c2) = range(field(op, "range")?)?;
            format_cost += (r2 - r1 + 1) * (c2 - c1 + 1);
            ensure!(format_cost <= 10_000, "单次区域格式总量最多10000格");
        }
        match (ext, field(op, "kind")?) {
            ("xlsx", "add_sheet" | "rename_sheet" | "delete_sheet") => xlsx_sheet(&mut pkg, op)?,
            ("xlsx", "format_range") => cell_style(&mut pkg, op)?,
            ("xlsx", "add_chart" | "delete_chart") => chart(&mut pkg, op)?,
            ("pptx", "add_slide" | "delete_slide" | "move_slide") => ppt_slide(&mut pkg, op)?,
            ("pptx", "import_slides") => import_slides(&mut pkg, op)?,
            (
                "pptx",
                "add_textbox" | "insert_image" | "set_object_frame" | "set_object_fill"
                | "delete_object" | "move_object",
            ) => ppt_object(&mut pkg, op)?,
            ("pptx", "set_speaker_notes") => notes(&mut pkg, op)?,
            ("docx", "add_paragraph" | "insert_image") => word(&mut pkg, op)?,
            ("docx" | "pptx", "insert_chart") => insert_office_chart(&mut pkg, ext, op)?,
            _ => anyhow::bail!("此产物不支持该对象操作"),
        }
        ensure!(
            pkg.len() <= 3000 && pkg.values().map(Vec::len).sum::<usize>() <= 64_000_000,
            "对象修改超过Office资源上限"
        );
    }
    if ext == "xlsx" {
        refresh_xlsx(&mut pkg)?;
    }
    finish(pkg)
}
fn refresh_xlsx(pkg: &mut Package) -> Result<()> {
    if pkg.remove("xl/calcChain.xml").is_some() {
        let mut relations = rels(pkg, "xl/workbook.xml")?;
        root_mut(&mut relations, "Relationships")?
            .children
            .retain(|n| !matches!(n,Item::Element(n)if n.attr("Type").ends_with("/calcChain")));
        write(pkg, &rel_path("xl/workbook.xml"), &relations)?;
        remove_content_type(pkg, "xl/calcChain.xml")?;
    }
    let sheets = spreadsheet::xlsx_view(&finish(pkg.clone())?)?;
    for sheet in &sheets {
        let Some(id) = sheet["id"].as_str() else {
            continue;
        };
        let source =
            std::str::from_utf8(pkg.get(id).ok_or_else(|| anyhow::anyhow!("工作表缺失"))?)?;
        let changed = spreadsheet::rewrite(
            source,
            id,
            &std::collections::HashMap::new(),
            sheet["cells"].as_array().map(Vec::as_slice).unwrap_or(&[]),
        )?;
        pkg.insert(id.into(), changed.into_bytes());
    }
    fn walk(node: &mut Node, sheets: &[Value]) -> Result<()> {
        if matches!(node.local(), "strRef" | "numRef")
            && let Some(formula) = node.child("f").map(Node::text)
        {
            if formula.starts_with("#REF!") {
                let numeric = node.local() == "numRef";
                let cache=cache_ref(if numeric{"num"}else{"str"},&formula,&[]).children.into_iter().find(|n|matches!(n,Item::Element(n)if matches!(n.local(),"numCache"|"strCache"))).ok_or_else(||anyhow::anyhow!("图表缓存无效"))?;
                node.remove_children(&["numCache", "strCache"]);
                node.children.push(cache);
            }
            if let Some((name, area)) = formula.rsplit_once('!') {
                let name = name.trim_matches('\'').replace("''", "'");
                if let Some(sheet) = sheets.iter().find(|s| {
                    s["name"]
                        .as_str()
                        .is_some_and(|v| v.eq_ignore_ascii_case(&name))
                }) && let Ok((r1, c1, r2, c2)) = range(&area.replace('$', ""))
                {
                    let cells = sheet["cells"].as_array().map(Vec::as_slice).unwrap_or(&[]);
                    let numeric = node.local() == "numRef";
                    let mut values = Vec::new();
                    for row in r1..=r2 {
                        for col in c1..=c2 {
                            let address = spreadsheet::address(row, col);
                            let cell = cells.iter().find(|c| c["address"] == address);
                            values.push(if numeric {
                                cell.and_then(|c| c["value"].as_f64())
                                    .unwrap_or(0.0)
                                    .to_string()
                            } else {
                                cell.and_then(|c| c["display"].as_str())
                                    .unwrap_or("")
                                    .to_owned()
                            });
                        }
                    }
                    let cache=cache_ref(if numeric{"num"}else{"str"},&formula,&values).children.into_iter().find(|n|matches!(n,Item::Element(n) if matches!(n.local(),"numCache"|"strCache"))).ok_or_else(||anyhow::anyhow!("图表缓存无效"))?;
                    node.remove_children(&["strCache", "numCache"]);
                    node.children.push(cache);
                }
            }
        }
        for child in node.children_mut() {
            walk(child, sheets)?;
        }
        Ok(())
    }
    let charts = pkg
        .keys()
        .filter(|n| n.starts_with("xl/charts/") && n.ends_with(".xml") && !n.contains("/_rels/"))
        .cloned()
        .collect::<Vec<_>>();
    for file in charts {
        let mut tree = read(pkg, &file)?;
        walk(&mut tree, &sheets)?;
        write(pkg, &file, &tree)?;
    }
    if !pkg.contains_key("xl/workbook.xml") {
        return Ok(());
    }
    let mut book = read(pkg, "xl/workbook.xml")?;
    let pr = root_mut(&mut book, "workbook")?.ensure_child("calcPr")?;
    pr.attrs.insert("fullCalcOnLoad".into(), "1".into());
    pr.attrs.insert("forceFullCalc".into(), "1".into());
    write(pkg, "xl/workbook.xml", &book)
}
pub fn ordered_members(
    zip: &mut zip::ZipArchive<Cursor<&[u8]>>,
    ext: &str,
    fallback: Vec<String>,
) -> Result<Vec<String>> {
    let (owner, container, entry) = match ext {
        "xlsx" => ("xl/workbook.xml", "sheets", "sheet"),
        "pptx" => ("ppt/presentation.xml", "sldIdLst", "sldId"),
        _ => return Ok(fallback),
    };
    let (Ok(book), Ok(rel)) = (zip_text(zip, owner), zip_text(zip, &rel_path(owner))) else {
        return Ok(fallback);
    };
    let book = xml::parse(&book)?;
    let rel = xml::parse(&rel)?;
    let mut lists = Vec::new();
    book.descendants(container, &mut lists);
    let mut entries = Vec::new();
    rel.descendants("Relationship", &mut entries);
    let mut out = Vec::new();
    if let Some(list) = lists.first() {
        for n in list.children().filter(|n| n.local() == entry) {
            if let Some(r) = entries
                .iter()
                .find(|r| r.attr("Id") == n.attr("r:id") && r.attr("TargetMode") != "External")
            {
                let name = target(owner, r.attr("Target"))?;
                if fallback.contains(&name) && !out.contains(&name) {
                    out.push(name);
                }
            }
        }
    }
    if out.is_empty() {
        Ok(fallback)
    } else {
        Ok(out)
    }
}
fn cache_values(reference: &Node) -> Vec<String> {
    let mut pts = Vec::new();
    reference.descendants("pt", &mut pts);
    let mut count = Vec::new();
    reference.descendants("ptCount", &mut count);
    let declared = count
        .first()
        .and_then(|n| n.attr("val").parse::<usize>().ok())
        .unwrap_or(0);
    let used = pts
        .iter()
        .filter_map(|n| n.attr("idx").parse::<usize>().ok())
        .max()
        .unwrap_or(0)
        .saturating_add(usize::from(!pts.is_empty()));
    let mut values = vec![String::new(); declared.max(used).min(200)];
    for pt in pts {
        if let Ok(index) = pt.attr("idx").parse::<usize>()
            && let Some(value) = values.get_mut(index)
        {
            *value = pt.child("v").map(Node::text).unwrap_or_default();
        }
    }
    values
}
fn chart_view(pkg: &Package, file: &str) -> Result<Value> {
    let tree = read(pkg, file)?;
    let mut series = Vec::new();
    let mut nodes = Vec::new();
    tree.descendants("ser", &mut nodes);
    for n in nodes.into_iter().take(8) {
        series.push(json!({"name":n.child("tx").map(|n|n.child("v").map(Node::text).unwrap_or_else(||cache_values(n).join(""))).unwrap_or_default(),"labels":n.child("cat").or_else(||n.child("xVal")).map(cache_values).unwrap_or_default(),"values":n.child("val").or_else(||n.child("yVal")).map(cache_values).unwrap_or_default()}));
    }
    let mut types = Vec::new();
    for kind in [
        "barChart",
        "lineChart",
        "pieChart",
        "areaChart",
        "scatterChart",
    ] {
        let mut ns = Vec::new();
        tree.descendants(kind, &mut ns);
        if !ns.is_empty() {
            types.push(kind.trim_end_matches("Chart"));
        }
    }
    let mut titles = Vec::new();
    tree.descendants("title", &mut titles);
    let title = titles.first().map(|n| n.text()).unwrap_or_default();
    let mut formulas = Vec::new();
    tree.descendants("f", &mut formulas);
    Ok(
        json!({"id":file,"title":title,"chart_type":types.first().unwrap_or(&"unsupported"),"series":series,"formulas":formulas.iter().map(|n|n.text()).collect::<Vec<_>>(),"preview_point_limit":200}),
    )
}
pub fn picture(pkg: &BTreeMap<String, Vec<u8>>, owner: &str, node: &Node) -> Result<Option<Value>> {
    let mut blips = Vec::new();
    node.descendants("blip", &mut blips);
    let Some(blip) = blips.first() else {
        return Ok(None);
    };
    let Ok(file) = relationship(pkg, owner, blip.attr("r:embed")) else {
        return Ok(None);
    };
    let Some(bytes) = pkg.get(&file) else {
        return Ok(None);
    };
    let Ok(ext) = validate_image(bytes) else {
        return Ok(None);
    };
    Ok(Some(
        json!({"mime":if ext=="png"{"image/png"}else{"image/jpeg"},"data":STANDARD.encode(bytes),"member":file}),
    ))
}
pub fn enrich(bytes: &[u8], ext: &str, view: &mut Value) -> Result<()> {
    let pkg = load(bytes)?;
    view["object_operations_version"] = json!(1);
    view["object_operations"] = match ext {
        "xlsx" => {
            json!({"add_sheet":"{kind,name}","rename_sheet":"{kind,sheet:id,name}","delete_sheet":"{kind,sheet:id}","format_range":"{kind,sheet:id,range:A1:B4,style:{bold,italic,underline,font_size,font_family,color,fill,align}}","add_chart":"{kind,sheet:id,range:A1:B4,chart_type:bar|line|pie|area|scatter,title}; first row headers/first column categories, 2–201 rows/2–9 columns","delete_chart":"{kind,sheet:id,chart:chart.id}"})
        }
        "pptx" => {
            json!({"import_slides":"{kind,data:PPTX_base64}; same canvas size, <=2MB, imports all slides with package-local resources/masters", "add_slide":"{kind,template:blank|title|title-body|two-column,title?}","delete_slide":"{kind,slide:section.id}","move_slide":"{kind,slide:section.id,index:zero_based}","add_textbox":"{kind,slide:section.id,text,bbox:{x,y,width,height}}","insert_image":"{kind,slide:section.id,data:PNG_or_JPEG_base64 or attachment_id:current_scope_frozen_image,name,bbox?}","insert_chart":"{kind,slide:section.id,chart_type:bar|line|pie|area|scatter,title,labels:[string],series:[{name,values:[finite_number]}],bbox?}","set_object_frame":"{kind,slide:section.id,object_id:block.object_id,bbox:{x,y,width,height}}","set_object_fill":"{kind,slide:section.id,object_id:block.object_id,color:RGB}","delete_object":"{kind,slide:section.id,object_id:block.object_id}; direct non-group objects only","move_object":"{kind,slide:section.id,object_id:block.object_id,index:zero_based_object_order}","set_speaker_notes":"{kind,slide:section.id,text}"})
        }
        "docx" => {
            json!({"add_paragraph":"{kind,text}","insert_image":"{kind,data:PNG_or_JPEG_base64 or attachment_id:current_scope_frozen_image,name,bbox:{width,height}}","insert_chart":"{kind,chart_type:bar|line|pie|area|scatter,title,labels:[string],series:[{name,values:[finite_number]}],bbox:{width,height}}"})
        }
        _ => json!({}),
    };
    if ext == "xlsx"
        && let Some(sheets) = view["sheets"].as_array_mut()
    {
        for sheet in sheets {
            let id = sheet["id"].as_str().unwrap_or("");
            let tree = read(&pkg, id)?;
            let mut charts = Vec::new();
            let mut drawings = Vec::new();
            tree.descendants("drawing", &mut drawings);
            for d in drawings {
                let Ok(drawing) = relationship(&pkg, id, d.attr("r:id")) else {
                    continue;
                };
                let t = read(&pkg, &drawing)?;
                let mut refs = Vec::new();
                t.descendants("chart", &mut refs);
                for r in refs {
                    let Ok(file) = relationship(&pkg, &drawing, r.attr("r:id")) else {
                        continue;
                    };
                    if let Ok(chart) = chart_view(&pkg, &file) {
                        charts.push(chart)
                    }
                }
            }
            sheet["charts"] = json!(charts);
            let mut cellstyles = Vec::new();
            if let Ok(st) = read(&pkg, "xl/styles.xml") {
                let mut xfs = Vec::new();
                st.descendants("cellXfs", &mut xfs);
                if let Some(xfs) = xfs.first() {
                    for xf in xfs.children() {
                        let mut style = json!({});
                        let mut fonts = Vec::new();
                        st.descendants("fonts", &mut fonts);
                        if let Some(font) = fonts
                            .first()
                            .and_then(|n| n.children().nth(xf.attr("fontId").parse().unwrap_or(0)))
                        {
                            style["bold"] = json!(font.child("b").is_some());
                            style["italic"] = json!(font.child("i").is_some());
                            style["underline"] = json!(font.child("u").is_some());
                            if let Some(n) = font.child("sz") {
                                style["font_size"] =
                                    json!(n.attr("val").parse::<f64>().unwrap_or(11.0));
                            }
                            if let Some(n) = font.child("name") {
                                style["font_family"] = json!(n.attr("val"));
                            }
                            if let Some(n) = font.child("color")
                                && n.attr("rgb").len() == 8
                                && n.attr("rgb").bytes().all(|b| b.is_ascii_hexdigit())
                            {
                                style["color"] = json!(format!("#{}", &n.attr("rgb")[2..]));
                            }
                        }
                        let mut fills = Vec::new();
                        st.descendants("fills", &mut fills);
                        if let Some(n) = fills
                            .first()
                            .and_then(|n| n.children().nth(xf.attr("fillId").parse().unwrap_or(0)))
                            .and_then(|n| n.child("patternFill"))
                            .and_then(|n| n.child("fgColor"))
                            && n.attr("rgb").len() == 8
                            && n.attr("rgb").bytes().all(|b| b.is_ascii_hexdigit())
                        {
                            style["fill"] = json!(format!("#{}", &n.attr("rgb")[2..]));
                        }
                        if let Some(n) = xf.child("alignment") {
                            style["align"] = json!(n.attr("horizontal"));
                        }
                        cellstyles.push(style);
                    }
                }
            }
            if let Some(cells) = sheet["cells"].as_array_mut() {
                for c in cells {
                    let n = c["style_id"]
                        .as_str()
                        .and_then(|s| s.parse::<usize>().ok())
                        .unwrap_or(0);
                    if let Some(style) = cellstyles.get(n) {
                        c["style"] = style.clone();
                    }
                }
            }
        }
    }
    if matches!(ext, "pptx" | "docx")
        && let Some(sections) = view["structure"]["sections"].as_array_mut()
    {
        for section in sections {
            let id = section["id"].as_str().unwrap_or("").to_owned();
            let tree = read(&pkg, &id)?;
            if ext == "pptx" {
                let order = ppt_geometry::layout(&tree);
                let prior = section["blocks"].as_array().cloned().unwrap_or_default();
                let mut blocks = Vec::new();
                let mut shape_index = 0;
                for entry in order {
                    let n = entry.node;
                    let object = ppt_geometry::id(n);
                    let start = blocks.len();
                    if n.local() == "sp" {
                        let value = if object.is_empty() {
                            prior
                                .iter()
                                .filter(|b| b["kind"] == "shape")
                                .nth(shape_index)
                        } else {
                            prior.iter().find(|b| b["object_id"] == object)
                        };
                        if let Some(b) = value {
                            blocks.push(b.clone());
                        }
                        shape_index += 1;
                    } else if n.local() == "pic" {
                        if let Some(image) = picture(&pkg, &id, n)? {
                            let mut transforms = Vec::new();
                            n.descendants("xfrm", &mut transforms);
                            let bbox = transforms
                                .first()
                                .map(|n| frame(n))
                                .unwrap_or(json!({"x":0,"y":0,"width":400,"height":240}));
                            blocks.push(json!({"kind":"image","object_id":object,"bbox":bbox,"image":image}));
                        }
                    } else {
                        let mut refs = Vec::new();
                        n.descendants("chart", &mut refs);
                        let chart = refs
                            .first()
                            .and_then(|n| relationship(&pkg, &id, n.attr("r:id")).ok())
                            .and_then(|f| chart_view(&pkg, &f).ok());
                        let mut transforms = Vec::new();
                        n.descendants("xfrm", &mut transforms);
                        let bbox = transforms
                            .first()
                            .map(|n| frame(n))
                            .unwrap_or(json!({"x":0,"y":0,"width":400,"height":240}));
                        if let Some(table) = prior
                            .iter()
                            .find(|b| b["kind"] == "table" && b["object_id"] == object)
                        {
                            let mut block = table.clone();
                            block["bbox"] = bbox;
                            blocks.push(block);
                        } else if let Some(chart) = chart {
                            blocks.push(json!({"kind":"chart","object_id":object,"bbox":bbox,"chart":chart}));
                        } else {
                            blocks.push(json!({"kind":"unsupported_object","object_id":object,"bbox":bbox,"paragraphs":[],"notice":"嵌入对象由Office PDF预览显示；可调整位置或保留原包。"}));
                        }
                    }
                    for block in blocks.iter_mut().skip(start) {
                        entry.geometry.apply(block, entry.unique);
                    }
                }
                section["blocks"] = json!(blocks);
                let r = rels(&pkg, &id)?;
                let mut rs = Vec::new();
                r.descendants("Relationship", &mut rs);
                let notes = rs
                    .iter()
                    .find(|n| {
                        n.attr("Type").ends_with("/notesSlide")
                            && n.attr("TargetMode") != "External"
                    })
                    .and_then(|n| target(&id, n.attr("Target")).ok())
                    .and_then(|name| read(&pkg, &name).ok())
                    .map(|t| {
                        let mut shapes = Vec::new();
                        t.descendants("sp", &mut shapes);
                        let body = shapes
                            .into_iter()
                            .filter(|s| {
                                let mut ph = Vec::new();
                                s.descendants("ph", &mut ph);
                                ph.iter().any(|p| p.attr("type") == "body")
                            })
                            .collect::<Vec<_>>();
                        let mut ps = Vec::new();
                        if body.is_empty() {
                            t.descendants("p", &mut ps);
                        } else {
                            for body in body {
                                body.descendants("p", &mut ps);
                            }
                        }
                        ps.iter()
                            .filter(|p| {
                                let mut ts = Vec::new();
                                p.descendants("t", &mut ts);
                                !ts.is_empty()
                            })
                            .map(|p| p.text())
                            .collect::<Vec<_>>()
                            .join("\n")
                    })
                    .unwrap_or_default();
                section["speaker_notes"] = json!(notes);
            } else {
                let mut images = Vec::new();
                let mut pictures = Vec::new();
                tree.descendants("drawing", &mut pictures);
                for n in pictures {
                    if let Some(image) = picture(&pkg, &id, n)? {
                        images.push(json!({"kind":"image","image":image}));
                    }
                    let mut refs = Vec::new();
                    n.descendants("chart", &mut refs);
                    for r in refs {
                        if let Ok(f) = relationship(&pkg, &id, r.attr("r:id"))
                            && let Ok(chart) = chart_view(&pkg, &f)
                        {
                            images.push(json!({"kind":"chart","chart":chart}));
                        }
                    }
                }
                if let Some(blocks) = section["blocks"].as_array_mut() {
                    blocks.extend(images);
                }
            }
        }
    }
    Ok(())
}
pub fn frame(n: &Node) -> Value {
    let off = n.child("off");
    let size = n.child("ext");
    json!({"x":off.and_then(|n|n.attr("x").parse::<f64>().ok()).unwrap_or(0.0)/9525.0,"y":off.and_then(|n|n.attr("y").parse::<f64>().ok()).unwrap_or(0.0)/9525.0,"width":size.and_then(|n|n.attr("cx").parse::<f64>().ok()).unwrap_or(3_810_000.0)/9525.0,"height":size.and_then(|n|n.attr("cy").parse::<f64>().ok()).unwrap_or(2_286_000.0)/9525.0})
}

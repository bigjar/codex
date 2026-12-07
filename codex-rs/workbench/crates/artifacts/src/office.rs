//! Local Office structural layout and run formatting. No macros, relationship fetches or scripts.
use super::{
    archive, selected_members,
    xml::{self, Item, Node},
    zip_text,
};
use anyhow::{Result, ensure};
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashMap};
fn color(raw: &str) -> Option<String> {
    (raw.len() == 6 && raw.bytes().all(|byte| byte.is_ascii_hexdigit()))
        .then(|| format!("#{}", raw.to_ascii_uppercase()))
}
fn yes(node: &Node) -> bool {
    !matches!(node.attr("w:val"), "0" | "false" | "off")
}
fn properties(node: Option<&Node>, ext: &str) -> Value {
    let mut result = json!({});
    let Some(node) = node else { return result };
    if ext == "docx" {
        for (tag, key) in [("b", "bold"), ("i", "italic"), ("u", "underline")] {
            if let Some(value) = node.child(tag) {
                result[key] = json!(yes(value) && value.attr("w:val") != "none")
            }
        }
        if let Some(value) = node
            .child("sz")
            .and_then(|node| node.attr("w:val").parse::<f64>().ok())
        {
            result["font_size"] = json!((value / 2.0).clamp(6.0, 100.0))
        }
        if let Some(value) = node
            .child("color")
            .and_then(|node| color(node.attr("w:val")))
        {
            result["color"] = json!(value)
        }
        if let Some(value) = node.child("rFonts") {
            let font = if !value.attr("w:eastAsia").is_empty() {
                value.attr("w:eastAsia")
            } else {
                value.attr("w:ascii")
            };
            if !font.is_empty() {
                result["font_family"] = json!(font)
            }
        }
        if let Some(value) = node.child("jc") {
            result["align"] = json!(match value.attr("w:val") {
                "center" => "center",
                "right" => "right",
                "both" => "justify",
                _ => "left",
            })
        }
    } else {
        for (key, attr) in [("bold", "b"), ("italic", "i")] {
            if !node.attr(attr).is_empty() {
                result[key] = json!(node.attr(attr) == "1")
            }
        }
        if !node.attr("u").is_empty() {
            result["underline"] = json!(node.attr("u") != "none")
        }
        if let Ok(value) = node.attr("sz").parse::<f64>() {
            result["font_size"] = json!((value / 100.0).clamp(6.0, 100.0))
        }
        if let Some(value) = node
            .child("solidFill")
            .and_then(|node| node.child("srgbClr"))
            .and_then(|node| color(node.attr("val")))
        {
            result["color"] = json!(value)
        }
        if let Some(font) = node.child("latin")
            && !font.attr("typeface").is_empty()
        {
            result["font_family"] = json!(font.attr("typeface"))
        }
        if !node.attr("algn").is_empty() {
            result["align"] = json!(match node.attr("algn") {
                "ctr" => "center",
                "r" => "right",
                "just" => "justify",
                _ => "left",
            })
        }
    }
    result
}
fn merge(into: &mut Value, other: Value) {
    if let (Some(into), Some(other)) = (into.as_object_mut(), other.as_object()) {
        for (key, value) in other {
            into.insert(key.clone(), value.clone());
        }
    }
}
fn indices(
    node: &Node,
    member: &str,
    tag: &str,
    counter: &mut usize,
    ids: &mut HashMap<usize, String>,
) {
    if node.name == tag {
        ids.insert(
            node as *const Node as usize,
            format!("{member}#{}", *counter),
        );
        *counter += 1;
    }
    for child in node.children() {
        indices(child, member, tag, counter, ids)
    }
}
fn paragraphs(
    node: &Node,
    member: &str,
    ext: &str,
    ids: &HashMap<usize, String>,
    styles: &HashMap<String, Value>,
) -> Vec<Value> {
    let mut output = Vec::new();
    fn walk(
        node: &Node,
        member: &str,
        ext: &str,
        ids: &HashMap<usize, String>,
        styles: &HashMap<String, Value>,
        out: &mut Vec<Value>,
    ) {
        if node.local() == "p" {
            let mut runs = Vec::new();
            let mut style = json!({});
            if let Some(id) = node
                .child("pPr")
                .and_then(|node| node.child("pStyle"))
                .map(|node| node.attr("w:val"))
                && let Some(named) = styles.get(id)
            {
                merge(&mut style, named.clone())
            }
            merge(&mut style, properties(node.child("pPr"), ext));
            let mut text_nodes = Vec::new();
            node.descendants("t", &mut text_nodes);
            for text in text_nodes {
                let Some(id) = ids.get(&(text as *const Node as usize)) else {
                    continue;
                };
                fn run_owner(root: &Node, text: *const Node) -> Option<&Node> {
                    for child in root.children() {
                        if child.children().any(|node| std::ptr::eq(node, text)) {
                            return Some(child);
                        }
                        if let Some(owner) = run_owner(child, text) {
                            return Some(owner);
                        }
                    }
                    None
                }
                let owner = run_owner(node, text as *const Node);
                let mut run_style = style.clone();
                merge(
                    &mut run_style,
                    properties(owner.and_then(|node| node.child("rPr")), ext),
                );
                runs.push(json!({"id":id,"text":text.text(),"style":run_style}));
            }
            let bullet = node
                .child("pPr")
                .and_then(|node| node.child("numPr"))
                .is_some()
                || node.child("pPr").is_some_and(|node| {
                    node.child("buChar").is_some() || node.child("buAutoNum").is_some()
                });
            out.push(json!({"id":format!("{member}:p{}",out.len()),"runs":runs,"style":style,"bullet":bullet}));
            return;
        }
        for child in node.children() {
            walk(child, member, ext, ids, styles, out)
        }
    }
    walk(node, member, ext, ids, styles, &mut output);
    output
}
fn named_styles(source: Option<String>) -> Result<HashMap<String, Value>> {
    let Some(source) = source else {
        return Ok(HashMap::new());
    };
    let tree = xml::parse(&source)?;
    let mut nodes = Vec::new();
    tree.descendants("style", &mut nodes);
    let mut raw = HashMap::new();
    for node in nodes {
        let mut style = properties(node.child("rPr"), "docx");
        merge(&mut style, properties(node.child("pPr"), "docx"));
        raw.insert(
            node.attr("w:styleId").to_owned(),
            (
                node.child("basedOn")
                    .map(|node| node.attr("w:val").to_owned()),
                style,
            ),
        );
    }
    fn resolved(id: &str, raw: &HashMap<String, (Option<String>, Value)>, depth: usize) -> Value {
        let Some((parent, style)) = raw.get(id) else {
            return json!({});
        };
        let mut result = if depth < 16 {
            parent
                .as_ref()
                .map(|parent| resolved(parent, raw, depth + 1))
                .unwrap_or(json!({}))
        } else {
            json!({})
        };
        merge(&mut result, style.clone());
        result
    }
    Ok(raw
        .keys()
        .map(|id| (id.clone(), resolved(id, &raw, 0)))
        .collect())
}
pub fn view(bytes: &[u8], ext: &str) -> Result<Value> {
    let mut zip = archive(bytes)?;
    let members = selected_members(&mut zip, ext)?;
    let styles = if ext == "docx" {
        named_styles(zip_text(&mut zip, "word/styles.xml").ok())?
    } else {
        HashMap::new()
    };
    let mut sections = Vec::new();
    let mut slide_size = (960.0, 540.0);
    if ext == "pptx"
        && let Ok(source) = zip_text(&mut zip, "ppt/presentation.xml")
    {
        let tree = xml::parse(&source)?;
        let mut size = Vec::new();
        tree.descendants("sldSz", &mut size);
        if let Some(node) = size.first() {
            slide_size = (
                node.attr("cx").parse::<f64>().unwrap_or(9_144_000.0) / 9525.0,
                node.attr("cy").parse::<f64>().unwrap_or(5_143_500.0) / 9525.0,
            );
        }
    }
    for member in members {
        let tree = xml::parse(&zip_text(&mut zip, &member)?)?;
        let mut ids = HashMap::new();
        indices(
            &tree,
            &member,
            if ext == "docx" { "w:t" } else { "a:t" },
            &mut 0,
            &mut ids,
        );
        let mut blocks = Vec::new();
        if ext == "docx" {
            let body = tree
                .children()
                .find(|node| node.local() == "document")
                .and_then(|node| node.child("body"))
                .or_else(|| tree.children().find(|node| node.local() == "document"));
            if let Some(body) = body {
                for node in body.children() {
                    if node.local() == "tbl" {
                        let mut rows = Vec::new();
                        for row in node.children().filter(|node| node.local() == "tr") {
                            rows.push(row.children().filter(|node|node.local()=="tc").map(|cell|json!({"paragraphs":paragraphs(cell,&member,ext,&ids,&styles),"span":cell.child("tcPr").and_then(|node|node.child("gridSpan")).and_then(|node|node.attr("w:val").parse::<u32>().ok()).unwrap_or(1).clamp(1,256)})).collect::<Vec<_>>());
                        }
                        blocks.push(json!({"kind":"table","rows":rows}));
                    } else if node.local() == "p" {
                        blocks.push(json!({"kind":"paragraphs","paragraphs":paragraphs(node,&member,ext,&ids,&styles)}));
                    }
                }
            }
        } else {
            let mut shapes = Vec::new();
            tree.descendants("sp", &mut shapes);
            for shape in shapes {
                let mut transforms = Vec::new();
                shape.descendants("xfrm", &mut transforms);
                let bbox=transforms.first().map(|node|{let off=node.child("off");let size=node.child("ext");json!({"x":off.map(|node|node.attr("x").parse::<f64>().unwrap_or(0.0)/9525.0).unwrap_or(0.0),"y":off.map(|node|node.attr("y").parse::<f64>().unwrap_or(0.0)/9525.0).unwrap_or(0.0),"width":size.map(|node|node.attr("cx").parse::<f64>().unwrap_or(3_810_000.0)/9525.0).unwrap_or(400.0),"height":size.map(|node|node.attr("cy").parse::<f64>().unwrap_or(1_905_000.0)/9525.0).unwrap_or(200.0)})}).unwrap_or(json!({"x":20,"y":20+blocks.len()*80,"width":900,"height":75}));
                let fill = shape
                    .child("spPr")
                    .and_then(|node| node.child("solidFill"))
                    .and_then(|node| node.child("srgbClr"))
                    .and_then(|node| color(node.attr("val")));
                let mut names = Vec::new();
                shape.descendants("cNvPr", &mut names);
                let object_id = names.first().map(|n| n.attr("id")).unwrap_or("");
                blocks.push(json!({"kind":"shape","object_id":object_id,"bbox":bbox,"fill":fill,"paragraphs":paragraphs(shape,&member,ext,&ids,&styles)}));
            }
            let mut frames = Vec::new();
            tree.descendants("graphicFrame", &mut frames);
            for frame in frames {
                let Some(table) = frame
                    .child("graphic")
                    .and_then(|g| g.child("graphicData"))
                    .and_then(|d| d.child("tbl"))
                else {
                    continue;
                };
                let mut rows = Vec::new();
                for row in table.children().filter(|n| n.local() == "tr") {
                    let mut cells = Vec::new();
                    for cell in row.children().filter(|c| c.local() == "tc") {
                        if [cell.attr("hMerge"), cell.attr("vMerge")]
                            .iter()
                            .any(|v| matches!(*v, "1" | "true"))
                        {
                            continue;
                        }
                        let fill = cell
                            .child("tcPr")
                            .and_then(|p| p.child("solidFill"))
                            .and_then(|p| p.child("srgbClr"))
                            .filter(|rgb| rgb.children().next().is_none())
                            .and_then(|rgb| color(rgb.attr("val")));
                        cells.push(json!({"paragraphs":paragraphs(cell,&member,ext,&ids,&styles),"fill":fill,
                            "span":cell.attr("gridSpan").parse::<u32>().unwrap_or(1).clamp(1,256),
                            "row_span":cell.attr("rowSpan").parse::<u32>().unwrap_or(1).clamp(1,256)}));
                    }
                    rows.push(cells);
                }
                let object_id = frame
                    .child("nvGraphicFramePr")
                    .and_then(|nv| nv.child("cNvPr"))
                    .map(|n| n.attr("id"))
                    .unwrap_or("");
                blocks.push(json!({"kind":"table","object_id":object_id,"rows":rows}));
            }
        }
        sections
            .push(json!({"id":member,"blocks":blocks,"width":slide_size.0,"height":slide_size.1}));
    }
    Ok(
        json!({"sections":sections,"editable_run_styles":["bold","italic","underline","font_size","color","font_family","align"],"notice":"本地结构视图：段落、表格、文本框位置和直接文字格式；不执行宏。母版、浮动对象、分页与图文精确版式请查看本地Office转PDF预览。"}),
    )
}
fn validate_style(style: &Value) -> Result<()> {
    let object = style
        .as_object()
        .ok_or_else(|| anyhow::anyhow!("文字样式无效"))?;
    ensure!(object.len() <= 7, "文字样式字段过多");
    for (key, value) in object {
        match key.as_str() {
            "bold" | "italic" | "underline" => ensure!(value.is_boolean(), "文字样式须为布尔值"),
            "font_size" => ensure!(
                value
                    .as_f64()
                    .is_some_and(|value| value.is_finite() && (6.0..=100.0).contains(&value)),
                "字号范围为6–100pt"
            ),
            "color" => ensure!(
                value
                    .as_str()
                    .is_some_and(|value| color(value.trim_start_matches('#')).is_some()),
                "颜色须为RGB十六进制"
            ),
            "font_family" => ensure!(
                value.as_str().is_some_and(|s| !s.is_empty()
                    && s.len() <= 100
                    && !s.contains(['\0', '\n', '\r'])),
                "字体无效"
            ),
            "align" => ensure!(
                matches!(
                    value.as_str(),
                    Some("left" | "center" | "right" | "justify")
                ),
                "段落对齐无效"
            ),
            _ => anyhow::bail!("不支持的文字样式字段"),
        }
    }
    Ok(())
}
fn apply_run(node: &mut Node, ext: &str, style: &Value) -> Result<()> {
    let prefix = if ext == "docx" { "w" } else { "a" };
    let props = node.ensure_child(&format!("{prefix}:rPr"))?;
    for (key, tag) in [("bold", "b"), ("italic", "i"), ("underline", "u")] {
        if let Some(value) = style[key].as_bool() {
            if ext == "docx" {
                let property = props.ensure_child(&format!("w:{tag}"))?;
                property.attrs.insert(
                    "w:val".into(),
                    if key == "underline" {
                        if value { "single" } else { "none" }
                    } else if value {
                        "1"
                    } else {
                        "0"
                    }
                    .into(),
                );
            } else {
                props.attrs.insert(
                    tag.into(),
                    if key == "underline" {
                        if value { "sng" } else { "none" }
                    } else if value {
                        "1"
                    } else {
                        "0"
                    }
                    .into(),
                );
            }
        }
    }
    if let Some(value) = style["font_family"].as_str() {
        if ext == "docx" {
            let fonts = props.ensure_child("w:rFonts")?;
            for name in [
                "w:asciiTheme",
                "w:hAnsiTheme",
                "w:eastAsiaTheme",
                "w:cstheme",
            ] {
                fonts.attrs.remove(name);
            }
            for name in ["w:ascii", "w:hAnsi", "w:eastAsia", "w:cs"] {
                fonts.attrs.insert(name.into(), value.into());
            }
        } else {
            for name in ["a:latin", "a:ea", "a:cs"] {
                props
                    .ensure_child(name)?
                    .attrs
                    .insert("typeface".into(), value.into());
            }
        }
    }
    if let Some(value) = style["font_size"].as_f64() {
        if ext == "docx" {
            props
                .ensure_child("w:sz")?
                .attrs
                .insert("w:val".into(), format!("{:.0}", value * 2.0));
        } else {
            props
                .attrs
                .insert("sz".into(), format!("{:.0}", value * 100.0));
        }
    }
    if let Some(value) = style["color"].as_str() {
        let value = value.trim_start_matches('#').to_ascii_uppercase();
        if ext == "docx" {
            props
                .ensure_child("w:color")?
                .attrs
                .insert("w:val".into(), value);
        } else {
            // The drawing text fill is a choice. Leaving an old noFill next to a
            // solid color makes the supposedly repaired text invisible in Office.
            props.children.retain(|item| {
                !matches!(item,Item::Element(n) if matches!(n.local(),
                "noFill" | "solidFill" | "gradFill" | "blipFill" | "pattFill" | "grpFill"))
            });
            let mut color = Node::new("a:srgbClr");
            color.attrs.insert("val".into(), value);
            let mut fill = Node::new("a:solidFill");
            fill.children.push(Item::Element(color));
            let pos = props
                .children
                .iter()
                .position(|item| matches!(item,Item::Element(n) if n.local() != "ln"))
                .unwrap_or(props.children.len());
            props.children.insert(pos, Item::Element(fill));
        }
    } // Property elements precede text/paragraph children in OOXML.
    node.children.sort_by_key(|item| {
        if matches!(item,Item::Element(node) if node.local()=="rPr") {
            0
        } else {
            1
        }
    });
    Ok(())
}
pub fn styles(source: &str, member: &str, ext: &str, changes: &[Value]) -> Result<String> {
    let mut tree = xml::parse(source)?;
    let tag = if ext == "docx" { "w:t" } else { "a:t" };
    let mut desired = BTreeMap::new();
    for change in changes {
        let id = change["id"]
            .as_str()
            .ok_or_else(|| anyhow::anyhow!("样式缺少文本身份"))?;
        if let Some(index) = id.strip_prefix(&format!("{member}#")) {
            let index = index.parse::<usize>()?;
            validate_style(&change["style"])?;
            ensure!(
                desired.insert(index, change["style"].clone()).is_none(),
                "样式文本身份重复"
            );
        }
    }
    fn visit(
        node: &mut Node,
        ext: &str,
        tag: &str,
        counter: &mut usize,
        desired: &BTreeMap<usize, Value>,
    ) -> Result<Vec<Value>> {
        let mut found = Vec::new();
        if node.name == tag {
            if let Some(value) = desired.get(counter) {
                found.push(value.clone())
            }
            *counter += 1;
            return Ok(found);
        }
        for child in node.children_mut() {
            found.extend(visit(child, ext, tag, counter, desired)?)
        }
        if matches!(node.local(), "r" | "fld") {
            let mut style = json!({});
            for value in &found {
                for key in [
                    "bold",
                    "italic",
                    "underline",
                    "font_size",
                    "color",
                    "font_family",
                ] {
                    if value.get(key).is_some() {
                        ensure!(
                            style.get(key).is_none() || style[key] == value[key],
                            "同一文本run不能同时应用冲突样式"
                        );
                        style[key] = value[key].clone();
                    }
                }
            }
            if style.as_object().is_some_and(|style| !style.is_empty()) {
                apply_run(node, ext, &style)?
            }
        }
        if node.local() == "p" {
            let mut align = None;
            for value in &found {
                if let Some(value) = value["align"].as_str() {
                    ensure!(
                        align.is_none_or(|old| old == value),
                        "同一段落不能同时应用冲突对齐"
                    );
                    align = Some(value)
                }
            }
            if let Some(align) = align {
                if ext == "docx" {
                    node.ensure_child("w:pPr")?
                        .ensure_child("w:jc")?
                        .attrs
                        .insert(
                            "w:val".into(),
                            match align {
                                "justify" => "both",
                                other => other,
                            }
                            .into(),
                        );
                } else {
                    node.ensure_child("a:pPr")?.attrs.insert(
                        "algn".into(),
                        match align {
                            "center" => "ctr",
                            "right" => "r",
                            "justify" => "just",
                            _ => "l",
                        }
                        .into(),
                    );
                }
                node.children.sort_by_key(|item| {
                    if matches!(item,Item::Element(node) if node.local()=="pPr") {
                        0
                    } else {
                        1
                    }
                });
            }
        }
        Ok(found)
    }
    let mut count = 0;
    visit(&mut tree, ext, tag, &mut count, &desired)?;
    ensure!(
        desired.keys().all(|index| *index < count),
        "样式文本身份不存在"
    );
    xml::render(&tree)
}

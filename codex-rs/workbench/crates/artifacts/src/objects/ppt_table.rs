use super::{graphic_frame, node, push, text_node, xml::Node, xml_text_valid};
use anyhow::{Result, ensure};
use serde_json::{Value, json};

fn solid(rgb: &str) -> Node {
    let mut fill = Node::new("a:solidFill");
    push(&mut fill, node("a:srgbClr", &[("val", rgb.into())]));
    fill
}

fn cell(text: &str, header: bool) -> Node {
    let mut tc = Node::new("a:tc");
    let mut body = Node::new("a:txBody");
    push(&mut body, Node::new("a:bodyPr"));
    push(&mut body, Node::new("a:lstStyle"));
    for line in text.split('\n') {
        let mut para = Node::new("a:p");
        let mut run = Node::new("a:r");
        let mut props = node(
            "a:rPr",
            &[("sz", "1600".into()), ("b", u8::from(header).to_string())],
        );
        push(&mut props, solid(if header { "FFFFFF" } else { "172B40" }));
        push(&mut run, props);
        push(&mut run, text_node("a:t", line));
        push(&mut para, run);
        push(&mut body, para);
    }
    push(&mut tc, body);
    let mut props = node("a:tcPr", &[("anchor", "ctr".into())]);
    push(&mut props, solid(if header { "24405C" } else { "FFFFFF" }));
    push(&mut tc, props);
    tc
}

pub(super) fn create(input: &Value, caption: bool) -> Result<Node> {
    let rows = input
        .as_array()
        .filter(|r| (1..=12).contains(&r.len()))
        .ok_or_else(|| anyhow::anyhow!("每页原生表格需要 1 至 12 行（含表头）"))?;
    let cols = rows[0].as_array().map_or(0, Vec::len);
    ensure!((1..=8).contains(&cols), "原生表格需要 1 至 8 列");
    let height = (rows.len() * 52).min(if caption { 300 } else { 365 });
    let mut table = Node::new("a:tbl");
    push(&mut table, Node::new("a:tblPr"));
    let mut grid = Node::new("a:tblGrid");
    for _ in 0..cols {
        push(
            &mut grid,
            node("a:gridCol", &[("w", (840 * 9525 / cols).to_string())]),
        );
    }
    push(&mut table, grid);
    for (row_idx, row) in rows.iter().enumerate() {
        let values = row
            .as_array()
            .filter(|r| r.len() == cols)
            .ok_or_else(|| anyhow::anyhow!("表格第 {} 行列数与表头不符", row_idx + 1))?;
        let mut tr = node("a:tr", &[("h", (height * 9525 / rows.len()).to_string())]);
        for v in values {
            let value = v
                .as_str()
                .filter(|s| s.chars().count() <= 200 && xml_text_valid(s))
                .ok_or_else(|| anyhow::anyhow!("每格应为不超过 200 字的有效文本"))?;
            push(&mut tr, cell(value, row_idx == 0));
        }
        push(&mut table, tr);
    }
    let mut data = node(
        "a:graphicData",
        &[(
            "uri",
            "http://schemas.openxmlformats.org/drawingml/2006/table".into(),
        )],
    );
    push(&mut data, table);
    graphic_frame(
        4,
        "Table",
        &json!({"bbox":{"x":40,"y":if caption{200}else{125},"width":840,"height":height}}),
        data,
    )
}

//! Bounded local spreadsheet evaluation with IronCalc. Original package members are preserved.
use super::{
    archive, csv_rows, selected_members, shared_strings,
    xml::{self, Item, Node},
    zip_text,
};
use anyhow::{Result, ensure};
use ironcalc_base::{Model, cell::CellValue, types::CellType};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, HashMap},
    sync::OnceLock,
};
const MAX_CELLS: usize = 10_000;
const MAX_FORMULAS: usize = 1000;
#[derive(Clone)]
struct Cell {
    address: String,
    row: i32,
    column: i32,
    input: String,
    kind: String,
    complex: bool,
    style: String,
}
#[derive(Clone)]
struct Sheet {
    id: String,
    name: String,
    cells: Vec<Cell>,
    column_widths: BTreeMap<i32, f64>,
}
pub fn address(row: i32, column: i32) -> String {
    let mut value = column;
    let mut name = String::new();
    while value > 0 {
        value -= 1;
        name.insert(0, (b'A' + (value % 26) as u8) as char);
        value /= 26;
    }
    format!("{name}{row}")
}
pub fn coordinate(value: &str) -> Result<(i32, i32)> {
    let split = value
        .find(|c: char| c.is_ascii_digit())
        .ok_or_else(|| anyhow::anyhow!("单元格地址无效"))?;
    let (mut column, letters) = (0i32, &value[..split]);
    ensure!(
        !letters.is_empty()
            && letters.len() <= 3
            && letters.bytes().all(|b| b.is_ascii_uppercase()),
        "单元格列地址无效"
    );
    for c in letters.bytes() {
        column = column * 26 + i32::from(c - b'A' + 1)
    }
    let row = value[split..].parse::<i32>()?;
    ensure!(
        (1..=5000).contains(&row) && (1..=256).contains(&column),
        "本地表格编辑最多5000行、256列"
    );
    Ok((row, column))
}
fn formula_guard(formula: &str, cost: &mut usize) -> std::result::Result<(), String> {
    if formula.len() > 4000 {
        return Err("公式超过4000字节".into());
    }
    let mut masked = String::new();
    let (mut quoted, mut single, mut depth) = (false, false, 0usize);
    let mut chars = formula.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '"' && !single {
            if quoted && chars.peek() == Some(&'"') {
                chars.next();
                masked.push_str("  ");
                continue;
            }
            quoted = !quoted;
            masked.push(' ')
        } else if c == '\'' && !quoted {
            single = !single;
            masked.push(' ')
        } else if quoted || single {
            masked.push(' ')
        } else {
            if c == '(' {
                depth += 1;
                if depth > 64 {
                    return Err("公式嵌套超过64层".into());
                }
            }
            if c == ')' {
                depth = depth.saturating_sub(1)
            }
            masked.push(c)
        }
    }
    if masked.contains(['[', ']', '\\', '{', '}', '&']) {
        return Err("外部工作簿、数组常量和扩展语法不在本地求值范围".into());
    }
    static FUNCTIONS: OnceLock<std::result::Result<regex::Regex, regex::Error>> = OnceLock::new();
    let function = FUNCTIONS
        .get_or_init(|| regex::Regex::new(r"(?i)([a-z_][a-z0-9_.]*)\s*\("))
        .as_ref()
        .map_err(ToString::to_string)?;
    const ALLOWED: &[&str] = &[
        "SUM",
        "AVERAGE",
        "MIN",
        "MAX",
        "COUNT",
        "COUNTA",
        "COUNTBLANK",
        "IF",
        "IFERROR",
        "IFNA",
        "AND",
        "OR",
        "NOT",
        "ABS",
        "ROUND",
        "ROUNDUP",
        "ROUNDDOWN",
        "INT",
        "TRUNC",
        "MOD",
        "POWER",
        "SQRT",
        "SIGN",
        "CEILING",
        "FLOOR",
        "SUMIF",
        "SUMIFS",
        "COUNTIF",
        "COUNTIFS",
        "AVERAGEIF",
        "AVERAGEIFS",
        "LEN",
        "LEFT",
        "RIGHT",
        "MID",
        "UPPER",
        "LOWER",
        "TRIM",
        "EXACT",
        "ISNUMBER",
        "ISTEXT",
        "ISBLANK",
        "ISERROR",
        "ISERR",
        "ISNA",
        "TRUE",
        "FALSE",
        "VLOOKUP",
        "HLOOKUP",
        "MATCH",
        "INDEX",
    ];
    for captures in function.captures_iter(&masked) {
        if !ALLOWED.contains(&captures[1].to_ascii_uppercase().as_str()) {
            return Err(format!("本地暂不求值函数 {}", &captures[1]));
        }
    }
    static REFERENCES: OnceLock<std::result::Result<regex::Regex, regex::Error>> = OnceLock::new();
    let references=REFERENCES.get_or_init(||regex::Regex::new(r"(?i)(?:^|[^a-z0-9_])\$?([a-z]{1,3})\$?([0-9]{1,7})(?::\$?([a-z]{1,3})\$?([0-9]{1,7}))?")).as_ref().map_err(ToString::to_string)?;
    for captures in references.captures_iter(&masked) {
        let first = coordinate(&format!(
            "{}{}",
            captures[1].to_ascii_uppercase(),
            &captures[2]
        ))
        .map_err(|e| e.to_string())?;
        let area = if captures.get(3).is_some() {
            let last = coordinate(&format!(
                "{}{}",
                captures[3].to_ascii_uppercase(),
                &captures[4]
            ))
            .map_err(|e| e.to_string())?;
            ((last.0 - first.0).unsigned_abs() as usize + 1)
                * ((last.1 - first.1).unsigned_abs() as usize + 1)
        } else {
            1
        };
        *cost = cost.saturating_add(area);
        if *cost > 500_000 {
            return Err("工作簿公式引用总量超过500000个单元".into());
        }
    }
    // Whole row/column ranges can expand beyond the declared bounds in an engine.
    let stripped = references.replace_all(&masked, " ");
    if stripped.contains(':') {
        return Err("仅支持有界A1:B10范围；不计算整行/整列范围".into());
    }
    Ok(())
}
fn worksheet_cells(tree: &Node, shared: &[String]) -> Result<Vec<Cell>> {
    let mut nodes = Vec::new();
    tree.descendants("c", &mut nodes);
    ensure!(nodes.len() <= MAX_CELLS, "工作表最多10000个已使用单元");
    let mut cells = Vec::new();
    for node in nodes {
        let addr = node.attr("r").to_owned();
        let (row, column) = coordinate(&addr)?;
        let kind = node.attr("t");
        let raw = node.child("v").map(Node::text).unwrap_or_default();
        let input = if let Some(formula) = node.child("f") {
            if formula.text().is_empty() {
                "=WB_UNSUPPORTED_SHARED()".into()
            } else {
                format!("={}", formula.text())
            }
        } else if kind == "s" {
            shared
                .get(raw.parse::<usize>()?)
                .ok_or_else(|| anyhow::anyhow!("共享文本索引无效"))?
                .clone()
        } else if kind == "inlineStr" {
            let mut text = Vec::new();
            node.descendants("t", &mut text);
            text.into_iter().map(Node::text).collect()
        } else if kind == "b" {
            if raw == "1" {
                "TRUE".into()
            } else {
                "FALSE".into()
            }
        } else {
            raw
        };
        cells.push(Cell {
            address: addr,
            row,
            column,
            input,
            kind: if node.child("f").is_some() {
                "formula"
            } else if matches!(kind, "s" | "inlineStr" | "str") {
                "string"
            } else if kind == "b" {
                "boolean"
            } else {
                "number"
            }
            .into(),
            complex: node
                .child("f")
                .is_some_and(|formula| !formula.attrs.is_empty()),
            style: node.attr("s").into(),
        });
    }
    Ok(cells)
}
fn worksheet_column_widths(tree: &Node) -> BTreeMap<i32, f64> {
    let mut widths = BTreeMap::new();
    if let Some(columns) = tree
        .child("worksheet")
        .and_then(|sheet| sheet.child("cols"))
    {
        for column in columns.children().filter(|node| node.local() == "col") {
            let (Ok(first), Ok(last), Ok(width)) = (
                column.attr("min").parse::<i32>(),
                column.attr("max").parse::<i32>(),
                column.attr("width").parse::<f64>(),
            ) else {
                continue;
            };
            if width.is_finite() && width > 0.0 {
                for index in first.max(1)..=last.min(256) {
                    widths.insert(index, width);
                }
            }
        }
    }
    widths
}
fn xlsx_sheets(bytes: &[u8]) -> Result<Vec<Sheet>> {
    let mut zip = archive(bytes)?;
    let members = selected_members(&mut zip, "xlsx")?;
    ensure!(members.len() <= 50, "本地求值最多50张工作表");
    let shared = shared_strings(&mut zip)?;
    let mut names = HashMap::new();
    if let (Ok(workbook), Ok(rels)) = (
        zip_text(&mut zip, "xl/workbook.xml"),
        zip_text(&mut zip, "xl/_rels/workbook.xml.rels"),
    ) {
        let book = xml::parse(&workbook)?;
        let relations = xml::parse(&rels)?;
        let mut entries = Vec::new();
        relations.descendants("Relationship", &mut entries);
        let targets = entries
            .iter()
            .filter(|node| node.attr("TargetMode") != "External")
            .map(|node| (node.attr("Id"), node.attr("Target")))
            .collect::<HashMap<_, _>>();
        let mut sheets = Vec::new();
        book.descendants("sheet", &mut sheets);
        for sheet in sheets {
            if let Some(target) = targets.get(sheet.attr("r:id")) {
                let target = target.trim_start_matches('/');
                let member = if target.starts_with("xl/") {
                    target.to_owned()
                } else {
                    format!("xl/{target}")
                };
                names.insert(member, sheet.attr("name").to_owned());
            }
        }
    }
    let mut result = Vec::new();
    for (n, id) in members.into_iter().enumerate() {
        let tree = xml::parse(&zip_text(&mut zip, &id)?)?;
        let cells = worksheet_cells(&tree, &shared)?;
        result.push(Sheet {
            name: names
                .get(&id)
                .cloned()
                .unwrap_or_else(|| format!("Sheet{}", n + 1)),
            id,
            cells,
            column_widths: worksheet_column_widths(&tree),
        })
    }
    Ok(result)
}
fn evaluate(sheets: &[Sheet]) -> Result<Vec<Value>> {
    ensure!(
        sheets.iter().map(|sheet| sheet.cells.len()).sum::<usize>() <= MAX_CELLS,
        "工作簿最多10000个已使用单元"
    );
    let mut model = Model::new_empty("workbench", "en", "UTC", "en").map_err(anyhow::Error::msg)?;
    for (n, sheet) in sheets.iter().enumerate() {
        if n == 0 {
            model
                .rename_sheet_by_index(0, &sheet.name)
                .map_err(anyhow::Error::msg)?
        } else {
            model.add_sheet(&sheet.name).map_err(anyhow::Error::msg)?
        }
    }
    let (mut count, mut cost) = (0usize, 0usize);
    let mut denied = HashMap::new();
    for (n, sheet) in sheets.iter().enumerate() {
        for cell in &sheet.cells {
            ensure!(cell.input.len() <= 100_000, "单元格输入超过100 KB");
            let input =
                if cell.kind == "formula" || cell.input.starts_with('=') && cell.kind == "auto" {
                    count += 1;
                    let reason = if count > MAX_FORMULAS {
                        Some("公式超过1000个".into())
                    } else if cell.complex {
                        Some("共享/数组公式保留原包，不在本地重写计算".into())
                    } else {
                        formula_guard(&cell.input, &mut cost).err()
                    };
                    if let Some(reason) = reason {
                        denied.insert((n, cell.address.clone()), reason);
                        "=WB_UNSUPPORTED()".into()
                    } else {
                        cell.input.clone()
                    }
                } else if cell.kind == "string" {
                    format!("'{}", cell.input)
                } else {
                    cell.input.clone()
                };
            model
                .set_user_input(n as u32, cell.row, cell.column, input)
                .map_err(anyhow::Error::msg)?
        }
    }
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| model.evaluate()))
        .map_err(|_| anyhow::anyhow!("本地公式引擎拒绝了此工作簿"))?;
    let mut output = Vec::new();
    for (n, sheet) in sheets.iter().enumerate() {
        let mut cells = Vec::new();
        for cell in &sheet.cells {
            let value = match model
                .get_cell_value_by_index(n as u32, cell.row, cell.column)
                .map_err(anyhow::Error::msg)?
            {
                CellValue::None => Value::Null,
                CellValue::Number(value) => json!(value),
                CellValue::String(value) => json!(value),
                CellValue::Boolean(value) => json!(value),
            };
            let error = denied.get(&(n, cell.address.clone())).cloned().or_else(|| {
                matches!(
                    model.get_cell_type(n as u32, cell.row, cell.column),
                    Ok(CellType::ErrorValue)
                )
                .then(|| {
                    model
                        .get_formatted_cell_value(n as u32, cell.row, cell.column)
                        .unwrap_or_default()
                })
            });
            cells.push(json!({"address":cell.address,"row":cell.row,"column":cell.column,"input":cell.input,"value":value,"display":model.get_formatted_cell_value(n as u32,cell.row,cell.column).map_err(anyhow::Error::msg)?,"formula":cell.kind=="formula"||cell.input.starts_with('=')&&cell.kind=="auto","error":error,"style_id":cell.style,"complex_formula":cell.complex}));
        }
        let rows = sheet.cells.iter().map(|cell| cell.row).max().unwrap_or(0);
        let columns = sheet
            .cells
            .iter()
            .map(|cell| cell.column)
            .max()
            .unwrap_or(0);
        output.push(json!({"id":sheet.id,"name":sheet.name,"cells":cells,"row_count":rows,"column_count":columns,"column_widths":sheet.column_widths}));
    }
    Ok(output)
}
pub fn csv_view(source: &str, separator: char) -> Result<Vec<Value>> {
    let rows = csv_rows(source, separator)?;
    let mut cells = Vec::new();
    for (r, row) in rows.iter().enumerate() {
        for (c, input) in row.iter().enumerate() {
            cells.push(Cell {
                address: address(r as i32 + 1, c as i32 + 1),
                row: r as i32 + 1,
                column: c as i32 + 1,
                input: input.clone(),
                kind: "auto".into(),
                complex: false,
                style: String::new(),
            })
        }
    }
    evaluate(&[Sheet {
        id: "csv".into(),
        name: "Sheet1".into(),
        cells,
        column_widths: BTreeMap::new(),
    }])
}
pub fn xlsx_view(bytes: &[u8]) -> Result<Vec<Value>> {
    evaluate(&xlsx_sheets(bytes)?)
}
fn cell_content(node: &mut Node, input: &str, computed: Option<&Value>) {
    node.remove_children(&["f", "v", "is"]);
    node.attrs.remove("t");
    if let Some(formula) = input.strip_prefix('=') {
        let mut f = Node::new("f");
        f.set_text(formula.into());
        node.children.push(Item::Element(f));
        if let Some(value) = computed {
            let mut v = Node::new("v");
            match value["value"].clone() {
                Value::Number(number) => v.set_text(number.to_string()),
                Value::Bool(boolean) => {
                    node.attrs.insert("t".into(), "b".into());
                    v.set_text(if boolean { "1" } else { "0" }.into())
                }
                Value::String(text) => {
                    node.attrs.insert(
                        "t".into(),
                        if value["error"].is_null() { "str" } else { "e" }.into(),
                    );
                    v.set_text(text)
                }
                _ => v.set_text("0".into()),
            }
            node.children.push(Item::Element(v))
        }
    } else if input.eq_ignore_ascii_case("true") || input.eq_ignore_ascii_case("false") {
        node.attrs.insert("t".into(), "b".into());
        let mut v = Node::new("v");
        v.set_text(
            if input.eq_ignore_ascii_case("true") {
                "1"
            } else {
                "0"
            }
            .into(),
        );
        node.children.push(Item::Element(v))
    } else if let Some(number) = input
        .parse::<f64>()
        .ok()
        .filter(|number| number.is_finite())
    {
        let mut v = Node::new("v");
        v.set_text(number.to_string());
        node.children.push(Item::Element(v))
    } else {
        node.attrs.insert("t".into(), "inlineStr".into());
        let mut text = Node::new("t");
        text.attrs.insert("xml:space".into(), "preserve".into());
        text.set_text(input.strip_prefix('\'').unwrap_or(input).into());
        let mut inline = Node::new("is");
        inline.children.push(Item::Element(text));
        node.children.push(Item::Element(inline));
    }
}
pub fn rewrite(
    xml_source: &str,
    member: &str,
    changes: &HashMap<String, String>,
    computed: &[Value],
) -> Result<String> {
    let mut tree = xml::parse(xml_source)?;
    let worksheet = tree
        .children_mut()
        .find(|node| node.local() == "worksheet")
        .ok_or_else(|| anyhow::anyhow!("工作表根无效"))?;
    let data = worksheet.ensure_child("sheetData")?;
    let mut rows = BTreeMap::new();
    let mut other = Vec::new();
    for item in std::mem::take(&mut data.children) {
        if let Item::Element(node) = &item
            && node.local() == "row"
        {
            let row = node.attr("r").parse::<i32>()?;
            ensure!((1..=5000).contains(&row), "工作表行号超限");
            rows.insert(row, node.clone());
            continue;
        }
        other.push(item)
    }
    let prefix = format!("{member}#");
    let mut updates = BTreeMap::new();
    for (id, input) in changes {
        if let Some(addr) = id.strip_prefix(&prefix) {
            let (row, column) = coordinate(addr)?;
            updates.insert((row, column), input);
        }
    }
    for ((row, column), input) in &updates {
        let row_node = rows.entry(*row).or_insert_with(|| {
            let mut node = Node::new("row");
            node.attrs.insert("r".into(), row.to_string());
            node
        });
        let addr = address(*row, *column);
        let position = row_node.children.iter().position(
            |item| matches!(item,Item::Element(node) if node.local()=="c"&&node.attr("r")==addr),
        );
        if position.is_none() {
            let mut cell = Node::new("c");
            cell.attrs.insert("r".into(), addr.clone());
            row_node.children.push(Item::Element(cell));
        }
        if let Some(node) = row_node
            .children_mut()
            .find(|node| node.local() == "c" && node.attr("r") == addr)
        {
            cell_content(
                node,
                input,
                computed.iter().find(|value| value["address"] == addr),
            )
        }
    }
    // Recalculate caches only for supported plain formulas. Preserve complex/shared formulas verbatim.
    for row in rows.values_mut() {
        for node in row.children_mut().filter(|node| node.local() == "c") {
            if node
                .child("f")
                .is_some_and(|formula| formula.attrs.is_empty())
            {
                let addr = node.attr("r").to_owned();
                if let Some(value) = computed.iter().find(|value| {
                    value["address"] == addr
                        && value["formula"] == true
                        && value["complex_formula"] != true
                }) {
                    let input = value["input"].as_str().unwrap_or("");
                    cell_content(node, input, Some(value));
                }
            }
        }
        row.children.sort_by_key(|item| match item {
            Item::Element(node) if node.local() == "c" => coordinate(node.attr("r"))
                .map(|(_, column)| column)
                .unwrap_or(i32::MAX),
            _ => i32::MAX,
        });
    }
    data.children = rows.into_values().map(Item::Element).chain(other).collect();
    xml::render(&tree)
}
pub fn changed_view(bytes: &[u8], changes: &HashMap<String, String>) -> Result<Vec<Value>> {
    let mut sheets = xlsx_sheets(bytes)?;
    for sheet in &mut sheets {
        for (id, input) in changes {
            if let Some(addr) = id.strip_prefix(&format!("{}#", sheet.id)) {
                let (row, column) = coordinate(addr)?;
                if let Some(cell) = sheet.cells.iter_mut().find(|cell| cell.address == addr) {
                    cell.input = input.clone();
                    cell.kind = "auto".into();
                    cell.complex = false
                } else {
                    sheet.cells.push(Cell {
                        address: addr.into(),
                        row,
                        column,
                        input: input.clone(),
                        kind: "auto".into(),
                        complex: false,
                        style: String::new(),
                    })
                }
            }
        }
    }
    evaluate(&sheets)
}

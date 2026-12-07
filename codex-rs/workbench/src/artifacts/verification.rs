use anyhow::{Result, ensure};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::HashMap;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Check {
    #[serde(default)]
    contains: Vec<String>,
    sheet: Option<String>,
    #[serde(default)]
    scenarios: Vec<Scenario>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Scenario {
    #[serde(default)]
    inputs: HashMap<String, String>,
    expect: HashMap<String, String>,
}

pub(crate) fn check(path: &str, bytes: &[u8], check: &Value) -> Result<Value> {
    let check: Check = serde_json::from_value(check.clone())?;
    ensure!(
        matches!(super::extension(path).as_str(), "docx" | "pptx" | "xlsx"),
        "请选择 Office 交付文件"
    );
    ensure!(
        !check.contains.is_empty() || !check.scenarios.is_empty(),
        "缺少内容验收条件"
    );
    ensure!(
        check.contains.len() <= 64 && check.scenarios.len() <= 8,
        "校验条件过多"
    );
    let presentation = super::extension(path) == "pptx";
    if presentation {
        super::office_table_check::check(bytes)?;
    }
    let view = super::parse(path, bytes)?;
    let sheets = view["sheets"].as_array().into_iter().flatten();
    let mut text = Vec::new();
    if super::extension(path) == "xlsx" {
        let selected: Vec<_> = sheets
            .filter(|s| check.sheet.as_deref().is_none_or(|n| s["name"] == n))
            .collect();
        ensure!(!selected.is_empty(), "找不到要核验的工作表");
        text.extend(
            selected
                .iter()
                .flat_map(|s| s["cells"].as_array().into_iter().flatten())
                .filter_map(|c| c["input"].as_str().map(str::to_owned)),
        );
    } else {
        paragraphs(&view["structure"]["sections"], &mut text);
        if text.is_empty() {
            text.extend(
                view["parts"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|p| p["text"].as_str().map(str::to_owned)),
            );
        }
    }
    for needle in &check.contains {
        ensure!(
            !needle.trim().is_empty()
                && needle.len() <= 4000
                && text.iter().any(|p| {
                    if needle.starts_with('=') && super::extension(path) == "xlsx" {
                        p == needle
                    } else {
                        p.contains(needle)
                    }
                }),
            "未匹配交付内容：{needle}"
        );
    }
    for scenario in &check.scenarios {
        ensure!(super::extension(path) == "xlsx", "场景重算需要 XLSX 文件");
        let sheet = view["sheets"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|s| check.sheet.as_deref().is_some_and(|name| s["name"] == name))
            .ok_or_else(|| anyhow::anyhow!("找不到要重算的工作表"))?;
        let sheet_id = sheet["id"]
            .as_str()
            .ok_or_else(|| anyhow::anyhow!("缺少表格 ID"))?;
        ensure!(
            scenario.inputs.len() <= 32 && (1..=32).contains(&scenario.expect.len()),
            "每个重算场景需提供结果，最多32个输入与结果"
        );
        let mut edits = HashMap::new();
        for (address, input) in &scenario.inputs {
            ensure!(
                input.len() <= 1000
                    && !input.starts_with('=')
                    && !scenario.expect.contains_key(address),
                "重算输入不能代替结果或引入公式"
            );
            ensure!(
                cell(sheet, address).is_some_and(|c| c["formula"] == false),
                "重算输入单元格无效：{address}"
            );
            edits.insert(format!("{sheet_id}#{address}"), input.clone());
        }
        let recalculated;
        let actual = if edits.is_empty() {
            sheet
        } else {
            recalculated = super::spreadsheet::changed_view(bytes, &edits)?;
            recalculated
                .iter()
                .find(|s| s["id"] == sheet_id)
                .ok_or_else(|| anyhow::anyhow!("重算结果缺少工作表"))?
        };
        for (address, expected) in &scenario.expect {
            ensure!(
                cell(actual, address)
                    .is_some_and(|c| c["error"].is_null()
                        && c["display"].as_str() == Some(expected.as_str())),
                "工作表 {sheet_id} 的 {address} 重算结果与 {expected} 不符"
            );
        }
    }
    Ok(json!({"path":path,"matched":check.contains.len(),"scenarios":check.scenarios.len()}))
}

fn cell<'a>(sheet: &'a Value, address: &str) -> Option<&'a Value> {
    sheet["cells"]
        .as_array()?
        .iter()
        .find(|c| c["address"] == address)
}

fn paragraphs(node: &Value, out: &mut Vec<String>) {
    if let Some(runs) = node["runs"].as_array() {
        out.push(runs.iter().filter_map(|run| run["text"].as_str()).collect());
    } else if let Some(items) = node.as_array() {
        for item in items {
            paragraphs(item, out);
        }
    } else if let Some(object) = node.as_object() {
        for item in object.values() {
            paragraphs(item, out);
        }
    }
}

//! Inert Notebook v4 inputs and saved outputs; no kernel or external resource access.
use super::{bound_parts, part, source_text};
use anyhow::{Result, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde_json::{Value, json};

fn strings(value: &Value) -> Option<String> {
    if let Some(value) = value.as_str() {
        return Some(value.into());
    }
    value
        .as_array()?
        .iter()
        .map(|value| value.as_str())
        .collect::<Option<Vec<_>>>()
        .map(|values| values.join(""))
}
pub fn parse(bytes: &[u8]) -> Result<Value> {
    let notebook: Value = serde_json::from_slice(bytes)?;
    ensure!(notebook["nbformat"] == 4, "仅支持Notebook v4");
    let cells = notebook["cells"]
        .as_array()
        .ok_or_else(|| anyhow::anyhow!("Notebook没有cells"))?;
    ensure!(cells.len() <= 1000, "Notebook最多1000个单元");
    let mut parts = Vec::new();
    let mut rendered = Vec::new();
    let mut remaining = 4_000_000usize;
    let mut remaining_outputs = 1000usize;
    let mut truncated = false;
    for (n, cell) in cells.iter().enumerate() {
        let source = source_text(&cell["source"])?;
        let kind = cell["cell_type"].as_str().unwrap_or("raw");
        parts.push(part(
            format!("cell:{n}"),
            format!("单元 {} · {kind}", n + 1),
            source,
        ));
        let mut outputs = Vec::new();
        if let Some(values) = cell["outputs"].as_array() {
            for (index, output) in values.iter().enumerate().take(100) {
                if remaining_outputs == 0 {
                    truncated = true;
                    break;
                }
                remaining_outputs -= 1;
                let mut representations = Vec::new();
                let data = &output["data"];
                for mime in [
                    "image/png",
                    "image/jpeg",
                    "text/html",
                    "text/markdown",
                    "text/plain",
                ] {
                    let Some(value) = strings(&data[mime]) else {
                        continue;
                    };
                    if value.len() > 2_000_000 || value.len() > remaining {
                        truncated = true;
                        continue;
                    }
                    remaining -= value.len();
                    if mime.starts_with("image/") {
                        let encoded = value
                            .chars()
                            .filter(|c| !c.is_ascii_whitespace())
                            .collect::<String>();
                        let bytes = STANDARD.decode(encoded)?;
                        let extension = super::objects::validate_image(&bytes)?;
                        representations.push(json!({"mime":if extension=="png"{"image/png"}else{"image/jpeg"},"data":STANDARD.encode(bytes)}));
                    } else {
                        representations.push(json!({"mime":mime,"text":value}));
                    }
                }
                let kind = output["output_type"].as_str().unwrap_or("unknown");
                let text = if kind == "stream" {
                    strings(&output["text"])
                } else if kind == "error" {
                    Some(format!(
                        "{}: {}\n{}",
                        output["ename"].as_str().unwrap_or("Error"),
                        output["evalue"].as_str().unwrap_or(""),
                        output["traceback"]
                            .as_array()
                            .map(|values| values
                                .iter()
                                .filter_map(Value::as_str)
                                .collect::<Vec<_>>()
                                .join("\n"))
                            .unwrap_or_default()
                    ))
                } else {
                    None
                };
                if let Some(text) = text {
                    if text.len() <= remaining && text.len() <= 1_000_000 {
                        remaining -= text.len();
                        representations.push(json!({"mime":"text/plain","text":text}));
                    } else {
                        truncated = true;
                    }
                }
                outputs.push(json!({"index":index,"kind":kind,"execution_count":output["execution_count"],"representations":representations}));
            }
            truncated |= values.len() > 100;
        }
        rendered.push(json!({"id":format!("cell:{n}"),"cell_type":kind,"execution_count":cell["execution_count"],"outputs":outputs}));
    }
    bound_parts(&parts)?;
    Ok(
        json!({"kind":"notebook","parts":parts,"cells":rendered,"outputs_truncated":truncated,"editable":true,"notice":"显示已保存的Notebook输出；HTML在无网络、无宿主权限的独立沙箱中预览，不运行内核。修改代码会清除该单元旧输出。输出最多每单元100项/总1000项/4MB，超限时明确省略。"}),
    )
}

//! Final-delivery checks on directly specified DrawingML paint. Unknown theme or
//! inherited paint must not be mistaken for black text or a white background.
use super::{
    archive, selected_members,
    xml::{self, Node},
    zip_text,
};
use anyhow::{Result, ensure};

fn luminance(props: Option<&Node>) -> Option<f64> {
    let color = props?.child("solidFill")?.child("srgbClr")?;
    if color.children().next().is_some() {
        return None;
    } // tint, shade or alpha transform
    let rgb = color.attr("val").as_bytes();
    if rgb.len() != 6 || !rgb.iter().all(u8::is_ascii_hexdigit) {
        return None;
    }
    let mut y = 0.0;
    for (digits, w) in rgb.chunks_exact(2).zip([0.2126, 0.7152, 0.0722]) {
        let s = u8::from_str_radix(std::str::from_utf8(digits).ok()?, 16).ok()? as f64 / 255.0;
        y += w * if s <= 0.04045 {
            s / 12.92
        } else {
            ((s + 0.055) / 1.055).powf(2.4)
        };
    }
    Some(y)
}

fn check_cell(cell: &Node, slide: usize, row: usize, column: usize) -> Result<()> {
    let bg = luminance(cell.child("tcPr"));
    let Some(body) = cell.child("txBody") else {
        return Ok(());
    };
    for p in body.children().filter(|n| n.local() == "p") {
        for run in p.children().filter(|n| matches!(n.local(), "r" | "fld")) {
            if run.child("t").is_none_or(|t| t.text().trim().is_empty()) {
                continue;
            }
            let direct = run.child("rPr");
            let default = p.child("pPr").and_then(|v| v.child("defRPr"));
            // A visible outline, effect or highlight can change glyph/background paint.
            if direct.into_iter().chain(default).any(|props| {
                props
                    .children()
                    .any(|n| matches!(n.local(), "ln" | "effectLst" | "effectDag" | "highlight"))
            }) {
                continue;
            }
            let Some(style) = direct.into_iter().chain(default).find(|props| {
                props.children().any(|n| {
                    matches!(
                        n.local(),
                        "noFill" | "solidFill" | "gradFill" | "blipFill" | "pattFill" | "grpFill"
                    )
                })
            }) else {
                continue;
            };
            let invisible = style.child("noFill").is_some();
            let insufficient = bg
                .zip(luminance(Some(style)))
                .is_some_and(|(a, b)| (a.max(b) + 0.05) / (a.min(b) + 0.05) < 3.0);
            ensure!(
                !invisible && !insufficient,
                "第 {slide} 页表格第 {row} 行第 {column} 列文字不可见或前景/背景对比度低于 3:1。请为文字和单元格指定清晰对比的实色，再重新校验。"
            );
        }
    }
    Ok(())
}

pub fn check(bytes: &[u8]) -> Result<()> {
    let mut zip = archive(bytes)?;
    for (slide, member) in selected_members(&mut zip, "pptx")?.iter().enumerate() {
        let tree = xml::parse(&zip_text(&mut zip, member)?)?;
        let mut tables = Vec::new();
        tree.descendants("tbl", &mut tables);
        for table in tables {
            for (r, row) in table.children().filter(|n| n.local() == "tr").enumerate() {
                for (c, cell) in row.children().filter(|n| n.local() == "tc").enumerate() {
                    check_cell(cell, slide + 1, r + 1, c + 1)?;
                }
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(fg: &str, bg: &str) -> Result<()> {
        let tree = xml::parse(&format!(
            "<tc><txBody><p><r><rPr>{fg}</rPr><t>细项</t></r></p></txBody><tcPr>{bg}</tcPr></tc>"
        ))?;
        check_cell(tree.child("tc").unwrap(), 2, 1, 1)
    }

    #[test]
    fn rejects_invisible_or_low_contrast_text_without_guessing_theme_colors() {
        let white = "<solidFill><srgbClr val='FFFFFF'/></solidFill>";
        let pale = "<solidFill><srgbClr val='D9E2F3'/></solidFill>";
        let dark = "<solidFill><srgbClr val='172B40'/></solidFill>";
        let theme = "<solidFill><schemeClr val='accent1'/></solidFill>";
        let err = sample("<noFill/>", "").unwrap_err().to_string();
        assert!(err.contains("第 2 页表格第 1 行第 1 列"), "{err}");
        assert!(sample(pale, white).is_err());
        assert!(sample(white, white).is_err());
        assert!(sample(white, dark).is_ok());
        assert!(sample(pale, theme).is_ok());
        assert!(sample(theme, white).is_ok());
        assert!(sample(white, "").is_ok());
        assert!(sample("<ln/><noFill/>", white).is_ok());
        assert!(
            sample(
                "<solidFill><srgbClr val='FFFFFF'><shade val='15000'/></srgbClr></solidFill>",
                white
            )
            .is_ok()
        );
    }
}

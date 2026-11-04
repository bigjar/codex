//! DrawingML group coordinates are local; API frames are slide-space bounds.
//! Keep the full affine transform for rendering, and invert bounds only when
//! their width/height uniquely determine the original local rectangle.
use super::{Node, Value, json};
use anyhow::{Result, ensure};

const EMU: f64 = 9525.0;
#[derive(Clone, Copy, Debug)]
struct Matrix([f64; 6]);
impl Matrix {
    const ID: Self = Self([1.0, 0.0, 0.0, 1.0, 0.0, 0.0]);
    fn product(self, rhs: Self) -> Self {
        let [a, b, c, d, e, f] = self.0;
        let [g, h, i, j, k, l] = rhs.0;
        Self([
            a * g + c * h,
            b * g + d * h,
            a * i + c * j,
            b * i + d * j,
            a * k + c * l + e,
            b * k + d * l + f,
        ])
    }
    fn translate(x: f64, y: f64) -> Self {
        Self([1.0, 0.0, 0.0, 1.0, x, y])
    }
    fn scale(x: f64, y: f64) -> Self {
        Self([x, 0.0, 0.0, y, 0.0, 0.0])
    }
    fn point(self, x: f64, y: f64) -> (f64, f64) {
        let [a, b, c, d, e, f] = self.0;
        (a * x + c * y + e, b * x + d * y + f)
    }
    fn inverse(self) -> Result<Self> {
        let [a, b, c, d, e, f] = self.0;
        let det = a * d - b * c;
        ensure!(
            det.is_finite() && det.abs() > 1e-12,
            "组合坐标不可逆，位置只读"
        );
        Ok(Self([
            d / det,
            -b / det,
            -c / det,
            a / det,
            (c * f - d * e) / det,
            (b * e - a * f) / det,
        ]))
    }
    fn valid(self) -> bool {
        self.0.iter().all(|n| n.is_finite() && n.abs() <= 1e9)
    }
}
fn clean(n: f64) -> f64 {
    if n.abs() < 1e-9 {
        0.0
    } else if (n - n.round()).abs() < 1e-8 {
        n.round()
    } else {
        n
    }
}
fn number(n: &Node, key: &str) -> Result<f64> {
    let value = n.attr(key).parse::<f64>()?;
    ensure!(
        value.is_finite() && value.abs() <= i32::MAX as f64,
        "组合坐标超出有效范围"
    );
    Ok(value / EMU)
}
fn pair(n: &Node, child: &str, x: &str, y: &str) -> Result<(f64, f64)> {
    let n = n
        .child(child)
        .ok_or_else(|| anyhow::anyhow!("组合缺少{child}坐标"))?;
    Ok((number(n, x)?, number(n, y)?))
}
fn orientation(n: Option<&Node>) -> Result<Matrix> {
    let Some(n) = n else { return Ok(Matrix::ID) };
    let angle = if n.attr("rot").is_empty() {
        0.0
    } else {
        n.attr("rot").parse::<f64>()? / 60_000.0
    };
    ensure!(
        angle.is_finite() && angle.abs() <= 360_000.0,
        "对象旋转无效"
    );
    let flip = |key: &str| -> Result<f64> {
        match n.attr(key) {
            "" | "0" | "false" => Ok(1.0),
            "1" | "true" => Ok(-1.0),
            _ => anyhow::bail!("对象翻转无效"),
        }
    };
    let radians = angle.to_radians();
    let (s, c) = radians.sin_cos();
    Ok(Matrix([clean(c), clean(s), clean(-s), clean(c), 0.0, 0.0])
        .product(Matrix::scale(flip("flipH")?, flip("flipV")?)))
}
fn group(n: &Node) -> Result<Matrix> {
    let x = n
        .child("grpSpPr")
        .and_then(|n| n.child("xfrm"))
        .ok_or_else(|| anyhow::anyhow!("组合缺少显式变换，坐标只读"))?;
    let (ox, oy) = pair(x, "off", "x", "y")?;
    let (w, h) = pair(x, "ext", "cx", "cy")?;
    let (cx, cy) = pair(x, "chOff", "x", "y")?;
    let (cw, ch) = pair(x, "chExt", "cx", "cy")?;
    ensure!(
        w > 0.0 && h > 0.0 && cw > 0.0 && ch > 0.0,
        "组合尺寸为零或负数，坐标只读"
    );
    let result = Matrix::translate(ox + w / 2.0, oy + h / 2.0)
        .product(orientation(Some(x))?)
        .product(Matrix::translate(-w / 2.0, -h / 2.0))
        .product(Matrix::scale(w / cw, h / ch))
        .product(Matrix::translate(-cx, -cy));
    ensure!(result.valid(), "组合变换超出可呈现范围");
    Ok(result)
}
pub(super) fn id(n: &Node) -> &str {
    n.children()
        .find_map(|n| {
            matches!(
                n.local(),
                "nvSpPr" | "nvPicPr" | "nvGraphicFramePr" | "nvGrpSpPr"
            )
            .then(|| n.child("cNvPr").map(|n| n.attr("id")))
            .flatten()
        })
        .unwrap_or("")
}
fn xfrm(n: &Node) -> Option<&Node> {
    n.child("spPr")
        .and_then(|n| n.child("xfrm"))
        .or_else(|| n.child("xfrm"))
}
#[derive(Clone)]
pub(super) struct Geometry {
    parent: Matrix,
    direction: Matrix,
    render: Matrix,
    width: f64,
    height: f64,
    bbox: Value,
    reason: Option<String>,
    valid: bool,
    pub groups: Vec<String>,
    layer: usize,
    layers: usize,
}
impl Geometry {
    fn from(
        n: &Node,
        parent: Matrix,
        groups: Vec<String>,
        layer: usize,
        layers: usize,
        inherited: Option<String>,
        fallback: usize,
    ) -> Self {
        let mut reason = inherited;
        let mut valid = reason.is_none();
        let transform = xfrm(n);
        if let Some(transform) = transform {
            let parsed =
                pair(transform, "off", "x", "y").and_then(|_| pair(transform, "ext", "cx", "cy"));
            if let Err(error) = parsed {
                valid = false;
                reason.get_or_insert_with(|| format!("对象坐标无效：{error}"));
            }
        }
        let frame = transform.map(super::frame).unwrap_or_else(
            || json!({"x":20.0,"y":20.0+fallback as f64*80.0,"width":900.0,"height":75.0}),
        );
        let x = frame["x"].as_f64().unwrap_or(0.0);
        let y = frame["y"].as_f64().unwrap_or(0.0);
        let width = frame["width"].as_f64().unwrap_or(400.0);
        let height = frame["height"].as_f64().unwrap_or(240.0);
        if !groups.is_empty() && transform.is_none() {
            valid = false;
            reason.get_or_insert_with(|| "组合子对象缺少显式坐标，位置只读".into());
        }
        let direction = orientation(transform).unwrap_or_else(|error| {
            valid = false;
            reason.get_or_insert_with(|| error.to_string());
            Matrix::ID
        });
        let render = parent
            .product(Matrix::translate(x + width / 2.0, y + height / 2.0))
            .product(direction)
            .product(Matrix::translate(-width / 2.0, -height / 2.0));
        let points = [(0.0, 0.0), (width, 0.0), (0.0, height), (width, height)]
            .map(|(x, y)| render.point(x, y));
        let min = |axis: usize| {
            points
                .iter()
                .map(|p| if axis == 0 { p.0 } else { p.1 })
                .fold(f64::INFINITY, f64::min)
        };
        let max = |axis: usize| {
            points
                .iter()
                .map(|p| if axis == 0 { p.0 } else { p.1 })
                .fold(f64::NEG_INFINITY, f64::max)
        };
        if !render.valid()
            || !points
                .iter()
                .all(|(x, y)| x.is_finite() && y.is_finite() && x.abs() <= 1e9 && y.abs() <= 1e9)
            || width <= 0.0
            || height <= 0.0
        {
            valid = false;
            reason.get_or_insert_with(|| "对象变换或尺寸无效，位置只读".into());
        }
        let global_direction = parent.product(direction);
        let [a, b, c, d, _, _] = global_direction.0;
        let determinant = a.abs() * d.abs() - b.abs() * c.abs();
        let magnitude = (a.abs() * d.abs() + b.abs() * c.abs()).max(1e-12);
        if determinant.abs() / magnitude < 1e-6 || parent.inverse().is_err() {
            reason.get_or_insert_with(|| "当前组合/旋转的边界无法唯一反解尺寸，位置只读".into());
        }
        Self {
            parent,
            direction,
            render,
            width,
            height,
            bbox: if valid {
                json!({"x":clean(min(0)),"y":clean(min(1)),"width":clean(max(0)-min(0)),"height":clean(max(1)-min(1))})
            } else {
                json!({"x":20.0,"y":20.0+fallback as f64*80.0,"width":900.0,"height":75.0})
            },
            reason,
            valid,
            groups,
            layer,
            layers,
        }
    }
    pub fn apply(&self, block: &mut Value, unique: bool) {
        block["bbox"] = self.bbox.clone();
        block["group_path"] = json!(self.groups);
        block["layer_index"] = json!(self.layer);
        block["layer_count"] = json!(self.layers);
        block["object_editable"] = json!(unique);
        block["frame_editable"] = json!(unique && self.reason.is_none());
        block["geometry_valid"] = json!(self.valid);
        if !unique {
            block["geometry_notice"] = json!("对象ID为空或重复，结构操作只读");
        } else if let Some(reason) = &self.reason {
            block["geometry_notice"] = json!(reason);
        }
        let [a, b, c, d, _, _] = self.render.0;
        if self.valid
            && ((a - 1.0).abs() > 1e-9
                || b.abs() > 1e-9
                || c.abs() > 1e-9
                || (d - 1.0).abs() > 1e-9)
        {
            block["render_transform"] = json!(self.render.0.map(clean));
            block["render_size"] = json!({"width":self.width,"height":self.height});
        }
    }
    fn local_frame(&self, op: &Value) -> Result<(i64, i64, i64, i64)> {
        ensure!(
            self.reason.is_none(),
            "{}",
            self.reason.as_deref().unwrap_or("位置只读")
        );
        let (x, y, w, h) = super::bbox(op)?;
        let (x, y, w, h) = (
            x as f64 / EMU,
            y as f64 / EMU,
            w as f64 / EMU,
            h as f64 / EMU,
        );
        let (cx, cy) = self.parent.inverse()?.point(x + w / 2.0, y + h / 2.0);
        let [a, b, c, d, _, _] = self.parent.product(self.direction).0;
        let (a, b, c, d) = (a.abs(), b.abs(), c.abs(), d.abs());
        let det = a * d - b * c;
        let width = (w * d - c * h) / det;
        let height = (a * h - b * w) / det;
        ensure!(
            width > 0.0 && height > 0.0,
            "该边界尺寸与固定组合/旋转不兼容，请调整宽高比例"
        );
        let values = [
            (cx - width / 2.0) * EMU,
            (cy - height / 2.0) * EMU,
            width * EMU,
            height * EMU,
        ];
        ensure!(
            values
                .iter()
                .all(|n| n.is_finite() && n.abs() <= i32::MAX as f64),
            "反解后的局部坐标越界"
        );
        let values = values.map(|n| n.round() as i64);
        ensure!(values[2] > 0 && values[3] > 0, "反解后的对象尺寸过小");
        Ok((values[0], values[1], values[2], values[3]))
    }
}
pub(super) struct Entry<'a> {
    pub node: &'a Node,
    pub geometry: Geometry,
    pub unique: bool,
}
pub(super) fn layout(tree: &Node) -> Vec<Entry<'_>> {
    let mut all = Vec::new();
    tree.descendants("cNvPr", &mut all);
    let mut counts = std::collections::BTreeMap::new();
    for n in all {
        *counts.entry(n.attr("id")).or_insert(0usize) += 1;
    }
    fn visit<'a>(
        n: &'a Node,
        parent: Matrix,
        groups: &[String],
        inherited: Option<String>,
        counts: &std::collections::BTreeMap<&str, usize>,
        entries: &mut Vec<Entry<'a>>,
    ) {
        let children = n
            .children()
            .filter(|n| matches!(n.local(), "sp" | "pic" | "graphicFrame" | "grpSp"))
            .collect::<Vec<_>>();
        for (layer, child) in children.iter().enumerate() {
            if child.local() == "grpSp" {
                let mut path = groups.to_vec();
                path.push(id(child).to_owned());
                let mut reason = inherited.clone();
                let matrix = group(child).unwrap_or_else(|error| {
                    reason.get_or_insert_with(|| error.to_string());
                    Matrix::ID
                });
                visit(
                    child,
                    parent.product(matrix),
                    &path,
                    reason,
                    counts,
                    entries,
                );
            } else {
                let object = id(child);
                entries.push(Entry {
                    node: child,
                    geometry: Geometry::from(
                        child,
                        parent,
                        groups.to_vec(),
                        layer,
                        children.len(),
                        inherited.clone(),
                        entries.len(),
                    ),
                    unique: !object.is_empty() && counts.get(object) == Some(&1),
                });
            }
        }
    }
    let mut roots = Vec::new();
    tree.descendants("spTree", &mut roots);
    let mut entries = Vec::new();
    if let Some(root) = roots.first() {
        let explicit = root.child("grpSpPr").and_then(|n| n.child("xfrm"));
        let nonzero = explicit.is_some_and(|n| {
            n.children().any(|n| {
                n.attrs
                    .values()
                    .any(|v| v.parse::<f64>().is_ok_and(|v| v != 0.0))
            })
        });
        let mut reason = None;
        let parent = if nonzero {
            group(root).unwrap_or_else(|error| {
                reason = Some(error.to_string());
                Matrix::ID
            })
        } else {
            Matrix::ID
        };
        visit(root, parent, &[], reason, &counts, &mut entries);
    }
    entries
}
pub(super) fn require_object(tree: &Node, object: &str) -> Result<Geometry> {
    let entry = layout(tree)
        .into_iter()
        .find(|e| id(e.node) == object)
        .ok_or_else(|| anyhow::anyhow!("对象不存在"))?;
    ensure!(entry.unique, "对象ID为空或重复，未修改文件");
    Ok(entry.geometry)
}
pub(super) fn set_frame(tree: &mut Node, object: &str, op: &Value) -> Result<()> {
    let geometry = require_object(tree, object)?;
    let (x, y, w, h) = geometry.local_frame(op)?;
    let n = super::find_object_mut(tree, object).ok_or_else(|| anyhow::anyhow!("对象不存在"))?;
    let graphic = n.local() == "graphicFrame";
    let props = if graphic {
        n
    } else {
        n.ensure_child("p:spPr")?
    };
    let transform = props.ensure_child(if graphic { "p:xfrm" } else { "a:xfrm" })?;
    let off = transform.ensure_child("a:off")?;
    off.attrs.insert("x".into(), x.to_string());
    off.attrs.insert("y".into(), y.to_string());
    let ext = transform.ensure_child("a:ext")?;
    ext.attrs.insert("cx".into(), w.to_string());
    ext.attrs.insert("cy".into(), h.to_string());
    Ok(())
}
pub(super) fn remove_or_move(tree: &mut Node, object: &str, index: Option<usize>) -> Result<()> {
    let _ = require_object(tree, object)?;
    fn change(n: &mut Node, object: &str, index: Option<usize>) -> Result<bool> {
        let children = n
            .children
            .iter()
            .enumerate()
            .filter_map(|(i, n)| {
                if let super::Item::Element(n) = n {
                    matches!(n.local(), "sp" | "pic" | "graphicFrame" | "grpSp")
                        .then_some((i, id(n).to_owned()))
                } else {
                    None
                }
            })
            .collect::<Vec<_>>();
        if let Some((position, _)) = children.iter().find(|(_, id)| id == object) {
            if let Some(index) = index {
                ensure!(index < children.len(), "同一组合内的对象层级越界");
                let target = children[index].0;
                let item = n.children.remove(*position);
                n.children.insert(target, item);
            } else {
                n.children.remove(*position);
            }
            return Ok(true);
        }
        for child in n.children_mut() {
            if change(child, object, index)? {
                return Ok(true);
            }
        }
        Ok(false)
    }
    ensure!(change(tree, object, index)?, "对象不存在");
    Ok(())
}

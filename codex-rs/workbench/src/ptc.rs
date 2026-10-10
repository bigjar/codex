//! Python-shaped AST interpreter. Python code is never executed or imported.
use crate::{runtime::RunContext, tools};
use anyhow::{Result, bail, ensure};
use rustpython_parser::{Parse, ast};
use serde_json::{Value, json};
use std::{collections::HashMap, sync::Arc};

#[derive(Clone, Debug)]
enum PValue {
    Json(Value),
    List(Vec<PValue>),
    Call(String, Value),
}
impl PValue {
    fn json(self) -> Result<Value> {
        match self {
            Self::Json(v) => Ok(v),
            Self::List(v) => Ok(Value::Array(
                v.into_iter().map(Self::json).collect::<Result<_>>()?,
            )),
            Self::Call(..) => bail!("tool_call 描述不能作为 JSON 返回"),
        }
    }
    fn truth(&self) -> bool {
        match self {
            Self::Json(v) => match v {
                Value::Null => false,
                Value::Bool(b) => *b,
                Value::Number(n) => n.as_f64().unwrap_or(0.) != 0.,
                Value::String(s) => !s.is_empty(),
                Value::Array(a) => !a.is_empty(),
                Value::Object(o) => !o.is_empty(),
            },
            Self::List(v) => !v.is_empty(),
            Self::Call(..) => true,
        }
    }
}
struct Interpreter {
    ctx: Arc<RunContext>,
    parent: String,
    env: HashMap<String, PValue>,
    calls: usize,
}
pub async fn run(ctx: Arc<RunContext>, code: &str, parent: &str) -> Result<Value> {
    ensure!(code.chars().count() <= 8000, "代码超过8000字符限制");
    let suite = ast::Suite::parse(code, "<ptc>")?;
    ensure!(suite.len() <= 40, "语句超过40条限制");
    let mut count = 0;
    for statement in &suite {
        validate_stmt(statement, &mut count)?;
    }
    ensure!(count <= 240, "AST 超过240节点限制");
    let mut interpreter = Interpreter {
        ctx,
        parent: parent.into(),
        env: HashMap::new(),
        calls: 0,
    };
    for statement in &suite {
        interpreter.statement(statement).await?;
    }
    let result = interpreter
        .env
        .remove("result")
        .ok_or_else(|| anyhow::anyhow!("必须设置 result"))?
        .json()?;
    ensure!(
        result.to_string().len() <= 40_000,
        "result 超过40000字符限制"
    );
    Ok(result)
}
fn validate_stmt(stmt: &ast::Stmt, count: &mut usize) -> Result<()> {
    *count += 1;
    match stmt {
        ast::Stmt::Assign(a) => {
            ensure!(
                a.targets.len() == 1 && matches!(a.targets[0], ast::Expr::Name(_)),
                "赋值目标必须是单个变量"
            );
            validate_expr(&a.value, count)
        }
        ast::Stmt::If(a) => {
            validate_expr(&a.test, count)?;
            for s in a.body.iter().chain(&a.orelse) {
                validate_stmt(s, count)?;
            }
            Ok(())
        }
        ast::Stmt::Expr(a) => validate_expr(&a.value, count),
        _ => bail!("禁止 import、循环、函数定义及其他语句"),
    }
}
fn validate_expr(expr: &ast::Expr, count: &mut usize) -> Result<()> {
    *count += 1;
    ensure!(*count <= 240, "AST 超过240节点限制");
    match expr {
        ast::Expr::Constant(_) | ast::Expr::Name(_) => Ok(()),
        ast::Expr::List(a) => {
            for e in &a.elts {
                validate_expr(e, count)?;
            }
            Ok(())
        }
        ast::Expr::Tuple(a) => {
            for e in &a.elts {
                validate_expr(e, count)?;
            }
            Ok(())
        }
        ast::Expr::Dict(a) => {
            for key in &a.keys {
                validate_expr(
                    key.as_ref()
                        .ok_or_else(|| anyhow::anyhow!("禁止字典展开"))?,
                    count,
                )?;
            }
            for e in &a.values {
                validate_expr(e, count)?;
            }
            Ok(())
        }
        ast::Expr::Subscript(a) => {
            validate_expr(&a.value, count)?;
            validate_expr(&a.slice, count)
        }
        ast::Expr::Slice(a) => {
            for e in [&a.lower, &a.upper, &a.step].into_iter().flatten() {
                validate_expr(e, count)?;
            }
            Ok(())
        }
        ast::Expr::UnaryOp(a) => validate_expr(&a.operand, count),
        ast::Expr::BinOp(a) => {
            validate_expr(&a.left, count)?;
            validate_expr(&a.right, count)
        }
        ast::Expr::BoolOp(a) => {
            for e in &a.values {
                validate_expr(e, count)?;
            }
            Ok(())
        }
        ast::Expr::Compare(a) => {
            validate_expr(&a.left, count)?;
            for e in &a.comparators {
                validate_expr(e, count)?;
            }
            Ok(())
        }
        ast::Expr::IfExp(a) => {
            validate_expr(&a.test, count)?;
            validate_expr(&a.body, count)?;
            validate_expr(&a.orelse, count)
        }
        ast::Expr::Call(a) => {
            ensure!(
                matches!(&*a.func, ast::Expr::Name(n) if matches!(n.id.as_str(), "call_tool"|"tool_call"|"parallel"|"len"|"sorted"|"sum"|"min"|"max"))
                    && a.keywords.is_empty(),
                "SDK只接受普通函数和位置参数"
            );
            for e in &a.args {
                validate_expr(e, count)?;
            }
            Ok(())
        }
        _ => bail!("禁止属性访问、推导式与其他表达式"),
    }
}
fn numeric(v: &Value) -> Result<f64> {
    if let Some(n) = v.as_f64() {
        Ok(n)
    } else if let Some(b) = v.as_bool() {
        Ok(if b { 1. } else { 0. })
    } else {
        bail!("需要数字")
    }
}
fn number(n: f64, integral: bool) -> Result<Value> {
    ensure!(n.is_finite(), "数值计算越界");
    Ok(
        if integral && n.fract() == 0. && n.abs() < i64::MAX as f64 {
            json!(n as i64)
        } else {
            json!(n)
        },
    )
}
fn compare(left: &Value, right: &Value) -> Result<std::cmp::Ordering> {
    if let (Ok(a), Ok(b)) = (numeric(left), numeric(right)) {
        Ok(a.partial_cmp(&b).unwrap_or(std::cmp::Ordering::Equal))
    } else if let (Some(a), Some(b)) = (left.as_str(), right.as_str()) {
        Ok(a.cmp(b))
    } else {
        bail!("值不可比较")
    }
}
impl Interpreter {
    #[async_recursion::async_recursion]
    async fn statement(&mut self, stmt: &ast::Stmt) -> Result<()> {
        match stmt {
            ast::Stmt::Assign(a) => {
                let ast::Expr::Name(name) = &a.targets[0] else {
                    bail!("赋值目标无效")
                };
                let value = self.expression(&a.value).await?;
                self.env.insert(name.id.to_string(), value);
            }
            ast::Stmt::If(a) => {
                let branch = if self.expression(&a.test).await?.truth() {
                    &a.body
                } else {
                    &a.orelse
                };
                for s in branch {
                    self.statement(s).await?;
                }
            }
            ast::Stmt::Expr(a) => {
                self.expression(&a.value).await?;
            }
            _ => bail!("语句被禁止"),
        };
        Ok(())
    }
    #[async_recursion::async_recursion]
    async fn expression(&mut self, e: &ast::Expr) -> Result<PValue> {
        ensure!(!self.ctx.cancel.is_cancelled(), "任务已取消");
        match e {
            ast::Expr::Constant(a) => Ok(PValue::Json(match &a.value {
                ast::Constant::None => Value::Null,
                ast::Constant::Bool(b) => json!(b),
                ast::Constant::Str(s) => json!(s),
                ast::Constant::Int(i) => json!(i.to_string().parse::<i64>()?),
                ast::Constant::Float(f) => json!(f),
                _ => bail!("常量类型禁止"),
            })),
            ast::Expr::Name(a) => self
                .env
                .get(a.id.as_str())
                .cloned()
                .ok_or_else(|| anyhow::anyhow!("变量未定义：{}", a.id)),
            ast::Expr::List(a) => {
                let mut items = Vec::new();
                for e in &a.elts {
                    items.push(self.expression(e).await?);
                }
                Ok(PValue::List(items))
            }
            ast::Expr::Tuple(a) => {
                let mut items = Vec::new();
                for e in &a.elts {
                    items.push(self.expression(e).await?);
                }
                Ok(PValue::List(items))
            }
            ast::Expr::Dict(a) => {
                let mut values = serde_json::Map::new();
                for (k, v) in a.keys.iter().zip(&a.values) {
                    let key = self
                        .expression(k.as_ref().ok_or_else(|| anyhow::anyhow!("禁止字典展开"))?)
                        .await?
                        .json()?;
                    let value = self.expression(v).await?.json()?;
                    values.insert(
                        key.as_str()
                            .ok_or_else(|| anyhow::anyhow!("JSON字典键必须是字符串"))?
                            .into(),
                        value,
                    );
                }
                Ok(PValue::Json(Value::Object(values)))
            }
            ast::Expr::BoolOp(a) => {
                let mut last = PValue::Json(Value::Null);
                for e in &a.values {
                    last = self.expression(e).await?;
                    if (a.op == ast::BoolOp::And && !last.truth())
                        || (a.op == ast::BoolOp::Or && last.truth())
                    {
                        break;
                    }
                }
                Ok(last)
            }
            ast::Expr::IfExp(a) => {
                if self.expression(&a.test).await?.truth() {
                    self.expression(&a.body).await
                } else {
                    self.expression(&a.orelse).await
                }
            }
            ast::Expr::UnaryOp(a) => {
                let v = self.expression(&a.operand).await?;
                Ok(PValue::Json(match a.op {
                    ast::UnaryOp::Not => json!(!v.truth()),
                    ast::UnaryOp::UAdd => v.json()?,
                    ast::UnaryOp::USub => {
                        let v = v.json()?;
                        number(-numeric(&v)?, v.is_i64())?
                    }
                    _ => bail!("运算符禁止"),
                }))
            }
            ast::Expr::BinOp(a) => {
                let l = self.expression(&a.left).await?.json()?;
                let r = self.expression(&a.right).await?.json()?;
                let v = match a.op {
                    ast::Operator::Add if l.is_string() && r.is_string() => {
                        ensure!(
                            l.as_str()
                                .ok_or_else(|| anyhow::anyhow!("运算类型不匹配"))?
                                .len()
                                + r.as_str()
                                    .ok_or_else(|| anyhow::anyhow!("运算类型不匹配"))?
                                    .len()
                                <= 40000,
                            "序列过大"
                        );
                        json!(format!(
                            "{}{}",
                            l.as_str()
                                .ok_or_else(|| anyhow::anyhow!("运算类型不匹配"))?,
                            r.as_str()
                                .ok_or_else(|| anyhow::anyhow!("运算类型不匹配"))?
                        ))
                    }
                    ast::Operator::Add if l.is_array() && r.is_array() => {
                        let mut list = l
                            .as_array()
                            .ok_or_else(|| anyhow::anyhow!("运算类型不匹配"))?
                            .clone();
                        ensure!(
                            list.len()
                                + r.as_array()
                                    .ok_or_else(|| anyhow::anyhow!("运算类型不匹配"))?
                                    .len()
                                <= 40000,
                            "序列过大"
                        );
                        list.extend_from_slice(
                            r.as_array()
                                .ok_or_else(|| anyhow::anyhow!("运算类型不匹配"))?,
                        );
                        json!(list)
                    }
                    ast::Operator::Mult if (l.is_string() || l.is_array()) && r.is_i64() => {
                        let n = r
                            .as_i64()
                            .ok_or_else(|| anyhow::anyhow!("运算类型不匹配"))?
                            .max(0) as usize;
                        let len = if let Some(s) = l.as_str() {
                            s.len()
                        } else {
                            l.as_array()
                                .ok_or_else(|| anyhow::anyhow!("运算类型不匹配"))?
                                .len()
                        };
                        ensure!(len.saturating_mul(n) <= 40000, "序列过大");
                        if let Some(s) = l.as_str() {
                            json!(s.repeat(n))
                        } else {
                            let list = l
                                .as_array()
                                .ok_or_else(|| anyhow::anyhow!("序列类型无效"))?;
                            json!((0..n).flat_map(|_| list.clone()).collect::<Vec<_>>())
                        }
                    }
                    _ => {
                        let x = numeric(&l)?;
                        let y = numeric(&r)?;
                        let value = match a.op {
                            ast::Operator::Add => x + y,
                            ast::Operator::Sub => x - y,
                            ast::Operator::Mult => x * y,
                            ast::Operator::Div => {
                                ensure!(y != 0., "除零");
                                x / y
                            }
                            ast::Operator::Mod => {
                                ensure!(y != 0., "除零");
                                x - y * (x / y).floor()
                            }
                            _ => bail!("运算符禁止"),
                        };
                        number(
                            value,
                            l.is_i64() && r.is_i64() && a.op != ast::Operator::Div,
                        )?
                    }
                };
                Ok(PValue::Json(v))
            }
            ast::Expr::Compare(a) => {
                let mut left = self.expression(&a.left).await?.json()?;
                for (op, e) in a.ops.iter().zip(&a.comparators) {
                    let right = self.expression(e).await?.json()?;
                    let ok = match op {
                        ast::CmpOp::Eq => {
                            left == right
                                || compare(&left, &right).is_ok_and(std::cmp::Ordering::is_eq)
                        }
                        ast::CmpOp::NotEq => {
                            !(left == right
                                || compare(&left, &right).is_ok_and(std::cmp::Ordering::is_eq))
                        }
                        ast::CmpOp::Lt => compare(&left, &right)?.is_lt(),
                        ast::CmpOp::LtE => !compare(&left, &right)?.is_gt(),
                        ast::CmpOp::Gt => compare(&left, &right)?.is_gt(),
                        ast::CmpOp::GtE => !compare(&left, &right)?.is_lt(),
                        ast::CmpOp::In | ast::CmpOp::NotIn => {
                            let contains = if let Some(a) = right.as_array() {
                                a.contains(&left)
                            } else if let (Some(a), Some(b)) = (left.as_str(), right.as_str()) {
                                b.contains(a)
                            } else if let (Some(a), Some(b)) = (left.as_str(), right.as_object()) {
                                b.contains_key(a)
                            } else {
                                bail!("成员运算类型无效")
                            };
                            if *op == ast::CmpOp::NotIn {
                                !contains
                            } else {
                                contains
                            }
                        }
                        _ => bail!("比较运算符禁止"),
                    };
                    if !ok {
                        return Ok(PValue::Json(json!(false)));
                    }
                    left = right;
                }
                Ok(PValue::Json(json!(true)))
            }
            ast::Expr::Subscript(a) => {
                let value = self.expression(&a.value).await?;
                if let ast::Expr::Slice(slice) = &*a.slice {
                    let sequence = value.json()?;
                    let len = sequence
                        .as_array()
                        .map(Vec::len)
                        .or_else(|| sequence.as_str().map(|s| s.chars().count()))
                        .ok_or_else(|| anyhow::anyhow!("切片类型无效"))?
                        as i64;
                    let lower = if let Some(e) = &slice.lower {
                        self.expression(e)
                            .await?
                            .json()?
                            .as_i64()
                            .ok_or_else(|| anyhow::anyhow!("切片下标必须为整数"))?
                    } else {
                        0
                    };
                    let upper = if let Some(e) = &slice.upper {
                        self.expression(e)
                            .await?
                            .json()?
                            .as_i64()
                            .ok_or_else(|| anyhow::anyhow!("切片下标必须为整数"))?
                    } else {
                        len
                    };
                    ensure!(slice.step.is_none(), "不支持切片步长");
                    let norm = |n: i64| if n < 0 { (len + n).max(0) } else { n.min(len) };
                    let (start, end) =
                        (norm(lower) as usize, norm(upper).max(norm(lower)) as usize);
                    return Ok(PValue::Json(if let Some(a) = sequence.as_array() {
                        json!(a[start..end])
                    } else {
                        json!(
                            sequence
                                .as_str()
                                .ok_or_else(|| anyhow::anyhow!("切片需要字符串"))?
                                .chars()
                                .skip(start)
                                .take(end - start)
                                .collect::<String>()
                        )
                    }));
                }
                let index = self.expression(&a.slice).await?.json()?;
                match value {
                    PValue::List(items) => {
                        let i = index
                            .as_i64()
                            .ok_or_else(|| anyhow::anyhow!("下标必须为整数"))?;
                        let i = if i < 0 { items.len() as i64 + i } else { i };
                        items
                            .get(i as usize)
                            .cloned()
                            .ok_or_else(|| anyhow::anyhow!("下标越界"))
                    }
                    PValue::Json(v) => {
                        if let Some(key) = index.as_str() {
                            Ok(PValue::Json(
                                v.get(key)
                                    .cloned()
                                    .ok_or_else(|| anyhow::anyhow!("键不存在"))?,
                            ))
                        } else {
                            let i = index
                                .as_i64()
                                .ok_or_else(|| anyhow::anyhow!("下标类型无效"))?;
                            if let Some(a) = v.as_array() {
                                let i = if i < 0 { a.len() as i64 + i } else { i };
                                Ok(PValue::Json(
                                    a.get(i as usize)
                                        .cloned()
                                        .ok_or_else(|| anyhow::anyhow!("下标越界"))?,
                                ))
                            } else if let Some(s) = v.as_str() {
                                let i = if i < 0 {
                                    s.chars().count() as i64 + i
                                } else {
                                    i
                                };
                                Ok(PValue::Json(json!(
                                    s.chars()
                                        .nth(i as usize)
                                        .ok_or_else(|| anyhow::anyhow!("下标越界"))?
                                        .to_string()
                                )))
                            } else {
                                bail!("不支持下标")
                            }
                        }
                    }
                    _ => bail!("工具描述不能取下标"),
                }
            }
            ast::Expr::Call(a) => {
                let ast::Expr::Name(name) = &*a.func else {
                    bail!("禁止属性调用")
                };
                let mut args = Vec::new();
                for e in &a.args {
                    args.push(self.expression(e).await?);
                }
                match name.id.as_str() {
                    "tool_call" | "call_tool" => {
                        ensure!(args.len() == 2, "工具调用需要两个参数");
                        let tool = args[0]
                            .clone()
                            .json()?
                            .as_str()
                            .ok_or_else(|| anyhow::anyhow!("工具名称必须为字符串"))?
                            .to_string();
                        let parameters = args[1].clone().json()?;
                        ensure!(parameters.is_object(), "工具参数必须为对象");
                        if name.id.as_str() == "tool_call" {
                            Ok(PValue::Call(tool, parameters))
                        } else {
                            self.calls += 1;
                            ensure!(self.calls <= 12, "底层调用超过12次");
                            Ok(PValue::Json(
                                tools::dispatch(
                                    self.ctx.clone(),
                                    &tool,
                                    parameters,
                                    &crate::types::id("ptc-call"),
                                    Some(&self.parent),
                                )
                                .await?,
                            ))
                        }
                    }
                    "parallel" => {
                        ensure!(args.len() == 1, "parallel 需要一个参数");
                        let PValue::List(items) = args.remove(0) else {
                            bail!("parallel 必须是工具描述列表")
                        };
                        let mut calls = Vec::new();
                        for item in items {
                            let PValue::Call(name, args) = item else {
                                bail!("parallel 只能包含 tool_call 描述")
                            };
                            ensure!(
                                tools::concurrent_in(&self.ctx, &name),
                                "parallel 仅允许无副作用工具"
                            );
                            calls.push((name, args));
                        }
                        self.calls += calls.len();
                        ensure!(self.calls <= 12, "底层调用超过12次");
                        let ctx = self.ctx.clone();
                        let parent = self.parent.clone();
                        let outputs =
                            futures::future::try_join_all(calls.into_iter().map(|(name, args)| {
                                let ctx = ctx.clone();
                                let parent = parent.clone();
                                async move {
                                    tools::dispatch(
                                        ctx,
                                        &name,
                                        args,
                                        &crate::types::id("ptc-call"),
                                        Some(&parent),
                                    )
                                    .await
                                }
                            }))
                            .await?;
                        Ok(PValue::Json(json!(outputs)))
                    }
                    "len" => {
                        ensure!(args.len() == 1, "len 需要一个参数");
                        let v = args.remove(0).json()?;
                        Ok(PValue::Json(json!(if let Some(a) = v.as_array() {
                            a.len()
                        } else if let Some(s) = v.as_str() {
                            s.chars().count()
                        } else if let Some(o) = v.as_object() {
                            o.len()
                        } else {
                            bail!("len 参数无效")
                        })))
                    }
                    "sorted" | "sum" | "min" | "max" => {
                        ensure!(!args.is_empty(), "函数参数为空");
                        let mut values = if args.len() == 1 {
                            args.remove(0)
                                .json()?
                                .as_array()
                                .ok_or_else(|| anyhow::anyhow!("参数必须是序列"))?
                                .clone()
                        } else {
                            args.into_iter()
                                .map(PValue::json)
                                .collect::<Result<Vec<_>>>()?
                        };
                        let result = match name.id.as_str() {
                            "sum" => number(
                                values
                                    .iter()
                                    .map(numeric)
                                    .collect::<Result<Vec<_>>>()?
                                    .iter()
                                    .sum(),
                                values.iter().all(Value::is_i64),
                            )?,
                            "sorted" => {
                                for v in &values {
                                    compare(v, v)?;
                                }
                                values.sort_by(|a, b| {
                                    compare(a, b).unwrap_or(std::cmp::Ordering::Equal)
                                });
                                json!(values)
                            }
                            "min" | "max" => {
                                ensure!(!values.is_empty(), "序列为空");
                                values.sort_by(|a, b| {
                                    compare(a, b).unwrap_or(std::cmp::Ordering::Equal)
                                });
                                if name.id.as_str() == "min" {
                                    values.remove(0)
                                } else {
                                    values.pop().ok_or_else(|| anyhow::anyhow!("序列为空"))?
                                }
                            }
                            _ => unreachable!(),
                        };
                        Ok(PValue::Json(result))
                    }
                    _ => bail!("SDK 函数被禁止"),
                }
            }
            _ => bail!("表达式被禁止"),
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    #[test]
    fn rejects_ambient_capabilities_before_execution() {
        for code in [
            "import os",
            "for x in [1]:\n result=x",
            "result=x.y",
            "result=__import__('os')",
        ] {
            let suite = ast::Suite::parse(code, "test").unwrap();
            let mut count = 0;
            let validation = suite.iter().try_for_each(|s| validate_stmt(s, &mut count));
            assert!(validation.is_err());
        }
    }
}

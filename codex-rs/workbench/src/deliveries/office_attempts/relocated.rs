//! A denied temporary script can be attributed to an Office producer only if
//! its two shell steps both failed before execution and the equivalent local
//! producer subsequently ran, received a current byte receipt and was removed.
use super::{command_exit, new_root_entry};
use rustpython_parser::{Parse, ast, ast::Fold, text_size::TextRange};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::LazyLock;

fn denied_script<'a>(command: &'a str, error: &str) -> Option<(&'a str, &'a str)> {
    static HEADER: LazyLock<Option<regex::Regex>> = LazyLock::new(|| {
        regex::Regex::new(r#"^cat > (/tmp/([a-zA-Z_][a-zA-Z_0-9-]{0,63}\.py)) <<(?:'([A-Za-z_]\w{0,31})'|"([A-Za-z_]\w{0,31})")$"#).ok()
    });
    let (head, rest) = command.split_once('\n')?;
    let cap = HEADER.as_ref()?.captures(head)?;
    let (path, script) = (cap.get(1)?.as_str(), cap.get(2)?.as_str());
    let marker = cap.get(3).or_else(|| cap.get(4))?.as_str();
    let (source, launch) = rest.split_once(&format!("\n{marker}\n"))?;
    if source.len() > 16_384 || launch.trim_end_matches('\n') != format!("python3 {path}") {
        return None;
    }
    let (write, open) = error.trim_end_matches('\n').split_once('\n')?;
    let denied_write = format!(
        "sandbox error: sandbox denied exec error, exit code: 2, stdout: , stderr: /bin/sh: {path}: Operation not permitted"
    );
    let (python, failure) = open.split_once(": can't open file ")?;
    (write == denied_write
        && matches!(
            python,
            "/usr/bin/python3" | "/Library/Developer/CommandLineTools/usr/bin/python3"
        )
        && failure == format!("'{path}': [Errno 1] Operation not permitted"))
    .then_some((script, source))
}

pub(super) fn verified(
    root: &Path,
    files: &BTreeMap<String, String>,
    failed: &Value,
    calls: &[Value],
    original: Option<&[Value]>,
) -> bool {
    let Some((script, source)) = failed["arguments"]["command"]
        .as_str()
        .zip(failed["result"]["error"].as_str())
        .and_then(|(cmd, error)| denied_script(cmd, error))
    else {
        return false;
    };
    if !new_root_entry(script, original)
        || !root
            .join(script)
            .symlink_metadata()
            .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
    {
        return false;
    }
    // Wrappers and project reads contribute no provenance. Any intervening
    // editing or execution outside the four expected steps invalidates it.
    let mut steps = calls.iter().filter(|c| {
        !matches!(
            c["name"].as_str(),
            Some("run_code" | "read_file" | "list_files")
        )
    });
    let (Some(create), Some(run), Some(check), Some(clean)) =
        (steps.next(), steps.next(), steps.next(), steps.next())
    else {
        return false;
    };
    if ![create, run, check, clean].iter().all(|c| {
        c["phase"] == "finished"
            && c["result"]["ok"] == true
            && c["result"]["outcome_unknown"] != true
            && c["result"]["_approval_required"] != true
            && c["result"].get("hook_error").is_none()
    }) || create["name"] != "apply_patch"
        || create["arguments"]["path"] != script
        || create["arguments"]["old_text"] != ""
        || run["name"] != "run_command"
        || run["arguments"]["command"] != format!("python3 {script}")
        || run["arguments"].get("delivery_check").is_some()
        || run["arguments"]["run_in_background"] == true
        || run["arguments"]["sandbox_permissions"] == "require_escalated"
        || command_exit(run).is_none_or(|(_, code)| code != 0)
        || check["name"] != "artifact_open"
        || check["arguments"].get("delivery_check").is_none()
        || clean["name"] != "delete_file"
        || clean["arguments"]["path"] != script
    {
        return false;
    }
    let (Some(output), Some(local)) = (
        check["arguments"]["path"].as_str(),
        create["arguments"]["new_text"].as_str(),
    ) else {
        return false;
    };
    files
        .get(output)
        .is_some_and(|sha| check["result"]["verified_files"][output].as_str() == Some(sha))
        && producer(source, output).is_some_and(|program| producer(local, output) == Some(program))
}

fn name(expr: &ast::Expr) -> Option<&str> {
    if let ast::Expr::Name(n) = expr {
        Some(n.id.as_str())
    } else {
        None
    }
}
fn literal(expr: &ast::Expr) -> Option<&str> {
    if let ast::Expr::Constant(c) = expr
        && let ast::Constant::Str(s) = &c.value
    {
        Some(s)
    } else {
        None
    }
}
fn member(expr: &ast::Expr, owner: &str, field: &str) -> bool {
    matches!(expr, ast::Expr::Attribute(a) if name(&a.value)==Some(owner) && a.attr.as_str()==field)
}
fn symbol(id: &str) -> ast::Expr<()> {
    ast::ExprName {
        range: (),
        id: id.into(),
        ctx: ast::ExprContext::Load,
    }
    .into()
}

// Compare parsed programs independent of quote style and source positions.
// Only imports of the two known standard modules may be regrouped. Require
// one top-level OOXML ZIP writer and restrict all other calls to text assembly.
type Program = (BTreeSet<String>, Vec<ast::Stmt<()>>);
fn producer(source: &str, output: &str) -> Option<Program> {
    if source.len() > 16_384 {
        return None;
    }
    let mut body = Vec::new();
    let mut imports = BTreeSet::new();
    let mut definitions = BTreeSet::new();
    let mut writer = None;
    let mut literals = BTreeMap::new();
    for s in ast::Suite::parse(source, "<office producer>").ok()? {
        match &s {
            ast::Stmt::Import(imp) => {
                for n in &imp.names {
                    if n.asname.is_some()
                        || !matches!(n.name.as_str(), "os" | "zipfile")
                        || !imports.insert(n.name.to_string())
                    {
                        return None;
                    }
                }
                continue;
            }
            ast::Stmt::Assign(a) => {
                if let [target] = a.targets.as_slice()
                    && let Some(variable) = name(target)
                {
                    literals.insert(variable.to_owned(), literal(&a.value).map(str::to_owned));
                }
            }
            ast::Stmt::With(w) => {
                let [item] = w.items.as_slice() else {
                    return None;
                };
                let ast::Expr::Call(c) = &item.context_expr else {
                    return None;
                };
                let [path, mode, compression] = c.args.as_slice() else {
                    return None;
                };
                let var = name(path).map(str::to_owned);
                let path_value = literal(path).or_else(|| literals.get(var.as_ref()?)?.as_deref());
                if writer.is_some()
                    || !member(&c.func, "zipfile", "ZipFile")
                    || path_value != Some(output)
                    || literal(mode) != Some("w")
                    || !member(compression, "zipfile", "ZIP_DEFLATED")
                    || !c.keywords.is_empty()
                {
                    return None;
                }
                let archive = name(item.optional_vars.as_deref()?)?.to_owned();
                writer = Some((c.range, var, archive));
            }
            ast::Stmt::FunctionDef(f) => {
                definitions.insert(f.name.to_string());
            }
            _ => {}
        }
        body.push(s);
    }
    if !imports.contains("zipfile") {
        return None;
    }
    let (writer, variable, archive) = writer?;
    let mut guard = Generator {
        writer,
        variable,
        archive,
        output,
        definitions,
        writes: 0,
        assignments: 0,
    };
    let body = guard.fold(body).ok()?;
    (guard.writes > 0 && guard.assignments == usize::from(guard.variable.is_some()))
        .then_some((imports, body))
}

struct Generator<'a> {
    writer: TextRange,
    variable: Option<String>,
    archive: String,
    output: &'a str,
    definitions: BTreeSet<String>,
    writes: usize,
    assignments: usize,
}
impl Fold<TextRange> for Generator<'_> {
    type TargetU = ();
    type Error = ();
    type UserContext = ();
    fn will_map_user(&mut self, _: &TextRange) {}
    fn map_user(&mut self, _: TextRange, _: ()) -> Result<(), ()> {
        Ok(())
    }
    fn fold_stmt(&mut self, s: ast::Stmt) -> Result<ast::Stmt<()>, ()> {
        use ast::Stmt::*;
        match &s {
            Assign(_) | AugAssign(_) | FunctionDef(_) | If(_) | Return(_) | With(_) | Expr(_) => {
                ast::fold::fold_stmt(self, s)
            }
            _ => Err(()),
        }
    }
    fn fold_expr(&mut self, e: ast::Expr) -> Result<ast::Expr<()>, ()> {
        use ast::Expr::*;
        match &e {
            Name(n) if !matches!(n.id.as_str(), "os" | "zipfile") && !n.id.starts_with('_') => {
                if n.ctx == ast::ExprContext::Store
                    && Some(n.id.as_str()) == self.variable.as_deref()
                {
                    self.assignments += 1;
                }
            }
            Constant(_) | BinOp(_) | List(_) | Tuple(_) | ListComp(_) => {}
            Attribute(_) if member(&e, "zipfile", "ZIP_DEFLATED") => {
                return Ok(symbol("$zipfile.ZIP_DEFLATED"));
            }
            Call(c) => {
                let intrinsic = if c.range == self.writer {
                    Some("$zipfile.ZipFile")
                } else if let Attribute(a) = &*c.func
                    && a.attr.as_str() == "getsize"
                    && member(&a.value, "os", "path")
                    && matches!(c.args.as_slice(),[arg] if literal(arg)==Some(self.output) || name(arg).is_some_and(|n| Some(n)==self.variable.as_deref()))
                    && c.keywords.is_empty()
                {
                    Some("$os.path.getsize")
                } else if let Attribute(a) = &*c.func
                    && a.attr.as_str() == "writestr"
                    && name(&a.value) == Some(&self.archive)
                    && matches!(c.args.as_slice(),[path,_] if literal(path).is_some_and(|p| !p.is_empty() && !p.starts_with('/') && p.split('/').all(|part| part!=".." && !part.is_empty())))
                    && c.keywords.is_empty()
                {
                    self.writes += 1;
                    Some("$archive.writestr")
                } else {
                    None
                };
                if let Some(id) = intrinsic {
                    return Ok(ast::ExprCall {
                        range: (),
                        func: Box::new(symbol(id)),
                        args: self.fold(c.args.clone())?,
                        keywords: self.fold(c.keywords.clone())?,
                    }
                    .into());
                }
                if !(name(&c.func)
                    .is_some_and(|n| matches!(n, "zip" | "print") || self.definitions.contains(n))
                    || matches!(&*c.func,Attribute(a) if matches!(a.attr.as_str(),"replace"|"join")))
                {
                    return Err(());
                }
            }
            Attribute(a) if matches!(a.attr.as_str(), "replace" | "join") => {}
            _ => return Err(()),
        }
        ast::fold::fold_expr(self, e)
    }
}

#[cfg(test)]
#[path = "relocated_tests.rs"]
mod tests;

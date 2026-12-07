//! Recognize source-only Python syntax checks. No archived code is executed.
use super::{ordinary, plain_path};
use crate::{runtime::RunContext, types::sha};
use rustpython_parser::{Parse, ast};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

fn name(e: &ast::Expr) -> Option<&str> {
    match e {
        ast::Expr::Name(n) => Some(n.id.as_str()),
        _ => None,
    }
}
fn literal(e: &ast::Expr) -> Option<&str> {
    match e {
        ast::Expr::Constant(c) => match &c.value {
            ast::Constant::Str(s) => Some(s),
            _ => None,
        },
        _ => None,
    }
}
fn call(e: &ast::Expr) -> Option<&ast::ExprCall> {
    match e {
        ast::Expr::Call(c) if c.keywords.is_empty() => Some(c),
        _ => None,
    }
}
/// ast.parse(open(path).read()) with an optional, identical filename argument.
fn parsed_path(e: &ast::Expr) -> Option<&ast::Expr> {
    let parse = call(e)?;
    let ast::Expr::Attribute(method) = parse.func.as_ref() else {
        return None;
    };
    if method.attr.as_str() != "parse" || name(&method.value) != Some("ast") {
        return None;
    }
    let read = call(parse.args.first()?)?;
    let ast::Expr::Attribute(read_fn) = read.func.as_ref() else {
        return None;
    };
    let open = call(&read_fn.value)?;
    if read_fn.attr.as_str() != "read"
        || !read.args.is_empty()
        || name(&open.func) != Some("open")
        || open.args.len() != 1
    {
        return None;
    }
    let p = &open.args[0];
    match parse.args.as_slice() {
        [_] => Some(p),
        [_, f]
            if literal(f).is_some() && literal(f) == literal(p)
                || name(f).is_some() && name(f) == name(p) =>
        {
            Some(p)
        }
        _ => None,
    }
}

#[derive(PartialEq, Debug)]
struct Syntax {
    python: String,
    paths: BTreeSet<String>,
}

fn syntax(command: &str) -> Option<Syntax> {
    if command.len() > 16_000 {
        return None;
    }
    let parse = codex_shell_command::bash::parse_shell_script_into_commands;
    let (dir, step) = if let Some((cd, step)) = command.split_once("&&") {
        let parts = parse(cd)?;
        let [part] = parts.as_slice() else {
            return None;
        };
        let [cmd, folder] = part.as_slice() else {
            return None;
        };
        if cmd != "cd" || !plain_path(folder) {
            return None;
        }
        (folder.to_string(), step)
    } else {
        (String::new(), command)
    };
    let steps = parse(step)?;
    let [words] = steps.as_slice() else {
        return None;
    };
    let [python, flag, source] = words.as_slice() else {
        return None;
    };
    if !python.strip_prefix("python3").is_some_and(|v| {
        v.is_empty()
            || v.strip_prefix('.')
                .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
    }) || flag != "-c"
    {
        return None;
    }
    let suite = ast::Suite::parse(source, "<syntax check>").ok()?;
    let (first, body) = suite.split_first()?;
    let ast::Stmt::Import(import) = first else {
        return None;
    };
    if import.names.len() != 1
        || import.names[0].name.as_str() != "ast"
        || import.names[0].asname.is_some()
    {
        return None;
    }
    let mut paths = BTreeSet::new();
    let mut add = |s: &str| {
        if !plain_path(s) || !s.ends_with(".py") || paths.len() >= 32 {
            return None;
        }
        paths.insert(Path::new(&dir).join(s).to_str()?.to_owned());
        Some(())
    };
    for stmt in body {
        let ast::Stmt::Expr(expr) = stmt else {
            return None;
        };
        if let Some(path) = parsed_path(&expr.value) {
            add(literal(path)?)?;
        } else if let ast::Expr::ListComp(comp) = expr.value.as_ref() {
            let [iter] = comp.generators.as_slice() else {
                return None;
            };
            if iter.is_async
                || !iter.ifs.is_empty()
                || name(&iter.target)? != name(parsed_path(&comp.elt)?)?
                || matches!(name(&iter.target)?, "ast" | "open" | "print")
            {
                return None;
            }
            let ast::Expr::List(seq) = &iter.iter else {
                return None;
            };
            for item in &seq.elts {
                add(literal(item)?)?;
            }
        } else {
            let c = call(&expr.value)?;
            if name(&c.func) != Some("print") || !c.args.iter().all(|v| literal(v).is_some()) {
                return None;
            }
        }
    }
    (!paths.is_empty()).then(|| Syntax {
        python: python.clone(),
        paths,
    })
}

/// CPython's final frames for an unsupported top-level PEP 695 type alias.
/// Restrict the fallback to an anonymous source passed to the standard ast module.
fn old_alias_error(stderr: &str) -> Option<(usize, &str)> {
    if stderr.len() > 16_000 {
        return None;
    }
    let mut lines = stderr.lines().rev();
    if lines.next()? != "SyntaxError: invalid syntax" || lines.next()? != "         ^" {
        return None;
    }
    let line = lines.next()?.strip_prefix("    ")?;
    let (alias, _) = line.strip_prefix("type ")?.split_once(" = ")?;
    if !alias.starts_with(|c: char| c == '_' || c.is_ascii_alphabetic())
        || !alias
            .bytes()
            .all(|b| b == b'_' || b.is_ascii_alphanumeric())
        || line.len() > 2048
    {
        return None;
    }
    let number: usize = lines
        .next()?
        .strip_prefix("  File \"<unknown>\", line ")?
        .parse()
        .ok()?;
    if number == 0
        || !lines
            .next()?
            .trim_start()
            .starts_with("return compile(source, filename, mode, flags")
    {
        return None;
    }
    let frame = lines
        .next()?
        .strip_prefix("  File \"")?
        .strip_suffix(", in parse")?;
    let (path, index) = frame.rsplit_once("\", line ")?;
    let version_dir = Path::new(path.strip_suffix("/ast.py")?)
        .file_name()?
        .to_str()?;
    let minor: u8 = version_dir.strip_prefix("python3.")?.parse().ok()?;
    if !index.bytes().all(|b| b.is_ascii_digit())
        || index.is_empty()
        || minor >= 12
        || !matches!(
            ast::Suite::parse(line, "<type alias>").ok()?.as_slice(),
            [ast::Stmt::TypeAlias(_)]
        )
    {
        return None;
    }
    Some((number, line))
}

fn python_compatibility_required(prompt: &str, baseline: &Value) -> bool {
    let prompt = prompt.to_lowercase();
    [
        "python",
        "解释器",
        "兼容",
        "interpreter",
        "compatib",
        "语法",
        "cpython",
        "pypy",
    ]
    .iter()
    .any(|s| prompt.contains(s))
        || prompt
            .as_bytes()
            .windows(3)
            .any(|s| s[0].is_ascii_digit() && s[1] == b'.' && s[2].is_ascii_digit())
        || baseline["files"].as_object().is_none_or(|files| {
            files.keys().any(|path| {
                matches!(
                    Path::new(path).file_name().and_then(|f| f.to_str()),
                    Some(
                        ".python-version"
                            | ".tool-versions"
                            | "pyproject.toml"
                            | "setup.cfg"
                            | "setup.py"
                            | "tox.ini"
                            | "Pipfile"
                            | "runtime.txt"
                    )
                )
            })
        })
}

fn alias_prefix<'a>(source: &'a str, num: usize, line: &str) -> Option<&'a str> {
    let mut start = 0;
    for (i, current) in source.split_inclusive('\n').enumerate() {
        let end = start + current.len();
        if i + 1 == num {
            return (current.trim_end_matches(['\n', '\r']) == line).then(|| &source[..end]);
        }
        start = end;
    }
    None
}

// Use only immutable host snapshots and original edit bytes with the baseline digest.
fn original_source(
    ctx: &RunContext,
    path: &str,
    baseline: &Value,
    calls: &[Value],
    current: &str,
    current_sha: &str,
    reads: &mut usize,
) -> Option<String> {
    let state = &baseline["files"][path];
    let expected = state["digest"].as_str()?;
    if current_sha == expected {
        return Some(current.to_owned());
    }
    if let Some(text) = state["text"]
        .as_str()
        .filter(|s| sha(s.as_bytes()) == expected)
    {
        return Some(text.to_owned());
    }
    for call in calls.iter().filter(|c| {
        c["name"] == "apply_patch"
            && c["arguments"]["path"] == path
            && c["phase"] == "finished"
            && c["result"]["ok"] == true
    }) {
        let Some(id) = call["result"]["result"]["edit_id"].as_str() else {
            continue;
        };
        *reads = reads.checked_sub(1)?;
        let Some(mut edit) = ctx.app.store.entity("edit", id).ok()? else {
            continue;
        };
        if edit["run_id"] != ctx.rid || edit["path"].as_str() != ctx.root.join(path).to_str() {
            continue;
        }
        if let Value::String(before) = edit["before"].take()
            && before.len() <= crate::workspace::TEXT_LIMIT
            && sha(before.as_bytes()) == expected
        {
            return Some(before);
        }
    }
    None
}

pub(super) fn replacement<'a>(
    ctx: &RunContext,
    failed: &Value,
    later: &'a [Value],
    files: &BTreeMap<String, String>,
    baseline: Option<&Value>,
    calls: &[Value],
    budget: &mut usize,
) -> Option<&'a Value> {
    let check = syntax(failed["arguments"]["command"].as_str()?)?;
    let diagnostic = failed["result"]["result"]["commands"][0]["stderr"].as_str()?;
    if diagnostic.len() > 16_000
        || !diagnostic
            .lines()
            .last()
            .is_some_and(|s| s.starts_with("SyntaxError:") || s.starts_with("IndentationError:"))
    {
        return None;
    }
    // A pinned rerun of the same language version can provide its own final
    // file hashes. Never infer old-interpreter compatibility from a newer parser.
    let observed_receipt = |c: &Value| {
        check.paths.iter().all(|p| {
            files.get(p).is_some_and(|hash| {
                c["result"]["verified_files"][p].as_str() == Some(hash.as_str())
            })
        })
    };
    let mut alias = None;
    let passed = later.iter().find(|c| {
        if !super::before(failed, c)
            || !ordinary(c)
            || c["result"]["ok"] != true
            || c["result"]["result"]["commands"][0]["exit_code"] != 0
        {
            return false;
        }
        let Some(next) = c["arguments"]["command"].as_str().and_then(syntax) else {
            return false;
        };
        if next.paths != check.paths {
            return false;
        }
        if next.python == check.python && observed_receipt(c) {
            return true;
        }
        if check.python != "python3"
            || next.python != "python3.12"
            || !ctx.request.acceptance.is_empty()
            || baseline.is_none_or(|b| {
                b["limited"] != false || python_compatibility_required(&ctx.request.prompt, b)
            })
        {
            return false;
        }
        alias = old_alias_error(diagnostic);
        alias.is_some()
    })?;
    let scope = super::super::scope(ctx);
    let mut remaining = 2_000_000usize;
    let mut reads = 32usize;
    let mut matching = 0;
    for path in &check.paths {
        let expected = files.get(path)?;
        let bytes = super::super::checks::read_bytes(
            &ctx.app,
            &scope,
            path,
            remaining.min(*budget).min(crate::workspace::TEXT_LIMIT) as u64,
        )
        .ok()?;
        *budget = budget.checked_sub(bytes.len())?;
        remaining = remaining.checked_sub(bytes.len())?;
        if sha(&bytes) != *expected {
            return None;
        }
        let source = std::str::from_utf8(&bytes).ok()?;
        ast::Suite::parse(source, path).ok()?;
        if let Some((number, line)) = alias {
            let previous =
                original_source(ctx, path, baseline?, calls, source, expected, &mut reads)?;
            match (
                alias_prefix(&previous, number, line),
                alias_prefix(source, number, line),
            ) {
                (None, None) => {}
                (Some(a), Some(b)) if a == b => matching += 1,
                _ => return None,
            }
        }
    }
    (alias.is_none() || matching == 1).then_some(passed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const OLD: &str = r#"cd libs/code && python3 -c "import ast; ast.parse(open('deepagents_code/config.py').read()); ast.parse(open('deepagents_code/config_manifest.py').read()); ast.parse(open('deepagents_code/_env_vars.py').read()); print('syntax OK')""#;
    const NEW: &str = r#"cd libs/code && python3.12 -c "import ast; [ast.parse(open(f).read(), f) for f in ['deepagents_code/config.py','deepagents_code/config_manifest.py','deepagents_code/_env_vars.py']]; print('syntax OK')""#;
    const TRACE: &str = "Traceback (most recent call last):\n  File \"<string>\", line 1, in <module>\n  File \"/Library/Developer/CommandLineTools/Library/Frameworks/Python3.framework/Versions/3.9/lib/python3.9/ast.py\", line 50, in parse\n    return compile(source, filename, mode, flags,\n  File \"<unknown>\", line 374\n    type _IntKind = Literal[OptionKind.INT, OptionKind.NON_NEGATIVE_INT]\n         ^\nSyntaxError: invalid syntax\n";

    #[test]
    fn matches_plain_source_checks_and_exact_pre_312_diagnostic() {
        let prior = syntax(OLD).unwrap();
        let next = syntax(NEW).unwrap();
        assert_eq!(prior.paths, next.paths);
        assert_eq!(prior.paths.len(), 3);
        assert_eq!(
            (prior.python.as_str(), next.python.as_str()),
            ("python3", "python3.12")
        );
        let (num, line) = old_alias_error(TRACE).unwrap();
        assert_eq!(num, 374);
        for changed in [
            TRACE.replace("python3.9/ast.py", "python3.12/ast.py"),
            TRACE.replace("         ^", "       ^"),
            TRACE.replace("invalid syntax", "'(' was never closed"),
            TRACE.replace("File \"<unknown>\"", "File \"other.py\""),
            TRACE.replace("type _IntKind =", "_IntKind ="),
            TRACE.replace("type _IntKind =", "type _IntKind = invalid + ;"),
            format!("{TRACE}ValueError: other"),
        ] {
            assert!(old_alias_error(&changed).is_none());
        }
        let original = format!("{}{line}\nold tail\n", "# retained prefix\n".repeat(373));
        let current = original.replace("old tail", "new tail");
        assert_eq!(
            alias_prefix(&original, num, line),
            alias_prefix(&current, num, line)
        );
        assert!(alias_prefix(&original, num - 1, line).is_none());
        let changed = current.replacen("retained", "changed", 1);
        assert_ne!(
            alias_prefix(&original, num, line),
            alias_prefix(&changed, num, line)
        );
    }

    #[test]
    fn preserves_extra_assertions_and_explicit_runtime_requirements() {
        for other in [
            OLD.replace("print('syntax OK')", "assert False"),
            OLD.replace("print('syntax OK')", "import pytest"),
            format!("{OLD} | tail -1"),
            OLD.replace(
                "open('deepagents_code/config.py')",
                "open('deepagents_code/config.py','w')",
            ),
            NEW.replace("for f in", "for open in"),
        ] {
            assert!(syntax(&other).is_none(), "{other}");
        }
        assert_ne!(
            syntax(OLD).unwrap().paths,
            syntax(&NEW.replace(",'deepagents_code/_env_vars.py'", ""))
                .unwrap()
                .paths
        );
        let empty = json!({"files":{}});
        for prompt in [
            "保持 Python 3.9",
            "兼容旧解释器",
            "retain interpreter compatibility",
        ] {
            assert!(python_compatibility_required(prompt, &empty));
        }
        assert!(python_compatibility_required(
            "fix path parsing",
            &json!({"files":{"lib/pyproject.toml":{}}})
        ));
        assert!(!python_compatibility_required("fix path parsing", &empty));
    }
}

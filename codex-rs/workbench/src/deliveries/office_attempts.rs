//! Reconcile superseded Office preparation attempts only after the entire final
//! Office delivery has independently passed its byte and workspace checks.
#[path = "office_attempts/relocated.rs"]
mod relocated;

use crate::policy::Progress;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Component, Path};
use std::sync::LazyLock;

pub(super) fn office_path(path: &str) -> bool {
    Path::new(path)
        .extension()
        .and_then(|v| v.to_str())
        .is_some_and(|ext| {
            ["docx", "pptx", "xlsx"]
                .iter()
                .any(|kind| ext.eq_ignore_ascii_case(kind))
        })
}

pub(super) fn superseded(
    root: &Path,
    progress: &Progress,
    files: &BTreeMap<String, String>,
    calls: &[Value],
    original: Option<&[Value]>,
) -> BTreeSet<String> {
    let mut recovered = BTreeSet::new();
    let mut required = BTreeSet::new();
    let mut builders = BTreeMap::new();
    for (index, call) in calls.iter().enumerate() {
        let args = &call["arguments"];
        let result = &call["result"];
        if call["name"] == "apply_patch"
            && result["ok"] == true
            && let (Some(path), Some(source)) = (args["path"].as_str(), args["new_text"].as_str())
        {
            // Link an authoring script to the actual output. A read-only
            // verifier, a repository script and a pre-existing user file do
            // not become optional just because their interpreter failed.
            if new_root_entry(path, original) && writes_office(source, files) {
                builders.insert(path, source);
            } else {
                builders.remove(path);
            }
        }
        if call["name"] == "delete_file"
            && result["ok"] == true
            && let Some(path) = args["path"].as_str()
        {
            builders.remove(path);
        }
        if call["name"] != "run_command" {
            continue;
        }
        let Some(command) = args["command"].as_str() else {
            continue;
        };
        let key = format!("run_command:{command}");
        if !progress.failures.contains(&key) {
            continue;
        }
        recovered.remove(&key);
        if result["ok"] == true {
            required.remove(&key);
            continue;
        }
        // A launcher failure on retry cannot erase a previous failed assertion.
        if !required.insert(key.clone()) {
            continue;
        }
        if call["phase"] != "finished"
            || result["ok"] != false
            || result["outcome_unknown"] != false
            || result["_approval_required"] != false
            || result.get("hook_error").is_some()
            || args.get("delivery_check").is_some()
            || args["run_in_background"] == true
            || args["sandbox_permissions"] == "require_escalated"
        {
            continue;
        }
        if repaired_generator(root, files, &builders, call, &calls[index + 1..])
            || relocated::verified(root, files, call, &calls[index + 1..], original)
        {
            required.remove(&key);
            recovered.insert(key);
            continue;
        }
        let error = result["error"].as_str().unwrap_or("");
        if !error.starts_with("sandbox error: sandbox denied exec error, exit code: ") {
            continue;
        }
        // Workspace language-launcher stubs can fail before any script runs.
        let launcher_unavailable = error.contains("xcode-select: error:")
            || error.contains("realpath:") && error.contains("Operation not permitted");
        let command = command.replace("2>&1", "");
        let command = command.trim();
        let command = command
            .strip_prefix("DEVELOPER_DIR=")
            .and_then(|rest| rest.split_once(' '))
            .filter(|(path, _)| {
                path.starts_with('/')
                    && path
                        .chars()
                        .all(|c| c.is_ascii_alphanumeric() || "/._-".contains(c))
            })
            .map_or(command, |(_, body)| body);
        if codex_shell_command::bash::parse_shell_script_into_commands(command).is_some_and(
            |steps| {
                // Piped filters and display-only companions are not evidence by themselves.
                steps.iter().any(|step| {
                    step.first()
                        .is_some_and(|name| !matches!(name.as_str(), "cd" | "echo" | "grep"))
                }) && steps.iter().all(|step| {
                    preparation_step(root, step, original, &builders, launcher_unavailable)
                })
            },
        ) {
            required.remove(&key);
            recovered.insert(key);
        }
    }
    recovered
}

// Recognize a single direct producer, with an optional root cd and listings of
// verified output paths. Every step must succeed for the shell to return zero.
fn producer_command(
    root: &Path,
    command: &str,
    files: &BTreeMap<String, String>,
) -> Option<(String, String)> {
    let mut producer = None;
    for step in command.split("&&").map(str::trim) {
        if producer.is_none() && step == r#"cd "$PWD""# {
            continue;
        }
        if step.contains([';', '|', '&', '\n', '\r']) {
            return None;
        }
        let commands = codex_shell_command::bash::parse_shell_script_into_commands(step)?;
        let [words] = commands.as_slice() else {
            return None;
        };
        match words.as_slice() {
            [cd, path]
                if producer.is_none() && cd == "cd" && (path == "." || Path::new(path) == root) => {
            }
            [python, script]
                if producer.is_none() && matches!(python.as_str(), "python" | "python3") =>
            {
                let script = script.strip_prefix("./").unwrap_or(script);
                if !script.ends_with(".py") {
                    return None;
                }
                producer = Some((python.clone(), script.to_owned()));
            }
            [ls, args @ ..]
                if producer.is_some()
                    && ls == "ls"
                    && args.iter().any(|arg| files.contains_key(arg))
                    && args.iter().all(|arg| {
                        files.contains_key(arg)
                            || matches!(arg.as_str(), "-la" | "-al" | "-l" | "-a" | "-lh" | "--")
                    }) => {}
            _ => return None,
        }
    }
    producer
}

fn command_exit(call: &Value) -> Option<(&str, i64)> {
    let [row] = call["result"]["result"]["commands"].as_array()?.as_slice() else {
        return None;
    };
    (row["command"] == call["arguments"]["command"] && row["outcome_unknown"] == false)
        .then_some((row["stderr"].as_str()?, row["exit_code"].as_i64()?))
}

fn repaired_generator(
    root: &Path,
    files: &BTreeMap<String, String>,
    builders: &BTreeMap<&str, &str>,
    failed: &Value,
    subsequent: &[Value],
) -> bool {
    let Some((stderr, exit)) = command_exit(failed) else {
        return false;
    };
    // A Python parser diagnostic for the main file occurs before execution.
    // An assertion, imported module failure or traceback from a running script
    // may be a genuine acceptance failure, even when the file is a producer.
    let mut lines = stderr.trim().lines();
    let Some(path) = lines
        .next()
        .and_then(|line| line.trim().strip_prefix("File \""))
        .and_then(|line| line.split_once("\", line "))
        .map(|(path, _)| Path::new(path))
    else {
        return false;
    };
    if exit == 0
        || !lines.last().is_some_and(|line| {
            ["SyntaxError:", "IndentationError:", "TabError:"]
                .iter()
                .any(|kind| line.starts_with(kind))
        })
    {
        return false;
    }
    let Some(command) = failed["arguments"]["command"].as_str() else {
        return false;
    };
    let Some(producer) = producer_command(root, command, files) else {
        return false;
    };
    let script = &producer.1;
    let Some(&original_source) = builders.get(script.as_str()) else {
        return false;
    };
    if path != root.join(script)
        || !root
            .join(script)
            .symlink_metadata()
            .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
    {
        return false;
    }

    // Both script versions must directly write the same named output. Pair its
    // successful retry with a later host verification of the current bytes.
    files.iter().any(|(output, version)| {
        let target = regex::escape(output);
        let literal = format!(r#"(?:'{target}'|"{target}")"#);
        // A generator statement may carry a leading '+' in a malformed patch.
        // Ignore comments and snippets embedded in ordinary print statements.
        let Ok(writer) = regex::Regex::new(&format!(
            r#"(?m)^[ \t]*\+?[ \t]*(?:[a-zA-Z_][a-zA-Z_0-9.]*\.save\(\s*{literal}\s*\)|(?:with[ \t]+|[a-zA-Z_]\w*[ \t]*=[ \t]*)?(?:zipfile\.)?ZipFile\(\s*{literal}\s*,\s*(?:'[wx]'|"[wx]"))"#
        )) else { return false };
        if !writer.is_match(original_source) {
            return false;
        }
        let mut rewritten = false;
        let mut ran = false;
        for call in subsequent {
            let args = &call["arguments"];
            let result = &call["result"];
            if call["phase"] != "finished" || result["ok"] != true || result["outcome_unknown"] == true
                || result["_approval_required"] == true || result.get("hook_error").is_some() {
                continue;
            }
            if call["name"] == "apply_patch" && args["path"].as_str() == Some(script) {
                rewritten = args["new_text"].as_str().is_some_and(|s| s != original_source && writer.is_match(s));
                ran = false;
            } else if call["name"] == "delete_file" && args["path"].as_str() == Some(script) {
                rewritten = false;
            } else if ran && matches!(call["name"].as_str(), Some("artifact_open" | "run_command"))
                && args.get("delivery_check").is_some() && result["verified_files"][output].as_str() == Some(version) {
                return true;
            } else if rewritten && call["name"] == "run_command" && args.get("delivery_check").is_none()
                && args["run_in_background"] != true && args["sandbox_permissions"] != "require_escalated"
                && command_exit(call).is_some_and(|(_, code)| code == 0)
                && args["command"].as_str().and_then(|c| producer_command(root, c, files)).as_ref() == Some(&producer) {
                ran = true;
            }
        }
        false
    })
}

fn writes_office(source: &str, files: &BTreeMap<String, String>) -> bool {
    let writes = source.contains(".save(")
        || source.contains("writeFileSync(")
        || source.contains(".writestr(");
    writes
        && files.keys().any(|path| {
            source.contains(&format!("'{path}'")) || source.contains(&format!("\"{path}\""))
        })
}

// Limit inferred cleanup to new top-level entries. The final diff protects
// original files; the separate baseline includes untouched empty directories.
fn new_root_entry(name: &str, original: Option<&[Value]>) -> bool {
    let mut parts = Path::new(name).components();
    matches!(parts.next(), Some(Component::Normal(_)))
        && parts.next().is_none()
        && !name.starts_with(['-', '.'])
        && original.is_some_and(|names| !names.iter().any(|n| n.as_str() == Some(name)))
}
fn scratch_is_gone(root: &Path, name: &str, original: Option<&[Value]>) -> bool {
    if !new_root_entry(name, original) {
        return false;
    }
    let path = root.join(name);
    match path.symlink_metadata() {
        Err(err) => err.kind() == std::io::ErrorKind::NotFound,
        Ok(meta) if meta.is_dir() => {
            let mut entries = walkdir::WalkDir::new(path).into_iter().take(257);
            // Some OS sandboxes leave empty directories. Files, symlinks,
            // excessive nesting and failed walks require human attention.
            entries
                .by_ref()
                .take(256)
                .all(|e| e.is_ok_and(|e| e.file_type().is_dir()))
                && entries.next().is_none()
        }
        _ => false,
    }
}
fn preparation_step(
    root: &Path,
    step: &[String],
    original: Option<&[Value]>,
    builders: &BTreeMap<&str, &str>,
    launcher_unavailable: bool,
) -> bool {
    let Some((command, args)) = step.split_first() else {
        return false;
    };
    let name = Path::new(command)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("");
    match name {
        "cd" => args.len() == 1 && (args[0] == "." || Path::new(&args[0]) == root),
        "rm" | "rmdir" => {
            let names = args
                .iter()
                .skip_while(|s| matches!(s.as_str(), "-f" | "-r" | "-rf" | "-fr" | "--"))
                .collect::<Vec<_>>();
            !names.is_empty()
                && names
                    .iter()
                    .all(|path| scratch_is_gone(root, path, original))
        }
        "ls" | "cat" => args.iter().all(|s| {
            s.starts_with('-')
                || [
                    "/opt/",
                    "/usr/",
                    "/bin/",
                    "/Library/",
                    "/System/",
                    "/var/select/",
                ]
                .iter()
                .any(|p| s.starts_with(p))
        }),
        "xcode-select" => args == ["-p"],
        "which" => {
            !args.is_empty()
                && args
                    .iter()
                    .all(|a| matches!(a.as_str(), "-a" | "python" | "python3" | "node" | "zip"))
        }
        "echo" => true,
        // A filter on a preceding listing; an independent grep over project
        // files is a possible acceptance check and must remain blocking.
        "grep" => {
            matches!(args,[flag, pattern] if flag=="-i" && pattern.chars().all(char::is_alphanumeric))
                || matches!(args,[i, e, pattern] if i=="-i" && e=="-E" && pattern.chars().all(|c| c.is_alphanumeric() || c=='|'))
        }
        "env" if command == "/usr/bin/env" => {
            preparation_step(root, args, original, builders, launcher_unavailable)
        }
        _ => {
            static PYTHON: LazyLock<Option<regex::Regex>> =
                LazyLock::new(|| regex::Regex::new(r"^python(?:[23](?:\.[0-9]+)?)?$").ok());
            static INSPECT: LazyLock<Option<regex::Regex>> = LazyLock::new(|| {
                regex::Regex::new(r"^\s*(?:import [A-Za-z_][A-Za-z0-9_., ]*;\s*)?print\(\s*(?:[0-9+ ]+|[A-Za-z_][A-Za-z0-9_]*\.(?:__version__|version))\s*\)\s*$").ok()
            });
            PYTHON.as_ref().is_some_and(|re| re.is_match(name))
                && match args {
                    [version] if matches!(version.as_str(), "--version" | "-V") => true,
                    [flag, code] if flag == "-c" => {
                        INSPECT.as_ref().is_some_and(|re| re.is_match(code))
                    }
                    [script] => launcher_unavailable && builders.contains_key(script.as_str()),
                    _ => false,
                }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn failed(command: &str) -> Value {
        json!({"name":"run_command","phase":"finished","arguments":{"command":command},
            "result":{"ok":false,"outcome_unknown":false,"_approval_required":false,
                "error":"sandbox error: sandbox denied exec error, exit code: 1, stdout: , stderr: xcode-select: error: unable to start Python"}})
    }

    #[test]
    fn repaired_office_generator_needs_corrected_run_then_current_receipt() {
        let work = tempfile::tempdir().unwrap();
        let root = work.path();
        let script = "build_docx.py";
        let output = "行动纪要.docx";
        let files = BTreeMap::from([(output.to_owned(), "sha-v2".to_owned())]);
        let first = r#"cd "$PWD" && python3 build_docx.py && ls -la 行动纪要.docx"#;
        let next = r#"cd . && python3 ./build_docx.py && ls -l "行动纪要.docx""#;
        let diagnostic = format!(
            "  File \"{}/{}\", line 1\n    *** Begin Patch\n    ^\nSyntaxError: invalid syntax\n",
            root.display(),
            script
        );
        let cmd = |command: &str, code: i32, stderr: &str| {
            json!({"name":"run_command","phase":"finished","arguments":{"command":command},
                "result":{"ok":code==0,"outcome_unknown":false,"_approval_required":false,
                    "result":{"commands":[{"command":command,"exit_code":code,"outcome_unknown":false,"stderr":stderr}]}}})
        };
        let patch = |source: &str| json!({"name":"apply_patch","phase":"finished","arguments":{"path":script,"new_text":source},"result":{"ok":true}});
        let source = "doc.save('行动纪要.docx')";
        let calls = vec![
            patch(&format!("*** Begin Patch\n+{source}")),
            cmd(first, 1, &diagnostic),
            json!({"name":"delete_file","phase":"finished","arguments":{"path":script},"result":{"ok":true}}),
            patch(source),
            cmd(next, 0, ""),
            json!({"name":"artifact_open","phase":"finished","arguments":{"path":output,"delivery_check":{}},
                "result":{"ok":true,"verified_files":{(output):"sha-v2"}}}),
        ];
        let key = format!("run_command:{first}");
        let recovered = |calls: &[Value], original: &[Value]| {
            let mut p = Progress::default();
            p.failures.insert(key.clone());
            superseded(root, &p, &files, calls, Some(original)).contains(&key)
        };
        assert!(recovered(&calls, &[]));
        assert!(!recovered(&calls, &[json!(script)]));
        // An ordinary failing test, a different file's parser error, a failed
        // or unknown retry and an invocation which can return zero without
        // producing the file must all keep the original failure blocking.
        for (index, replacement) in [
            (
                1,
                cmd(
                    first,
                    1,
                    "Traceback (most recent call last):\nAssertionError: invalid totals",
                ),
            ),
            (1, cmd(first, 1, &diagnostic.replace(script, "source.py"))),
            (3, patch("print('行动纪要.docx')")),
            (3, patch(r#"print("doc.save('行动纪要.docx')")"#)),
            (3, patch("# doc.save('行动纪要.docx')")),
            (3, patch("doc.save('other.docx')")),
            (4, cmd(next, 1, "error")),
            (4, cmd("python3 unrelated.py", 0, "")),
            (4, cmd("python3 build_docx.py || ls 行动纪要.docx", 0, "")),
            (4, cmd("python3 build_docx.py; ls 行动纪要.docx", 0, "")),
            (4, cmd("python3 build_docx.py && python3 test.py", 0, "")),
        ] {
            let mut variant = calls.clone();
            variant[index] = replacement;
            assert!(!recovered(&variant, &[]));
        }
        for field in ["outcome_unknown", "_approval_required", "hook_error"] {
            let mut variant = calls.clone();
            variant[4]["result"][field] = json!(true);
            assert!(!recovered(&variant, &[]));
        }
        for missing in [3, 4, 5] {
            let mut variant = calls.clone();
            variant.remove(missing);
            assert!(!recovered(&variant, &[]));
        }
        let mut stale = calls.clone();
        stale[5]["result"]["verified_files"][output] = json!("sha-v1");
        assert!(!recovered(&stale, &[]));
        let mut early = calls.clone();
        early.swap(4, 5);
        assert!(!recovered(&early, &[]));
        std::fs::write(root.join(script), source).unwrap();
        assert!(!recovered(&calls, &[]));
    }

    #[test]
    fn recovered_office_setup_requires_provenance_and_keeps_required_checks() {
        let work = tempfile::tempdir().unwrap();
        std::fs::create_dir(work.path().join("build_tmp")).unwrap();
        std::fs::create_dir(work.path().join("original")).unwrap();
        std::fs::create_dir(work.path().join("still_dirty")).unwrap();
        std::fs::write(work.path().join("still_dirty/left.txt"), "keep").unwrap();
        let original = vec![json!("original")];
        let files = BTreeMap::from([("handover.docx".to_owned(), "v1".to_owned())]);
        let builder = json!({"name":"apply_patch","phase":"finished","arguments":{"path":"produce.py",
            "new_text":"document.save('handover.docx')"},"result":{"ok":true}});
        let cleanup = format!(
            "cd {} && rm -rf build_tmp produce.py && ls -la",
            work.path().display()
        );
        let permitted = [
            "python3 produce.py",
            "python3 -c \"import docx; print(docx.__version__)\"",
            "ls /usr/bin 2>&1 | grep -i python; echo ---; xcode-select -p",
            &cleanup,
        ];
        let blocked = [
            "python3 test_delivery.py",
            "python3 -m pytest",
            "python3 -c \"assert False\"",
            "rm -rf original",
            "rm -rf still_dirty",
            "rm -rf ../other",
            "ls data.csv",
            "exit 2",
            "cat /usr/bin/python; npm test",
        ];
        let mut calls = vec![builder];
        calls.extend(permitted.iter().chain(&blocked).map(|c| failed(c)));
        let mut progress = Progress::default();
        for c in &calls {
            progress.effect(c["name"].as_str().unwrap(), &c["arguments"], &c["result"]);
        }
        let keys = |cmds: &[&str]| {
            cmds.iter()
                .map(|c| format!("run_command:{c}"))
                .collect::<BTreeSet<_>>()
        };
        assert_eq!(
            superseded(work.path(), &progress, &files, &calls, Some(&original)),
            keys(&permitted)
        );
        for field in ["outcome_unknown", "_approval_required", "hook_error"] {
            let mut denied = failed(permitted[0]);
            denied["result"][field] = json!(true);
            let attempts = [calls[0].clone(), denied];
            assert!(
                superseded(work.path(), &progress, &files, &attempts, Some(&original)).is_empty()
            );
        }
        let mut unrelated = failed(permitted[0]);
        unrelated["result"]["error"] = json!("AssertionError: incomplete content");
        assert!(
            superseded(
                work.path(),
                &progress,
                &files,
                &[calls[0].clone(), unrelated, failed(permitted[0])],
                Some(&original)
            )
            .is_empty()
        );
        let mut assertion = failed(permitted[0]);
        assertion["result"]["error"] = json!("AssertionError: missing field");
        assert!(
            superseded(
                work.path(),
                &progress,
                &files,
                &[calls[0].clone(), assertion],
                Some(&original)
            )
            .is_empty()
        );
    }
}

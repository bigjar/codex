use crate::types::Permission;
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Component, Path, PathBuf};

pub fn safe_path(root: &Path, data: &Path, raw: &str, permission: Permission) -> Result<PathBuf> {
    let root = root.canonicalize()?;
    let data = data.canonicalize()?;
    ensure!(!raw.contains('\0'), "路径无效");
    let candidate = if Path::new(raw).is_absolute() {
        PathBuf::from(raw)
    } else {
        root.join(raw)
    };
    let mut suffix = Vec::new();
    let mut cursor = candidate.as_path();
    while !cursor.exists() {
        suffix.push(
            cursor
                .file_name()
                .ok_or_else(|| anyhow::anyhow!("路径不存在"))?
                .to_os_string(),
        );
        cursor = cursor.parent().ok_or_else(|| anyhow::anyhow!("路径无效"))?;
    }
    let mut resolved = cursor.canonicalize()?;
    for part in suffix.into_iter().rev() {
        resolved.push(part);
    }
    ensure!(
        !candidate
            .components()
            .any(|c| matches!(c, Component::ParentDir)),
        "路径不能包含 .."
    );
    ensure!(
        permission == Permission::FullAccess || resolved.starts_with(&root),
        "路径超出工作区"
    );
    ensure!(
        !resolved.starts_with(&data)
            || (root.starts_with(data.join("worktrees")) && resolved.starts_with(&root)),
        "运行数据不可通过工具访问"
    );
    ensure!(
        !resolved.components().collect::<Vec<_>>().windows(2).any(|parts|parts[0].as_os_str()==".codex" && parts[1].as_os_str()=="environments"),
        "环境配置仅可通过受审核环境编辑器修改"
    );
    ensure!(
        !resolved
            .strip_prefix(&root)
            .unwrap_or(&resolved)
            .components()
            .any(|c| {
                let s = c.as_os_str().to_string_lossy().to_ascii_lowercase();
                s == ".git"
                    || s == ".agent-state"
                    || s == ".agent-tmp"
                    || s == ".env"
                    || s.starts_with(".env.")
                    || s == ".agent-project.json"
                    || s == "auth.json"
            }),
        "路径受保护"
    );
    Ok(resolved)
}

#[derive(Default, Clone, Serialize, Deserialize)]
pub struct Progress {
    // Advisory only. A resumed run starts a fresh observation window.
    #[serde(skip)]
    pub(crate) guidance: ExecutionGuidance,
    pub failures: BTreeSet<String>,
    #[serde(default)]
    pub probe_failures: BTreeSet<String>,
    /// None until an explicit final check; an empty map means a stale or failed check.
    #[serde(default)]
    pub delivery_check: Option<BTreeMap<String, String>>,
    #[serde(default)]
    pub office_delivery: bool,
    #[serde(default)]
    pub verification_script: Option<String>,
    #[serde(default, alias = "changed_after_office_check")]
    pub changed_after_delivery_check: bool,
    pub unknown: BTreeSet<String>,
    pub files: BTreeSet<String>,
    pub passed_checks: BTreeSet<String>,
    pub observations: BTreeSet<String>,
    pub stalled_rounds: u32,
    pub round: u32,
    #[serde(default)]
    pub round_has_tools: bool,
    #[serde(default)]
    pub round_has_progress: bool,
}

#[derive(Default, Clone)]
pub(crate) struct ExecutionGuidance {
    inspection_rounds: u32,
    inspected: bool,
    acted: bool,
    dependency_failure: bool,
    dependency_hint_sent: bool,
}

impl ExecutionGuidance {
    pub(crate) fn observe(&mut self, tool: &str, result: &Value) {
        match tool {
            // PTC inner calls have already reported their individual outcomes.
            "run_code" | "todo_write" | "update_plan" => {}
            "list_files" | "read_file" | "search_files" | "glob" | "grep" | "git_status"
            | "git_diff" | "git_log" | "read_run_evidence" => self.inspected = true,
            _ => self.acted = true,
        }
        if !self.dependency_hint_sent
            && matches!(tool, "run_command" | "run_tests" | "run_diagnostics")
            && result["ok"] == false
            && result["outcome_unknown"] != true
            && result.get("hook_error").is_none()
        {
            self.dependency_failure |= result["result"]["commands"]
                .as_array()
                .is_some_and(|commands| commands.iter().any(missing_dependency));
        }
    }

    pub(crate) fn take_hint(&mut self) -> Option<&'static str> {
        let inspected = std::mem::take(&mut self.inspected);
        if std::mem::take(&mut self.acted) {
            self.inspection_rounds = 0;
        } else if inspected {
            self.inspection_rounds = self.inspection_rounds.saturating_add(1);
        }
        if std::mem::take(&mut self.dependency_failure) {
            self.dependency_hint_sent = true;
            return Some(
                "刚才有命令非零退出，输出含缺少依赖或工具的诊断。先区分项目自身的导入缺陷和环境缺项。若依赖确实不可用，用现有工具执行能覆盖已改实现的最小行为检查。避免重复探测同一环境，报告原命令、剩余失败和局部检查覆盖的范围。用户要求的检查仍须逐项交代。",
            );
        }
        (inspected && self.inspection_rounds == 4).then_some(
            "已连续四轮仅检索或阅读项目文件。若任务要求修复代码，先用已有证据确定一个可检验的原因，优先运行最小复现。定位后修改实际实现并验证相关调用入口。若缺少关键上下文，合并独立检索、按命中行定向读取。仅分析的任务可据现有证据作答，或继续收集回答所需的证据。",
        )
    }
}

fn missing_dependency(command: &Value) -> bool {
    let Some(exit) = command["exit_code"].as_i64().filter(|exit| *exit > 0) else {
        return false;
    };
    ["stderr", "stdout"].iter().any(|stream| {
        command[*stream].as_str().is_some_and(|output| {
            output.lines().any(|line| {
                line.contains("ModuleNotFoundError: No module named")
                    || line.contains("ImportError: cannot import name")
                    || line.contains("Error: Cannot find module")
                    || line.contains("Error [ERR_MODULE_NOT_FOUND]")
                    || exit == 127
                        && (line.contains("command not found") || line.ends_with(": not found"))
            })
        })
    })
}

impl Progress {
    pub fn effect(&mut self, tool: &str, args: &Value, result: &Value) {
        let mut key = format!(
            "{tool}:{}",
            args["path"]
                .as_str()
                .or(args["command"].as_str())
                .or(args["target"].as_str())
                .unwrap_or(if matches!(tool, "run_tests" | "run_diagnostics") {
                    "all"
                } else {
                    ""
                })
        );
        let final_check =
            matches!(tool, "run_command" | "artifact_open") && args.get("delivery_check").is_some();
        if final_check {
            self.office_delivery = tool == "artifact_open";
            self.verification_script = if tool == "run_command" {
                result["verification_driver"].as_str().map(str::to_owned)
            } else {
                None
            };
            self.changed_after_delivery_check = false;
            key = if tool == "run_command" {
                crate::deliveries::bound_command_key(
                    &args["command"],
                    &args["delivery_check"],
                    &result["verification_driver_digest"],
                )
            } else {
                let paths: BTreeSet<_> = args["delivery_check"]["paths"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                    .chain(args["path"].as_str())
                    .collect();
                format!("delivery_check:{}", json!(paths))
            };
        }
        let signature = crate::types::sha(
            if result["ok"] == false {
                json!([tool, result["error"]]).to_string()
            } else {
                json!([tool, args, result]).to_string()
            }
            .as_bytes(),
        );
        if tool != "run_code" || !self.round_has_tools {
            self.round_has_tools = true;
            self.round_has_progress |= self.observations.insert(signature);
        }
        if result["outcome_unknown"] == true {
            self.unknown.insert(key.clone());
        }
        let mutating = matches!(
            tool,
            "apply_patch"
                | "artifact_edit"
                | "create_presentation"
                | "move_file"
                | "delete_file"
                | "edit_restore"
                | "browser_save_download"
                | "run_command"
                | "plugin_hook_command"
                | "run_tests"
                | "run_diagnostics"
                | "start_process"
                | "stop_process"
                | "job_kill"
                | "update_scheduled_task"
                | "delete_scheduled_task"
        ) || final_check
            || result["_approval_required"] == true
            || tool.starts_with("computer_") && !crate::tools::read_only(tool);
        if mutating {
            if result["ok"] == false {
                // Only a declared optional foreground probe with a definite exit
                // can be superseded, and only by verified final delivery.
                let optional_probe = tool == "run_command"
                    && args["probe"] == true
                    && !final_check
                    && args["run_in_background"] != true
                    && args["sandbox_permissions"] != "require_escalated"
                    && result["_approval_required"] != true
                    && result["outcome_unknown"] != true
                    && result["result"]["commands"][0]["exit_code"]
                        .as_i64()
                        .is_some_and(|n| n > 0);
                if optional_probe && !self.failures.contains(&key) {
                    self.probe_failures.insert(key.clone());
                } else if !optional_probe {
                    self.probe_failures.remove(&key);
                }
                self.failures.insert(key.clone());
            } else {
                self.failures.remove(&key);
                self.probe_failures.remove(&key);
            }
        }
        let definite_foreground_result = result["ok"] == true
            && result["outcome_unknown"] != true
            && result.get("hook_error").is_none()
            && result["_approval_required"] != true
            && args["run_in_background"] != true
            && args["sandbox_permissions"] != "require_escalated";
        let inspection = definite_foreground_result
            && !final_check
            && tool == "run_command"
            && self.delivery_check.as_ref().is_some_and(|v| !v.is_empty())
            && args["command"].as_str().is_some_and(git_inspection);
        // A typed removal can dispose of both the generator and the test driver.
        // The final workspace diff will reject removal of any pre-existing file.
        let cleanup = tool == "delete_file" && args["path"].as_str().is_some_and(|raw| {
            self.files.contains(raw) && Path::new(raw).components().all(|component| {
                matches!(component, Component::Normal(part) if !crate::deliveries::excluded_entry(part))
            })
        });
        if final_check {
            self.delivery_check = Some(
                if result["ok"] == true
                    && result["outcome_unknown"] != true
                    && result.get("hook_error").is_none()
                {
                    serde_json::from_value(result["verified_files"].clone()).unwrap_or_default()
                } else {
                    BTreeMap::new()
                },
            );
        } else if self.delivery_check.as_ref().is_some_and(|v| !v.is_empty())
            && (inspection
                || cleanup
                || self.office_delivery && matches!(tool, "delete_file" | "run_command")
                || self
                    .verification_script
                    .as_deref()
                    .is_some_and(|script| removes_script(tool, args, script)))
            && definite_foreground_result
        {
            // The finalizer must still compare every verified hash and the whole diff.
            self.changed_after_delivery_check = true;
        } else if self.delivery_check.is_some() && (!crate::tools::read_only(tool) || mutating) {
            self.delivery_check = Some(BTreeMap::new());
        }
        if result["ok"] != false
            && (matches!(
                tool,
                "apply_patch"
                    | "artifact_edit"
                    | "create_presentation"
                    | "move_file"
                    | "delete_file"
                    | "edit_restore"
                    | "browser_save_download"
                    | "run_command"
                    | "plugin_hook_command"
            ) || tool.starts_with("external_") && result["_approval_required"] == true
                || tool.starts_with("computer_") && !crate::tools::read_only(tool))
        {
            if !inspection {
                self.passed_checks.clear();
            }
            if let Some(path) = args["path"].as_str() {
                self.files.insert(path.into());
            }
        }
        if tool == "run_tests" && result["ok"] == true {
            self.passed_checks
                .insert(args["target"].as_str().unwrap_or("all").into());
        }
    }
    pub fn blocked(&self) -> bool {
        !self.failures.is_empty() || !self.unknown.is_empty()
    }
    pub fn next_round(&mut self) {
        if self.round_has_tools && !self.round_has_progress {
            self.stalled_rounds += 1;
        } else {
            self.stalled_rounds = 0;
        }
        self.round_has_tools = false;
        self.round_has_progress = false;
        self.round += 1;
    }
}
fn literal_step(command: &str) -> Option<Vec<String>> {
    let mut steps = codex_shell_command::bash::parse_shell_script_into_commands(command)?;
    (steps.len() == 1).then(|| steps.remove(0))
}

// Resolve the executable test file against the same working directory as the shell.
// Only literal invocations and stdout filters can identify a disposable test driver.
pub(crate) fn verification_driver(command: &str, root: &Path) -> Option<(String, bool)> {
    let mut pipeline = command.split('|');
    let invocation = pipeline.next()?.trim();
    let mut filtered = false;
    for filter in pipeline {
        let words = literal_step(filter.trim())?;
        if !matches!(words.as_slice(), [cmd, opt, pattern] if cmd == "grep" && opt == "-v" && !pattern.starts_with('-'))
            && !matches!(words.as_slice(), [cmd, opt] if cmd == "tail" && (opt == "-1" || opt == "-n1"))
            && !matches!(words.as_slice(), [cmd, opt, n] if cmd == "tail" && opt == "-n" && n == "1")
        {
            return None;
        }
        filtered = true;
    }
    let root = root.canonicalize().ok()?;
    let (cwd, invocation) = if let Some((prefix, step)) = invocation.split_once("&&") {
        let words = literal_step(prefix.trim())?;
        let [cd, dir] = words.as_slice() else {
            return None;
        };
        if cd != "cd" || dir.starts_with('-') {
            return None;
        }
        (root.join(dir), step.trim())
    } else {
        (root.clone(), invocation)
    };
    let invocation = invocation.strip_suffix(" 2>&1").unwrap_or(invocation);
    // The program and script must be literal. Permit a quoted working-directory
    // prefix in subsequent arguments without interpreting any shell expression.
    let words = literal_step(invocation).or_else(|| {
        let tree = codex_shell_command::bash::try_parse_shell(invocation)?;
        let command = tree.root_node().named_child(0)?;
        let end = command.named_child(1)?.end_byte();
        let (target, args) = invocation.split_at(end);
        let args = args.replace("\"$PWD/", "\"./").replace("\"${PWD}/", "\"./");
        literal_step(&format!("{target}{args}"))
    })?;
    let [runtime, path, ..] = words.as_slice() else {
        return None;
    };
    if !matches!(
        Path::new(runtime).file_name()?.to_str()?,
        "node" | "python" | "python3" | "ruby" | "sh" | "bash"
    ) || path.starts_with('-')
        || path.contains(['$', '`', ';', '|', '&', '>', '<', '\n', '*', '?'])
        || !Path::new(path)
            .components()
            .all(|p| matches!(p, Component::Normal(_) | Component::CurDir))
    {
        return None;
    }
    let file = cwd.join(path).canonicalize().ok()?;
    Some((file.strip_prefix(root).ok()?.to_str()?.to_owned(), filtered))
}

fn git_inspection(command: &str) -> bool {
    // These are the specific Git reports we can preserve a receipt across. Reject
    // dynamic words, redirects to files, arbitrary Git flags, and other commands.
    let mut saw_git = false;
    for part in command.split(';').flat_map(|part| part.split("&&")) {
        let part = part.trim();
        let Some(words) = literal_step(part.strip_suffix(" 2>/dev/null").unwrap_or(part)) else {
            return false;
        };
        match words.as_slice() {
            [cmd, dir] if cmd == "cd" && !dir.starts_with('-') => {}
            [cmd, text] if cmd == "echo" && !text.contains(['\n', '\r']) => {}
            [git, sub, flags @ ..]
                if git == "git"
                    && sub == "status"
                    && flags.iter().all(|f| {
                        matches!(
                            f.as_str(),
                            "--porcelain" | "--short" | "-s" | "--branch" | "-b"
                        )
                    }) =>
            {
                saw_git = true;
            }
            [git, sub, flags @ ..]
                if git == "git"
                    && sub == "diff"
                    && !flags.is_empty()
                    && flags.iter().all(|f| {
                        matches!(
                            f.as_str(),
                            "--stat"
                                | "--name-only"
                                | "--numstat"
                                | "--no-ext-diff"
                                | "--no-textconv"
                        )
                    }) =>
            {
                saw_git = true;
            }
            _ => return false,
        }
    }
    saw_git
}
fn removes_script(tool: &str, args: &Value, script: &str) -> bool {
    // The final diff can catch a deleted pre-existing driver only in a scanned directory.
    if !Path::new(script)
        .components()
        .all(|p| matches!(p, Component::Normal(name) if !crate::deliveries::excluded_entry(name)))
    {
        return false;
    }
    if tool == "delete_file" {
        return args["path"]
            .as_str()
            .is_some_and(|p| p.trim_start_matches("./") == script);
    }
    if tool != "run_command" {
        return false;
    }
    let Some(words) = args["command"]
        .as_str()
        .and_then(|s| shell_words::split(s).ok())
    else {
        return false;
    };
    let path = match words.as_slice() {
        [rm, path] if rm == "rm" => path,
        [rm, flag, path] if rm == "rm" && (flag == "-f" || flag == "--") => path,
        _ => return false,
    };
    path.trim_start_matches("./") == script
}
pub fn acceptance(root: &Path, data: &Path, criteria: &[Value], progress: &Progress) -> Value {
    let items:Vec<Value>=criteria.iter().map(|c|{
    let verified=match c["kind"].as_str().unwrap_or("manual"){
      "file_exists"=>safe_path(root,data,c["path"].as_str().unwrap_or(""),Permission::ReadOnly).is_ok_and(|p|p.is_file()),
      "file_contains"|"file_equals"=>safe_path(root,data,c["path"].as_str().unwrap_or(""),Permission::ReadOnly).ok().and_then(|p|std::fs::read_to_string(p).ok()).is_some_and(|s|if c["kind"]=="file_equals"{Some(s.as_str())==c["expected"].as_str()}else{c["expected"].as_str().is_some_and(|e|!e.is_empty()&&s.contains(e))}),
      "check_passed"=>progress.passed_checks.contains(c["target"].as_str().unwrap_or("all")),
      _=>false,
    };
    json!({"description":c["description"],"status":if verified{"verified"}else if c["kind"]=="manual"{"unverified"}else{"failed"}})
 }).collect();
    let status = if items.is_empty() {
        "not_requested"
    } else if items.iter().all(|i| i["status"] == "verified") {
        "verified"
    } else if items.iter().any(|i| i["status"] == "failed") {
        "failed"
    } else {
        "unverified"
    };
    json!({"status":status,"criteria":items})
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn verification_script_arguments_preserve_the_literal_driver_identity() -> Result<()> {
        let root = tempfile::tempdir()?;
        std::fs::create_dir(root.path().join("scripts"))?;
        let driver = "scripts/.verify.mjs";
        std::fs::write(root.path().join(driver), "console.log(process.argv[2]);")?;
        for argument in ["answer.txt", "\"$PWD/answer.txt\"", "\"${PWD}/answer.txt\""] {
            let command = format!("node {driver} {argument} | tail -1");
            assert_eq!(
                verification_driver(&command, root.path()),
                Some((driver.into(), true))
            );
        }
        for command in [
            "node \"$PWD/scripts/.verify.mjs\" answer.txt",
            "node scripts/.verify.mjs \"$(echo answer.txt)\"",
            "node scripts/.verify.mjs \"$PWD/$(echo answer.txt)\"",
            "node scripts/.verify.mjs answer.txt > log.txt",
            "node scripts/.verify.mjs answer.txt; rm answer.txt",
        ] {
            assert!(
                verification_driver(command, root.path()).is_none(),
                "{command}"
            );
        }
        assert!(!removes_script(
            "delete_file",
            &json!({"path":"target/old.mjs"}),
            "target/old.mjs"
        ));
        Ok(())
    }

    #[test]
    fn exploration_hint_counts_tool_rounds_and_ignores_ptc_wrappers() {
        let mut guidance = ExecutionGuidance::default();
        for round in 1..=6 {
            for tool in ["list_files", "grep", "read_file", "run_code"] {
                guidance.observe(tool, &json!({"ok":true}));
            }
            assert_eq!(guidance.take_hint().is_some(), round == 4);
            assert!(guidance.take_hint().is_none());
        }
        // A mixed round resets the window regardless of tool completion order.
        for tool in ["apply_patch", "read_file", "run_code"] {
            guidance.observe(tool, &json!({"ok":true}));
        }
        assert!(guidance.take_hint().is_none());
        for round in 1..=4 {
            guidance.observe("read_file", &json!({"ok":true}));
            assert_eq!(guidance.take_hint().is_some(), round == 4);
        }
    }

    #[test]
    fn dependency_hint_keeps_required_failure_and_excludes_assertions_and_unknown_results() {
        let mut progress = Progress::default();
        let args = json!({"command":"python3 -m unittest"});
        let mut result = json!({
            "ok":false,
            "result":{"commands":[{"exit_code":1,"stdout":"","stderr":"AssertionError: got 5"}]}
        });
        progress.guidance.observe("run_command", &result);
        assert!(progress.guidance.take_hint().is_none());
        result["result"]["commands"][0]["stderr"] =
            json!("ModuleNotFoundError: No module named 'fixture'");
        result["outcome_unknown"] = json!(true);
        progress.guidance.observe("run_command", &result);
        assert!(progress.guidance.take_hint().is_none());
        result["outcome_unknown"] = json!(false);
        progress.effect("run_command", &args, &result);
        progress.guidance.observe("run_command", &result);
        assert!(progress.guidance.take_hint().is_some());
        progress.guidance.observe("run_command", &result);
        assert!(progress.guidance.take_hint().is_none());
        assert!(progress.blocked());
        assert!(progress.probe_failures.is_empty());
        assert!(!progress.failures.is_empty());
    }

    #[test]
    fn protected_paths_and_symlinks() -> Result<()> {
        let root = tempfile::tempdir()?;
        let data = tempfile::tempdir()?;
        assert!(safe_path(root.path(), data.path(), "../outside", Permission::ReadOnly).is_err());
        assert!(
            safe_path(
                root.path(),
                data.path(),
                ".env.secret",
                Permission::FullAccess
            )
            .is_err()
        );
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(data.path(), root.path().join("link"))?;
            assert!(
                safe_path(
                    root.path(),
                    data.path(),
                    "link/secrets",
                    Permission::FullAccess
                )
                .is_err()
            );
        }
        Ok(())
    }
    #[test]
    fn edits_invalidate_checks_and_failures_block() {
        let mut p = Progress::default();
        p.effect(
            "run_tests",
            &json!({"target":"backend"}),
            &json!({"ok":true}),
        );
        assert!(p.passed_checks.contains("backend"));
        p.effect("apply_patch", &json!({"path":"a"}), &json!({"ok":true}));
        assert!(p.passed_checks.is_empty());
        p.effect("run_command", &json!({}), &json!({"ok":false}));
        assert!(p.blocked());
    }
    #[test]
    fn desktop_mutations_invalidate_previous_checks() {
        let mut p = Progress::default();
        p.effect(
            "run_tests",
            &json!({"target":"backend"}),
            &json!({"ok":true}),
        );
        p.effect(
            "computer_snapshot",
            &json!({"app_id":"editor"}),
            &json!({"ok":true,"_approval_required":false}),
        );
        assert!(p.passed_checks.contains("backend"));
        p.effect(
            "computer_type",
            &json!({"app_id":"editor","text":"changed"}),
            &json!({"ok":true,"_approval_required":false}),
        );
        assert!(p.passed_checks.is_empty());
        p.effect(
            "computer_key",
            &json!({"app_id":"editor","key":"Enter"}),
            &json!({"ok":false,"_approval_required":false}),
        );
        assert!(p.blocked());
    }
}

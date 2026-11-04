use crate::types::Permission;
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeSet;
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
    pub failures: BTreeSet<String>,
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
impl Progress {
    pub fn effect(&mut self, tool: &str, args: &Value, result: &Value) {
        let key = format!(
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
        ) || result["_approval_required"] == true
            || tool.starts_with("computer_") && !crate::tools::read_only(tool);
        if mutating {
            if result["ok"] == false {
                self.failures.insert(key.clone());
            } else {
                self.failures.remove(&key);
            }
        }
        if result["ok"] != false
            && (matches!(
                tool,
                "apply_patch"
                    | "artifact_edit"
                    | "move_file"
                    | "delete_file"
                    | "edit_restore"
                    | "browser_save_download"
                    | "run_command"
                    | "plugin_hook_command"
            ) || tool.starts_with("external_") && result["_approval_required"] == true
                || tool.starts_with("computer_") && !crate::tools::read_only(tool))
        {
            self.passed_checks.clear();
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

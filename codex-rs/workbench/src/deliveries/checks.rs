//! A review of checks already bound to a run. Retrying a recorded Office
//! predicate operates on the bytes in memory and never executes a saved command.
mod blockers;

use super::{authorized_delivery, office_attempts, regular, stamp};
use crate::{
    Workbench, artifacts,
    types::sha,
    workspace::{Scope, project_roots, reject_symlinks},
};
use anyhow::{Result, ensure};
use serde::Serialize;
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    io::Read,
    path::{Component, Path},
};

pub(super) const RECEIPT_BYTES: u64 = 64_000_000;

#[derive(Serialize)]
struct Check {
    id: String,
    path: String,
    tool: &'static str,
    status: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    reason: Option<String>,
    retryable: bool,
    rechecked: bool,
    // Original progress identities already explained in this file's check row.
    #[serde(skip)]
    covered_failures: Option<Vec<String>>,
    #[serde(skip)]
    predicate: Option<Value>,
    // Bytes on which this particular outcome was observed, including local failures.
    #[serde(skip)]
    digest: Option<String>,
}

fn safe_display(app: &Workbench, scope: &Scope, raw: &str) -> Option<String> {
    let path = Path::new(raw);
    if raw.is_empty()
        || raw.len() > 4096
        || raw.contains('\0')
        || path.components().any(|p| matches!(p, Component::ParentDir))
    {
        return None;
    }
    let path: std::path::PathBuf = path.components().collect();
    if path.is_absolute() {
        project_roots::display(app, &scope.project, &scope.root, &path).ok()
    } else {
        path.to_str()
            .filter(|s| !matches!(*s, "" | "."))
            .map(|s| s.trim_start_matches("./").to_owned())
    }
}

fn receipt_digest(value: &Value) -> Option<String> {
    value
        .as_str()
        .filter(|s| s.len() == 64 && s.bytes().all(|c| c.is_ascii_hexdigit()))
        .map(str::to_owned)
}

pub(super) fn read_bytes(app: &Workbench, scope: &Scope, raw: &str, limit: u64) -> Result<Vec<u8>> {
    reject_symlinks(app, scope, raw)?;
    let path = scope.path(app, raw)?;
    let file = regular(&path)?;
    let metadata = file.metadata()?;
    ensure!(metadata.len() <= limit, "文件超过本次验收大小限制");
    let mut bytes = Vec::new();
    (&file).take(metadata.len() + 1).read_to_end(&mut bytes)?;
    ensure!(
        bytes.len() as u64 == metadata.len()
            && stamp(&file.metadata()?) == stamp(&metadata)
            && stamp(&std::fs::symlink_metadata(&path)?) == stamp(&metadata)
            && path.canonicalize()? == path,
        "验收读取期间文件发生变化"
    );
    Ok(bytes)
}

struct Review {
    checks: BTreeMap<(String, String), Check>,
    last_pass: BTreeMap<String, String>,
}

impl Review {
    fn load(app: &Workbench, scope: &Scope, rid: &str, delivery: &Value) -> Result<Self> {
        let mut review = Self {
            checks: BTreeMap::new(),
            last_pass: BTreeMap::new(),
        };
        let rechecks = app
            .store
            .entity("run_delivery_rechecks", rid)?
            .unwrap_or_default();
        let mut covered_calls = BTreeSet::new();
        let mut replacement_calls = BTreeSet::new();
        for link in delivery["verification"]["recovered_checks"]
            .as_object()
            .into_iter()
            .flat_map(|sets| sets.values())
            .filter_map(Value::as_array)
            .flatten()
        {
            if let (Some(first), Some(last)) = (
                link["failed_call_id"].as_str(),
                link["passed_call_id"].as_str(),
            ) {
                covered_calls.insert(first);
                replacement_calls.insert(last);
            }
        }
        for call in app.store.delivery_calls(rid)? {
            let Some(id) = call["id"].as_str() else {
                continue;
            };
            if covered_calls.contains(id) {
                continue;
            }
            let office = call["tool"] == "artifact_open";
            let paths: Vec<_> = if office {
                call["path"].as_str().into_iter().collect()
            } else {
                call["check"]["paths"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                    .take(32)
                    .collect()
            };
            let predicate = &call["check"];
            let tool = if office {
                "artifact_open"
            } else {
                "run_command"
            };
            // Different assertions on the same file remain independently visible.
            let key = if office {
                sha(json!([tool, predicate, call["command"]])
                    .to_string()
                    .as_bytes())
            } else {
                super::bound_command_key(&call["command"], predicate, &call["driver_digest"])
            };
            let definitive = call["phase"] == "finished"
                && call["unknown"] != true
                && call["approval"] != true
                && call["hook_error"].is_null()
                && call["background"] != true
                && call["probe"] != true;
            let progress_key = format!(
                "delivery_check:{}",
                json!(paths.iter().collect::<BTreeSet<_>>())
            );
            for raw in paths {
                let Some(path) = safe_display(app, scope, raw) else {
                    continue;
                };
                let digest = receipt_digest(&call["versions"][&path]);
                let status = if definitive && call["ok"] == true && digest.is_some() {
                    "passed"
                } else if definitive && call["ok"] == false {
                    "failed"
                } else {
                    "unknown"
                };
                let reason = match status {
                    "failed" => Some(
                        call["error"]
                            .as_str()
                            .map(str::to_owned)
                            .or_else(|| {
                                call["exit_code"]
                                    .as_i64()
                                    .map(|v| format!("验证命令退出码为 {v}"))
                            })
                            .unwrap_or_else(|| "验收未通过".into()),
                    ),
                    "unknown" => Some("未取得此项验收的确定结果".into()),
                    _ => None,
                };
                let mut check = Check {
                    id: if office {
                        id.to_owned()
                    } else {
                        format!("{id}:{}", sha(path.as_bytes()))
                    },
                    path: path.clone(),
                    tool,
                    status,
                    reason: if status == "passed" && replacement_calls.contains(id) {
                        Some("同一项检查已在后续执行中通过".into())
                    } else {
                        reason
                    },
                    rechecked: false,
                    retryable: false,
                    covered_failures: (status != "passed").then(|| {
                        let mut keys = vec![progress_key.clone(), format!("{tool}:{id}")];
                        if !office {
                            keys.push(key.clone());
                        }
                        keys
                    }),
                    predicate: (office
                        && office_attempts::office_path(&path)
                        && definitive
                        && call["approval"] == false
                        && status != "unknown")
                        .then(|| predicate.clone()),
                    digest,
                };
                if check.status == "passed"
                    && let Some(hash) = &check.digest
                {
                    review.last_pass.insert(path.clone(), hash.clone());
                }
                if check.predicate.is_some()
                    && let Some(saved) = rechecks.get(id)
                    && let Some(hash) = receipt_digest(&saved["digest"])
                {
                    check.rechecked = true;
                    check.status = if saved["passed"] == true {
                        "passed"
                    } else {
                        "failed"
                    };
                    check.reason = saved["reason"].as_str().map(str::to_owned);
                    if check.status == "passed" {
                        review.last_pass.insert(path.clone(), hash.clone());
                    }
                    check.digest = Some(hash);
                }
                review.checks.insert((path, key.clone()), check);
            }
        }
        let verification = &delivery["verification"];
        for (raw, version) in verification["versions"].as_object().into_iter().flatten() {
            let (Some(path), Some(digest)) =
                (safe_display(app, scope, raw), receipt_digest(version))
            else {
                continue;
            };
            if verification["status"] == "verified" {
                review
                    .last_pass
                    .entry(path.clone())
                    .or_insert_with(|| digest.clone());
            }
            if verification["source"] == "file_equals" {
                let passed = verification["status"] == "verified";
                review.checks.insert(
                    (path.clone(), "file_equals".to_owned()),
                    Check {
                        id: format!("file_equals:{}", sha(path.as_bytes())),
                        path,
                        tool: "file_equals",
                        status: if passed { "passed" } else { "unknown" },
                        reason: None,
                        retryable: false,
                        rechecked: false,
                        predicate: None,
                        covered_failures: None,
                        digest: passed.then_some(digest),
                    },
                );
            }
        }
        Ok(review)
    }

    fn retry(
        &self,
        app: &Workbench,
        scope: &Scope,
        rid: &str,
        id: &str,
        fingerprint: &str,
    ) -> Result<()> {
        let check = self
            .checks
            .values()
            .find(|c| c.id == id && c.predicate.is_some())
            .ok_or_else(|| anyhow::anyhow!("该验收项不支持单独重验"))?;
        let bytes = read_bytes(app, scope, &check.path, artifacts::FILE_LIMIT as u64)?;
        let digest = sha(&bytes);
        ensure!(
            check.status == "failed" || check.digest.as_ref() != Some(&digest),
            "此版本已通过验收"
        );
        let predicate = check
            .predicate
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("缺少原验收条件"))?;
        let result = artifacts::verification::check(&check.path, &bytes, predicate);
        ensure!(
            project_roots::fingerprint(app, &scope.project, &scope.root)? == fingerprint,
            "原任务的项目目录授权或身份已变化"
        );
        let mut saved = app
            .store
            .entity("run_delivery_rechecks", rid)?
            .unwrap_or_else(|| json!({}));
        saved[id] = json!({"digest":digest,"passed":result.is_ok(),"reason":result.err().map(|e|e.to_string().chars().take(480).collect::<String>())});
        // The workspace route holds the configuration gate across this update.
        app.store.put("run_delivery_rechecks", rid, saved)
    }

    fn response(
        mut self,
        app: &Workbench,
        scope: &Scope,
        rid: &str,
        delivery: &Value,
        can_retry: bool,
    ) -> Value {
        let mut roles = BTreeMap::new();
        for file in delivery["files"].as_array().into_iter().flatten() {
            if let Some(path) = file["path"]
                .as_str()
                .and_then(|p| safe_display(app, scope, p))
            {
                roles.insert(path, "output");
            }
        }
        for path in self
            .last_pass
            .keys()
            .chain(self.checks.keys().map(|(p, _)| p))
        {
            roles.entry(path.clone()).or_insert("input");
        }
        let mut files = Vec::new();
        let mut remaining = 2 * RECEIPT_BYTES;
        for (path, role) in roles {
            let mut status = "unverified";
            let hash = self.last_pass.get(&path);
            let mut checks = self
                .checks
                .range_mut((path.clone(), String::new())..)
                .take_while(|((p, _), _)| p == &path)
                .map(|(_, c)| c)
                .peekable();
            // Avoid reading unchecked outputs. Only checks with observed bytes
            // require a content comparison. Failed Office checks also need a
            // readable scoped file for the single-item retry button.
            if hash.is_some() || checks.peek().is_some() {
                let (current, office_readable) =
                    match read_bytes(app, scope, &path, remaining.min(RECEIPT_BYTES)) {
                        Ok(bytes) => {
                            remaining -= bytes.len() as u64;
                            (Some(sha(&bytes)), bytes.len() <= artifacts::FILE_LIMIT)
                        }
                        Err(_) => (None, false),
                    };
                let mut changed = hash.is_some_and(|h| Some(h) != current.as_ref());
                let mut failed = false;
                let mut unknown = false;
                for check in checks {
                    let stale = check.digest.is_some() && check.digest != current;
                    changed |= stale;
                    failed |= check.status == "failed" && !stale;
                    unknown |= check.status == "unknown";
                    check.retryable = can_retry
                        && check.predicate.is_some()
                        && office_readable
                        && (check.status == "failed" || stale);
                    if stale {
                        check.status = "unknown";
                        check.reason = Some(
                            if current.is_some() {
                                "该结果对应先前的文件版本，当前版本待验收"
                            } else {
                                "当前文件不可用，无法比对上次验收版本"
                            }
                            .to_owned(),
                        );
                    }
                }
                status = if current.is_none() {
                    "unavailable"
                } else if failed {
                    "failed"
                } else if changed {
                    "changed"
                } else if unknown || hash.is_none() {
                    "unverified"
                } else {
                    "verified"
                };
            }
            let mut file = json!({"path":path,"status":status,"role":role});
            if let Some(hash) = hash {
                file["verified_sha256"] = json!(hash);
            }
            files.push(file);
        }
        json!({"run_id":rid,"files":files,"checks":self.checks.values().collect::<Vec<_>>()})
    }
}

pub(crate) fn inspect(
    app: &Workbench,
    scope: &Scope,
    rid: &str,
    retry: Option<&str>,
) -> Result<Value> {
    ensure!(!scope.thread.is_empty(), "缺少原聊天范围");
    let fingerprint = project_roots::fingerprint(app, &scope.project, &scope.root)?;
    let (run, delivery) = authorized_delivery(app, scope, rid, &fingerprint)?;
    let Some(delivery) = delivery else {
        ensure!(retry.is_none(), "原任务没有可重验的文件记录");
        let blockers = blockers::list(app, rid, &run, &Value::Null, &BTreeSet::new())?;
        return Ok(json!({"run_id":rid,"files":[],"checks":[],"blockers":blockers}));
    };
    let mut review = Review::load(app, scope, rid, &delivery)?;
    let can_retry = run["thread_id"] == scope.thread
        && !matches!(run["status"].as_str(), Some("running" | "waiting"));
    if let Some(id) = retry {
        ensure!(can_retry, "请在原聊天中对已结束的任务重验");
        review.retry(app, scope, rid, id, &fingerprint)?;
        review = Review::load(app, scope, rid, &delivery)?;
    }
    let covered = review
        .checks
        .values()
        .filter_map(|check| check.covered_failures.as_ref())
        .flatten()
        .map(String::as_str)
        .collect();
    let blockers = blockers::list(app, rid, &run, &delivery, &covered)?;
    let mut result = review.response(app, scope, rid, &delivery, can_retry);
    result["blockers"] = json!(blockers);
    ensure!(
        project_roots::fingerprint(app, &scope.project, &scope.root)? == fingerprint,
        "原任务的项目目录授权或身份已变化"
    );
    Ok(result)
}

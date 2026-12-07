//! Link a failed foreground check to a later, independently verified check of the same work.
use super::bound_command_key;
use crate::{policy::Progress, runtime::RunContext};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::{Component, Path};

mod syntax;

fn ordinary(call: &Value) -> bool {
    let args = &call["arguments"];
    let result = &call["result"];
    call["name"] == "run_command"
        && call["main"] == true
        && call["phase"] == "finished"
        && args["probe"] != true
        && args["run_in_background"] != true
        && args["sandbox_permissions"] != "require_escalated"
        && result["_approval_required"] == false
        && result["outcome_unknown"] == false
        && result["hook_error"].is_null()
        && result["result"]["commands"]
            .as_array()
            .is_some_and(|c| c.len() == 1)
}

fn before(first: &Value, second: &Value) -> bool {
    matches!((first["end_seq"].as_i64(),second["start_seq"].as_i64()),(Some(a),Some(b)) if a<b)
}

fn plain_path(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 4096
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"/._-".contains(&b))
        && Path::new(s)
            .components()
            .all(|c| matches!(c, Component::Normal(_)))
        && !s.starts_with('-')
}

fn check_key(args: &Value, result: &Value) -> String {
    if let Some(check) = args.get("delivery_check") {
        bound_command_key(
            &args["command"],
            check,
            &result["verification_driver_digest"],
        )
    } else {
        format!("run_command:{}", args["command"].as_str().unwrap_or(""))
    }
}

/// Node treats a bare module specifier like pkg/file.mjs as a package import.
/// Only an observed loader error for that very target can be repaired by passing
/// its absolute path to the same test driver. Other argv changes remain distinct.
fn retried_driver(failed: &Value, passed: &Value, files: &BTreeMap<String, String>) -> bool {
    let before = &failed["arguments"];
    let after = &passed["arguments"];
    let Some(check) = before.get("delivery_check") else {
        return false;
    };
    if after.get("delivery_check") != Some(check) {
        return false;
    }
    let Some(command) = before["command"].as_str() else {
        return false;
    };
    let words: Vec<_> = command.split_ascii_whitespace().collect();
    let ["node", driver, target] = words.as_slice() else {
        return false;
    };
    if !plain_path(driver)
        || !plain_path(target)
        || !files.contains_key(*target)
        || !check["paths"]
            .as_array()
            .is_some_and(|p| p.iter().any(|v| v.as_str() == Some(*target)))
        || after["command"].as_str() != Some(format!("node {driver} \"$PWD/{target}\"").as_str())
    {
        return false;
    }
    let Some((package, _)) = target.split_once('/') else {
        return false;
    };
    let command_result = &failed["result"]["result"]["commands"][0];
    let reason =
        format!("Error [ERR_MODULE_NOT_FOUND]: Cannot find package '{package}' imported from ");
    let stderr = command_result["stderr"].as_str().unwrap_or("");
    if !stderr.lines().any(|line| line.starts_with(&reason)) || stderr.contains("AssertionError") {
        return false;
    }
    passed["result"]["verified_files"]
        .as_object()
        .is_some_and(|versions| {
            versions.len() == files.len()
                && files.iter().all(|(path, hash)| {
                    versions.get(path).and_then(Value::as_str) == Some(hash.as_str())
                })
        })
}

fn stable_driver(ctx: &RunContext, calls: &[Value], failed: &Value, passed: &Value) -> bool {
    let prior = &failed["result"]["verification_driver_digest"];
    let next = &passed["result"]["verification_driver_digest"];
    if !prior.is_null() || !next.is_null() {
        return prior.as_str().is_some_and(|s| s.len() == 64) && prior == next;
    }
    // Older kernels recorded full pre/post images for typed edits and deletion.
    let Some(driver) = failed["arguments"]["command"]
        .as_str()
        .and_then(|s| s.split_ascii_whitespace().nth(1))
    else {
        return false;
    };
    let same = |c: &&Value| {
        c["main"] == true && c["arguments"]["path"] == driver && c["result"]["ok"] == true
    };
    let prior = calls
        .iter()
        .filter(same)
        .rfind(|c| c["name"] == "apply_patch" && before(c, failed));
    let after = calls
        .iter()
        .filter(same)
        .find(|c| c["name"] == "delete_file" && before(passed, c));
    let edit = |c: &Value| {
        let id = c["result"]["result"]["edit_id"].as_str()?;
        let e = ctx.app.store.entity("edit", id).ok()??;
        (e["run_id"] == ctx.rid && e["path"].as_str() == ctx.root.join(driver).to_str())
            .then_some(e)
    };
    let (Some(prior), Some(after)) = (prior, after) else {
        return false;
    };
    // Only the two observed checks and read-only calls may lie between the edit
    // and deletion. Reject missing, overlapping or unrelated mutating evidence.
    if calls.iter().any(|c| {
        !before(c, prior)
            && !before(after, c)
            && ![
                &prior["call_id"],
                &after["call_id"],
                &failed["call_id"],
                &passed["call_id"],
            ]
            .contains(&&c["call_id"])
            && c["name"] != "run_code"
            && !crate::tools::read_only(c["name"].as_str().unwrap_or(""))
    }) {
        return false;
    }
    let (Some(written), Some(removed)) = (edit(prior), edit(after)) else {
        return false;
    };
    removed["before"].as_str().is_some_and(|bytes| {
        removed["status"] == "deleted"
            && written["status"] == "finished"
            && written["after_hash"] == crate::types::sha(bytes.as_bytes())
    })
}

pub(super) fn reconcile(
    ctx: &RunContext,
    progress: &Progress,
    files: &BTreeMap<String, String>,
    calls: &[Value],
    baseline: Option<&Value>,
) -> BTreeMap<String, Value> {
    let mut recovered = BTreeMap::new();
    if !progress.unknown.is_empty()
        || progress.failures.len() > 128
        || calls.iter().any(|c| {
            c["arguments"]["run_in_background"] == true
                || !c["start_seq"].is_number()
                || !c["end_seq"].is_number()
        })
    {
        return recovered;
    }
    let mut pending = BTreeMap::new();
    for (i, call) in calls.iter().enumerate() {
        if call["name"] != "run_command" {
            continue;
        }
        let key = check_key(&call["arguments"], &call["result"]);
        if progress.failures.contains(&key) && !progress.probe_failures.contains(&key) {
            pending.entry(key).or_insert_with(Vec::new).push(i);
        }
    }
    let mut syntax_budget = 4_000_000usize;
    for (key, attempts) in pending {
        // Every failed attempt represented by the same key needs an explanation.
        let mut links = Vec::new();
        for i in attempts {
            let failed = &calls[i];
            if failed["result"]["ok"] == true {
                links.clear();
                continue;
            }
            if !ordinary(failed)
                || failed["result"]["result"]["commands"][0]["exit_code"]
                    .as_i64()
                    .is_none_or(|n| n <= 0)
            {
                links.clear();
                break;
            }
            let later = &calls[i + 1..];
            let matched = if failed["arguments"].get("delivery_check").is_some() {
                later
                    .iter()
                    .take_while(|c| {
                        c["name"] == "run_code"
                            || crate::tools::read_only(c["name"].as_str().unwrap_or(""))
                            || c["name"] == "run_command"
                                && ordinary(c)
                                && retried_driver(failed, c, files)
                    })
                    .find(|c| {
                        ordinary(c)
                            && before(failed, c)
                            && c["result"]["ok"] == true
                            && c["result"]["result"]["commands"][0]["exit_code"] == 0
                            && retried_driver(failed, c, files)
                            && stable_driver(ctx, calls, failed, c)
                    })
                    .map(|c| (c, "driver_target"))
            } else {
                syntax::replacement(
                    ctx,
                    failed,
                    later,
                    files,
                    baseline,
                    calls,
                    &mut syntax_budget,
                )
                .map(|c| (c, "python_syntax"))
            };
            let Some((passed, kind)) = matched else {
                links.clear();
                break;
            };
            links.push(json!({"kind":kind,"failed_call_id":failed["call_id"],"passed_call_id":passed["call_id"]}));
        }
        if !links.is_empty() {
            recovered.insert(key, json!(links));
        }
    }
    recovered
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_different_assertion_on_the_same_files_cannot_clear_a_failure() {
        let mut progress = Progress::default();
        let check = json!({"command":"node verify.mjs","delivery_check":{"paths":["b.js","a.js"],"expected_last_line":"42"}});
        let bad = json!({"ok":false,"outcome_unknown":false,"_approval_required":false,
                         "result":{"commands":[{"exit_code":1,"stderr":"AssertionError"}]}});
        let ok = json!({"ok":true,"outcome_unknown":false,"_approval_required":false,
                        "verified_files":{"a.js":"v","b.js":"v"}});
        progress.effect("run_command", &check, &bad);
        let mut other = check.clone();
        other["command"] = json!("node other-test.mjs");
        progress.effect("run_command", &other, &ok);
        other = check.clone();
        other["delivery_check"]["expected_last_line"] = json!("13");
        progress.effect("run_command", &other, &ok);
        assert_eq!(progress.failures.len(), 1);
        let mut retry = check.clone();
        retry["delivery_check"]["paths"] = json!(["a.js", "b.js"]);
        progress.effect("run_command", &retry, &ok);
        assert!(progress.failures.is_empty());

        let mut failed_version = bad;
        failed_version["verification_driver_digest"] = json!("a".repeat(64));
        progress.effect("run_command", &check, &failed_version);
        let mut changed_driver = ok;
        changed_driver["verification_driver_digest"] = json!("b".repeat(64));
        progress.effect("run_command", &retry, &changed_driver);
        assert_eq!(progress.failures.len(), 1);
        changed_driver["verification_driver_digest"] =
            failed_version["verification_driver_digest"].clone();
        progress.effect("run_command", &retry, &changed_driver);
        assert!(progress.failures.is_empty());
    }

    #[test]
    fn driver_invocation_repair_requires_a_matching_target_and_original_loading_error() {
        let files = BTreeMap::from([("scripts/task.mjs".into(), "current".into())]);
        let predicate = json!({"paths":["scripts/task.mjs"],"expected_last_line":"42"});
        let failed = json!({"arguments":{"command":"node verify.mjs scripts/task.mjs","delivery_check":predicate},
                 "result":{"result":{"commands":[{"stderr":"Error [ERR_MODULE_NOT_FOUND]: Cannot find package 'scripts' imported from /work/[eval1]"}]}}});
        let passed = json!({"arguments":{"command":"node verify.mjs \"$PWD/scripts/task.mjs\"","delivery_check":predicate},
                  "result":{"verified_files":files}});
        assert!(retried_driver(&failed, &passed, &files));
        let mut other = passed.clone();
        other["arguments"]["command"] = json!("node other.mjs \"$PWD/scripts/task.mjs\"");
        assert!(!retried_driver(&failed, &other, &files));
        let mut assertion = failed;
        assertion["result"]["result"]["commands"][0]["stderr"] =
            json!("AssertionError: incompatible result");
        assert!(!retried_driver(&assertion, &passed, &files));
        assert!(!before(&json!({"end_seq":4}), &json!({"start_seq":3})));
        assert!(!before(&Value::Null, &json!({"start_seq":3})));
    }
}

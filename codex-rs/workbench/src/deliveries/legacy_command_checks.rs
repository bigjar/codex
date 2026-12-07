//! Rebuild an old path-only command failure on an explicitly resumed run.
use super::bound_command_key;
use crate::policy::Progress;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

fn paths(call: &Value) -> Option<BTreeSet<&str>> {
    let args = &call["arguments"];
    let check = args.get("delivery_check")?;
    let mut paths: BTreeSet<_> = check["paths"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    if call["name"] == "artifact_open" {
        paths.extend(args["path"].as_str());
    }
    Some(paths)
}

fn sha256(value: &Value) -> bool {
    value
        .as_str()
        .is_some_and(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()))
}

// A driver without a recorded digest may have changed between calls. Only
// direct, literal reads or fixed-string searches have no separate test file.
fn unbound_check(command: &str, paths: &BTreeSet<&str>) -> bool {
    let Some(words) = codex_shell_command::bash::parse_shell_script_into_commands(command) else {
        return false;
    };
    let [step] = words.as_slice() else {
        return false;
    };
    let path = match step.as_slice() {
        [cmd, path] if matches!(cmd.as_str(), "cat" | "/bin/cat") => path,
        [cmd, flags, pattern, path]
            if matches!(cmd.as_str(), "grep" | "/usr/bin/grep")
                && flags == "-Fx"
                && !pattern.starts_with('-') =>
        {
            path
        }
        _ => return false,
    };
    !path.starts_with('-') && paths.len() == 1 && paths.contains(path.as_str())
}

fn replay(group: &[&Value]) -> Option<BTreeSet<String>> {
    let mut pending = BTreeSet::new();
    let mut end = 0;
    let mut last_failed = false;
    for call in group {
        let args = &call["arguments"];
        let result = &call["result"];
        let check = &args["delivery_check"];
        let command = args["command"].as_str()?;
        let checked = paths(call)?;
        let raw = check["paths"].as_array()?;
        let start = call["start_seq"].as_i64()?;
        let finished = call["end_seq"].as_i64()?;
        let [entry] = result["result"]["commands"].as_array()?.as_slice() else {
            return None;
        };
        let exit = entry["exit_code"].as_i64()?;
        let passed = result["ok"].as_bool()?;
        let digest = &result["verification_driver_digest"];
        let expected = match (
            check.get("expected_stdout"),
            check.get("expected_last_line"),
        ) {
            (Some(s), None) | (None, Some(s)) => s.as_str()?,
            _ => return None,
        };
        if call["name"] != "run_command"
            || call["main"] != true
            || call["phase"] != "finished"
            || args["probe"] == true
            || args["run_in_background"] == true
            || args["sandbox_permissions"] == "require_escalated"
            || result["outcome_unknown"] != false
            || result["_approval_required"] != false
            || !result["hook_error"].is_null()
            || exit < 0
            || (passed && exit != 0)
            || start <= end
            || finished <= start
            || command.is_empty()
            || command.len() > 16_000
            || raw.is_empty()
            || raw.len() > 32
            || raw.iter().any(|v| v.as_str().is_none_or(str::is_empty))
            || expected.trim().is_empty()
            || expected.len() > 32_000
            || if digest.is_null() {
                !unbound_check(command, &checked)
            } else {
                !sha256(digest)
            }
        {
            return None;
        }
        let key = bound_command_key(&args["command"], check, digest);
        if passed {
            let files = result["verified_files"].as_object()?;
            if files.len() != checked.len()
                || !checked.iter().all(|p| files.get(*p).is_some_and(sha256))
            {
                return None;
            }
            pending.remove(&key);
        } else {
            pending.insert(key);
        }
        end = finished;
        last_failed = !passed;
    }
    // A retained legacy key must agree with the last outcome under old semantics.
    (last_failed && !pending.is_empty()).then_some(pending)
}

fn office_only(group: &[&Value]) -> bool {
    let mut end = 0;
    group.last().is_some_and(|c| c["result"]["ok"] == false)
        && group.iter().all(|c| {
            let (Some(start), Some(finish)) = (c["start_seq"].as_i64(), c["end_seq"].as_i64())
            else {
                return false;
            };
            let ordered = start > end && finish > start;
            end = finish;
            ordered
                && c["name"] == "artifact_open"
                && c["phase"] == "finished"
                && c["main"] == true
                && c["result"]["ok"].is_boolean()
                && c["result"]["outcome_unknown"] == false
                && c["result"]["_approval_required"] == false
                && c["result"]["hook_error"].is_null()
        })
}

pub(crate) fn on_resume(
    app: &crate::Workbench,
    progress: &mut Progress,
    parent: &str,
    prior: &Value,
) -> anyhow::Result<()> {
    if !progress
        .failures
        .iter()
        .any(|key| key.starts_with("delivery_check:"))
    {
        return Ok(());
    }
    let mut lineage = vec![parent.to_owned()];
    let mut ancestor = prior["parent_id"].as_str().map(str::to_owned);
    while let Some(id) = ancestor {
        if lineage.len() >= 16 || lineage.contains(&id) {
            upgrade(progress, &[]);
            return Ok(());
        }
        ancestor = app.store.run(&id)?["parent_id"].as_str().map(str::to_owned);
        lineage.push(id);
    }
    // Event sequences restart at zero for each run. A resumed run begins
    // after its parent is terminal, so their complete histories can be joined.
    let mut calls = Vec::new();
    let mut offset = 1i64;
    for id in lineage.iter().rev() {
        let mut batch = app.store.code_closure_calls(id)?;
        if batch.is_empty() || calls.len() + batch.len() > 512 {
            upgrade(progress, &[]);
            return Ok(());
        }
        let mut last = offset;
        for call in &mut batch {
            for field in ["start_seq", "end_seq"] {
                if let Some(seq) = call[field].as_i64() {
                    let adjusted = offset.saturating_add(seq);
                    call[field] = json!(adjusted);
                    last = last.max(adjusted);
                }
            }
        }
        offset = last.saturating_add(1);
        calls.extend(batch);
    }
    upgrade(progress, &calls);
    Ok(())
}

fn upgrade(progress: &mut Progress, calls: &[Value]) {
    let mut groups: BTreeMap<String, Vec<&Value>> = progress
        .failures
        .iter()
        .filter(|k| k.starts_with("delivery_check:"))
        .map(|k| (k.clone(), Vec::new()))
        .collect();
    if groups.is_empty() {
        return;
    }
    for call in calls {
        if !matches!(call["name"].as_str(), Some("artifact_open" | "run_command")) {
            continue;
        }
        if let Some(checked) = paths(call)
            && let Some(group) = groups.get_mut(&format!("delivery_check:{}", json!(checked)))
        {
            group.push(call);
        }
    }
    for (key, group) in groups {
        if office_only(&group) {
            continue;
        }
        let keys = if !progress.unknown.contains(&key) && !progress.probe_failures.contains(&key) {
            replay(&group)
        } else {
            None
        };
        if let Some(keys) = keys {
            progress.failures.remove(&key);
            progress.failures.extend(keys);
        } else {
            // An Office reopen still uses the old path key. An ambiguous code
            // failure must remain a required blocker even after such a reopen.
            progress.failures.remove(&key);
            progress.failures.insert(format!(
                "legacy_command_check:{}",
                crate::types::sha(key.as_bytes())
            ));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const OLD: &str = "delivery_check:[\"answer.txt\"]";
    fn progress() -> Progress {
        let mut p = Progress::default();
        p.failures.insert(OLD.into());
        p
    }
    fn command(seq: i64, cmd: &str, expect: &str, ok: bool) -> Value {
        json!({"name":"run_command","main":true,"phase":"finished","start_seq":seq,"end_seq":seq+1,
            "arguments":{"command":cmd,"delivery_check":{"paths":["answer.txt"],"expected_stdout":expect}},
            "result":{"ok":ok,"outcome_unknown":false,"_approval_required":false,
                "verified_files":{"answer.txt":"a".repeat(64)},"result":{"commands":[{"exit_code":0}]}}})
    }
    fn effect(p: &mut Progress, c: &Value) {
        p.effect(c["name"].as_str().unwrap(), &c["arguments"], &c["result"]);
    }

    #[test]
    fn resumed_history_requires_matching_checks_from_both_runs() -> anyhow::Result<()> {
        let temp = tempfile::tempdir()?;
        let app = crate::Workbench::open(temp.path().join("state"), temp.path().into())?;
        let request =
            serde_json::from_value(json!({"thread_id":"resume","prompt":"check outputs"}))?;
        let original = app.store.create_run(&request, None)?;
        let mut a = command(0, "cat answer.txt", "42", false);
        let mut b = command(0, "grep -Fx 42 answer.txt", "42", false);
        let record = |rid: &str, id: &str, c: &Value| -> anyhow::Result<()> {
            app.store
                .call_start(rid, id, "run_command", &c["arguments"], None)?;
            app.store
                .event(rid, json!({"kind":"tool_call","call_id":id}))?;
            app.store.call_finish(rid, id, &c["result"])?;
            app.store
                .event(rid, json!({"kind":"tool_result","call_id":id}))?;
            Ok(())
        };
        record(&original, "first", &a)?;
        app.store
            .finalize(&original, "needs_attention", "", json!({}))?;
        let resumed = app.store.create_run(&request, Some(&original))?;
        record(&resumed, "second", &b)?;
        let mut p = progress();
        on_resume(&app, &mut p, &resumed, &app.store.run(&resumed)?)?;
        assert_eq!(p.failures.len(), 2);
        b["result"]["ok"] = json!(true);
        effect(&mut p, &b);
        assert!(p.blocked());
        a["result"]["ok"] = json!(true);
        effect(&mut p, &a);
        assert!(!p.blocked());
        Ok(())
    }

    #[test]
    fn distinct_commands_and_expected_outputs_need_their_own_success() {
        let a = command(1, "cat answer.txt", "42", false);
        let b = command(3, "grep -Fx 42 answer.txt", "42", false);
        let mut c = command(5, "cat answer.txt", "43", false);
        let mut p = progress();
        upgrade(&mut p, &[a.clone(), b.clone(), c.clone()]);
        assert_eq!(p.failures.len(), 3);
        c["result"]["ok"] = json!(true);
        effect(&mut p, &c);
        assert_eq!(p.failures.len(), 2);
        let mut passed_a = a.clone();
        passed_a["start_seq"] = json!(7);
        passed_a["end_seq"] = json!(8);
        passed_a["result"]["ok"] = json!(true);
        effect(&mut p, &passed_a);
        assert_eq!(p.failures.len(), 1);
        let mut resumed = progress();
        let mut b = b;
        b["start_seq"] = json!(9);
        b["end_seq"] = json!(10);
        upgrade(&mut resumed, &[a, passed_a, b]);
        assert_eq!(resumed.failures, p.failures);
    }

    #[test]
    fn mutable_driver_needs_a_matching_recorded_digest() {
        let mut a = command(1, "node verify.mjs", "42", false);
        let mut p = progress();
        upgrade(&mut p, &[a.clone()]);
        a["result"]["ok"] = json!(true);
        effect(&mut p, &a);
        assert!(p.blocked());
        a["result"]["ok"] = json!(false);
        a["result"]["verification_driver_digest"] = json!("a".repeat(64));
        let mut p = progress();
        upgrade(&mut p, &[a.clone()]);
        a["result"]["ok"] = json!(true);
        a["result"]["verification_driver_digest"] = json!("b".repeat(64));
        effect(&mut p, &a);
        assert!(p.blocked());
        a["result"]["verification_driver_digest"] = json!("a".repeat(64));
        effect(&mut p, &a);
        assert!(!p.blocked());
    }

    #[test]
    fn ambiguous_history_stays_blocked_across_an_office_reopen() {
        let a = command(1, "cat answer.txt", "42", false);
        let office = json!({"name":"artifact_open","arguments":{"path":"answer.txt","delivery_check":{"contains":["x"]}},"result":{"ok":true}});
        let mut missing = a.clone();
        missing["end_seq"] = Value::Null;
        let mut overlap = a.clone();
        overlap["end_seq"] = json!(4);
        let mut sub = a.clone();
        sub["main"] = json!(false);
        for history in [
            vec![],
            vec![a.clone(), office.clone()],
            vec![missing],
            vec![a.clone(), overlap],
            vec![sub],
        ] {
            let mut p = progress();
            upgrade(&mut p, &history);
            effect(&mut p, &office);
            assert!(p.blocked());
        }
        let mut p = progress();
        let failed_office = json!({"name":"artifact_open","main":true,"phase":"finished","start_seq":1,"end_seq":2,
            "arguments":office["arguments"],"result":{"ok":false,"outcome_unknown":false,"_approval_required":false}});
        upgrade(&mut p, &[failed_office]);
        assert!(p.failures.contains(OLD));
    }
}

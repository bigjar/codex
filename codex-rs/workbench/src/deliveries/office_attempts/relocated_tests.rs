use super::*;
use serde_json::json;

const SOURCE: &str = "import zipfile\npath = 'report.docx'\nwith zipfile.ZipFile(path, 'w', zipfile.ZIP_DEFLATED) as z:\n    z.writestr('word/document.xml', '<doc/>')";
const SHELL: &str = "/bin/sh";
fn command(source: &str) -> String {
    format!("cat > /tmp/make.py <<'PY'\n{source}\nPY\npython3 /tmp/make.py")
}
fn denied(path: &str) -> String {
    format!(
        "sandbox error: sandbox denied exec error, exit code: 2, stdout: , stderr: {SHELL}: {path}: Operation not permitted\n/usr/bin/python3: can't open file '{path}': [Errno 1] Operation not permitted\n"
    )
}

#[test]
fn only_both_denied_steps_with_an_unexpanded_heredoc_can_relocate() {
    let cmd = command(SOURCE);
    let err = denied("/tmp/make.py");
    assert_eq!(denied_script(&cmd, &err), Some(("make.py", SOURCE)));
    for cmd in [
        cmd.replace("<<'PY'", "<<PY"),
        cmd.replace("/tmp/", "/etc/"),
        cmd.replace("/tmp/make.py", "/tmp/sub/make.py"),
        cmd.replace("/tmp/make.py", "/tmp/../make.py"),
        cmd.replace("cat >", "cat >>"),
        cmd.replace(" <<", " 2>/tmp/error <<"),
        cmd.replace(
            "python3 /tmp/make.py",
            "python3 /tmp/make.py && python3 other.py",
        ),
        cmd.replace("python3 /tmp/make.py", "python3 /tmp/other.py"),
        cmd.replace(" <<", "; ls <<"),
    ] {
        assert!(denied_script(&cmd, &err).is_none());
    }
    for err in [
        err.lines().next().unwrap().to_owned(),
        err.lines().nth(1).unwrap().to_owned(),
        err.replace("exit code: 2", "exit code: 0"),
        err.replace("stdout: ,", "stdout: nonempty,"),
        err.replace(
            "can't open file '/tmp/make.py'",
            "can't open file '/tmp/other.py'",
        ),
        err.replace(
            "[Errno 1] Operation not permitted",
            "SyntaxError: invalid syntax",
        ),
        format!("{err}unexpected command failed\n"),
    ] {
        assert!(denied_script(&cmd, &err).is_none());
    }
}

#[test]
fn relocated_office_requires_the_same_single_output_program_and_ordered_receipt() {
    let root = tempfile::tempdir().unwrap();
    let cmd = command(SOURCE);
    let mut failed = json!({"name":"run_command","phase":"finished","arguments":{"command":cmd},
        "result":{"ok":false,"outcome_unknown":false,"_approval_required":false,"error":denied("/tmp/make.py")}});
    let files = BTreeMap::from([("report.docx".to_owned(), "sha-v2".to_owned())]);
    let calls = vec![
        json!({"name":"apply_patch","phase":"finished","arguments":{"path":"make.py","old_text":"","new_text":SOURCE.replace('\'',"\"")},"result":{"ok":true}}),
        json!({"name":"run_command","phase":"finished","arguments":{"command":"python3 make.py"},"result":{"ok":true,"result":{"commands":[{"command":"python3 make.py","exit_code":0,"outcome_unknown":false,"stderr":""}]}}}),
        json!({"name":"artifact_open","phase":"finished","arguments":{"path":"report.docx","delivery_check":{"contains":["title"]}},"result":{"ok":true,"verified_files":{"report.docx":"sha-v2"}}}),
        json!({"name":"delete_file","phase":"finished","arguments":{"path":"make.py"},"result":{"ok":true}}),
    ];
    let check = |failed: &Value, calls: &[Value], original: &[Value]| {
        let key = format!(
            "run_command:{}",
            failed["arguments"]["command"].as_str().unwrap()
        );
        let mut p = crate::policy::Progress::default();
        p.failures.insert(key.clone());
        let mut journal = vec![failed.clone()];
        journal.extend_from_slice(calls);
        super::super::superseded(root.path(), &p, &files, &journal, Some(original)).contains(&key)
    };
    assert!(check(&failed, &calls, &[]));
    assert!(!check(&failed, &calls, &[json!("make.py")]));
    for i in 0..calls.len() {
        let mut c = calls.clone();
        c.remove(i);
        assert!(!check(&failed, &c, &[]));
    }
    for (i, field, value) in [
        (0, "path", json!("other.py")),
        (0, "old_text", json!("original")),
        (0, "new_text", json!(SOURCE.replace("<doc/>", "other"))),
        (
            0,
            "new_text",
            json!(SOURCE.replace("report.docx", "other.docx")),
        ),
        (1, "command", json!("python3 make.py && python3 test.py")),
        (1, "run_in_background", json!(true)),
        (1, "sandbox_permissions", json!("require_escalated")),
        (2, "path", json!("other.docx")),
        (3, "path", json!("other.py")),
    ] {
        let mut c = calls.clone();
        c[i]["arguments"][field] = value;
        assert!(!check(&failed, &c, &[]));
    }
    for field in ["outcome_unknown", "_approval_required", "hook_error"] {
        let mut c = calls.clone();
        c[1]["result"][field] = json!(true);
        assert!(!check(&failed, &c, &[]));
        let mut f = failed.clone();
        f["result"][field] = json!(true);
        assert!(!check(&f, &calls, &[]));
    }
    let mut stale = calls.clone();
    stale[2]["result"]["verified_files"]["report.docx"] = json!("sha-v1");
    assert!(!check(&failed, &stale, &[]));
    let mut swapped = calls.clone();
    swapped.swap(1, 2);
    assert!(!check(&failed, &swapped, &[]));
    let mut mixed = calls.clone();
    mixed.insert(
        2,
        json!({"name":"run_tests","phase":"finished","result":{"ok":false}}),
    );
    assert!(!check(&failed, &mixed, &[]));
    for extra in [
        "assert False",
        "open('other.txt','w')",
        "import subprocess",
        "os.remove('other.txt')",
        "os.replace('a','b')",
        "z.extractall('/tmp')",
        "print(os.path.getsize('/other'))",
        "path='other.docx'",
        "with zipfile.ZipFile('other.docx','w',zipfile.ZIP_DEFLATED) as z:\n    z.writestr('a','b')",
    ] {
        let source = format!("{SOURCE}\n{extra}");
        let mut f = failed.clone();
        f["arguments"]["command"] = json!(command(&source));
        let mut c = calls.clone();
        c[0]["arguments"]["new_text"] = json!(source);
        assert!(!check(&f, &c, &[]), "{extra}");
    }
    std::fs::write(root.path().join("make.py"), SOURCE).unwrap();
    assert!(!check(&failed, &calls, &[]));
    failed["arguments"]["delivery_check"] = json!({"paths":["report.docx"]});
    assert!(!check(&failed, &calls, &[]));
}

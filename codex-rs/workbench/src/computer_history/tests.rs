#![allow(clippy::unwrap_used)]
use super::*;
use std::os::unix::fs::PermissionsExt;
fn fixture() -> Result<(tempfile::TempDir, Arc<Workbench>)> {
    let temp = tempfile::tempdir()?;
    let root = temp.path().join("workspace");
    std::fs::create_dir(&root)?;
    let app = Workbench::open(temp.path().join("data"), root)?;
    app.store.put(
        "thread",
        "chat",
        json!({"id":"chat","workspace_id":"default","title":"history synthetic"}),
    )?;
    Ok((temp, app))
}
fn app_rule(browser: bool) -> Value {
    json!([{"app_id":if browser{"com.google.Chrome"}else{"test.readonly.app"},"name":"Synthetic App","browser":browser,"hosts":if browser{json!(["allowed.example"])}else{json!([])}}])
}
fn observed(browser: bool) -> Observation {
    Observation {
        app_id: if browser {
            "com.google.Chrome".into()
        } else {
            "test.readonly.app".into()
        },
        name: "Synthetic App".into(),
        trigger: "initial".into(),
        observed_at: now(),
        url: browser.then(|| "https://allowed.example/document?secret=STRIP#fragment".into()),
        text: "Synthetic static AX document".into(),
        title: "Synthetic title".into(),
        is_browser: browser,
    }
}
fn event(observation: Observation) -> Event {
    Event {
        id: crate::types::id("history"),
        source_version: sha(
            &serde_json::to_vec(&serde_json::to_value(&observation).unwrap()).unwrap(),
        ),
        capture_revision: 1,
        capture_generation: "synthetic".into(),
        received_at: now(),
        observation,
    }
}
async fn call(app: Arc<Workbench>, method: &str, parts: &[&str], body: Value) -> Result<Value> {
    handle(app, method, parts, &body, &body).await
}
fn script(path: &std::path::Path, payload: &Value, delay: bool) -> Result<PathBuf> {
    let file = path.join("fake-history");
    let reply =
        json!({"ok":true,"result":{"accessibility":true,"observations":[payload]}}).to_string();
    let quote = |value: &str| format!("'{}'", value.replace('\'', "'\\''"));
    let marker = path.join("driver-started");
    let script = format!(
        "#!/bin/sh\n[ \"$1\" = --history-only ] || exit 2\nprintf '%s' \"$$\" > {}\nwhile IFS= read -r line; do\ncase \"$line\" in\n*history_status*) printf '%s\\n' '{{\"ok\":true,\"result\":{{\"history_protocol\":1,\"mode\":\"history-only\",\"accessibility\":true,\"apps\":[]}}}}';;\n*history_start*) printf '%s\\n' '{{\"ok\":true,\"result\":{{\"accessibility\":true,\"running\":true}}}}';;\n*history_poll*) {} printf '%s\\n' {};;\n*) printf '%s\\n' '{{\"ok\":false,\"error\":\"no other actions\"}}';;\nesac\ndone\n",
        quote(&marker.to_string_lossy()),
        if delay { "/bin/sleep 1;" } else { "" },
        quote(&reply)
    );
    std::fs::write(&file, script)?;
    std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o700))?;
    Ok(file)
}
#[tokio::test]
async fn default_off_control_cas_cold_pause_and_no_late_write() -> Result<()> {
    let (temp, mut app) = fixture()?;
    let observation = serde_json::to_value(observed(false))?;
    let program = script(temp.path(), &observation, true)?;
    Arc::get_mut(&mut app)
        .context("test app already shared")?
        .computer_history
        .program = Some(program);
    let status = call(app.clone(), "GET", &[], json!({})).await?;
    assert_eq!(status["state"], "off");
    assert_eq!(status["permissions"], "not_checked");
    assert!(!temp.path().join("driver-started").exists());
    assert!(
        call(
            app.clone(),
            "POST",
            &["start"],
            json!({"revision":0,"reviewed":true})
        )
        .await
        .is_err()
    );
    let configured = call(
        app.clone(),
        "PUT",
        &[],
        json!({"revision":0,"reviewed":true,"applications":app_rule(false)}),
    )
    .await?;
    assert!(!temp.path().join("driver-started").exists());
    assert!(
        call(
            app.clone(),
            "PUT",
            &[],
            json!({"revision":0,"reviewed":true,"applications":[]})
        )
        .await
        .is_err()
    );
    let running = call(
        app.clone(),
        "POST",
        &["start"],
        json!({"revision":configured["configuration"]["revision"],"reviewed":true}),
    )
    .await?;
    assert_eq!(running["state"], "running");
    let pid = std::fs::read_to_string(temp.path().join("driver-started"))?.parse::<i32>()?;
    tokio::time::sleep(Duration::from_millis(60)).await;
    let paused = call(
        app.clone(),
        "POST",
        &["pause"],
        json!({"revision":running["configuration"]["revision"],"reviewed":true}),
    )
    .await?;
    assert_eq!(paused["state"], "paused");
    assert_eq!(
        unsafe { libc::kill(pid, 0) },
        -1,
        "owned fake helper must be reaped before pause returns"
    );
    tokio::time::sleep(Duration::from_millis(1100)).await;
    assert!(
        timeline(&app)?.events.is_empty(),
        "late fake response must not persist after pause"
    );
    let mut config = configuration(&app)?;
    config.enabled = true;
    config.paused = false;
    config.generation = Some("dead-process".into());
    write_config(&app, &config)?;
    recover(&app)?;
    let recovered = response(&app)?;
    assert_eq!(recovered["state"], "paused");
    assert!(configuration(&app)?.generation.is_none());
    assert!(!recovered["collector_active"].as_bool().unwrap());
    app.computer_history.shutdown(&app).await?;
    Ok(())
}
#[tokio::test]
async fn synthetic_driver_records_sanitized_url_and_permission_rules_bound_sources() -> Result<()> {
    let (temp, mut app) = fixture()?;
    let input = serde_json::to_value(observed(true))?;
    let program = script(temp.path(), &input, false)?;
    Arc::get_mut(&mut app)
        .context("test app already shared")?
        .computer_history
        .program = Some(program);
    let configured = call(
        app.clone(),
        "PUT",
        &[],
        json!({"revision":0,"reviewed":true,"applications":app_rule(true)}),
    )
    .await?;
    let _running = call(
        app.clone(),
        "POST",
        &["start"],
        json!({"revision":configured["configuration"]["revision"],"reviewed":true}),
    )
    .await?;
    tokio::time::timeout(Duration::from_secs(3), async {
        loop {
            if !timeline(&app).unwrap().events.is_empty() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await
        }
    })
    .await?;
    let data = query(&app, &json!({"q":"static","limit":"50"}))?;
    assert_eq!(data["events"][0]["url"], "https://allowed.example/document");
    assert!(!data.to_string().contains("secret=STRIP"));
    assert!(
        data["events"][0]["capture_generation"]
            .as_str()
            .is_some_and(|v| !v.is_empty())
    );
    let mut wrong = observed(true);
    wrong.url = Some("https://not-allowed.example/private".into());
    assert!(validate_observation(wrong, &configuration(&app)?).is_err());
    let mut wrong = observed(true);
    wrong.app_id = "unapproved.app".into();
    assert!(validate_observation(wrong, &configuration(&app)?).is_err());
    let mut raw = serde_json::to_value(observed(true))?;
    raw["screenshot"] = json!("must never be accepted");
    assert!(serde_json::from_value::<Observation>(raw).is_err());
    app.computer_history.shutdown(&app).await?;
    Ok(())
}
#[tokio::test]
async fn explicit_reference_requires_project_grant_and_rechecks_revoke_epoch_and_source()
-> Result<()> {
    let (_temp, app) = fixture()?;
    let mut data = Timeline::default();
    data.events.push(event(observed(false)));
    write_timeline(&app, &data)?;
    let record = &data.events[0];
    let records = json!([{"id":record.id,"source_version":record.source_version}]);
    let view = references::grant_view(&app, &json!({"project_id":"default","thread_id":"chat"}))?;
    let body = json!({"project_id":"default","thread_id":"chat","root":view["root"],"fingerprint":view["fingerprint"],"grant_revision":0,"reviewed":true,"records":records});
    assert!(references::reference(&app, &body).await.is_err());
    let granted=references::save_grant(&app,&json!({"project_id":"default","thread_id":"chat","revision":0,"root":view["root"],"fingerprint":view["fingerprint"],"enabled":true,"reviewed":true})).await?;
    let mut body = body;
    body["grant_revision"] = granted["revision"].clone();
    let result = references::reference(&app, &body).await?;
    let item = &result["attachments"][0];
    assert_eq!(item["source"], "computer_history");
    assert_eq!(item["external_context"], true);
    let scope = Scope::resolve(&app, "default", "chat")?;
    let reference = crate::attachments::AttachmentRef {
        id: item["id"].as_str().unwrap().into(),
    };
    let _ = crate::attachments::load(&app, &scope, &reference)?;
    let request: crate::types::RunRequest =
        serde_json::from_value(json!({"thread_id":"chat","prompt":"use selected history"}))?;
    assert!(has_external_context(
        &app,
        &request,
        std::slice::from_ref(&reference)
    )?);
    references::save_grant(&app,&json!({"project_id":"default","thread_id":"chat","revision":granted["revision"],"root":view["root"],"fingerprint":view["fingerprint"],"enabled":false,"reviewed":true})).await?;
    assert!(
        crate::attachments::load(&app, &scope, &reference).is_err(),
        "a frozen attachment cannot bypass later read-grant revocation"
    );
    let regranted=references::save_grant(&app,&json!({"project_id":"default","thread_id":"chat","revision":granted["revision"].as_u64().unwrap()+1,"root":view["root"],"fingerprint":view["fingerprint"],"enabled":true,"reviewed":true})).await?;
    assert!(
        crate::attachments::load(&app, &scope, &reference).is_err(),
        "re-enabling does not revive prior grant generations"
    );
    body["grant_revision"] = regranted["revision"].clone();
    let selected = references::reference(&app, &body).await?;
    let fresh = crate::attachments::AttachmentRef {
        id: selected["attachments"][0]["id"].as_str().unwrap().into(),
    };
    let config = configuration(&app)?;
    let cleared = call(
        app.clone(),
        "POST",
        &["clear"],
        json!({"revision":config.revision,"timeline_revision":data.revision,"reviewed":true}),
    )
    .await?;
    assert_eq!(cleared["count"], 0);
    assert!(crate::attachments::load(&app, &scope, &fresh).is_err());
    assert!(references::reference(&app, &body).await.is_err());
    Ok(())
}
#[test]
fn host_limits_retention_and_private_timeline_are_bounded() -> Result<()> {
    assert_eq!(host("Allowed.EXAMPLE.")?, "allowed.example");
    for bad in [
        "*.example",
        "https://example",
        "example:443",
        "bad/path",
        "[::1]",
        "127.1",
        "bad..example",
    ] {
        assert!(host(bad).is_err(), "{bad}")
    }
    let mut data = Timeline::default();
    let mut old = observed(false);
    old.observed_at = (chrono::Utc::now() - chrono::Duration::hours(49)).to_rfc3339();
    data.events.push(event(old));
    data.events.push(event(observed(false)));
    assert!(prune(&mut data)?);
    assert_eq!(data.events.len(), 1);
    let normal = event(observed(false));
    data.events = (0..EVENT_LIMIT + 1).map(|_| normal.clone()).collect();
    assert!(prune(&mut data)?);
    assert_eq!(data.events.len(), EVENT_LIMIT);
    assert!(serde_json::to_vec(&data.events)?.len() <= BYTE_LIMIT);
    let text = observed(true);
    assert_eq!(
        safe_url(text.url.as_deref().unwrap())?,
        "https://allowed.example/document"
    );
    assert!(safe_url("https://user:password@allowed.example/private").is_err());
    Ok(())
}

#[test]
fn shutting_down_blocks_even_uncancelled_current_generation() -> Result<()> {
    let (_temp, app) = fixture()?;
    let config = Configuration {
        revision: 1,
        enabled: true,
        paused: false,
        applications: applications(&app_rule(false))?,
        generation: Some("valid-generation".into()),
        last_error: None,
    };
    write_config(&app, &config)?;
    let token = CancellationToken::new();
    app.computer_history
        .shutting_down
        .store(true, std::sync::atomic::Ordering::Release);
    append(&app, &token, "valid-generation", 0, vec![observed(false)])?;
    assert!(
        !token.is_cancelled(),
        "the shutdown fence itself must reject the append"
    );
    assert!(timeline(&app)?.events.is_empty());
    Ok(())
}

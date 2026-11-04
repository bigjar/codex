#![allow(clippy::unwrap_used)]
use anyhow::Result;
use codex_workbench::{
    Workbench, drafts,
    types::sha,
    workspace::{self, Scope},
};
use serde_json::{Value, json};
use std::{collections::HashMap, sync::Arc};
fn fixture() -> Result<(tempfile::TempDir, Arc<Workbench>, Scope)> {
    let t = tempfile::tempdir()?;
    let root = t.path().join("root");
    std::fs::create_dir(&root)?;
    std::fs::write(root.join("note.html"), "<h1>Saved source</h1>")?;
    let app = Workbench::open(t.path().join("data"), root)?;
    let scope = Scope::resolve(&app, "default", "")?;
    Ok((t, app, scope))
}
fn data(version: &str, value: &str) -> Value {
    json!({"version":version,"content":value,"parts":[]})
}
fn request(app: &Workbench, scope: &Scope, method: &str, body: Value) -> Result<Value> {
    drafts::artifact::handle(app, scope, method, &["file"], &body)
}
#[test]
fn durable_artifact_draft_survives_cold_open_source_change_and_explicit_cas_discard() -> Result<()>
{
    let (t, app, scope) = fixture()?;
    let source = std::fs::read(scope.root.join("note.html"))?;
    let version = sha(&source);
    let initial = request(&app, &scope, "GET", json!({"path":"note.html"}))?;
    assert!(initial["revision"].is_null());
    let saved = request(
        &app,
        &scope,
        "PUT",
        json!({"root":scope.root,"path":"note.html","revision":null,"data":data(&version,"<h1>Unsaved user draft</h1>")}),
    )?;
    assert_eq!(saved["dirty"], true);
    assert_eq!(saved["source_changed"], false);
    assert!(drafts::ensure_clean(&app, &scope).is_err());
    assert_eq!(
        std::fs::read(scope.root.join("note.html"))?,
        source,
        "persisting a rich draft never writes the source file"
    );
    let reopened = Workbench::open(t.path().join("data"), scope.root.clone())?;
    let cold = Scope::resolve(&reopened, "default", "")?;
    let restored = request(&reopened, &cold, "GET", json!({"path":"note.html"}))?;
    assert_eq!(restored["data"], saved["data"]);
    assert_eq!(restored["revision"], saved["revision"]);
    let list = drafts::artifact::list(&reopened, &cold)?;
    assert_eq!(list["drafts"].as_array().unwrap().len(), 1);
    assert!(
        list["drafts"][0]["data"].is_null(),
        "voice status response must not load rich text into the caller"
    );
    std::fs::write(
        scope.root.join("note.html"),
        "<h1>Changed by external editor</h1>",
    )?;
    let changed = request(&app, &scope, "GET", json!({"path":"note.html"}))?;
    assert_eq!(changed["source_changed"], true);
    assert_eq!(changed["data"], saved["data"]);
    assert!(
        request(
            &app,
            &scope,
            "DELETE",
            json!({"root":scope.root,"path":"note.html","revision":saved["revision"]})
        )
        .is_err()
    );
    let cleared = request(
        &app,
        &scope,
        "DELETE",
        json!({"root":scope.root,"path":"note.html","revision":saved["revision"],"reviewed":true}),
    )?;
    assert!(cleared["data"].is_null());
    assert_eq!(cleared["dirty"], false);
    assert_ne!(cleared["revision"], saved["revision"]);
    drafts::ensure_clean(&app, &scope)?;
    assert!(request(&app,&scope,"PUT",json!({"root":scope.root,"path":"note.html","revision":saved["revision"],"data":saved["data"]})).is_err(),"stale window must not resurrect a cleared draft");
    assert_eq!(
        std::fs::read_to_string(scope.root.join("note.html"))?,
        "<h1>Changed by external editor</h1>"
    );
    Ok(())
}
#[tokio::test]
async fn simultaneous_windows_compare_and_swap_do_not_overwrite_and_other_chat_scope_stays_clean()
-> Result<()> {
    let (_t, app, scope) = fixture()?;
    let version = sha(&std::fs::read(scope.root.join("note.html"))?);
    let a = json!({"root":scope.root,"path":"note.html","revision":null,"data":data(&version,"Window A")});
    let b = json!({"root":scope.root,"path":"note.html","revision":null,"data":data(&version,"Window B")});
    let query = HashMap::new();
    let (a, b) = tokio::join!(
        workspace::handle(
            app.clone(),
            "PUT",
            "default",
            &["drafts", "artifact", "file"],
            &query,
            a
        ),
        workspace::handle(
            app.clone(),
            "PUT",
            "default",
            &["drafts", "artifact", "file"],
            &query,
            b
        )
    );
    assert_ne!(a.is_ok(), b.is_ok());
    let winner = if let Ok(value) = a { value } else { b? };
    let current = request(&app, &scope, "GET", json!({"path":"note.html"}))?;
    assert_eq!(current["data"], winner["data"]);
    let replay = request(
        &app,
        &scope,
        "PUT",
        json!({"root":scope.root,"path":"note.html","revision":null,"data":winner["data"]}),
    )?;
    assert_eq!(
        replay["revision"], winner["revision"],
        "lost-response readback recovers identical saved content without another write"
    );
    app.store.put(
        "thread",
        "other",
        json!({"id":"other","workspace_id":"default","archived":false}),
    )?;
    let other = Scope::resolve(&app, "default", "other")?;
    assert!(request(&app, &other, "GET", json!({"path":"note.html"}))?["data"].is_null());
    drafts::ensure_clean(&app, &other)?;
    assert!(drafts::ensure_clean(&app, &scope).is_err());
    Ok(())
}
#[test]
fn typed_draft_rejects_binary_fields_bad_roots_and_malformed_cells_and_preserves_old_scope()
-> Result<()> {
    let (t, app, scope) = fixture()?;
    let version = sha(&std::fs::read(scope.root.join("note.html"))?);
    let original = std::fs::read(scope.root.join("note.html"))?;
    for invalid in [
        json!({"version":version,"parts":[],"data":"large image must not be stored"}),
        json!({"version":"stale","parts":[]}),
        json!({"version":version,"parts":[],"sheets":[{"id":"sheet","name":"Data","row_count":1,"column_count":1,"cells":[{"address":"A1","row":1,"column":1,"input":"x","image":"not allowed"}]}]}),
    ] {
        assert!(
            request(
                &app,
                &scope,
                "PUT",
                json!({"root":scope.root,"path":"note.html","revision":null,"data":invalid})
            )
            .is_err()
        );
    }
    assert!(request(&app,&scope,"PUT",json!({"root":"/other-root","path":"note.html","revision":null,"data":data(&version,"wrong root")})).is_err());
    assert!(request(&app, &scope, "GET", json!({"path":"../outside.html"})).is_err());
    let alias = format!("{}/", scope.root.display());
    assert!(request(&app,&scope,"PUT",json!({"draft_root":alias,"root":alias,"path":"note.html","revision":null,"data":data(&version,"noncanonical root")})).is_err());
    request(
        &app,
        &scope,
        "PUT",
        json!({"root":scope.root,"path":"note.html","revision":null,"data":data(&version,"old scope retained")}),
    )?;
    let other = t.path().join("new-root");
    std::fs::create_dir(&other)?;
    let other = other.canonicalize()?;
    std::fs::write(other.join("note.html"), "different project root")?;
    let mut project = app.store.entity("project", "default")?.unwrap();
    project["path"] = json!(other);
    project["folders"] = json!([{"id":"primary","path":other}]);
    project["primary_folder_id"] = json!("primary");
    app.store.put("project", "default", project)?;
    let changed = Scope::resolve(&app, "default", "")?;
    assert!(request(&app, &changed, "GET", json!({"path":"note.html"}))?["data"].is_null());
    assert_eq!(drafts::artifact::list(&app, &changed)?["drafts"], json!([]));
    assert_eq!(std::fs::read(scope.root.join("note.html"))?, original);
    assert_eq!(
        app.store
            .entities("artifact_draft")?
            .iter()
            .filter(|r| r["dirty"] == true)
            .count(),
        1,
        "root change must not delete or import the old draft"
    );
    drafts::ensure_clean(&app, &changed)?;
    let prior = drafts::artifact::handle(
        &app,
        &changed,
        "GET",
        &[],
        &json!({"include_prior_roots":"1"}),
    )?;
    assert_eq!(prior["drafts"].as_array().unwrap().len(), 1);
    assert_eq!(prior["drafts"][0]["root"], json!(scope.root));
    let private = request(
        &app,
        &changed,
        "GET",
        json!({"path":"note.html","draft_root":scope.root}),
    )?;
    assert_eq!(private["root"], json!(scope.root));
    assert_eq!(private["current_root"], json!(changed.root));
    assert_eq!(private["source_unavailable"], true);
    assert!(
        private["current_source_version"].is_null(),
        "old-root recovery must not read the live old file even while it exists"
    );
    assert_eq!(private["data"]["content"], "old scope retained");
    assert!(request(&app,&changed,"PUT",json!({"path":"note.html","draft_root":scope.root,"root":scope.root,"revision":private["revision"],"data":private["data"]})).is_err());
    assert!(request(&app,&changed,"DELETE",json!({"path":"note.html","draft_root":scope.root,"root":scope.root,"current_root":scope.root,"revision":private["revision"],"reviewed":true})).is_err());
    request(
        &app,
        &changed,
        "DELETE",
        json!({"path":"note.html","draft_root":scope.root,"root":scope.root,"current_root":changed.root,"revision":private["revision"],"reviewed":true}),
    )?;
    assert_eq!(
        drafts::artifact::handle(
            &app,
            &changed,
            "GET",
            &[],
            &json!({"include_prior_roots":"1"})
        )?["drafts"],
        json!([])
    );
    assert_eq!(std::fs::read(scope.root.join("note.html"))?, original);
    assert_eq!(
        std::fs::read_to_string(changed.root.join("note.html"))?,
        "different project root"
    );
    Ok(())
}
#[test]
fn revoked_additional_directory_keeps_its_private_draft_recoverable_and_explicitly_discardable()
-> Result<()> {
    let (t, app, scope) = fixture()?;
    let extra = t.path().join("extra");
    std::fs::create_dir(&extra)?;
    let extra = extra.canonicalize()?;
    std::fs::write(
        extra.join("retained.html"),
        "<h1>Private before revoke</h1>",
    )?;
    let version = sha(&std::fs::read(extra.join("retained.html"))?);
    let mut project = app.store.entity("project", "default")?.unwrap();
    project["folders"] = json!([{"id":"primary","path":scope.root},{"id":"extra","path":extra}]);
    app.store.put("project", "default", project.clone())?;
    let path = "@root/extra/retained.html";
    let saved = request(
        &app,
        &scope,
        "PUT",
        json!({"root":scope.root,"path":path,"revision":null,"data":data(&version,"Unsaved private buffer")}),
    )?;
    project["folders"] = json!([{"id":"primary","path":scope.root}]);
    app.store.put("project", "default", project)?;
    let recovered = request(&app, &scope, "GET", json!({"path":path}))?;
    assert_eq!(recovered["data"], saved["data"]);
    assert_eq!(recovered["source_unavailable"], true);
    assert!(
        recovered["current_source_version"].is_null(),
        "do not read the revoked live source"
    );
    assert!(request(&app,&scope,"PUT",json!({"root":scope.root,"path":path,"revision":saved["revision"],"data":data(&version,"New edit after revoke")})).is_err());
    request(
        &app,
        &scope,
        "DELETE",
        json!({"root":scope.root,"path":path,"revision":saved["revision"],"reviewed":true}),
    )?;
    drafts::ensure_clean(&app, &scope)?;
    assert_eq!(
        std::fs::read_to_string(extra.join("retained.html"))?,
        "<h1>Private before revoke</h1>"
    );
    Ok(())
}

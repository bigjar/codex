//! Official package/configuration lifecycle behind unchanged product identities.
use super::sessions::Connection;
use crate::Workbench;
use anyhow::{Result, ensure};
use codex_app_server_protocol::*;
use serde_json::{Value, json};
use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

pub(super) fn private_home(app: &Workbench, namespace: &str) -> Result<PathBuf> {
    ensure!(crate::types::valid_id(namespace), "集成命名空间无效");
    let data = app.data.canonicalize()?;
    let base = data.join("native-integrations");
    for directory in [&base, &base.join(namespace)] {
        if directory.exists() {
            ensure!(
                directory.is_dir()
                    && !std::fs::symlink_metadata(directory)?
                        .file_type()
                        .is_symlink()
                    && directory.canonicalize()? == *directory,
                "集成目录发生重定向"
            );
        } else {
            std::fs::create_dir(directory)?;
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(directory, std::fs::Permissions::from_mode(0o700))?;
        }
    }
    Ok(base.join(namespace))
}
fn write_new(root: &Path, path: &Path, text: &str) -> Result<()> {
    use std::io::Write;
    let relative = path.strip_prefix(root)?;
    let mut directory = root.to_path_buf();
    for part in relative
        .parent()
        .ok_or_else(|| anyhow::anyhow!("插件路径缺少父目录"))?
        .components()
    {
        ensure!(
            matches!(part, std::path::Component::Normal(_)),
            "插件路径越界"
        );
        directory.push(part);
        if directory.exists() {
            ensure!(
                directory.is_dir()
                    && !std::fs::symlink_metadata(&directory)?
                        .file_type()
                        .is_symlink()
                    && directory.canonicalize()? == directory,
                "插件目录发生重定向"
            );
        } else {
            std::fs::create_dir(&directory)?;
        }
    }
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)?;
    file.write_all(text.as_bytes())?;
    Ok(())
}
pub(crate) async fn transition(app: &Workbench, action: &str, item: Value) -> Result<Value> {
    transition_with_expected(app, action, item, None).await
}
pub(crate) async fn transition_owned(
    app: Arc<Workbench>,
    action: String,
    item: Value,
    expected: Option<Value>,
) -> Result<Value> {
    tokio::spawn(
        async move { transition_with_expected(&app, &action, item, expected.as_ref()).await },
    )
    .await?
}
struct TransitionReceiptGuard {
    store: crate::store::Store,
    operation: String,
    key: String,
}
impl Drop for TransitionReceiptGuard {
    fn drop(&mut self) {
        let _ = (|| -> Result<()> {
            let Some(mut record) = self
                .store
                .entity("integration_operation", &self.operation)?
            else {
                return Ok(());
            };
            if record["status"] != "executing" {
                return Ok(());
            }
            let Some(lock) = self.store.entity("integration_lock", &self.key)? else {
                return Ok(());
            };
            if lock["operation_id"] != self.operation || lock["status"] != "executing" {
                return Ok(());
            }
            record["status"] = json!("unknown");
            record["error"] = json!("插件操作任务中断，实际结果需核对；禁止自动重放");
            self.store.compare_and_put_entities(
                "integration_lock",
                &self.key,
                &lock,
                &[
                    (
                        "integration_operation".into(),
                        self.operation.clone(),
                        record,
                    ),
                    (
                        "integration_lock".into(),
                        self.key.clone(),
                        json!({"operation_id":self.operation,"status":"unknown"}),
                    ),
                ],
            )?;
            Ok(())
        })();
    }
}
async fn transition_with_expected(
    app: &Workbench,
    action: &str,
    mut item: Value,
    expected: Option<&Value>,
) -> Result<Value> {
    let _gate = app.configuration_gate.acquire().await?;
    let id = item["id"]
        .as_str()
        .ok_or_else(|| anyhow::anyhow!("插件身份缺失"))?
        .to_owned();
    for claim in app
        .store
        .entities("package_source_operation")?
        .into_iter()
        .filter(|claim| {
            claim["plugin_id"] == id
                && matches!(claim["status"].as_str(), Some("executing" | "unknown"))
        })
    {
        ensure!(
            action == "install"
                && claim["status"] == "executing"
                && item["source_operation_id"] == claim["id"]
                && item["package"]["digest"] == claim["desired_digest"],
            "插件来源操作未确认，仅允许已认领的同摘要来源安装；请先核对回执"
        );
    }
    let key = format!("plugin:{id}");
    if let Some(expected) = expected {
        if action == "install" && !expected.is_null() {
            ensure!(!app.store.busy()?, "请等待运行结束后更新插件");
        }
        ensure!(
            app.store.entity("plugin", &id)?.unwrap_or(Value::Null) == *expected,
            "插件状态已变化，请重新核对"
        );
    }
    if let Some(lock) = app.store.entity("integration_lock", &key)? {
        ensure!(
            lock["status"] == "completed",
            "插件操作结果未确认，禁止重放，请核对 {}",
            lock["operation_id"]
        );
    }
    if action != "install" && item["native"].is_null() {
        return Ok(item);
    }
    let operation = crate::types::id("plugin-op");
    let previous = app.store.entity("plugin", &id)?.unwrap_or(Value::Null);
    let mut record = json!({"id":operation,"plugin_id":id,"action":action,"status":"executing","phase":"prepared","created_at":crate::types::now(),"previous_snapshot":previous,"desired_snapshot":item,"previous_fingerprint":fingerprint(&previous),"desired_digest":snapshot_digest(&item)});
    if !previous.is_null() {
        if let Ok(files) = expected_inventory(&previous) {
            record["previous_inventory"] = files;
        }
        if action != "install" {
            record["desired_inventory"] = record["previous_inventory"].clone();
        }
    }
    app.store.put_entities(&[
        (
            "integration_operation".into(),
            operation.clone(),
            record.clone(),
        ),
        (
            "integration_lock".into(),
            key.clone(),
            json!({"operation_id":operation,"status":"executing"}),
        ),
    ])?;
    // Normal errors already persist unknown and success persists completed. Only a cancelled
    // internal reconcile/panic that bypasses those branches needs this conservative fallback.
    let _receipt_guard = TransitionReceiptGuard {
        store: app.store.clone(),
        operation: operation.clone(),
        key: key.clone(),
    };
    let result=async {
        let home=private_home(app,"plugins")?;
        let marketplace_name=format!("workbench-{id}");
        let native_id=format!("{id}@{marketplace_name}");
        let market=if action=="install" {
            let source=home.join("sources").join(&operation);
            let package=source.join("package");
            let mut paths=Vec::new();
            if item["package"].is_object(){crate::plugins::materialize_package(&app.data,&item,&package)?;}
            for (index,skill) in item["skills"].as_array().into_iter().flatten().enumerate() {
                if item["package"].is_object(){let path=skill["package_path"].as_str().ok_or_else(||anyhow::anyhow!("包内技能来源缺失"))?;let directory=Path::new(path).parent().ok_or_else(||anyhow::anyhow!("包内技能路径无效"))?;paths.push(format!("./{}",directory.to_string_lossy()));continue;}
                let relative=format!("skills/skill-{index}");
                let content=skill["content"].as_str().unwrap_or("");
                let projected=format!("---\nname: skill-{index}\ndescription: {}\n---\n{content}",serde_json::to_string(skill["name"].as_str().unwrap_or("skill"))?);
                write_new(&home,&package.join(&relative).join("SKILL.md"),&projected)?;
                paths.push(format!("./{relative}"));
            }
            write_new(&home,&package.join(".codex-plugin/plugin.json"),&projected_manifest(&item,paths).to_string())?;
            let manifest=source.join(".agents/plugins/marketplace.json");
            let mut entry=json!({"name":id,"source":{"source":"local","path":"./package"}});
            if item["source_policy"].is_object(){entry["policy"]=item["source_policy"].clone();}
            write_new(&home,&manifest,&json!({"name":marketplace_name,"plugins":[entry]}).to_string())?;
            record["desired_inventory"]=inventory(&package)?;
            record["materialized_manifest"]=json!(manifest);
            save_phase(app,&mut record,"materialized")?;
            manifest
        } else {PathBuf::from(item["native"]["marketplace_path"].as_str().ok_or_else(||anyhow::anyhow!("插件目录回执缺失"))?)};
        ensure!(market.canonicalize()?.starts_with(&home),"插件目录回执越界");
        let mut connection=Connection::open(app,&home,None).await?;
        let result=async {
            if action=="install" {
                let source_root=market.parent().and_then(Path::parent).and_then(Path::parent).ok_or_else(||anyhow::anyhow!("插件目录路径无效"))?;
                save_phase(app,&mut record,"marketplace_write_sent")?;
                let _:ConfigWriteResponse=connection.rpc.call(ClientRequest::ConfigValueWrite{request_id:RequestId::Integer(0),params:ConfigValueWriteParams{key_path:format!("marketplaces.{}",serde_json::to_string(&marketplace_name)?),value:json!({"source_type":"local","source":source_root}),merge_strategy:MergeStrategy::Replace,file_path:Some(home.join("config.toml").to_string_lossy().into()),expected_version:None}}).await?;
                let _:PluginReadResponse=connection.rpc.call(ClientRequest::PluginRead{request_id:RequestId::Integer(0),params:PluginReadParams{marketplace_path:Some(codex_utils_absolute_path::AbsolutePathBuf::from_absolute_path(&market)?),remote_marketplace_name:None,plugin_name:id.clone()}}).await?;
                save_phase(app,&mut record,"install_sent")?;
                let installed:PluginInstallResponse=connection.rpc.call(ClientRequest::PluginInstall{request_id:RequestId::Integer(0),params:PluginInstallParams{marketplace_path:Some(codex_utils_absolute_path::AbsolutePathBuf::from_absolute_path(&market)?),remote_marketplace_name:None,install_attempt_id:Some(operation.clone()),plugin_name:id.clone()}}).await?;
                let listed:PluginInstalledResponse=connection.rpc.call(ClientRequest::PluginInstalled{request_id:RequestId::Integer(0),params:PluginInstalledParams{cwds:None,install_suggestion_plugin_names:None}}).await?;
                let observed=listed.marketplaces.iter().flat_map(|market|&market.plugins).find(|plugin|plugin.id==native_id&&plugin.installed).ok_or_else(||anyhow::anyhow!("官方安装目录未确认该插件"))?;
                item["native"]=json!({"plugin_id":native_id,"marketplace_path":market,"operation_id":operation,"summary":observed,"auth_policy":installed.auth_policy});
                record["desired_snapshot"]=item.clone();
                save_phase(app,&mut record,"install_acknowledged")?;
                if item["global_enabled"] == false {
                    save_phase(app,&mut record,"disable_sent")?;
                    let _:ConfigWriteResponse=connection.rpc.call(ClientRequest::ConfigValueWrite{request_id:RequestId::Integer(0),params:ConfigValueWriteParams{key_path:format!("plugins.{}.enabled",serde_json::to_string(&native_id)?),value:json!(false),merge_strategy:MergeStrategy::Replace,file_path:Some(home.join("config.toml").to_string_lossy().into()),expected_version:None}}).await?;
                }
            } else if action=="uninstall" {
                save_phase(app,&mut record,"uninstall_sent")?;
                let _:PluginUninstallResponse=connection.rpc.call(ClientRequest::PluginUninstall{request_id:RequestId::Integer(0),params:PluginUninstallParams{plugin_id:native_id.clone()}}).await?;
            } else {
                save_phase(app,&mut record,"configure_sent")?;
                let _:ConfigWriteResponse=connection.rpc.call(ClientRequest::ConfigValueWrite{request_id:RequestId::Integer(0),params:ConfigValueWriteParams{key_path:format!("plugins.{}.enabled",serde_json::to_string(&native_id)?),value:json!(item["global_enabled"].as_bool().unwrap_or(true)),merge_strategy:MergeStrategy::Replace,file_path:Some(home.join("config.toml").to_string_lossy().into()),expected_version:None}}).await?;
            }
            Ok::<_,anyhow::Error>(())
        }.await;
        let closed=connection.close().await;
        result?;closed?;
        Ok::<_,anyhow::Error>(())
    }.await;
    match result {
        Ok(()) => {
            record["status"] = json!("completed");
            record["phase"] = json!("completed");
            record["desired_snapshot"] = item.clone();
            record["native"] = item["native"].clone();
            let mut changes = vec![
                ("integration_operation".into(), operation.clone(), record),
                (
                    "integration_lock".into(),
                    key,
                    json!({"operation_id":operation,"status":"completed"}),
                ),
            ];
            if action != "uninstall" {
                changes.push(("plugin".into(), id.clone(), item.clone()));
            }
            let deletes = if action == "uninstall" {
                vec![("plugin".into(), id.clone())]
            } else {
                vec![]
            };
            app.store.put_and_delete_entities(&changes, &deletes)?;
            Ok(item)
        }
        Err(error) => {
            record["status"] = json!("unknown");
            record["error"] = json!(error.to_string());
            app.store.put_entities(&[
                ("integration_operation".into(), operation.clone(), record),
                (
                    "integration_lock".into(),
                    key,
                    json!({"operation_id":operation,"status":"unknown"}),
                ),
            ])?;
            Err(error)
        }
    }
}

pub(crate) async fn reconcile(app: &Workbench) -> Result<Value> {
    ensure!(
        app.runtime.active.lock().await.is_empty(),
        "请等待运行结束再同步插件生命周期"
    );
    let mut migrated = Vec::new();
    for plugin in app.store.entities("plugin")? {
        if plugin["native"].is_null() {
            let item = transition(app, "install", plugin).await?;
            if item["global_enabled"] == false {
                transition(app, "configure", item.clone()).await?;
            }
            migrated.push(item["id"].clone());
        }
    }
    Ok(json!({"migrated":migrated,"source":"official-app-server"}))
}

fn fingerprint(item: &Value) -> String {
    if item.is_null() {
        "absent".into()
    } else {
        crate::types::sha(serde_json::to_vec(item).unwrap_or_default().as_slice())
    }
}
fn snapshot_digest(item: &Value) -> Value {
    item["package"]["digest"]
        .as_str()
        .map(|s| json!(s))
        .unwrap_or_else(|| json!(fingerprint(item)))
}
fn save_phase(app: &Workbench, record: &mut Value, phase: &str) -> Result<()> {
    record["phase"] = json!(phase);
    app.store.put(
        "integration_operation",
        record["id"].as_str().unwrap_or(""),
        record.clone(),
    )
}
/// Operation contents are private recovery evidence, not an API payload.
pub(crate) fn public_operation(record: &Value) -> Value {
    let mut value = record.clone();
    if let Some(object) = value.as_object_mut() {
        for key in [
            "desired_snapshot",
            "previous_snapshot",
            "desired_inventory",
            "previous_inventory",
        ] {
            object.remove(key);
        }
    }
    value
}
fn inventory(root: &Path) -> Result<Value> {
    use std::{collections::BTreeMap, io::Read};
    ensure!(
        root.is_dir()
            && root.canonicalize()? == root
            && !std::fs::symlink_metadata(root)?.is_symlink(),
        "插件缓存根目录重定向"
    );
    let mut pending = vec![root.to_path_buf()];
    let mut files = BTreeMap::new();
    let mut total = 0;
    let mut directories = 0;
    while let Some(directory) = pending.pop() {
        directories += 1;
        ensure!(directories <= 1000, "插件缓存目录过多");
        for entry in std::fs::read_dir(directory)? {
            let entry = entry?;
            let path = entry.path();
            let metadata = std::fs::symlink_metadata(&path)?;
            ensure!(!metadata.is_symlink(), "插件缓存包含链接");
            if metadata.is_dir() {
                ensure!(path.canonicalize()? == path, "插件缓存目录重定向");
                pending.push(path);
                continue;
            }
            ensure!(
                metadata.is_file() && metadata.len() <= 2_000_000,
                "插件缓存包含特殊或过大成员"
            );
            let mut bytes = Vec::new();
            std::fs::File::open(&path)?
                .take(2_000_001)
                .read_to_end(&mut bytes)?;
            total += bytes.len();
            ensure!(
                bytes.len() <= 2_000_000 && total <= 6_000_000 && files.len() < 600,
                "插件缓存超过核对上限"
            );
            let relative = path
                .strip_prefix(root)?
                .to_str()
                .ok_or_else(|| anyhow::anyhow!("缓存路径不是UTF8"))?
                .replace('\\', "/");
            files.insert(
                relative,
                json!({"sha256":crate::types::sha(&bytes),"size":bytes.len()}),
            );
        }
    }
    Ok(serde_json::to_value(files)?)
}
fn projected_manifest(item: &Value, paths: Vec<String>) -> Value {
    json!({"name":item["id"],"version":item["version"].as_str().unwrap_or("1.0.0"),"description":item["description"].as_str().unwrap_or(""),"interface":{"displayName":item["name"]},"skills":paths})
}
fn expected_inventory(item: &Value) -> Result<Value> {
    let mut files = serde_json::Map::new();
    let mut paths = Vec::new();
    if item["package"].is_object() {
        for file in item["package"]["files"]
            .as_array()
            .ok_or_else(|| anyhow::anyhow!("旧快照没有文件摘要"))?
        {
            let path = file["path"]
                .as_str()
                .ok_or_else(|| anyhow::anyhow!("旧快照路径无效"))?;
            if path != ".codex-plugin/plugin.json" {
                files.insert(
                    path.to_string(),
                    json!({"sha256":file["sha256"],"size":file["size"]}),
                );
            }
        }
    }
    for (index, skill) in item["skills"].as_array().into_iter().flatten().enumerate() {
        if item["package"].is_object() {
            let path = Path::new(
                skill["package_path"]
                    .as_str()
                    .ok_or_else(|| anyhow::anyhow!("旧技能路径缺失"))?,
            );
            paths.push(format!(
                "./{}",
                path.parent()
                    .ok_or_else(|| anyhow::anyhow!("旧技能路径无效"))?
                    .to_string_lossy()
            ));
        } else {
            let path = format!("skills/skill-{index}");
            let content = format!(
                "---\nname: skill-{index}\ndescription: {}\n---\n{}",
                serde_json::to_string(skill["name"].as_str().unwrap_or("skill"))?,
                skill["content"].as_str().unwrap_or("")
            );
            files.insert(
                format!("{path}/SKILL.md"),
                json!({"sha256":crate::types::sha(content.as_bytes()),"size":content.len()}),
            );
            paths.push(format!("./{path}"));
        }
    }
    let manifest = projected_manifest(item, paths).to_string();
    files.insert(
        ".codex-plugin/plugin.json".into(),
        json!({"sha256":crate::types::sha(manifest.as_bytes()),"size":manifest.len()}),
    );
    Ok(Value::Object(files))
}
async fn observe(app: &Workbench, record: &Value) -> Result<Value> {
    let home = private_home(app, "plugins")?;
    let id = record["plugin_id"]
        .as_str()
        .ok_or_else(|| anyhow::anyhow!("插件身份缺失"))?;
    let native_id = format!("{id}@workbench-{id}");
    // Inspect bootstrap disables remote plugins, hooks, tools, and inference. This RPC only lists
    // the private local catalog; no install/configure/uninstall request is sent.
    let mut connection = Connection::open(app, &home, None).await?;
    let listed: Result<PluginInstalledResponse> = connection
        .rpc
        .call(ClientRequest::PluginInstalled {
            request_id: RequestId::Integer(0),
            params: PluginInstalledParams {
                cwds: None,
                install_suggestion_plugin_names: None,
            },
        })
        .await;
    let closed = connection.close().await;
    let listed = listed?;
    closed?;
    ensure!(
        listed.marketplace_load_errors.is_empty(),
        "官方插件目录存在读取错误，无法证明安装结果"
    );
    let found = listed
        .marketplaces
        .iter()
        .flat_map(|market| &market.plugins)
        .find(|plugin| plugin.id == native_id && plugin.installed);
    let store = codex_core_plugins::store::PluginStore::try_new(home.clone())?;
    let plugin = codex_plugin::PluginId::parse(&native_id)?;
    let cache = store.active_plugin_root(&plugin);
    let cache_result = cache
        .as_ref()
        .map(|path| inventory(path.as_path()))
        .transpose();
    let cache_error = cache_result.as_ref().err().map(ToString::to_string);
    let cache_inventory = cache_result.unwrap_or(None);
    let cache_version = store.active_plugin_version(&plugin);
    let cache_match = |field: &str| {
        cache_inventory
            .as_ref()
            .is_some_and(|files| record[field].is_object() && *files == record[field])
    };
    let previous = &record["previous_snapshot"];
    let desired = &record["desired_snapshot"];
    let previous_enabled = previous["global_enabled"].as_bool().unwrap_or(true);
    let desired_enabled = desired["global_enabled"].as_bool().unwrap_or(true);
    let previous_version = previous["version"].as_str().unwrap_or("1.0.0");
    let desired_version = desired["version"].as_str().unwrap_or("1.0.0");
    let absent = found.is_none() && cache.is_none();
    let previous_matches = if previous.is_null() {
        absent
    } else {
        found.is_some_and(|plugin| plugin.enabled == previous_enabled)
            && cache_version.as_deref() == Some(previous_version)
            && cache_match("previous_inventory")
    };
    let desired_matches = match record["action"].as_str() {
        Some("uninstall") => absent,
        Some("install") => {
            found.is_some_and(|plugin| plugin.enabled == desired_enabled)
                && cache_version.as_deref() == Some(desired_version)
                && cache_match("desired_inventory")
        }
        Some("configure") => {
            found.is_some_and(|plugin| plugin.enabled == desired_enabled)
                && cache_version.as_deref() == Some(desired_version)
                && cache_match("previous_inventory")
        }
        _ => false,
    };
    let classification = if record["legacy_missing_evidence"] == true {
        "unknown"
    } else if desired_matches {
        "completed"
    } else if previous_matches {
        "no_effect"
    } else {
        "unknown"
    };
    let mut observation = json!({"classification":classification,"installed":found.is_some(),"enabled":found.map(|p|p.enabled),"version":cache_version,"cache_present":cache.is_some(),"cache_error":cache_error,"desired_cache_match":cache_match("desired_inventory"),"previous_cache_match":cache_match("previous_inventory"),"cache_fingerprint":cache_inventory.map(|files|fingerprint(&files)),"summary":found,"host_fingerprint":fingerprint(&app.store.entity("plugin",id)?.unwrap_or(Value::Null)),"desired_digest":record["desired_digest"],"operation_id":record["id"],"phase":record["phase"],"notice":"仅核对私有官方目录、实际缓存逐文件摘要和停用状态；不会重发原安装。无法核对时保留未知与暂停，可显式停用不明缓存。"});
    observation["evidence_fingerprint"] = json!(fingerprint(&observation));
    Ok(observation)
}
fn require_unknown(app: &Workbench, operation: &str) -> Result<Value> {
    let mut record = app
        .store
        .entity("integration_operation", operation)?
        .ok_or_else(|| anyhow::anyhow!("插件操作不存在"))?;
    ensure!(record["status"] == "unknown", "插件操作不需要恢复");
    let id = record["plugin_id"].as_str().unwrap_or("").to_owned();
    ensure!(crate::types::valid_id(&id), "插件身份无效");
    if !record["desired_snapshot"].is_object() {
        // Older receipts cannot establish completion or no effect. Still permit a verified
        // read of the actual private installation and an explicit disable-only quarantine.
        record["legacy_missing_evidence"] = json!(true);
        if record["previous_fingerprint"].is_null() {
            record["previous_fingerprint"] = json!(fingerprint(
                &app.store.entity("plugin", &id)?.unwrap_or(Value::Null)
            ));
        }
    }
    let lock = app
        .store
        .entity("integration_lock", &format!("plugin:{id}"))?
        .ok_or_else(|| anyhow::anyhow!("插件暂停身份已变化"))?;
    ensure!(
        lock["operation_id"] == operation && lock["status"] == "unknown",
        "插件暂停记录已变化"
    );
    ensure!(
        fingerprint(&app.store.entity("plugin", &id)?.unwrap_or(Value::Null))
            == record["previous_fingerprint"],
        "插件宿主状态已变化，不能套用旧操作"
    );
    Ok(record)
}
/// Detached owned recovery survives client disconnect and always closes its private process.
pub(crate) async fn recover_operation(
    app: Arc<Workbench>,
    operation: &str,
    action: &str,
    body: Value,
) -> Result<Value> {
    let operation = operation.to_string();
    let action = action.to_string();
    tokio::spawn(async move {
        let _gate=app.configuration_gate.acquire().await?;
        ensure!(!app.store.busy()?,"请等待模型运行结束再核对插件");
        if action=="resolve" && let Some(saved)=app.store.entity("integration_operation",&operation)? && saved["status"]=="resolved" {
            ensure!(body["reviewed"]==true && saved["resolution_observation_id"]==body["observation_id"] && saved["resolution"]==body["resolution"],"恢复回执已用于另一核对请求");
            return Ok(public_operation(&saved));
        }
        let mut record=require_unknown(&app,&operation)?;
        let observation=match observe(&app,&record).await {
            Ok(value)=>value,
            Err(error)=>{
                record["recovery_error"]=json!(error.to_string());record["observation"]=Value::Null;
                app.store.put("integration_operation",&operation,record)?;
                return Err(error);
            }
        };
        if action=="inspect" {
            let mut observation=observation;observation["observation_id"]=json!(crate::types::id("plugin-observation"));
            record["recovery_error"]=Value::Null;record["observation"]=observation.clone();app.store.put("integration_operation",&operation,record)?;return Ok(observation)
        }
        ensure!(body["reviewed"]==true,"请核对插件操作、缓存和原停用状态");
        let saved=&record["observation"];
        ensure!(saved["observation_id"].is_string()&&saved["observation_id"]==body["observation_id"]&&saved["evidence_fingerprint"]==observation["evidence_fingerprint"],"插件核对证据已变化，请重新读取并审核");
        let id=record["plugin_id"].as_str().unwrap_or("").to_owned();let home=private_home(&app,"plugins")?;
        let native_id=format!("{id}@workbench-{id}");
        if action=="repair" {
            let target=body["target"].as_str().unwrap_or("");
            let enabled=match target {
                "disabled"=>false,
                "desired"=>{ensure!(observation["desired_cache_match"]==true,"实际缓存并非目标快照，不能启用");record["desired_snapshot"]["global_enabled"].as_bool().unwrap_or(true)},
                "previous"=>{ensure!(observation["previous_cache_match"]==true,"实际缓存并非原快照，不能启用");record["previous_snapshot"]["global_enabled"].as_bool().unwrap_or(true)},
                _=>anyhow::bail!("修复目标无效"),
            };
            ensure!(observation["installed"]==true,"官方目录没有确认安装，不能修复停用状态");
            record["observation"]=Value::Null;save_phase(&app,&mut record,"recovery_enablement_sent")?;
            let mut connection=Connection::open(&app,&home,None).await?;
            let written:Result<ConfigWriteResponse>=connection.rpc.call(ClientRequest::ConfigValueWrite{request_id:RequestId::Integer(0),params:ConfigValueWriteParams{key_path:format!("plugins.{}.enabled",serde_json::to_string(&native_id)?),value:json!(enabled),merge_strategy:MergeStrategy::Replace,file_path:Some(home.join("config.toml").to_string_lossy().into()),expected_version:None}}).await;
            let closed=connection.close().await;written?;closed?;
            record["recovery_enablement"]=json!({"target":target,"enabled":enabled});
            app.store.put("integration_operation",&operation,record)?;
            return Ok(json!({"status":"unknown","notice":"已显式修复停用状态；原安装仍未自动重放或解锁，请重新读取证据并核对。"}))
        }
        ensure!(action=="resolve","恢复动作无效");
        let resolution=body["resolution"].as_str().unwrap_or("");
        ensure!(matches!(resolution,"completed"|"no_effect")&&observation["classification"]==resolution,"当前官方缓存及停用状态不支持所选核对结论");
        let mut desired=record["desired_snapshot"].clone();
        let mut changes=Vec::new();let mut deletes=Vec::new();
        if resolution=="completed" {
            if record["action"]=="uninstall" {deletes.push(("plugin".to_string(),id.clone()));}
            else {
                let market=record["materialized_manifest"].as_str().or_else(||desired["native"]["marketplace_path"].as_str()).ok_or_else(||anyhow::anyhow!("目标快照缺少原生来源回执"))?.to_owned();
                desired["native"]=json!({"plugin_id":native_id,"marketplace_path":market,"operation_id":operation,"summary":observation["summary"],"auth_policy":observation["summary"]["authPolicy"],"recovered":true});
                changes.push(("plugin".to_string(),id.clone(),desired));
            }
        }
        record["status"]=json!("resolved");record["resolution"]=json!(resolution);record["resolved_at"]=json!(crate::types::now());record["resolution_observation_id"]=body["observation_id"].clone();record["observation"]=observation;
        changes.push(("integration_operation".to_string(),operation.clone(),record.clone()));
        changes.push(("integration_lock".to_string(),format!("plugin:{id}"),json!({"operation_id":operation,"status":"completed","resolution":resolution})));
        app.store.put_and_delete_entities(&changes,&deletes)?;
        Ok(public_operation(&record))
    }).await?
}

#[cfg(all(test, unix))]
mod recovery_tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;
    struct Fixture {
        _temp: tempfile::TempDir,
        app: Arc<Workbench>,
        home: PathBuf,
        item: Value,
        record: Value,
    }
    fn fixture() -> Result<Fixture> {
        let temp = tempfile::tempdir()?;
        let workspace = temp.path().join("workspace");
        std::fs::create_dir(&workspace)?;
        let mut app = Workbench::open(temp.path().join("data"), workspace)?;
        let script = temp.path().join("official-fixture.cjs");
        std::fs::write(
            &script,
            r##"#!/usr/bin/env node
const fs=require('node:fs'),readline=require('node:readline'),path=require('node:path'),home=process.env.CODEX_HOME;
fs.appendFileSync(path.join(home,'fixture-pids.log'),process.pid+'\n');
const send=value=>process.stdout.write(JSON.stringify(value)+'\n');
readline.createInterface({input:process.stdin}).on('line',line=>{
 const message=JSON.parse(line);if(!message.method){send({method:'workbench/ready'});return}
 if(!message.id)return;
 fs.appendFileSync(path.join(home,'fixture-rpc.log'),message.method+'\n');
 if(message.method==='initialize'){send({id:message.id,result:{userAgent:'recovery-fixture',codexHome:home,platformFamily:'unix',platformOs:'macos'}});return}
 let state=JSON.parse(fs.readFileSync(path.join(home,'fixture-state.json'),'utf8'));
 if(state.error){send({id:message.id,error:{code:-32000,message:'fixture catalog failed'}});return}
 if(message.method==='plugin/installed'){setTimeout(()=>send({id:message.id,result:state}),state.delay_ms||0);return}
 if(message.method==='plugin/read'&&state.delay_read_ms){setTimeout(()=>send({id:message.id,error:{code:-32000,message:'fixture reviewed read rejected'}}),state.delay_read_ms);return}
 if(message.method==='config/value/write'){
  for(const market of state.marketplaces)for(const plugin of market.plugins)plugin.enabled=message.params.value;
  fs.writeFileSync(path.join(home,'fixture-state.json'),JSON.stringify(state));
  send({id:message.id,result:{status:'ok',version:'fixture',filePath:path.join(home,'config.toml'),overriddenMetadata:null}});return
 }
 send({id:message.id,error:{code:-32601,message:'unexpected mutation '+message.method}})
});
"##,
        )?;
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o700))?;
        Arc::get_mut(&mut app)
            .ok_or_else(|| anyhow::anyhow!("fixture app already shared"))?
            .app_server_executable = script;
        let home = private_home(&app, "plugins")?;
        std::fs::write(
            home.join("fixture-state.json"),
            r#"{"marketplaces":[],"marketplaceLoadErrors":[]}"#,
        )?;
        let market = home.join("sources/fixture/.agents/plugins/marketplace.json");
        std::fs::create_dir_all(
            market
                .parent()
                .ok_or_else(|| anyhow::anyhow!("fixture market parent missing"))?,
        )?;
        std::fs::write(&market, "{}")?;
        let item = json!({"id":"fixture","name":"Fixture","version":"1.0.0","description":"Recovery","skills":[],"global_enabled":false,"overrides":{},"native":{"marketplace_path":market}});
        let record = json!({"id":"fixture-op","plugin_id":"fixture","action":"install","status":"unknown","phase":"install_sent","previous_snapshot":null,"previous_fingerprint":"absent","desired_snapshot":item,"desired_inventory":expected_inventory(&item)?,"desired_digest":snapshot_digest(&item),"materialized_manifest":market});
        app.store
            .put("integration_operation", "fixture-op", record.clone())?;
        app.store.put(
            "integration_lock",
            "plugin:fixture",
            json!({"operation_id":"fixture-op","status":"unknown"}),
        )?;
        Ok(Fixture {
            _temp: temp,
            app,
            home,
            item,
            record,
        })
    }
    fn installed(f: &Fixture, enabled: bool) -> Result<()> {
        let summary = json!({"id":"fixture@workbench-fixture","remotePluginId":null,"version":null,"localVersion":"1.0.0","name":"fixture","shareContext":null,"source":{"type":"local","path":f.home.join("sources/fixture/package")},"installed":true,"enabled":enabled,"installPolicy":"AVAILABLE","installPolicySource":null,"authPolicy":"ON_INSTALL","interface":null});
        std::fs::write(f.home.join("fixture-state.json"),json!({"marketplaces":[{"name":"workbench-fixture","path":f.item["native"]["marketplace_path"],"interface":null,"plugins":[summary]}],"marketplaceLoadErrors":[]}).to_string())?;
        let cache = f
            .home
            .join("plugins/cache/workbench-fixture/fixture/1.0.0/.codex-plugin");
        std::fs::create_dir_all(&cache)?;
        std::fs::write(
            cache.join("plugin.json"),
            projected_manifest(&f.item, Vec::new()).to_string(),
        )?;
        Ok(())
    }
    async fn inspect(f: &Fixture) -> Result<Value> {
        recover_operation(f.app.clone(), "fixture-op", "inspect", json!({})).await
    }
    fn resolution(observation: &Value, value: &str) -> Value {
        json!({"reviewed":true,"observation_id":observation["observation_id"],"resolution":value})
    }
    #[tokio::test]
    async fn native_recovery_no_effect_requires_actual_absence_and_current_review() -> Result<()> {
        let f = fixture()?;
        let observation = inspect(&f).await?;
        assert_eq!(observation["classification"], "no_effect");
        assert!(recover_operation(f.app.clone(),"fixture-op","resolve",json!({"reviewed":false,"observation_id":observation["observation_id"],"resolution":"no_effect"})).await.is_err());
        assert!(
            recover_operation(
                f.app.clone(),
                "fixture-op",
                "resolve",
                json!({"reviewed":true,"observation_id":"stale","resolution":"no_effect"})
            )
            .await
            .is_err()
        );
        recover_operation(
            f.app.clone(),
            "fixture-op",
            "resolve",
            resolution(&observation, "no_effect"),
        )
        .await?;
        let before_repeat = std::fs::read_to_string(f.home.join("fixture-rpc.log"))?;
        recover_operation(
            f.app.clone(),
            "fixture-op",
            "resolve",
            resolution(&observation, "no_effect"),
        )
        .await?;
        assert_eq!(
            std::fs::read_to_string(f.home.join("fixture-rpc.log"))?,
            before_repeat,
            "resolved request returns its durable receipt without another process or RPC"
        );
        assert_eq!(
            f.app
                .store
                .entity("integration_lock", "plugin:fixture")?
                .unwrap()["status"],
            "completed"
        );
        assert!(f.app.store.entity("plugin", "fixture")?.is_none());
        let calls = std::fs::read_to_string(f.home.join("fixture-rpc.log"))?;
        assert!(
            calls
                .lines()
                .all(|method| matches!(method, "initialize" | "plugin/installed"))
        );
        Ok(())
    }
    #[tokio::test]
    async fn native_recovery_adopts_only_verified_cache_version_content_and_disabled_state()
    -> Result<()> {
        let f = fixture()?;
        installed(&f, false)?;
        let first = inspect(&f).await?;
        assert_eq!(first["classification"], "completed");
        let base = f.home.join("plugins/cache/workbench-fixture/fixture");
        std::fs::rename(base.join("1.0.0"), base.join("9.0.0"))?;
        assert_eq!(
            inspect(&f).await?["classification"],
            "unknown",
            "directory version must agree with the reviewed snapshot"
        );
        std::fs::rename(base.join("9.0.0"), base.join("1.0.0"))?;
        let first = inspect(&f).await?;
        let manifest = f
            .home
            .join("plugins/cache/workbench-fixture/fixture/1.0.0/.codex-plugin/plugin.json");
        std::fs::write(&manifest, "tampered")?;
        assert!(
            recover_operation(
                f.app.clone(),
                "fixture-op",
                "resolve",
                resolution(&first, "completed")
            )
            .await
            .is_err()
        );
        assert_eq!(
            f.app
                .store
                .entity("integration_lock", "plugin:fixture")?
                .unwrap()["status"],
            "unknown"
        );
        installed(&f, true)?;
        let wrong = inspect(&f).await?;
        assert_eq!(wrong["classification"], "unknown");
        recover_operation(
            f.app.clone(),
            "fixture-op",
            "repair",
            json!({"reviewed":true,"observation_id":wrong["observation_id"],"target":"desired"}),
        )
        .await?;
        assert_eq!(
            f.app
                .store
                .entity("integration_lock", "plugin:fixture")?
                .unwrap()["status"],
            "unknown"
        );
        let fixed = inspect(&f).await?;
        assert_eq!(fixed["classification"], "completed");
        recover_operation(
            f.app.clone(),
            "fixture-op",
            "resolve",
            resolution(&fixed, "completed"),
        )
        .await?;
        let adopted = f.app.store.entity("plugin", "fixture")?.unwrap();
        assert_eq!(adopted["global_enabled"], false);
        assert_eq!(adopted["native"]["summary"]["enabled"], false);
        assert!(
            public_operation(&f.record)
                .get("desired_snapshot")
                .is_none()
        );
        let calls = std::fs::read_to_string(f.home.join("fixture-rpc.log"))?;
        assert!(!calls.contains("plugin/install\n") && !calls.contains("plugin/uninstall"));
        Ok(())
    }
    #[tokio::test]
    async fn native_recovery_query_failure_and_cache_links_never_unlock_or_replay() -> Result<()> {
        let f = fixture()?;
        std::fs::write(f.home.join("fixture-state.json"), r#"{"error":true}"#)?;
        assert!(inspect(&f).await.is_err());
        assert!(
            f.app
                .store
                .entity("integration_operation", "fixture-op")?
                .unwrap()["observation"]
                .is_null()
        );
        installed(&f, true)?;
        let cache = f.home.join("plugins/cache/workbench-fixture/fixture/1.0.0");
        std::os::unix::fs::symlink(f.home.join("fixture-state.json"), cache.join("link"))?;
        let unsafe_cache = inspect(&f).await?;
        assert_eq!(unsafe_cache["classification"], "unknown");
        assert!(unsafe_cache["cache_error"].is_string());
        assert!(
            recover_operation(
                f.app.clone(),
                "fixture-op",
                "resolve",
                resolution(&unsafe_cache, "no_effect")
            )
            .await
            .is_err()
        );
        recover_operation(f.app.clone(),"fixture-op","repair",json!({"reviewed":true,"observation_id":unsafe_cache["observation_id"],"target":"disabled"})).await?;
        assert_eq!(
            f.app
                .store
                .entity("integration_lock", "plugin:fixture")?
                .unwrap()["status"],
            "unknown"
        );
        let next = inspect(&f).await?;
        assert_eq!(next["enabled"], false);
        assert_eq!(next["classification"], "unknown");
        Ok(())
    }
    #[tokio::test]
    async fn native_recovery_client_disconnect_finishes_owned_probe_and_reaps_process() -> Result<()>
    {
        let f = fixture()?;
        std::fs::write(
            f.home.join("fixture-state.json"),
            r#"{"marketplaces":[],"delay_ms":150}"#,
        )?;
        let app = f.app.clone();
        let caller = tokio::spawn(async move {
            recover_operation(app, "fixture-op", "inspect", json!({})).await
        });
        tokio::time::timeout(std::time::Duration::from_secs(5), async {
            loop {
                if std::fs::read_to_string(f.home.join("fixture-rpc.log"))
                    .unwrap_or_default()
                    .contains("plugin/installed")
                {
                    break;
                }
                tokio::time::sleep(std::time::Duration::from_millis(10)).await
            }
        })
        .await?;
        caller.abort();
        let _ = caller.await;
        tokio::time::timeout(std::time::Duration::from_secs(5), async {
            loop {
                if f.app
                    .store
                    .entity("integration_operation", "fixture-op")
                    .unwrap()
                    .unwrap()["observation"]["observation_id"]
                    .is_string()
                {
                    break;
                }
                tokio::time::sleep(std::time::Duration::from_millis(10)).await
            }
        })
        .await?;
        for pid in std::fs::read_to_string(f.home.join("fixture-pids.log"))?.lines() {
            assert_eq!(
                unsafe { libc::kill(pid.parse::<i32>()?, 0) },
                -1,
                "owned probe must reap before publishing evidence"
            )
        }
        assert_eq!(
            f.app
                .store
                .entity("integration_lock", "plugin:fixture")?
                .unwrap()["status"],
            "unknown"
        );
        Ok(())
    }
    #[tokio::test]
    async fn native_recovery_cold_executing_and_legacy_receipts_stay_unknown() -> Result<()> {
        let f = fixture()?;
        let mut record = f.record.clone();
        record["status"] = json!("executing");
        f.app
            .store
            .put("integration_operation", "fixture-op", record)?;
        f.app.store.put(
            "integration_lock",
            "plugin:fixture",
            json!({"operation_id":"fixture-op","status":"executing"}),
        )?;
        let reopened = Workbench::open(f.app.data.clone(), f.app.default_workspace.clone())?;
        assert_eq!(
            reopened
                .store
                .entity("integration_operation", "fixture-op")?
                .unwrap()["status"],
            "unknown"
        );
        assert_eq!(
            reopened
                .store
                .entity("integration_lock", "plugin:fixture")?
                .unwrap()["status"],
            "unknown"
        );
        f.app.store.put(
            "integration_operation",
            "fixture-op",
            json!({"id":"fixture-op","plugin_id":"fixture","action":"install","status":"unknown"}),
        )?;
        let old = inspect(&f).await?;
        assert_eq!(old["classification"], "unknown");
        assert!(
            recover_operation(
                f.app.clone(),
                "fixture-op",
                "resolve",
                resolution(&old, "no_effect")
            )
            .await
            .is_err()
        );
        Ok(())
    }
    #[tokio::test]
    async fn native_recovery_failed_update_verifies_previous_snapshot_and_rejects_host_drift()
    -> Result<()> {
        let f = fixture()?;
        installed(&f, false)?;
        let mut record = f.record.clone();
        let previous = f.item.clone();
        let mut desired = f.item.clone();
        desired["version"] = json!("2.0.0");
        record["previous_snapshot"] = previous.clone();
        record["previous_inventory"] = expected_inventory(&previous)?;
        record["previous_fingerprint"] = json!(fingerprint(&previous));
        record["desired_snapshot"] = desired.clone();
        record["desired_inventory"] = expected_inventory(&desired)?;
        f.app.store.put("plugin", "fixture", previous.clone())?;
        f.app
            .store
            .put("integration_operation", "fixture-op", record)?;
        let observed = inspect(&f).await?;
        assert_eq!(observed["classification"], "no_effect");
        let mut changed = previous.clone();
        changed["overrides"]["new-project"] = json!(false);
        f.app.store.put("plugin", "fixture", changed)?;
        assert!(
            recover_operation(
                f.app.clone(),
                "fixture-op",
                "resolve",
                resolution(&observed, "no_effect")
            )
            .await
            .is_err()
        );
        f.app.store.put("plugin", "fixture", previous.clone())?;
        recover_operation(
            f.app.clone(),
            "fixture-op",
            "resolve",
            resolution(&observed, "no_effect"),
        )
        .await?;
        assert_eq!(f.app.store.entity("plugin", "fixture")?.unwrap(), previous);
        Ok(())
    }
    #[tokio::test]
    async fn native_recovery_cancelled_internal_task_marks_only_its_executing_receipt_unknown()
    -> Result<()> {
        let f = fixture()?;
        let mut executing = f.record.clone();
        executing["status"] = json!("executing");
        f.app
            .store
            .put("integration_operation", "fixture-op", executing.clone())?;
        f.app.store.put(
            "integration_lock",
            "plugin:fixture",
            json!({"operation_id":"fixture-op","status":"executing"}),
        )?;
        let app = f.app.clone();
        let (ready, started) = tokio::sync::oneshot::channel();
        let task = tokio::spawn(async move {
            let _gate = app.configuration_gate.acquire().await.unwrap();
            let _receipt = TransitionReceiptGuard {
                store: app.store.clone(),
                operation: "fixture-op".into(),
                key: "plugin:fixture".into(),
            };
            ready.send(()).unwrap();
            std::future::pending::<()>().await;
        });
        started.await?;
        task.abort();
        let _ = task.await;
        assert_eq!(
            f.app
                .store
                .entity("integration_operation", "fixture-op")?
                .unwrap()["status"],
            "unknown"
        );
        assert_eq!(
            f.app
                .store
                .entity("integration_lock", "plugin:fixture")?
                .unwrap()["status"],
            "unknown"
        );
        f.app
            .store
            .put("integration_operation", "fixture-op", executing)?;
        f.app.store.put(
            "integration_lock",
            "plugin:fixture",
            json!({"operation_id":"newer-op","status":"executing"}),
        )?;
        drop(TransitionReceiptGuard {
            store: f.app.store.clone(),
            operation: "fixture-op".into(),
            key: "plugin:fixture".into(),
        });
        assert_eq!(
            f.app
                .store
                .entity("integration_operation", "fixture-op")?
                .unwrap()["status"],
            "executing"
        );
        assert_eq!(
            f.app
                .store
                .entity("integration_lock", "plugin:fixture")?
                .unwrap()["operation_id"],
            "newer-op"
        );
        Ok(())
    }
    #[tokio::test]
    async fn native_recovery_owned_transition_survives_disconnected_write_caller() -> Result<()> {
        let f = fixture()?;
        f.app.store.delete("integration_lock", "plugin:fixture")?;
        f.app.store.delete("integration_operation", "fixture-op")?;
        std::fs::write(
            f.home.join("fixture-state.json"),
            r#"{"marketplaces":[],"delay_read_ms":150}"#,
        )?;
        let app = f.app.clone();
        let item = f.item.clone();
        let caller = tokio::spawn(async move {
            transition_owned(app, "install".into(), item, Some(Value::Null)).await
        });
        tokio::time::timeout(std::time::Duration::from_secs(5), async {
            loop {
                if std::fs::read_to_string(f.home.join("fixture-rpc.log"))
                    .unwrap_or_default()
                    .contains("plugin/read")
                {
                    break;
                }
                tokio::time::sleep(std::time::Duration::from_millis(10)).await
            }
        })
        .await?;
        caller.abort();
        let _ = caller.await;
        let record = tokio::time::timeout(std::time::Duration::from_secs(5), async {
            loop {
                if let Some(operation) = f
                    .app
                    .store
                    .entities("integration_operation")
                    .unwrap()
                    .into_iter()
                    .find(|record| record["status"] == "unknown")
                {
                    break operation;
                }
                tokio::time::sleep(std::time::Duration::from_millis(10)).await
            }
        })
        .await?;
        assert!(
            record["error"]
                .as_str()
                .unwrap_or("")
                .contains("fixture reviewed read rejected"),
            "owned transition must finish its RPC/error path instead of cancelling with the caller"
        );
        assert_eq!(record["phase"], "marketplace_write_sent");
        for pid in std::fs::read_to_string(f.home.join("fixture-pids.log"))?.lines() {
            assert_eq!(unsafe { libc::kill(pid.parse::<i32>()?, 0) }, -1)
        }
        Ok(())
    }
    #[tokio::test]
    async fn native_recovery_source_claim_blocks_foreign_writes_inside_native_gate() -> Result<()> {
        let f = fixture()?;
        f.app.store.delete("integration_lock", "plugin:fixture")?;
        let mut claim = json!({"id":"source-claim","plugin_id":"fixture","status":"executing","desired_digest":"desired"});
        f.app
            .store
            .put("package_source_operation", "source-claim", claim.clone())?;
        for action in ["install", "configure", "uninstall"] {
            let error = transition_owned(f.app.clone(), action.into(), f.item.clone(), None)
                .await
                .unwrap_err();
            assert!(error.to_string().contains("来源操作未确认"), "{error}");
        }
        let mut owner = f.item.clone();
        owner["source_operation_id"] = json!("source-claim");
        owner["package"] = json!({"digest":"wrong"});
        assert!(
            transition_owned(f.app.clone(), "install".into(), owner.clone(), None)
                .await
                .unwrap_err()
                .to_string()
                .contains("来源操作未确认")
        );
        owner["package"]["digest"] = json!("desired");
        let allowed = transition_owned(f.app.clone(), "install".into(), owner.clone(), None)
            .await
            .unwrap_err();
        assert!(
            allowed.to_string().contains("插件包摘要无效"),
            "matching owner reaches package revalidation, never a foreign write: {allowed}"
        );
        claim["status"] = json!("unknown");
        f.app
            .store
            .put("package_source_operation", "source-claim", claim)?;
        assert!(
            transition_owned(f.app.clone(), "install".into(), owner, None)
                .await
                .unwrap_err()
                .to_string()
                .contains("来源操作未确认")
        );
        assert!(
            !f.home.join("fixture-pids.log").exists(),
            "claim failures and invalid package validation must not launch the official process"
        );
        Ok(())
    }
}

//! Adapt existing inline packages to official plugin metadata without enabling
//! native package hooks, filesystem components, remote installation or new auth sources.
//! Inline MCP-tool hooks are separately reviewed and executed by the host adapter.
use anyhow::{Result, ensure};
use codex_utils_path_uri::PathUri;
use serde_json::{Value, json};
use std::path::Path;

pub fn prepare_manifest(mut manifest: Value, data: &Path) -> Result<Value> {
    ensure!(
        manifest
            .as_object()
            .is_some_and(|o| o.keys().all(|key| matches!(
                key.as_str(),
                "id" | "name" | "description" | "version" | "connector" | "skills" | "hooks"
            ))),
        "插件仅支持声明式清单字段"
    );
    if let Some(hooks) = manifest.get("hooks") {
        crate::plugin_hooks::validate(hooks)?;
    }
    if manifest["skills"].is_null() {
        manifest["skills"] = json!([]);
    }
    ensure!(
        manifest["connector"].is_null() || manifest["connector"].is_boolean(),
        "connector 必须为布尔值"
    );
    let id = manifest["id"]
        .as_str()
        .ok_or_else(|| anyhow::anyhow!("插件缺少 id"))?;
    codex_plugin::validate_plugin_segment(id, "plugin name").map_err(anyhow::Error::msg)?;
    // Retain the existing Workbench ID contract; do not rename saved packages.
    ensure!(
        id.len() <= 60
            && id
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-'),
        "插件 id 无效"
    );
    ensure!(
        manifest["name"]
            .as_str()
            .is_some_and(|s| !s.is_empty() && s.len() <= 200)
            && manifest["skills"].as_array().is_some_and(|a| a.len() <= 50
                && a.iter().all(|s| s["name"]
                    .as_str()
                    .is_some_and(|n| !n.is_empty() && n.len() <= 100)
                    && s["content"].as_str().is_some_and(|t| t.len() <= 240_000))),
        "插件格式无效"
    );
    // Only metadata crosses the official package parser. Inline skill records
    // remain unchanged and never become paths interpreted by the kernel loader.
    let root = PathUri::from_host_native_path(data.join("plugins").join(id))?;
    let parsed = codex_core_plugins::manifest::parse_plugin_manifest_uri(
        &root,
        &root.join(".codex-plugin/plugin.json")?,
        &json!({
            "name":id,"version":manifest["version"],"description":manifest["description"],
            "interface":{"displayName":manifest["name"]}
        })
        .to_string(),
    )?;
    manifest["name"] = json!(parsed.display_name());
    manifest["version"] = json!(parsed.version);
    manifest["description"] = json!(parsed.description);
    manifest["global_enabled"] = json!(true);
    manifest["kind"] = json!(if manifest["connector"] == true {
        if manifest["skills"].as_array().is_some_and(|a| !a.is_empty()) {
            "bundle"
        } else {
            "tools"
        }
    } else {
        "skill"
    });
    Ok(manifest)
}

/// Import an explicitly selected local package as an immutable content-addressed snapshot.
/// Installation never starts package commands; hooks and MCP still need their existing review.
pub fn prepare_package(body: &Value, data: &Path) -> Result<Value> {
    use base64::{Engine, engine::general_purpose::STANDARD};
    let files = body["files"]
        .as_array()
        .filter(|a| !a.is_empty() && a.len() <= 500)
        .ok_or_else(|| anyhow::anyhow!("本地插件包须包含1–500个文件"))?;
    let mut contents = std::collections::BTreeMap::<String, Vec<u8>>::new();
    let mut total = 0;
    for file in files {
        let name = file["path"]
            .as_str()
            .filter(|s| {
                !s.is_empty()
                    && s.len() <= 500
                    && !s.contains(['\\', '\0'])
                    && !Path::new(s).is_absolute()
            })
            .ok_or_else(|| anyhow::anyhow!("插件包路径无效"))?;
        ensure!(
            Path::new(name)
                .components()
                .all(|c| matches!(c, std::path::Component::Normal(_))),
            "插件包不接受相对逃逸路径"
        );
        ensure!(
            !name.split('/').any(|p| p == ".git"
                || p.starts_with(".env")
                || matches!(p, "auth.json" | "credentials.json")),
            "插件包包含受保护配置，请排除后重新选择"
        );
        let encoded = file["data"]
            .as_str()
            .filter(|s| s.len() <= 2_666_672)
            .ok_or_else(|| anyhow::anyhow!("插件成员过大"))?;
        let bytes = STANDARD.decode(encoded)?;
        ensure!(bytes.len() <= 2_000_000, "插件成员上限2 MB");
        total += bytes.len();
        ensure!(total <= 5_000_000, "插件包总上限5 MB");
        ensure!(
            contents.insert(name.into(), bytes).is_none(),
            "插件包路径重复"
        );
    }
    let manifest = contents
        .get(".codex-plugin/plugin.json")
        .ok_or_else(|| anyhow::anyhow!("请选择含.codex-plugin/plugin.json的插件根目录"))?;
    let raw: Value = serde_json::from_slice(manifest)?;
    let id = raw["name"]
        .as_str()
        .ok_or_else(|| anyhow::anyhow!("插件manifest缺少name"))?;
    let package_digest = crate::types::sha(
        serde_json::to_vec(
            &contents
                .iter()
                .map(|(p, b)| json!({"path":p,"sha256":crate::types::sha(b)}))
                .collect::<Vec<_>>(),
        )?
        .as_slice(),
    );
    let root = data.join("plugins").join("packages").join(&package_digest);
    let root_uri = PathUri::from_host_native_path(&root)?;
    codex_core_plugins::manifest::parse_plugin_manifest_uri(
        &root_uri,
        &root_uri.join(".codex-plugin/plugin.json")?,
        std::str::from_utf8(manifest)?,
    )?;
    let skill_roots: Vec<String> = match raw.get("skills") {
        None | Some(Value::Null) => vec!["skills".into()],
        Some(Value::String(s)) => vec![s.trim_start_matches("./").to_owned()],
        Some(Value::Array(values)) => values
            .iter()
            .map(|v| {
                v.as_str()
                    .map(|s| s.trim_start_matches("./").to_owned())
                    .ok_or_else(|| anyhow::anyhow!("Skills路径声明无效"))
            })
            .collect::<Result<_>>()?,
        _ => anyhow::bail!("Skills路径声明无效"),
    };
    let mut skills = Vec::new();
    for (path, bytes) in &contents {
        if (path.ends_with("/SKILL.md") || path == "SKILL.md")
            && skill_roots
                .iter()
                .any(|root| path == root || path.starts_with(&format!("{root}/")))
        {
            ensure!(
                bytes.len() <= crate::skills::MAX_CONTENT_BYTES,
                "插件Skill过大"
            );
            let content = std::str::from_utf8(bytes)?;
            let fallback = Path::new(path)
                .parent()
                .and_then(Path::file_name)
                .and_then(|s| s.to_str())
                .unwrap_or("skill");
            let (name, description) = crate::skills::metadata(content, fallback)?;
            skills.push(json!({"name":name,"description":description,"content":content,"package_path":path}));
        }
    }
    let read_json = |value: &Value| -> Result<Value> {
        if let Some(path) = value.as_str() {
            let path = path.strip_prefix("./").unwrap_or(path);
            let bytes = contents
                .get(path)
                .ok_or_else(|| anyhow::anyhow!("插件声明的组件不存在：{path}"))?;
            ensure!(bytes.len() <= 240000, "插件组件配置过大");
            Ok(serde_json::from_slice(bytes)?)
        } else {
            Ok(value.clone())
        }
    };
    let mut hooks = json!({});
    if let Some(declaration) = raw.get("hooks") {
        let declarations = declaration
            .as_array()
            .cloned()
            .unwrap_or_else(|| vec![declaration.clone()]);
        for declaration in declarations {
            let value = read_json(&declaration)?;
            let value = value.get("hooks").cloned().unwrap_or(value);
            for (event, groups) in value
                .as_object()
                .ok_or_else(|| anyhow::anyhow!("Hooks组件须为事件对象"))?
            {
                let groups = groups
                    .as_array()
                    .ok_or_else(|| anyhow::anyhow!("Hooks事件须为数组"))?;
                if hooks.get(event).is_none() {
                    hooks[event] = json!([]);
                }
                hooks[event]
                    .as_array_mut()
                    .ok_or_else(|| anyhow::anyhow!("Hooks合并无效"))?
                    .extend(groups.iter().cloned());
            }
        }
    }
    if let Some(events) = hooks.as_object_mut() {
        for groups in events.values_mut() {
            for group in groups.as_array_mut().into_iter().flatten() {
                for handler in group["hooks"].as_array_mut().into_iter().flatten() {
                    if let Some(command) = handler["command"].as_str() {
                        let replacement = shell_words::quote(
                            root.to_str()
                                .ok_or_else(|| anyhow::anyhow!("插件目录非UTF-8"))?,
                        )
                        .into_owned();
                        handler["command"] = json!(
                            command
                                .replace("${CLAUDE_PLUGIN_ROOT}", &replacement)
                                .replace("${PLUGIN_ROOT}", &replacement)
                        );
                    }
                }
            }
        }
    }
    let servers = if let Some(declaration) = raw.get("mcpServers") {
        let value = read_json(declaration)?;
        value.get("mcpServers").cloned().unwrap_or(value)
    } else if let Some(bytes) = contents.get(".mcp.json") {
        let value: Value = serde_json::from_slice(bytes)?;
        value.get("mcpServers").cloned().unwrap_or(value)
    } else {
        json!({})
    };
    ensure!(
        servers.as_object().is_some_and(|s| s.len() <= 16),
        "插件MCP服务声明须为最多16项对象"
    );
    ensure!(servers.to_string().len() <= 64000, "插件MCP声明过大");
    let mut item = prepare_manifest(
        json!({"id":id,"name":raw["interface"]["displayName"].as_str().unwrap_or(id),"version":raw["version"],"description":raw["description"],"connector":!servers.as_object().is_none_or(serde_json::Map::is_empty),"skills":skills,"hooks":hooks}),
        data,
    )?;
    std::fs::create_dir_all(&root)?;
    ensure!(root.canonicalize()? == root, "插件包目录不能重定向");
    for (name, bytes) in &contents {
        let dest = root.join(name);
        if let Some(parent) = dest.parent() {
            std::fs::create_dir_all(parent)?;
            ensure!(
                parent.canonicalize()?.starts_with(&root),
                "插件资源目录已重定向"
            );
        }
        if let Ok(existing) = std::fs::symlink_metadata(&dest) {
            ensure!(
                existing.is_file() && !existing.is_symlink() && std::fs::read(&dest)? == *bytes,
                "已有插件快照已变化"
            );
        } else {
            crate::config::atomic_write(&dest, bytes, true)?;
        }
    }
    item["package"] = json!({"digest":package_digest,"root":root,"files":contents.iter().map(|(p,b)|json!({"path":p,"sha256":crate::types::sha(b),"size":b.len()})).collect::<Vec<_>>(),"mcp_servers":servers.as_object().map(|servers|servers.iter().map(|(name,server)|{let mut public=server.clone();if let Some(object)=public.as_object_mut(){object.remove("headers");object.remove("token");object.remove("env");}public["env_keys"]=json!(server["env"].as_object().map(|env|env.keys().cloned().collect::<Vec<_>>()).unwrap_or_default());(name.clone(),public)}).collect::<serde_json::Map<_,_>>()),"apps":raw["apps"],"source":"local_snapshot","notice":"包内程序不在导入时执行；MCP服务逐项配置并审核，hooks需项目内容信任。"});
    Ok(item)
}

/// Revalidate every immutable package member before copying into the private native installer.
/// The original executable manifest is replaced by a skills-only projection by its caller.
pub fn materialize_package(data: &Path, item: &Value, destination: &Path) -> Result<()> {
    let package = &item["package"];
    let digest = package["digest"]
        .as_str()
        .filter(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()))
        .ok_or_else(|| anyhow::anyhow!("插件包摘要无效"))?;
    let expected = data.join("plugins/packages").join(digest);
    let root = Path::new(package["root"].as_str().unwrap_or(""));
    ensure!(
        root == expected && root.canonicalize()? == expected,
        "插件包来源身份已变化"
    );
    ensure!(
        destination.starts_with(data.join("native-integrations")),
        "原生插件目标须为私有集成目录"
    );
    std::fs::create_dir_all(destination)?;
    ensure!(
        destination.canonicalize()? == destination,
        "原生插件目录被重定向"
    );
    let files = package["files"]
        .as_array()
        .filter(|a| a.len() <= 500)
        .ok_or_else(|| anyhow::anyhow!("插件包文件清单无效"))?;
    let mut total = 0;
    for item in files {
        let raw = item["path"]
            .as_str()
            .ok_or_else(|| anyhow::anyhow!("插件成员路径无效"))?;
        ensure!(
            !Path::new(raw).is_absolute()
                && Path::new(raw)
                    .components()
                    .all(|c| matches!(c, std::path::Component::Normal(_))),
            "插件资源路径越界"
        );
        let source = root.join(raw);
        let mut current = root.to_owned();
        for c in Path::new(raw).components() {
            current.push(c);
            ensure!(
                !std::fs::symlink_metadata(&current)?.is_symlink(),
                "插件资源被链接替换"
            );
        }
        let file = std::fs::File::open(&source)?;
        use std::io::Read;
        let mut bytes = Vec::new();
        file.take(2_000_001).read_to_end(&mut bytes)?;
        total += bytes.len();
        ensure!(
            bytes.len() <= 2_000_000
                && total <= 5_000_000
                && item["size"] == bytes.len()
                && item["sha256"] == crate::types::sha(&bytes),
            "插件快照已修改，拒绝安装"
        );
        if raw == ".codex-plugin/plugin.json" {
            continue;
        }
        let target = destination.join(raw);
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent)?;
            ensure!(
                parent.canonicalize()?.starts_with(destination),
                "插件目标目录重定向"
            );
        }
        crate::config::atomic_write(&target, &bytes, true)?;
    }
    Ok(())
}

/// Read-only UTF-8 resources from an imported immutable package. Never ambient filesystem access.
pub fn skill_resource(
    data: &Path,
    plugin: &Value,
    skill: &Value,
    resource: Option<&str>,
) -> Result<Value> {
    use std::{collections::BTreeMap, io::Read};
    fn relative(raw: &str) -> Result<&str> {
        let raw = raw.strip_prefix("./").unwrap_or(raw);
        ensure!(
            !raw.is_empty()
                && raw.len() <= 500
                && !raw.contains(['\\', '\0'])
                && !Path::new(raw).is_absolute()
                && raw
                    .split('/')
                    .all(|part| !part.is_empty() && part != "." && part != ".."),
            "技能资源路径须位于当前包内"
        );
        Ok(raw)
    }
    fn protected(raw: &str) -> bool {
        raw.split('/')
            .any(|part| part.starts_with('.') || matches!(part, "auth.json" | "credentials.json"))
    }
    let package = &plugin["package"];
    let digest = package["digest"]
        .as_str()
        .filter(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()))
        .ok_or_else(|| anyhow::anyhow!("技能没有可读取的本地包快照"))?;
    let root = data.join("plugins/packages").join(digest);
    ensure!(
        package["root"] == json!(root) && root.canonicalize()? == root,
        "技能包来源身份已变化"
    );
    let mut members = BTreeMap::new();
    let mut total = 0u64;
    for item in package["files"]
        .as_array()
        .filter(|files| !files.is_empty() && files.len() <= 500)
        .ok_or_else(|| anyhow::anyhow!("技能包文件索引无效"))?
    {
        let path = relative(item["path"].as_str().unwrap_or(""))?;
        let size = item["size"]
            .as_u64()
            .filter(|size| *size <= 2_000_000)
            .ok_or_else(|| anyhow::anyhow!("技能包文件大小无效"))?;
        total = total.saturating_add(size);
        ensure!(total <= 5_000_000, "技能包总大小无效");
        let hash = item["sha256"]
            .as_str()
            .filter(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()))
            .ok_or_else(|| anyhow::anyhow!("技能包成员摘要无效"))?;
        ensure!(
            members
                .insert(path.to_owned(), (hash.to_owned(), size))
                .is_none(),
            "技能包文件索引重复"
        );
    }
    let index = members
        .iter()
        .map(|(path, (hash, _))| json!({"path":path,"sha256":hash}))
        .collect::<Vec<_>>();
    ensure!(
        crate::types::sha(&serde_json::to_vec(&index)?) == digest,
        "技能包文件索引与快照摘要不符"
    );
    let read = |raw: &str, limit: usize| -> Result<Vec<u8>> {
        let (hash, size) = members
            .get(raw)
            .ok_or_else(|| anyhow::anyhow!("技能资源不在已捕获包内"))?;
        ensure!(*size <= limit as u64, "技能资源超过1 MB文本读取上限");
        let mut current = root.clone();
        for part in Path::new(raw).components() {
            current.push(part);
            ensure!(
                !std::fs::symlink_metadata(&current)?.is_symlink(),
                "技能资源被链接替换"
            );
        }
        let mut options = std::fs::OpenOptions::new();
        options.read(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.custom_flags(libc::O_NOFOLLOW);
        }
        let file = options.open(&current)?;
        ensure!(file.metadata()?.is_file(), "技能资源须为普通文件");
        let mut bytes = Vec::new();
        file.take((limit + 1) as u64).read_to_end(&mut bytes)?;
        ensure!(
            bytes.len() <= limit
                && bytes.len() as u64 == *size
                && crate::types::sha(&bytes) == *hash
                && current.canonicalize()? == current,
            "技能资源快照已变化"
        );
        Ok(bytes)
    };
    let manifest: Value = serde_json::from_slice(&read(".codex-plugin/plugin.json", 2_000_000)?)?;
    let mut configurations = Vec::new();
    fn paths(value: &Value, out: &mut Vec<String>) {
        match value {
            Value::String(path) => out.push(path.trim_start_matches("./").to_owned()),
            Value::Array(values) => {
                for value in values {
                    paths(value, out)
                }
            }
            _ => {}
        }
    }
    paths(&manifest["mcpServers"], &mut configurations);
    paths(&manifest["hooks"], &mut configurations);
    let available = |path: &str| {
        !protected(path)
            && !configurations
                .iter()
                .any(|configuration| configuration == path)
    };
    let main = relative(skill["package_path"].as_str().unwrap_or(""))?;
    ensure!(
        members.contains_key(main) && main.ends_with("SKILL.md"),
        "技能包正文来源无效"
    );
    ensure!(
        String::from_utf8(read(main, 240_000)?)? == skill["content"].as_str().unwrap_or(""),
        "技能正文快照已变化"
    );
    let folder = Path::new(main)
        .parent()
        .ok_or_else(|| anyhow::anyhow!("技能目录缺失"))?;
    if let Some(resource) = resource {
        let path = if let Some(path) = resource.strip_prefix("package:") {
            relative(path)?.to_owned()
        } else {
            folder
                .join(relative(resource)?)
                .to_str()
                .ok_or_else(|| anyhow::anyhow!("技能资源路径编码无效"))?
                .to_owned()
        };
        ensure!(available(&path), "技能资源属于受保护包配置");
        let bytes = read(&path, 1_000_000)?;
        ensure!(
            !bytes.contains(&0),
            "技能资源只支持UTF-8文本，不读取二进制内容"
        );
        let content = String::from_utf8(bytes)?;
        return Ok(
            json!({"id":skill["id"],"name":skill["name"],"package_digest":digest,"resource":resource,"package_resource":format!("package:{path}"),"content":content,"read_only":true,"executable":false}),
        );
    }
    let resources=members.iter().filter(|(path,(_,size))|available(path)&&path.as_str()!=main&&*size<=1_000_000).map(|(path,(_,size))|json!({"resource":Path::new(path).strip_prefix(folder).ok().and_then(Path::to_str),"package_resource":format!("package:{path}"),"size":size})).collect::<Vec<_>>();
    Ok(
        json!({"package_digest":digest,"resources":resources,"notice":"用Workbench skill工具传同一name及resource读取辅助文本：skill目录相对路径，或索引中的package:路径。只读UTF-8，不执行脚本；官方skills.read不支持此Custom来源。"}),
    )
}

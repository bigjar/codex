//! Reviewed remote ZIP/local marketplace snapshots. Acquisition never runs package code.
use crate::{Workbench, types::sha};
use anyhow::{Result, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    io::{Cursor, Read, Write},
    path::{Component, Path},
    sync::Arc,
};

fn relative(raw: &str) -> Result<&str> {
    ensure!(
        !raw.is_empty()
            && raw.len() <= 500
            && !raw.contains(['\\', '\0'])
            && !Path::new(raw).is_absolute()
            && Path::new(raw)
                .components()
                .all(|part| matches!(part, Component::Normal(_))),
        "来源包路径无效"
    );
    ensure!(
        !raw.split('/').any(|part| part == ".git"
            || part.starts_with(".env")
            || matches!(part, "auth.json" | "credentials.json")),
        "来源包包含受保护配置"
    );
    Ok(raw)
}
pub(crate) fn unzip(bytes: &[u8]) -> Result<BTreeMap<String, Vec<u8>>> {
    ensure!(bytes.len() <= 5_000_000, "远程压缩包上限5 MB");
    let declared = central_members(bytes)?;
    let mut archive = zip::ZipArchive::new(Cursor::new(bytes))?;
    ensure!(
        archive.len() == declared && archive.len() <= 1000,
        "来源包成员重复或索引不一致"
    );
    let mut files = BTreeMap::new();
    let mut total = 0;
    for index in 0..archive.len() {
        let file = archive.by_index(index)?;
        let raw = file.name()?.to_string();
        if file.is_dir() {
            relative(raw.trim_end_matches('/'))?;
            continue;
        }
        ensure!(
            file.unix_mode()
                .is_none_or(|mode| mode & 0o170000 == 0 || mode & 0o170000 == 0o100000),
            "来源包不接受符号链接或特殊文件"
        );
        let name = relative(&raw)?.to_string();
        ensure!(file.size() <= 2_000_000, "插件成员上限2 MB");
        let mut data = Vec::new();
        file.take(2_000_001).read_to_end(&mut data)?;
        total += data.len();
        ensure!(
            data.len() <= 2_000_000 && total <= 5_000_000 && files.len() < 500,
            "插件包上限500文件、5 MB"
        );
        ensure!(files.insert(name, data).is_none(), "来源包成员重复");
    }
    ensure!(!files.is_empty(), "来源包为空");
    normalize(files)
}
// ZipArchive's filename IndexMap hides duplicate central entries. Check the
// bounded standalone ZIP directory before relying on its decoded inventory.
fn central_members(bytes: &[u8]) -> Result<usize> {
    let u16_at = |offset: usize| -> Result<usize> {
        let raw = bytes
            .get(offset..offset + 2)
            .ok_or_else(|| anyhow::anyhow!("ZIP索引截断"))?;
        Ok(u16::from_le_bytes([raw[0], raw[1]]) as usize)
    };
    let u32_at = |offset: usize| -> Result<usize> {
        let raw = bytes
            .get(offset..offset + 4)
            .ok_or_else(|| anyhow::anyhow!("ZIP索引截断"))?;
        Ok(u32::from_le_bytes([raw[0], raw[1], raw[2], raw[3]]) as usize)
    };
    let end = (0..=bytes.len().saturating_sub(22))
        .rev()
        .find(|offset| {
            bytes.get(*offset..*offset + 4) == Some(b"PK\x05\x06".as_slice())
                && u16_at(*offset + 20).is_ok_and(|comment| *offset + 22 + comment == bytes.len())
        })
        .ok_or_else(|| anyhow::anyhow!("缺少完整ZIP结束索引"))?;
    let expected = u16_at(end + 10)?;
    ensure!(
        u16_at(end + 4)? == 0
            && u16_at(end + 6)? == 0
            && u16_at(end + 8)? == expected
            && expected <= 1000,
        "仅支持1000成员以内单卷ZIP"
    );
    let mut position = u32_at(end + 16)?;
    let size = u32_at(end + 12)?;
    let limit = position
        .checked_add(size)
        .filter(|limit| *limit <= end)
        .ok_or_else(|| anyhow::anyhow!("ZIP目录边界无效"))?;
    let mut names = std::collections::HashSet::new();
    let mut count = 0;
    while position < limit {
        ensure!(
            bytes.get(position..position + 4) == Some(b"PK\x01\x02".as_slice()),
            "ZIP中央目录格式无效"
        );
        let name_len = u16_at(position + 28)?;
        let extra = u16_at(position + 30)?;
        let comment = u16_at(position + 32)?;
        let next = position
            .checked_add(46 + name_len + extra + comment)
            .filter(|next| *next <= limit)
            .ok_or_else(|| anyhow::anyhow!("ZIP目录成员截断"))?;
        let name = bytes
            .get(position + 46..position + 46 + name_len)
            .ok_or_else(|| anyhow::anyhow!("ZIP文件名截断"))?;
        ensure!(names.insert(name.to_vec()), "ZIP中央目录文件名重复");
        count += 1;
        ensure!(count <= 1000, "来源包成员过多");
        position = next;
    }
    ensure!(position == limit && count == expected, "ZIP目录数量不一致");
    Ok(count)
}
fn normalize(mut files: BTreeMap<String, Vec<u8>>) -> Result<BTreeMap<String, Vec<u8>>> {
    // Git and npm archives have one repository/package directory. Preserve direct package roots.
    if let Some(first) = files
        .keys()
        .next()
        .and_then(|name| name.split_once('/').map(|(first, _)| first.to_owned()))
        && !first.starts_with('.')
        && files
            .keys()
            .all(|name| name.starts_with(&(first.clone() + "/")))
    {
        files = files
            .into_iter()
            .map(|(name, data)| (name[first.len() + 1..].to_string(), data))
            .collect()
    }
    Ok(files)
}
fn unpack(bytes: &[u8]) -> Result<BTreeMap<String, Vec<u8>>> {
    if !bytes.starts_with(&[0x1f, 0x8b]) {
        return unzip(bytes);
    }
    ensure!(bytes.len() <= 5_000_000, "来源压缩包上限5 MB");
    let decoder = flate2::read::GzDecoder::new(bytes).take(8_000_000);
    let mut archive = tar::Archive::new(decoder);
    let mut files = BTreeMap::new();
    let mut total = 0;
    for (index, entry) in archive.entries()?.enumerate() {
        ensure!(index < 1000, "来源包成员过多");
        let mut entry = entry?;
        let path = entry.path()?;
        let raw = path
            .to_str()
            .ok_or_else(|| anyhow::anyhow!("来源路径必须为UTF8"))?
            .trim_end_matches('/')
            .to_string();
        relative(&raw)?;
        if entry.header().entry_type().is_dir() {
            continue;
        }
        ensure!(
            entry.header().entry_type().is_file(),
            "来源包不接受链接或特殊文件"
        );
        ensure!(entry.size() <= 2_000_000, "插件成员上限2 MB");
        let mut data = Vec::new();
        entry.by_ref().take(2_000_001).read_to_end(&mut data)?;
        total += data.len();
        ensure!(
            data.len() <= 2_000_000 && total <= 5_000_000 && files.len() < 500,
            "插件包上限500文件、5 MB"
        );
        ensure!(files.insert(raw, data).is_none(), "来源包成员重复");
    }
    ensure!(!files.is_empty(), "来源包为空");
    normalize(files)
}
fn remote(raw: &str) -> Result<url::Url> {
    let url = url::Url::parse(raw)?;
    ensure!(
        (url.scheme() == "https"
            || url.scheme() == "http" && matches!(url.host_str(), Some("127.0.0.1" | "[::1]")))
            && url.username().is_empty()
            && url.password().is_none()
            && url.fragment().is_none()
            && url.as_str().len() <= 2000,
        "来源须为不含凭据的HTTPS地址；本机测试允许loopback HTTP"
    );
    Ok(url)
}
async fn download(url: url::Url, limit: usize) -> Result<Vec<u8>> {
    let client = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(std::time::Duration::from_secs(30))
        .build()?;
    let mut response = client.get(url).send().await?.error_for_status()?;
    ensure!(
        !response.status().is_redirection(),
        "请使用最终来源URL，不自动跨域重定向"
    );
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await? {
        ensure!(bytes.len() + chunk.len() <= limit, "来源响应超过大小限制");
        bytes.extend_from_slice(&chunk)
    }
    Ok(bytes)
}
fn github_archive(source: &Value) -> Result<url::Url> {
    let url = remote(source["url"].as_str().unwrap_or(""))?;
    ensure!(
        url.host_str() == Some("github.com") && url.query().is_none(),
        "此Git来源请提供经过核对的ZIP/TGZ最终压缩包URL"
    );
    let segments = url
        .path_segments()
        .into_iter()
        .flatten()
        .filter(|value| !value.is_empty())
        .collect::<Vec<_>>();
    ensure!(segments.len() == 2, "GitHub仓库地址无效");
    let repo = segments[1].strip_suffix(".git").unwrap_or(segments[1]);
    ensure!(!repo.is_empty(), "仓库名称无效");
    let reference = source["sha"]
        .as_str()
        .or_else(|| source["ref"].as_str())
        .unwrap_or("HEAD");
    ensure!(
        !reference.is_empty() && reference.len() <= 200 && !reference.contains(['\0', '\r', '\n']),
        "Git引用无效"
    );
    let mut archive = url::Url::parse("https://codeload.github.com/")?;
    archive
        .path_segments_mut()
        .map_err(|_| anyhow::anyhow!("仓库地址无效"))?
        .extend([segments[0], repo, "zip", reference]);
    Ok(archive)
}
fn npm_range(raw: &str) -> Result<Vec<semver::VersionReq>> {
    ensure!(raw.len() <= 200, "npm范围过长");
    let mut alternatives = Vec::new();
    let spaces = regex::Regex::new(r"([<>=~^]+)\s+")?;
    for branch in raw.split("||") {
        let branch = branch.trim();
        ensure!(!branch.is_empty() && alternatives.len() < 8, "npm范围无效");
        let normalized = if let Some((lo, hi)) = branch.split_once(" - ") {
            let parts = hi.trim().split('.').collect::<Vec<_>>();
            let upper = if parts.len() < 3
                && parts
                    .iter()
                    .all(|v| v.bytes().all(|b| b.is_ascii_digit()) && !v.is_empty())
            {
                let mut v = parts
                    .iter()
                    .map(|v| v.parse::<u64>())
                    .collect::<std::result::Result<Vec<_>, _>>()?;
                let last = v
                    .last_mut()
                    .ok_or_else(|| anyhow::anyhow!("范围上界无效"))?;
                *last = last
                    .checked_add(1)
                    .ok_or_else(|| anyhow::anyhow!("范围溢出"))?;
                format!(
                    "<{}",
                    v.iter().map(u64::to_string).collect::<Vec<_>>().join(".")
                )
            } else {
                format!("<={}", hi.trim())
            };
            format!(">={},{}", lo.trim(), upper)
        } else {
            spaces
                .replace_all(branch, "$1")
                .split(|c: char| c.is_whitespace() || c == ',')
                .filter(|v| !v.is_empty())
                .map(|v| {
                    let v = v.trim_start_matches('v');
                    if semver::Version::parse(v).is_ok() {
                        format!("={v}")
                    } else if v
                        .split('.')
                        .all(|part| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit()))
                    {
                        format!("{v}.*")
                    } else {
                        v.split('.')
                            .map(|part| if matches!(part, "x" | "X") { "*" } else { part })
                            .collect::<Vec<_>>()
                            .join(".")
                    }
                })
                .collect::<Vec<_>>()
                .join(",")
        };
        alternatives.push(semver::VersionReq::parse(&normalized)?);
    }
    Ok(alternatives)
}
fn package(files: &BTreeMap<String, Vec<u8>>, prefix: &str, app: &Workbench) -> Result<Value> {
    let mut selected = Vec::new();
    for (name, data) in files {
        if let Some(path) = name.strip_prefix(prefix) {
            selected.push(json!({"path":path,"data":STANDARD.encode(data)}))
        }
    }
    crate::plugins::prepare_package(&json!({"files":selected}), &app.data)
}
fn source_identity(item: &mut Value, name: &str) -> Result<()> {
    ensure!(
        !name.is_empty()
            && name.len() <= 60
            && name.chars().all(|character| character.is_ascii_lowercase()
                || character.is_ascii_digit()
                || character == '-'),
        "市场插件名不符合工作台身份规范"
    );
    item["source_plugin_name"] = item["id"].clone();
    item["id"] = json!(name);
    Ok(())
}
fn stage(app: &Workbench, files: &BTreeMap<String, Vec<u8>>) -> Result<(Vec<Value>, Vec<Value>)> {
    if files.contains_key(".codex-plugin/plugin.json") {
        return Ok((vec![package(files, "", app)?], Vec::new()));
    }
    let folder = app.data.join(crate::types::id("source-stage"));
    std::fs::create_dir(&folder)?;
    let result = (|| {
        for (name, data) in files {
            let path = folder.join(relative(name)?);
            std::fs::create_dir_all(
                path.parent()
                    .ok_or_else(|| anyhow::anyhow!("来源目录缺失"))?,
            )?;
            let mut file = std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(path)?;
            file.write_all(data)?;
        }
        let manifest = codex_core_plugins::marketplace::find_marketplace_manifest_path(&folder)
            .ok_or_else(|| anyhow::anyhow!("未发现原生插件或受支持的市场清单"))?;
        let market = codex_core_plugins::marketplace::load_marketplace(&manifest)?;
        ensure!(market.plugins.len() <= 50, "市场最多50项插件");
        let mut prepared = Vec::new();
        let mut unresolved = Vec::new();
        let mut names = std::collections::HashSet::new();
        for entry in market.plugins {
            ensure!(names.insert(entry.name.clone()), "市场插件名称重复");
            if let Err(error) = codex_core_plugins::marketplace::find_installable_marketplace_plugin(
                &manifest,
                &entry.name,
                Some(codex_protocol::protocol::Product::Codex),
            ) {
                unresolved.push(
                    json!({"name":entry.name,"kind":"unavailable","notice":error.to_string()}),
                );
                continue;
            }
            let policy = json!({"installation":match entry.policy.installation{codex_core_plugins::marketplace::MarketplacePluginInstallPolicy::NotAvailable=>"NOT_AVAILABLE",codex_core_plugins::marketplace::MarketplacePluginInstallPolicy::InstalledByDefault=>"INSTALLED_BY_DEFAULT",_=>"AVAILABLE"},"authentication":match entry.policy.authentication{codex_core_plugins::marketplace::MarketplacePluginAuthPolicy::OnInstall=>"ON_INSTALL",codex_core_plugins::marketplace::MarketplacePluginAuthPolicy::OnUse=>"ON_USE"},"products":entry.policy.products});
            use codex_core_plugins::marketplace::MarketplacePluginSource;
            match entry.source{
                MarketplacePluginSource::Local{path}=>{
                    let local=path.as_path().strip_prefix(&folder).map_err(|_|anyhow::anyhow!("市场插件路径越界"))?;
                    let prefix=local.to_string_lossy().replace('\\',"/");let prefix=if prefix.is_empty(){String::new()}else{relative(&prefix)?;format!("{prefix}/")};
                    let mut item=package(files,&prefix,app)?;source_identity(&mut item,&entry.name)?;item["source_marketplace"]=json!(market.name);item["source_policy"]=policy;prepared.push(item);
                }
                MarketplacePluginSource::Git{url,path,ref_name,sha}=>unresolved.push(json!({"name":entry.name,"kind":"git","url":url,"path":path,"ref":ref_name,"sha":sha,"policy":policy,"notice":"此条目是独立Git来源；请显式选择该来源的压缩包以审核，不隐式跨来源下载。"})),
                MarketplacePluginSource::Npm{package,version,registry}=>unresolved.push(json!({"name":entry.name,"kind":"npm","package":package,"version":version,"registry":registry,"policy":policy,"notice":"此条目是独立npm来源；导入不执行npm安装脚本。"})),
            }
        }
        ensure!(
            !prepared.is_empty() || !unresolved.is_empty(),
            "市场没有有效插件"
        );
        Ok((prepared, unresolved))
    })();
    let _ = std::fs::remove_dir_all(&folder);
    result
}
fn public(record: &Value) -> Value {
    json!({"id":record["id"],"url":record["url"],"digest":record["digest"],"created_at":record["created_at"],"acquisition":record["acquisition"],"plugins":record["plugins"].as_array().map(|items|items.iter().map(|item|json!({"id":item["id"],"name":item["name"],"version":item["version"],"description":item["description"],"digest":item["package"]["digest"],"files":item["package"]["files"],"skills":item["skills"].as_array().map(|skills|skills.iter().map(|skill|json!({"name":skill["name"],"description":skill["description"]})).collect::<Vec<_>>()),"mcp_servers":item["package"]["mcp_servers"],"hooks":item["hooks"],"source_marketplace":item["source_marketplace"],"source_policy":item["source_policy"],"source_plugin_name":item["source_plugin_name"]})).collect::<Vec<_>>()),"unresolved_sources":record["unresolved_sources"],"untrusted":true,"notice":"已读取内容寻址快照，未执行代码。安装或更新须核对摘要与组件；已有服务授权不会自动扩大。"})
}
fn remember(
    app: &Workbench,
    url: &url::Url,
    bytes: &[u8],
    files: &BTreeMap<String, Vec<u8>>,
    acquisition: Value,
    binding: Option<&Value>,
) -> Result<Value> {
    let (mut plugins, unresolved) = stage(app, files)?;
    if let Some(binding) = binding {
        ensure!(
            plugins.len() == 1 && unresolved.is_empty(),
            "独立来源须解析为一个插件包"
        );
        source_identity(&mut plugins[0], binding["name"].as_str().unwrap_or(""))?;
        plugins[0]["source_policy"] = binding["policy"].clone();
    }
    let id = crate::types::id("package-source");
    let record = json!({"id":id,"url":url.as_str(),"digest":sha(bytes),"created_at":crate::types::now(),"plugins":plugins,"unresolved_sources":unresolved,"acquisition":acquisition,"source_descriptor":binding});
    app.store.put("package_source", &id, record.clone())?;
    Ok(public(&record))
}
fn member(app: &Workbench, record: &Value, body: &Value) -> Result<Value> {
    let item = record["plugins"]
        .as_array()
        .and_then(|items| items.iter().find(|item| item["id"] == body["plugin_id"]))
        .ok_or_else(|| anyhow::anyhow!("插件不属于此来源快照"))?;
    ensure!(
        body["digest"] == item["package"]["digest"],
        "插件快照摘要不符"
    );
    let raw = relative(body["path"].as_str().unwrap_or(""))?;
    let metadata = item["package"]["files"]
        .as_array()
        .and_then(|files| files.iter().find(|file| file["path"] == raw))
        .ok_or_else(|| anyhow::anyhow!("文件不在来源快照索引中"))?;
    let digest = item["package"]["digest"]
        .as_str()
        .filter(|digest| digest.len() == 64 && digest.bytes().all(|byte| byte.is_ascii_hexdigit()))
        .ok_or_else(|| anyhow::anyhow!("包快照身份无效"))?;
    let root = app.data.join("plugins/packages").join(digest);
    ensure!(
        item["package"]["root"] == json!(root) && root.canonicalize()? == root,
        "包快照目录被替换"
    );
    let mut path = root;
    for part in Path::new(raw).components() {
        path.push(part);
        ensure!(
            !std::fs::symlink_metadata(&path)?.is_symlink(),
            "包成员被链接替换"
        )
    }
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW);
    }
    let file = options.open(&path)?;
    ensure!(file.metadata()?.is_file(), "包成员须为普通文件");
    let mut bytes = Vec::new();
    file.take(2_000_001).read_to_end(&mut bytes)?;
    ensure!(
        bytes.len() <= 2_000_000
            && metadata["size"] == bytes.len()
            && metadata["sha256"] == sha(&bytes),
        "包成员已变化，不能作为已审核快照"
    );
    let text = std::str::from_utf8(&bytes)
        .ok()
        .filter(|text| !text.contains('\0'));
    let preview = text.map(|text| text.chars().take(240000).collect::<String>());
    Ok(
        json!({"path":raw,"sha256":metadata["sha256"],"size":bytes.len(),"binary":text.is_none(),"text":preview,"truncated":text.is_some_and(|text|text.chars().count()>240000),"read_only":true,"executed":false}),
    )
}

async fn acquire_source(
    app: &Workbench,
    descriptor: &Value,
    id: &str,
    body: &Value,
) -> Result<(url::Url, Vec<u8>, Value)> {
    let (url, bytes, mut acquisition) = match descriptor["kind"].as_str() {
        Some("git") => {
            if body["verify_git"] == true {
                crate::plugin_git::acquire(app, descriptor).await?
            } else {
                let override_archive = body["archive_url"]
                    .as_str()
                    .is_some_and(|url| !url.is_empty());
                let url = if let Some(archive) =
                    body["archive_url"].as_str().filter(|url| !url.is_empty())
                {
                    remote(archive)?
                } else {
                    github_archive(descriptor)?
                };
                let bytes = download(url.clone(), 5_000_000).await?;
                (
                    url,
                    bytes,
                    json!({"kind":"git_archive","source":descriptor,"parent":id,"archive_override":override_archive,"git_commit_verified":false,"notice":"摘要仅固定下载的压缩包；未通过Git对象数据库验证原仓库ref/SHA，手工替代地址亦不证明原Git身份。"}),
                )
            }
        }
        Some("npm") => {
            let package = descriptor["package"]
                .as_str()
                .ok_or_else(|| anyhow::anyhow!("npm包名缺失"))?;
            ensure!(
                package.len() <= 200
                    && !package.is_empty()
                    && package
                        .bytes()
                        .all(|byte| byte.is_ascii_alphanumeric() || b"@/._-".contains(&byte)),
                "npm包名无效"
            );
            let version = descriptor["version"].as_str().unwrap_or("latest");
            ensure!(
                !version.is_empty()
                    && version.len() <= 200
                    && !version.contains(['\0', '\r', '\n']),
                "npm版本无效"
            );
            let exact = regex::Regex::new(
                r"^[0-9]+\.[0-9]+\.[0-9]+(?:-[0-9A-Za-z.-]+)?(?:\+[0-9A-Za-z.-]+)?$",
            )?
            .is_match(version);
            let tag = regex::Regex::new(r"^[A-Za-z][A-Za-z0-9._-]{0,79}$")?.is_match(version)
                && !matches!(version, "x" | "X");
            let range = if !exact && !tag {
                Some(npm_range(version)?)
            } else {
                None
            };
            let mut registry = remote(
                descriptor["registry"]
                    .as_str()
                    .unwrap_or("https://registry.npmjs.org/"),
            )?;
            ensure!(registry.query().is_none(), "npm registry不接受query凭据");
            {
                let mut segments = registry
                    .path_segments_mut()
                    .map_err(|_| anyhow::anyhow!("npm registry无效"))?;
                segments.pop_if_empty().push(package);
                if range.is_none() {
                    segments.push(version);
                }
            }
            let catalog: Value =
                serde_json::from_slice(&download(registry.clone(), 5_000_000).await?)?;
            let metadata = if let Some(range) = &range {
                ensure!(catalog["name"] == package, "npm registry返回不同包身份");
                catalog["versions"]
                    .as_object()
                    .into_iter()
                    .flatten()
                    .filter_map(|(name, value)| {
                        semver::Version::parse(name).ok().map(|v| (v, value))
                    })
                    .filter(|(v, value)| {
                        value["version"].as_str() == Some(v.to_string().as_str())
                            && range.iter().any(|r| r.matches(v))
                    })
                    .max_by(|a, b| a.0.cmp(&b.0))
                    .map(|(_, v)| v.clone())
                    .ok_or_else(|| anyhow::anyhow!("没有匹配npm范围的版本"))?
            } else {
                catalog
            };
            ensure!(
                metadata["name"] == package
                    && metadata["version"]
                        .as_str()
                        .is_some_and(|version| !version.is_empty() && version.len() <= 200),
                "npm registry返回不同包身份"
            );
            ensure!(
                !exact || metadata["version"] == version,
                "npm registry返回的版本与请求的精确版本不同"
            );
            let integrity = metadata["dist"]["integrity"]
                .as_str()
                .and_then(|value| {
                    value
                        .split_whitespace()
                        .find_map(|value| value.strip_prefix("sha512-"))
                })
                .ok_or_else(|| anyhow::anyhow!("npm来源缺少受支持的SHA512完整性记录"))?;
            let url = remote(metadata["dist"]["tarball"].as_str().unwrap_or(""))?;
            let bytes = download(url.clone(), 5_000_000).await?;
            use sha2::{Digest, Sha512};
            ensure!(
                STANDARD.encode(Sha512::digest(&bytes)) == integrity,
                "npm压缩包完整性校验失败"
            );
            (
                url,
                bytes,
                json!({"kind":"npm_archive","package":package,"requested_version":version,"version":metadata["version"],"registry":registry.as_str(),"integrity":format!("sha512-{integrity}"),"parent":id}),
            )
        }
        _ => anyhow::bail!("此来源条目不可安装"),
    };
    acquisition["parent"] = json!(id);
    Ok((url, bytes, acquisition))
}
pub async fn handle(
    app: Arc<Workbench>,
    method: &str,
    parts: &[&str],
    body: Value,
) -> Result<Value> {
    match (method, parts) {
        ("GET", []) => Ok(
            json!({"sources":app.store.entities("package_source")?.iter().map(public).collect::<Vec<_>>(),"operations":app.store.entities("package_source_operation")?,"installed":app.store.entities("plugin")?.iter().map(|item|json!({"id":item["id"],"version":item["version"],"digest":item["package"]["digest"],"fingerprint":installed_fingerprint(item)})).collect::<Vec<_>>()}),
        ),
        ("GET", [id, "files"]) => member(
            &app,
            &app.store
                .entity("package_source", id)?
                .ok_or_else(|| anyhow::anyhow!("来源快照不存在"))?,
            &body,
        ),
        ("POST", [id, "check"]) => {
            ensure!(body["reviewed"] == true, "请确认将检查已登记来源的更新");
            let previous = app
                .store
                .entity("package_source", id)?
                .ok_or_else(|| anyhow::anyhow!("来源不存在"))?;
            ensure!(
                body["source_digest"] == previous["digest"],
                "来源摘要已变化"
            );
            let binding = previous.get("source_descriptor").filter(|v| !v.is_null());
            let (url, bytes, acquisition) = if let Some(descriptor) = binding {
                let archive = if previous["acquisition"]["archive_override"] == true {
                    previous["url"].clone()
                } else {
                    Value::Null
                };
                acquire_source(&app,descriptor,previous["acquisition"]["parent"].as_str().unwrap_or(id),&json!({"verify_git":previous["acquisition"]["git_commit_verified"]==true,"archive_url":archive})).await?
            } else {
                let url = remote(previous["url"].as_str().unwrap_or(""))?;
                let bytes = download(url.clone(), 5_000_000).await?;
                (url, bytes, previous["acquisition"].clone())
            };
            if sha(&bytes) == previous["digest"] {
                return Ok(json!({"changed":false,"source":public(&previous)}));
            }
            let mut files = unpack(&bytes)?;
            if let Some(descriptor) = binding
                .filter(|d| d["kind"] == "git" && acquisition["git_subdirectory_applied"] != true)
                && let Some(path) = descriptor["path"]
                    .as_str()
                    .filter(|p| !p.is_empty() && *p != ".")
            {
                let prefix = format!("{}/", relative(path.strip_prefix("./").unwrap_or(path))?);
                files = files
                    .into_iter()
                    .filter_map(|(name, bytes)| {
                        name.strip_prefix(&prefix).map(|p| (p.to_owned(), bytes))
                    })
                    .collect();
            }
            let source = remember(&app, &url, &bytes, &files, acquisition, binding)?;
            app.store.put("package_source_update",id,json!({"source_id":id,"previous_digest":previous["digest"],"latest_id":source["id"],"latest_digest":source["digest"],"checked_at":crate::types::now()}))?;
            Ok(json!({"changed":true,"source":source,"installed":false}))
        }
        ("POST", ["preview"]) => {
            let url = remote(body["url"].as_str().unwrap_or(""))?;
            ensure!(body["reviewed"] == true, "请确认将从此来源读取压缩包");
            let bytes = download(url.clone(), 5_000_000).await?;
            let digest = sha(&bytes);
            if let Some(expected) = body["sha256"].as_str().filter(|value| !value.is_empty()) {
                ensure!(expected == digest, "来源压缩包SHA256不符")
            }
            remember(
                &app,
                &url,
                &bytes,
                &unpack(&bytes)?,
                json!({"kind":"explicit_archive"}),
                None,
            )
        }
        ("POST", [id, "read"]) => {
            ensure!(body["reviewed"] == true, "请核对独立来源后读取");
            let parent = app
                .store
                .entity("package_source", id)?
                .ok_or_else(|| anyhow::anyhow!("来源快照不存在"))?;
            ensure!(
                parent["digest"] == body["source_digest"],
                "来源快照摘要不符"
            );
            let descriptor = parent["unresolved_sources"]
                .as_array()
                .and_then(|sources| sources.iter().find(|source| source["name"] == body["name"]))
                .ok_or_else(|| anyhow::anyhow!("来源条目不存在"))?;
            let (url, bytes, acquisition) = acquire_source(&app, descriptor, id, &body).await?;
            let mut files = unpack(&bytes)?;
            if descriptor["kind"] == "git"
                && acquisition["git_subdirectory_applied"] != true
                && let Some(path) = descriptor["path"]
                    .as_str()
                    .filter(|path| !path.is_empty() && *path != ".")
            {
                let prefix = format!("{}/", relative(path.strip_prefix("./").unwrap_or(path))?);
                files = files
                    .into_iter()
                    .filter_map(|(path, data)| {
                        path.strip_prefix(&prefix)
                            .map(|relative| (relative.to_string(), data))
                    })
                    .collect();
                ensure!(!files.is_empty(), "Git来源内未发现所选插件路径");
            }
            remember(&app, &url, &bytes, &files, acquisition, Some(descriptor))
        }
        ("DELETE", [id]) => {
            ensure!(app.store.delete("package_source", id)?, "来源快照不存在");
            Ok(json!({"deleted":true}))
        }
        ("POST", ["operations", operation, "resolve"]) => {
            let _gate = app.configuration_gate.acquire().await?;
            ensure!(body["reviewed"] == true, "请先核对实际插件安装状态");
            let mut record = app
                .store
                .entity("package_source_operation", operation)?
                .ok_or_else(|| anyhow::anyhow!("来源操作不存在"))?;
            ensure!(record["status"] == "unknown", "此操作不需要人工核对");
            let id = record["plugin_id"].as_str().unwrap_or("");
            ensure!(
                app.store
                    .entity("integration_lock", &format!("plugin:{id}"))?
                    .is_none_or(|lock| lock["status"] == "completed"),
                "请先在官方插件操作回执中核对并解除未知状态"
            );
            let current = app.store.entity("plugin", id)?.unwrap_or(Value::Null);
            let fingerprint = if current.is_null() {
                "absent".to_string()
            } else {
                installed_fingerprint(&current)
            };
            ensure!(
                body["observed_fingerprint"] == fingerprint,
                "核对期间插件已变化，请刷新"
            );
            let resolution = body["resolution"].as_str().unwrap_or("");
            match resolution {
                "completed" => ensure!(
                    current["package"]["digest"] == record["desired_digest"],
                    "当前插件并非目标快照，不能标记已完成"
                ),
                "no_effect" => ensure!(
                    record["previous_fingerprint"] == fingerprint,
                    "当前状态并非操作前状态，不能标记无效果"
                ),
                _ => anyhow::bail!("核对结果无效"),
            };
            record["status"] = json!("resolved");
            record["resolution"] = json!(resolution);
            record["resolved_at"] = json!(crate::types::now());
            app.store
                .put("package_source_operation", operation, record.clone())?;
            Ok(record)
        }
        ("POST", [id, "apply"]) => {
            let claim = app.configuration_gate.acquire().await?;
            ensure!(body["reviewed"] == true, "请核对插件文件、组件和摘要");
            let operation = body["operation_id"]
                .as_str()
                .filter(|id| crate::types::valid_id(id))
                .ok_or_else(|| anyhow::anyhow!("缺少安装操作标识"))?;
            let fingerprint=sha(serde_json::to_vec(&json!({"source":id,"plugin_id":body["plugin_id"],"digest":body["digest"],"expected":body["expected"]}))?.as_slice());
            if let Some(saved) = app.store.entity("package_source_operation", operation)? {
                ensure!(
                    saved["fingerprint"] == fingerprint,
                    "安装操作标识已用于另一请求"
                );
                return Ok(saved);
            }
            ensure!(!app.store.busy()?, "请等待模型运行结束后更新插件");
            let source = app
                .store
                .entity("package_source", id)?
                .ok_or_else(|| anyhow::anyhow!("来源快照不存在"))?;
            let mut item = source["plugins"]
                .as_array()
                .and_then(|items| items.iter().find(|item| item["id"] == body["plugin_id"]))
                .cloned()
                .ok_or_else(|| anyhow::anyhow!("插件不属于已审核来源"))?;
            ensure!(
                item["package"]["digest"] == body["digest"],
                "插件快照摘要变化"
            );
            let plugin_id = item["id"].as_str().unwrap_or("").to_string();
            let previous = app
                .store
                .entity("plugin", &plugin_id)?
                .unwrap_or(Value::Null);
            ensure!(
                !app.store
                    .entities("package_source_operation")?
                    .iter()
                    .any(|operation| operation["plugin_id"] == plugin_id
                        && matches!(operation["status"].as_str(), Some("executing" | "unknown"))),
                "该插件存在未确认来源操作，请先核对回执，不得用新标识绕过"
            );
            let expected = if previous.is_null() {
                json!("absent")
            } else {
                json!(sha(serde_json::to_vec(&previous)?.as_slice()))
            };
            ensure!(body["expected"] == expected, "已安装插件已变化，请重新核对");
            for key in [
                "global_enabled",
                "overrides",
                "connector_id",
                "connector_ids",
            ] {
                if let Some(value) = previous.get(key) {
                    item[key] = value.clone()
                }
            }
            item["source_package"] = json!({"id":id,"url":source["url"],"digest":source["digest"]});
            item["source_operation_id"] = json!(operation);
            item["revision"] = json!(crate::types::id("revision"));
            let record = json!({"id":operation,"plugin_id":plugin_id,"fingerprint":fingerprint,"source_id":id,"desired_digest":item["package"]["digest"],"previous_fingerprint":expected,"status":"executing","created_at":crate::types::now()});
            app.store
                .put("package_source_operation", operation, record.clone())?;
            drop(claim);
            let app = app.clone();
            let operation = operation.to_string();
            tokio::spawn(async move {
                let mut record = record;
                #[cfg(feature = "app-server")]
                let result = crate::runtime::app_server::native_plugins::transition_owned(
                    app.clone(),
                    "install".into(),
                    item,
                    Some(previous),
                )
                .await;
                #[cfg(not(feature = "app-server"))]
                let result = {
                    let _gate = app.configuration_gate.acquire().await?;
                    if app
                        .store
                        .entity("plugin", &plugin_id)?
                        .unwrap_or(Value::Null)
                        != previous
                    {
                        Err(anyhow::anyhow!("插件已变化"))
                    } else {
                        app.store
                            .put("plugin", &plugin_id, item.clone())
                            .map(|_| item)
                    }
                };
                match result {
                    Ok(item) => {
                        record["status"] = json!("completed");
                        record["digest"] = item["package"]["digest"].clone();
                    }
                    Err(error) => {
                        record["status"] = json!("unknown");
                        record["error"] = json!(error.to_string());
                    }
                }
                app.store
                    .put("package_source_operation", &operation, record.clone())?;
                Ok::<_, anyhow::Error>(record)
            })
            .await?
        }
        _ => anyhow::bail!("插件来源接口不存在"),
    }
}
pub fn installed_fingerprint(item: &Value) -> String {
    sha(serde_json::to_vec(item).unwrap_or_default().as_slice())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn archive(files: &[(&str, &str)]) -> Result<Vec<u8>> {
        let mut output = Cursor::new(Vec::new());
        {
            let mut zip = zip::ZipWriter::new(&mut output);
            for (name, data) in files {
                zip.start_file(*name, zip::write::SimpleFileOptions::default())?;
                zip.write_all(data.as_bytes())?;
            }
            zip.finish()?;
        }
        Ok(output.into_inner())
    }
    #[test]
    fn remote_archive_paths_bounds_duplicates_and_repository_wrapper() -> Result<()> {
        let bytes = archive(&[
            ("repo/.codex-plugin/plugin.json", "{}"),
            ("repo/skills/a/SKILL.md", "hello"),
        ])?;
        let files = unzip(&bytes)?;
        assert!(files.contains_key(".codex-plugin/plugin.json"));
        for invalid in [
            "../escape",
            "safe/../../escape",
            ".env",
            "repo/credentials.json",
            "/absolute",
        ] {
            assert!(unzip(&archive(&[(invalid, "x")])?).is_err(), "{invalid}")
        }
        let mut duplicate = archive(&[("first", "a"), ("other", "b")])?;
        let positions = (0..duplicate.len().saturating_sub(4))
            .filter(|offset| &duplicate[*offset..*offset + 5] == b"other")
            .collect::<Vec<_>>();
        for offset in positions {
            duplicate[offset..offset + 5].copy_from_slice(b"first")
        }
        assert!(unzip(&duplicate).is_err());
        Ok(())
    }
    #[test]
    fn npm_tgz_is_materialized_without_scripts_and_git_urls_are_explicit() -> Result<()> {
        let mut gzip = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        {
            let mut archive = tar::Builder::new(&mut gzip);
            let data = b"{}";
            let mut header = tar::Header::new_gnu();
            header.set_size(data.len() as u64);
            header.set_mode(0o644);
            header.set_cksum();
            archive.append_data(
                &mut header,
                "package/.codex-plugin/plugin.json",
                data.as_slice(),
            )?;
            archive.finish()?;
        }
        let files = unpack(&gzip.finish()?)?;
        assert_eq!(
            files.get(".codex-plugin/plugin.json").map(Vec::as_slice),
            Some(b"{}".as_slice())
        );
        let url =
            github_archive(&json!({"url":"https://github.com/owner/repo.git","sha":"abc123"}))?;
        assert_eq!(
            url.as_str(),
            "https://codeload.github.com/owner/repo/zip/abc123"
        );
        assert!(github_archive(&json!({"url":"https://unreviewed.invalid/repo.git"})).is_err());
        assert!(remote("https://user:secret@example.invalid/a").is_err());
        Ok(())
    }
    #[test]
    fn marketplace_restrictions_authentication_aliases_and_unique_identity_are_preserved()
    -> Result<()> {
        let temp = tempfile::tempdir()?;
        let app = Workbench::open(temp.path().join("data"), temp.path().to_path_buf())?;
        let manifest = json!({"name":"policy-fixture","plugins":[{"name":"approved-alias","source":{"source":"local","path":"./plugin"},"policy":{"authentication":"ON_USE","products":["CODEX"]}},{"name":"empty-product","source":{"source":"local","path":"./plugin"},"policy":{"products":[]}},{"name":"other-product","source":{"source":"local","path":"./plugin"},"policy":{"products":["CHATGPT"]}}]});
        let files = unzip(&archive(&[
            (".agents/plugins/marketplace.json", &manifest.to_string()),
            (
                "plugin/.codex-plugin/plugin.json",
                r#"{"name":"canonical-plugin","version":"1.0.0"}"#,
            ),
        ])?)?;
        let (prepared, unavailable) = stage(&app, &files)?;
        assert_eq!(prepared.len(), 1);
        assert_eq!(unavailable.len(), 2);
        assert_eq!(prepared[0]["id"], "approved-alias");
        assert_eq!(prepared[0]["source_plugin_name"], "canonical-plugin");
        assert_eq!(prepared[0]["source_policy"]["authentication"], "ON_USE");
        let duplicated = json!({"name":"duplicate-fixture","plugins":[{"name":"same","source":{"source":"local","path":"./plugin"}},{"name":"same","source":{"source":"local","path":"./plugin"}}]});
        let files = unzip(&archive(&[
            (".agents/plugins/marketplace.json", &duplicated.to_string()),
            (
                "plugin/.codex-plugin/plugin.json",
                r#"{"name":"canonical-plugin"}"#,
            ),
        ])?)?;
        assert!(stage(&app, &files).is_err());
        Ok(())
    }
    #[tokio::test]
    async fn source_preview_uses_real_http_integrity_and_never_runs_package_scripts() -> Result<()>
    {
        use axum::{
            Router,
            http::{HeaderMap, StatusCode, Uri},
            response::IntoResponse,
            routing::any,
        };
        use sha2::{Digest, Sha512};
        use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
        let temp = tempfile::tempdir()?;
        let root = temp.path().join("workspace");
        std::fs::create_dir(&root)?;
        let app = Workbench::open(temp.path().join("data"), root.clone())?;
        let package_zip = archive(&[
            (
                "package/.codex-plugin/plugin.json",
                r#"{"name":"source-http-fixture","version":"1.0.0","skills":["./skills"]}"#,
            ),
            (
                "package/skills/helper/SKILL.md",
                "---\nname: source-helper\ndescription: source fixture\n---\nHello",
            ),
            (
                "package/package.json",
                r#"{"scripts":{"install":"touch should-not-run"}}"#,
            ),
        ])?;
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
        let base = format!("http://{}", listener.local_addr()?);
        let marketplace=archive(&[(".agents/plugins/marketplace.json",&json!({"name":"source-market-fixture","plugins":[{"name":"source-http-fixture","source":{"source":"npm","package":"@fixture/plugin","version":"1.0.0","registry":"https://registry.npmjs.org/"}}]}).to_string())])?;
        let invalid = Arc::new(AtomicBool::new(false));
        let wrong_version = Arc::new(AtomicBool::new(false));
        let hits = Arc::new(AtomicUsize::new(0));
        let private_hits = Arc::new(AtomicUsize::new(0));
        let router=Router::new().fallback(any({let base=base.clone();let zip=package_zip.clone();let invalid=invalid.clone();let wrong_version=wrong_version.clone();let hits=hits.clone();let private_hits=private_hits.clone();move|uri:Uri,headers:HeaderMap|{let base=base.clone();let zip=zip.clone();let market=marketplace.clone();let invalid=invalid.clone();let hits=hits.clone();let private_hits=private_hits.clone();async move{
            assert!(!headers.contains_key("authorization"));hits.fetch_add(1,Ordering::SeqCst);
            if uri.path()=="/redirect"{return (StatusCode::FOUND,[("location",format!("{base}/private"))],Vec::<u8>::new()).into_response()}
            if uri.path()=="/private"{private_hits.fetch_add(1,Ordering::SeqCst);return (StatusCode::OK,"must not fetch").into_response()}
            if uri.path().starts_with("/registry/"){let digest=if invalid.load(Ordering::SeqCst){"wrong".to_string()}else{STANDARD.encode(Sha512::digest(&zip))};return axum::Json(json!({"name":"@fixture/plugin","version":if wrong_version.load(Ordering::SeqCst){"9.9.9"}else{"1.0.0"},"dist":{"tarball":format!("{base}/plugin.zip"),"integrity":format!("sha512-{digest}")}})).into_response()}
            if uri.path()=="/market.zip"{return (StatusCode::OK,market).into_response()}
            (StatusCode::OK,zip).into_response()
        }}}));
        let server = tokio::spawn(async move { axum::serve(listener, router).await });
        let source = handle(
            app.clone(),
            "POST",
            &["preview"],
            json!({"url":format!("{base}/plugin.zip"),"reviewed":true,"sha256":sha(&package_zip)}),
        )
        .await?;
        assert_eq!(source["plugins"][0]["id"], "source-http-fixture");
        let source_id = source["id"].as_str().unwrap_or("");
        let unchanged = handle(
            app.clone(),
            "POST",
            &[source_id, "check"],
            json!({"reviewed":true,"source_digest":source["digest"]}),
        )
        .await?;
        assert_eq!(unchanged["changed"], false);
        assert!(
            handle(
                app.clone(),
                "POST",
                &[source_id, "check"],
                json!({"reviewed":true,"source_digest":"stale"})
            )
            .await
            .is_err()
        );
        assert!(
            handle(
                app.clone(),
                "POST",
                &[source_id, "check"],
                json!({"source_digest":source["digest"]})
            )
            .await
            .is_err()
        );
        assert!(app.store.entities("plugin")?.is_empty());
        assert!(!root.join("should-not-run").exists());
        assert!(
            handle(
                app.clone(),
                "POST",
                &["preview"],
                json!({"url":format!("{base}/redirect"),"reviewed":true})
            )
            .await
            .is_err()
        );
        assert_eq!(private_hits.load(Ordering::SeqCst), 0);
        assert!(
            handle(
                app.clone(),
                "POST",
                &["preview"],
                json!({"url":format!("{base}/plugin.zip"),"reviewed":true,"sha256":"incorrect"})
            )
            .await
            .is_err()
        );
        let parent = handle(
            app.clone(),
            "POST",
            &["preview"],
            json!({"url":format!("{base}/market.zip"),"reviewed":true}),
        )
        .await?;
        assert_eq!(parent["unresolved_sources"][0]["kind"], "npm");
        // A changed final archive produces a new immutable preview, never an install.
        let mut refresh_parent = app
            .store
            .entity("package_source", parent["id"].as_str().unwrap_or(""))?
            .ok_or_else(|| anyhow::anyhow!("parent missing"))?;
        refresh_parent["url"] = json!(format!("{base}/plugin.zip"));
        app.store.put(
            "package_source",
            parent["id"].as_str().unwrap_or(""),
            refresh_parent,
        )?;
        let updated = handle(
            app.clone(),
            "POST",
            &[parent["id"].as_str().unwrap_or(""), "check"],
            json!({"reviewed":true,"source_digest":parent["digest"]}),
        )
        .await?;
        assert_eq!(updated["changed"], true);
        assert_eq!(updated["installed"], false);
        assert_eq!(updated["source"]["digest"], source["digest"]);
        assert_eq!(
            app.store
                .entity("package_source", parent["id"].as_str().unwrap_or(""))?
                .unwrap_or(Value::Null)["digest"],
            parent["digest"]
        );
        let read =
            json!({"name":"source-http-fixture","source_digest":parent["digest"],"reviewed":true});
        let parent_id = parent["id"].as_str().unwrap_or("");
        // The official manifest parser intentionally requires HTTPS registries.
        // Keep that production rule; redirect this private test record only to the synthetic local HTTP registry.
        let mut local_parent = app
            .store
            .entity("package_source", parent_id)?
            .ok_or_else(|| anyhow::anyhow!("test source missing"))?;
        local_parent["unresolved_sources"][0]["registry"] = json!(format!("{base}/registry"));
        app.store.put("package_source", parent_id, local_parent)?;
        let fetched = handle(app.clone(), "POST", &[parent_id, "read"], read.clone()).await?;
        assert_eq!(fetched["acquisition"]["version"], "1.0.0");
        assert_eq!(fetched["plugins"][0]["id"], "source-http-fixture");
        wrong_version.store(true, Ordering::SeqCst);
        let before = app.store.entities("package_source")?.len();
        assert!(
            handle(app.clone(), "POST", &[parent_id, "read"], read.clone())
                .await
                .is_err()
        );
        assert_eq!(app.store.entities("package_source")?.len(), before);
        wrong_version.store(false, Ordering::SeqCst);
        invalid.store(true, Ordering::SeqCst);
        assert!(
            handle(app.clone(), "POST", &[parent_id, "read"], read)
                .await
                .is_err()
        );
        assert!(hits.load(Ordering::SeqCst) >= 7);
        assert!(app.store.entities("plugin")?.is_empty());
        assert!(!root.join("should-not-run").exists());
        server.abort();
        Ok(())
    }
}
#[test]
fn npm_ranges_use_npm_partial_exact_or_and_prerelease_boundaries() -> Result<()> {
    let accepts = |range: &str, version: &str| -> Result<bool> {
        let version = semver::Version::parse(version)?;
        Ok(npm_range(range)?.iter().any(|r| r.matches(&version)))
    };
    assert!(accepts("1.2", "1.2.9")?);
    assert!(!accepts("1.2", "1.3.0")?);
    assert!(accepts("1.2.3 || ^2.0.0", "2.4.0")?);
    assert!(!accepts("1.2.3 || ^2.0.0", "1.2.4")?);
    assert!(accepts(">= 1.2.0 < 2", "1.9.0")?);
    assert!(!accepts(">=1.2.0 <2", "2.0.0")?);
    assert!(accepts("1.2 - 2.3", "2.3.8")?);
    assert!(!accepts("1.2 - 2.3", "2.4.0")?);
    assert!(accepts("1.x", "1.9.2")?);
    assert!(!accepts("*", "1.0.0-beta")?);
    assert!(npm_range("1.0 ||").is_err());
    Ok(())
}

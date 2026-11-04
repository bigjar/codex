//! Tencent SkillHub catalog and immutable skills-only snapshots. No package code is run.
use crate::{Workbench, types::sha};
use anyhow::{Context, Result, bail, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde_json::{Value, json};
use std::{collections::HashMap, time::Duration};
use tokio::sync::OnceCell;
use url::Url;

const JSON_LIMIT: usize = 2_000_000;
const ZIP_LIMIT: usize = 5_000_000;

pub struct Service {
    origin: Url,
    client: OnceCell<reqwest::Client>,
}
impl Service {
    /// Host configuration only; never accept an origin from a model or API request.
    pub fn new(origin: &str) -> Result<Self> {
        let origin = Url::parse(origin)?;
        ensure!(
            (origin.scheme() == "https" || origin.scheme() == "http" && loopback(&origin))
                && origin.host_str().is_some()
                && origin.username().is_empty()
                && origin.password().is_none()
                && origin.path() == "/"
                && origin.query().is_none()
                && origin.fragment().is_none(),
            "SkillHub 来源必须是 HTTPS 源（本地测试可用 loopback HTTP）"
        );
        Ok(Self {
            origin,
            client: OnceCell::new(),
        })
    }
    async fn client(&self) -> Result<&reqwest::Client> {
        self.client
            .get_or_try_init(|| async {
                let mut builder = reqwest::Client::builder()
                    .timeout(Duration::from_secs(30))
                    .connect_timeout(Duration::from_secs(10))
                    .redirect(reqwest::redirect::Policy::none())
                    .user_agent("Codex-Workbench-SkillHub/1");
                if loopback(&self.origin) {
                    builder = builder.no_proxy();
                } else {
                    #[cfg(target_os = "macos")]
                    if !["HTTPS_PROXY", "https_proxy", "ALL_PROXY", "all_proxy"]
                        .iter()
                        .any(|name| std::env::var(name).is_ok_and(|v| !v.is_empty()))
                        && let Some(proxy) = system_https_proxy().await
                    {
                        builder = builder.proxy(reqwest::Proxy::https(proxy)?);
                    }
                }
                Ok(builder.build()?)
            })
            .await
    }
    fn endpoint(&self, path: &str, params: &[(&str, &str)]) -> Result<Url> {
        let mut url = self.origin.join(path)?;
        if !params.is_empty() {
            url.query_pairs_mut().extend_pairs(params.iter().copied());
        }
        Ok(url)
    }
    fn allowed_download(&self, url: &Url) -> bool {
        url.username().is_empty()
            && url.password().is_none()
            && url.fragment().is_none()
            && (url.origin() == self.origin.origin()
                || url.scheme() == "https"
                    && url.port_or_known_default() == Some(443)
                    && matches!(
                        url.host_str(),
                        Some(
                            "skillhub-1388575217.cos.accelerate.myqcloud.com"
                                | "skillhub-1388575217.cos.ap-guangzhou.myqcloud.com"
                        )
                    ))
    }
    async fn fetch(&self, mut url: Url, limit: usize, redirects: bool) -> Result<Vec<u8>> {
        let client = self.client().await?;
        for hop in 0..=5 {
            ensure!(
                self.allowed_download(&url),
                "SkillHub 下载跳转到了未支持的来源"
            );
            let mut response =
                client.get(url.clone()).send().await.map_err(|_| {
                    anyhow::anyhow!("无法连接 SkillHub，请检查网络或系统代理后重试")
                })?;
            if response.status().is_redirection() {
                ensure!(
                    redirects && hop < 5,
                    "SkillHub 重定向次数过多或接口发生迁移"
                );
                let location = response
                    .headers()
                    .get(reqwest::header::LOCATION)
                    .and_then(|v| v.to_str().ok())
                    .context("SkillHub 下载缺少跳转地址")?;
                url = url.join(location).context("SkillHub 下载跳转地址无效")?;
                continue;
            }
            ensure!(
                response.status().is_success(),
                "SkillHub 请求失败（HTTP {}）",
                response.status().as_u16()
            );
            ensure!(
                response.content_length().is_none_or(|n| n <= limit as u64),
                "SkillHub 响应超过大小上限"
            );
            let mut bytes = Vec::new();
            while let Some(chunk) = response
                .chunk()
                .await
                .map_err(|_| anyhow::anyhow!("SkillHub 下载中断，请重试"))?
            {
                ensure!(
                    bytes.len() + chunk.len() <= limit,
                    "SkillHub 响应超过大小上限"
                );
                bytes.extend_from_slice(&chunk);
            }
            return Ok(bytes);
        }
        bail!("SkillHub 下载跳转失败")
    }
    async fn json(&self, path: &str, params: &[(&str, &str)]) -> Result<Value> {
        let value: Value = serde_json::from_slice(
            &self
                .fetch(self.endpoint(path, params)?, JSON_LIMIT, false)
                .await?,
        )
        .context("SkillHub 返回的内容不是有效 JSON")?;
        ensure!(
            value.get("code").is_none_or(|code| code == 0),
            "SkillHub 暂时无法提供此内容"
        );
        Ok(value)
    }
    pub async fn categories(&self) -> Result<Value> {
        let value = self.json("/api/v1/categories", &[]).await?;
        let mut items = value["items"].as_array().context("SkillHub 分类格式已变化")?.iter()
            .filter(|v| v["active"] != false)
            .map(|v| Ok(json!({"key":segment(v["key"].as_str().unwrap_or(""))?,"name":text(v,"name",200),"order":v["sortOrder"].as_i64().unwrap_or(0)})))
            .collect::<Result<Vec<_>>>()?;
        items.sort_by_key(|v| v["order"].as_i64().unwrap_or(0));
        Ok(json!({"items":items}))
    }
    pub async fn catalog(&self, query: &HashMap<String, String>) -> Result<Value> {
        let keyword = query.get("query").map(String::as_str).unwrap_or("").trim();
        ensure!(keyword.len() <= 300, "搜索词过长");
        let category = query.get("category").map(String::as_str).unwrap_or("");
        if !category.is_empty() {
            segment(category)?;
        }
        let page = query
            .get("page")
            .map(|p| p.parse::<u32>())
            .transpose()?
            .unwrap_or(1);
        ensure!((1..=10000).contains(&page), "分页参数无效");
        let page_string = page.to_string();
        // The list API supports keyword + category together, unlike the ranked /v1/search endpoint.
        let value = self
            .json(
                "/api/skills",
                &[
                    ("page", &page_string),
                    ("pageSize", "24"),
                    ("sortBy", "score"),
                    ("order", "desc"),
                    ("keyword", keyword),
                    ("category", category),
                ],
            )
            .await?;
        let data = &value["data"];
        let items = data["skills"]
            .as_array()
            .context("SkillHub 列表格式已变化")?
            .iter()
            .map(normalize)
            .collect::<Result<Vec<_>>>()?;
        let total = data["total"].as_u64().context("SkillHub 列表总数缺失")?;
        Ok(json!({"items":items,"total":total,"page":page,"has_more":u64::from(page)*24<total}))
    }
    pub async fn details(&self, coordinate: &str) -> Result<Value> {
        let (namespace, slug) = coordinate_parts(coordinate)?;
        let params = namespace
            .map(|ns| vec![("namespace", ns)])
            .unwrap_or_default();
        let value = self
            .json(&format!("/api/v1/skills/{slug}"), &params)
            .await?;
        let mut item = normalize(&json!({
            "slug":value["skill"]["slug"],"namespace":value["namespace"],
            "name":value["skill"]["displayName"],"description":value["skill"]["summary"],
            "description_zh":value["skill"]["summary_zh"],"version":value["latestVersion"]["version"],
            "publisher":value["publisher"],"ownerName":value["owner"]["displayName"],
            "category":value["skill"]["category"],"labels":value["skill"]["labels"],
            "downloads":value["skill"]["stats"]["downloads"]
        }))?;
        ensure!(
            item["coordinate"] == coordinate,
            "SkillHub 返回了不同命名空间或技能身份"
        );
        item["overview"] = json!(text(&value["skill"], "overviewMd", 100_000));
        item["changelog"] = json!(text(&value["latestVersion"], "changelog", 10_000));
        Ok(item)
    }
    pub async fn prepare(&self, app: &Workbench, body: &Value) -> Result<Value> {
        let coordinate = body["coordinate"].as_str().context("缺少技能身份")?;
        let item = self.details(coordinate).await?;
        let version = item["version"]
            .as_str()
            .filter(|v| !v.is_empty())
            .context("SkillHub 技能缺少固定版本，暂不能安装")?;
        ensure!(
            body["version"] == version,
            "SkillHub 版本已变化，请刷新详情后重试"
        );
        let (namespace, slug) = coordinate_parts(coordinate)?;
        let mut params = vec![("slug", slug), ("version", version)];
        if let Some(ns) = namespace {
            params.push(("namespace", ns));
        }
        let archive = self
            .fetch(self.endpoint("/api/v1/download", &params)?, ZIP_LIMIT, true)
            .await?;
        let archive_digest = sha(&archive);
        let mut files = crate::plugin_sources::unzip(&archive)?;
        ensure!(files.contains_key("SKILL.md"), "技能包根目录缺少 SKILL.md");
        ensure!(
            !files.contains_key(".codex-plugin/plugin.json") && files.len() < 500,
            "此下载不是受支持的独立技能包"
        );
        if let Some(meta) = files.get("_meta.json") {
            let meta: Value = serde_json::from_slice(meta).context("技能包版本信息无效")?;
            ensure!(
                meta["slug"].as_str().is_none_or(|s| s == slug)
                    && meta["version"].as_str().is_none_or(|v| v == version),
                "技能包身份或版本与请求不符"
            );
        }
        let id = format!("skillhub-{}", &sha(coordinate.as_bytes())[..32]);
        // The local snapshot helper owns bounded, content-addressed writes. This generated
        // descriptor loads only SKILL.md; remote hooks/MCP declarations are inert resources.
        files.insert(
            ".codex-plugin/plugin.json".into(),
            serde_json::to_vec(&json!({
                "name":id,"version":version,"skills":"SKILL.md","mcpServers":{},
                "interface":{"displayName":item["name"]},"description":item["description"]
            }))?,
        );
        let package = crate::plugins::prepare_package(
            &json!({"files":files.iter().map(|(path,bytes)|json!({"path":path,"data":STANDARD.encode(bytes)})).collect::<Vec<_>>()}),
            &app.data,
        )?;
        let skill = package["skills"]
            .as_array()
            .and_then(|s| s.first())
            .context("技能包正文无法解析")?;
        let preview_id =
            sha(format!("{}:{coordinate}:{version}:{archive_digest}", self.origin).as_bytes());
        let record = json!({"id":preview_id,"item":item,"skill":skill,"package":package["package"],
            "archive_sha256":archive_digest,"origin":self.origin.as_str(),"created_at":crate::types::now()});
        let _gate = app.configuration_gate.acquire().await?;
        app.store
            .put("skillhub_preview", &preview_id, record.clone())?;
        Ok(preview(&record))
    }
}

fn loopback(url: &Url) -> bool {
    matches!(url.host_str(), Some("127.0.0.1" | "[::1]" | "localhost"))
}
fn segment(raw: &str) -> Result<&str> {
    ensure!(
        !raw.is_empty()
            && raw.len() <= 160
            && raw != "."
            && raw != ".."
            && raw
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.')),
        "SkillHub 技能或分类标识无效"
    );
    Ok(raw)
}
fn coordinate_parts(raw: &str) -> Result<(Option<&str>, &str)> {
    if let Some(raw) = raw.strip_prefix('@') {
        let (namespace, slug) = raw.split_once('/').context("SkillHub 命名空间格式无效")?;
        Ok((Some(segment(namespace)?), segment(slug)?))
    } else {
        Ok((None, segment(raw)?))
    }
}
fn text(value: &Value, field: &str, limit: usize) -> String {
    value[field]
        .as_str()
        .unwrap_or("")
        .chars()
        .take(limit)
        .collect()
}
fn normalize(value: &Value) -> Result<Value> {
    let slug = segment(value["slug"].as_str().unwrap_or(""))?;
    let namespace = value["namespace"]["handle"]
        .as_str()
        .map(segment)
        .transpose()?;
    let coordinate = namespace
        .map(|ns| format!("@{ns}/{slug}"))
        .unwrap_or_else(|| slug.into());
    let description = if value["description_zh"]
        .as_str()
        .is_some_and(|v| !v.is_empty())
    {
        text(value, "description_zh", 20_000)
    } else {
        text(value, "description", 20_000)
    };
    Ok(
        json!({"coordinate":coordinate,"slug":slug,"name":value["name"].as_str().filter(|v| !v.is_empty()).unwrap_or(slug).chars().take(200).collect::<String>(),
        "description":description,"version":text(value,"version",100),"category":text(value,"category",160),
        "author":value["publisher"]["name"].as_str().or_else(||value["ownerName"].as_str()).unwrap_or("").chars().take(200).collect::<String>(),
        "requires_api_key":value["labels"]["requires_api_key"] == "true" || value["labels"]["requires_api_key"] == true,
        "downloads":value["downloads"].as_u64().unwrap_or(0)}),
    )
}
fn preview(record: &Value) -> Value {
    json!({"preview_id":record["id"],"item":record["item"],"content":record["skill"]["content"],
        "files":record["package"]["files"],"archive_sha256":record["archive_sha256"]})
}
pub async fn handle(
    app: &Workbench,
    method: &str,
    parts: &[&str],
    query: &HashMap<String, String>,
    body: Value,
) -> Result<Value> {
    match (method, parts) {
        ("GET", ["categories"]) => app.skillhub.categories().await,
        ("GET", ["catalog"]) => app.skillhub.catalog(query).await,
        ("GET", ["details"]) => {
            app.skillhub
                .details(query.get("coordinate").context("缺少技能身份")?)
                .await
        }
        ("POST", ["prepare"]) => app.skillhub.prepare(app, &body).await,
        ("POST", ["install"]) => {
            let preview_id = body["preview_id"].as_str().context("请先读取技能包内容")?;
            let _gate = app.configuration_gate.acquire().await?;
            let record = app
                .store
                .entity("skillhub_preview", preview_id)?
                .context("技能预览已失效，请重新读取")?;
            ensure!(
                record["origin"] == app.skillhub.origin.as_str(),
                "SkillHub 来源已变化，请重新预览"
            );
            let workspace = body["workspace_id"].as_str();
            ensure!(
                body["workspace_id"].is_null() || workspace.is_some(),
                "安装范围无效"
            );
            if let Some(workspace) = workspace {
                ensure!(
                    app.store
                        .entity("project", workspace)?
                        .is_some_and(|p| p["closed"] != true),
                    "安装项目不存在或已关闭"
                );
            }
            let id = format!(
                "skillhub:{}",
                sha(&serde_json::to_vec(&json!([
                    record["item"]["coordinate"],
                    workspace
                ]))?)
            );
            if let Some(existing) = app.store.entity("skill", &id)? {
                ensure!(
                    existing["package_digest"] == record["package"]["digest"],
                    "已安装另一个版本，请先移除旧版；原内容与开关已保留"
                );
                crate::plugins::skill_resource(&app.data, &existing, &existing, None)?;
                verify_members(&existing)?;
                return Ok(json!({"id":id,"already_installed":true}));
            }
            let mut skill = record["skill"].clone();
            skill["id"] = json!(id);
            skill["source"] = json!("skillhub");
            skill["display_name"] = record["item"]["name"].clone();
            skill["version"] = record["item"]["version"].clone();
            skill["author"] = record["item"]["author"].clone();
            skill["coordinate"] = record["item"]["coordinate"].clone();
            skill["scope"] = json!(if workspace.is_some() {
                "project"
            } else {
                "global"
            });
            skill["workspace_id"] = json!(workspace);
            skill["removable"] = json!(true);
            skill["path"] = json!("skillhub:SKILL.md");
            skill["package"] = record["package"].clone();
            skill["package_digest"] = record["package"]["digest"].clone();
            skill["archive_sha256"] = record["archive_sha256"].clone();
            skill["installed_at"] = json!(crate::types::now());
            // Revalidate the entire snapshot before publishing the catalog record.
            crate::plugins::skill_resource(&app.data, &skill, &skill, None)?;
            verify_members(&skill)?;
            app.store.put("skill", &id, skill)?;
            Ok(json!({"id":id,"already_installed":false}))
        }
        _ => bail!("未知 SkillHub 操作"),
    }
}

pub fn resource(app: &Workbench, skill: &Value, resource: Option<&str>) -> Result<Value> {
    crate::plugins::skill_resource(&app.data, skill, skill, resource)
}

fn verify_members(skill: &Value) -> Result<()> {
    use std::{
        io::Read,
        path::{Component, Path},
    };
    let root = Path::new(
        skill["package"]["root"]
            .as_str()
            .context("技能包目录缺失")?,
    );
    for file in skill["package"]["files"]
        .as_array()
        .context("技能包索引缺失")?
    {
        let relative = Path::new(file["path"].as_str().context("技能包文件路径缺失")?);
        ensure!(
            relative
                .components()
                .all(|part| matches!(part, Component::Normal(_))),
            "技能包文件路径无效"
        );
        let mut path = root.to_path_buf();
        for part in relative.components() {
            path.push(part);
            ensure!(
                !std::fs::symlink_metadata(&path)?.is_symlink(),
                "技能包文件被链接替换"
            );
        }
        let size = file["size"]
            .as_u64()
            .filter(|n| *n <= 2_000_000)
            .context("技能包文件大小无效")?;
        let mut options = std::fs::OpenOptions::new();
        options.read(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.custom_flags(libc::O_NOFOLLOW);
        }
        let source = options.open(&path)?;
        ensure!(source.metadata()?.is_file(), "技能资源须为普通文件");
        let mut bytes = Vec::new();
        source.take(size + 1).read_to_end(&mut bytes)?;
        ensure!(
            bytes.len() as u64 == size
                && sha(&bytes) == file["sha256"]
                && path.canonicalize()? == path,
            "技能包文件已变化，原内容已保留"
        );
    }
    Ok(())
}

#[cfg(target_os = "macos")]
async fn system_https_proxy() -> Option<String> {
    let mut command = tokio::process::Command::new("/usr/sbin/scutil");
    command.arg("--proxy").kill_on_drop(true);
    let output = tokio::time::timeout(Duration::from_secs(1), command.output())
        .await
        .ok()?
        .ok()?;
    let output = String::from_utf8(output.stdout).ok()?;
    let fields = output
        .lines()
        .filter_map(|line| line.trim().split_once(" : "))
        .collect::<HashMap<_, _>>();
    if fields.get("HTTPSEnable") != Some(&"1") {
        return None;
    }
    let host = fields.get("HTTPSProxy")?;
    let port = fields.get("HTTPSPort")?.parse::<u16>().ok()?;
    let url = Url::parse(&format!("http://{host}:{port}")).ok()?;
    (url.host_str().is_some() && url.username().is_empty() && url.password().is_none())
        .then(|| url.to_string())
}

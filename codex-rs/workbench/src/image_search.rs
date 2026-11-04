//! Public Commons image discovery. The provider receives only the explicit query,
//! never model credentials; previews are immutable scoped attachments.
use crate::{Workbench, types::sha, workspace::Scope};
use anyhow::{Result, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde_json::{Value, json};
use std::sync::Arc;

fn safe_url(raw: &Value, host: &str) -> Option<String> {
    let url = url::Url::parse(raw.as_str()?).ok()?;
    (url.scheme() == "https"
        && url.host_str() == Some(host)
        && url.port().is_none()
        && url.username().is_empty()
        && url.password().is_none()
        && url.fragment().is_none()
        && url.as_str().len() <= 8192)
        .then(|| url.to_string())
}
fn plain(raw: &Value, limit: usize) -> String {
    scraper::Html::parse_fragment(raw.as_str().unwrap_or(""))
        .root_element()
        .text()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(limit)
        .collect()
}
fn parse(value: &Value, args: &Value) -> Result<Value> {
    ensure!(value.get("error").is_none(), "图片索引返回错误");
    let pages = value["query"]["pages"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    ensure!(pages.len() <= 50, "图片索引响应过大");
    let max = args["max_results"].as_u64().unwrap_or(8);
    ensure!((1..=8).contains(&max), "图片结果数量须为1–8");
    let mut pages = pages;
    pages.sort_by_key(|page| page["index"].as_u64().unwrap_or(u64::MAX));
    let mut seen = std::collections::HashSet::new();
    let mut results = Vec::new();
    for page in pages {
        let info = &page["imageinfo"][0];
        if !matches!(info["mime"].as_str(), Some("image/jpeg" | "image/png")) {
            continue;
        }
        let (Some(original), Some(preview), Some(source)) = (
            safe_url(&info["url"], "upload.wikimedia.org"),
            safe_url(&info["thumburl"], "upload.wikimedia.org"),
            safe_url(&info["descriptionurl"], "commons.wikimedia.org"),
        ) else {
            continue;
        };
        if !seen.insert(source.clone()) {
            continue;
        }
        let digest = sha(format!("{source}:{}", info["sha1"]).as_bytes());
        let meta = &info["extmetadata"];
        results.push(json!({"source_id":format!("image-{}",&digest[..20]),"title":plain(&page["title"],300),"url":original,"preview_url":preview,"source_url":source,"mime_type":info["mime"],"width":info["width"],"height":info["height"],"source_version":info["sha1"],"uploaded_at":info["timestamp"],"artist":plain(&meta["Artist"]["value"],500),"license":plain(&meta["LicenseShortName"]["value"],100),"license_url":safe_url(&meta["LicenseUrl"]["value"],"creativecommons.org"),"attribution_required":meta["AttributionRequired"]["value"],"untrusted":true}));
        if results.len() >= max as usize {
            break;
        }
    }
    Ok(
        json!({"provider":"Wikimedia Commons","coverage":"Commons JPEG/PNG files; not an index of the whole web","query":args["query"],"results":results,"retrieved_at":crate::types::now(),"untrusted":true}),
    )
}
async fn read(mut response: reqwest::Response, max: usize) -> Result<Vec<u8>> {
    response.error_for_status_ref()?;
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await? {
        ensure!(bytes.len() + chunk.len() <= max, "图片服务响应超过大小限制");
        bytes.extend_from_slice(&chunk);
    }
    Ok(bytes)
}
pub async fn search(args: &Value) -> Result<Value> {
    let query = args["query"]
        .as_str()
        .filter(|query| !query.trim().is_empty() && query.len() <= 2000)
        .ok_or_else(|| anyhow::anyhow!("搜索内容须为1–2000字节"))?;
    let max = args["max_results"].as_u64().unwrap_or(8);
    ensure!((1..=8).contains(&max), "图片结果数量须为1–8");
    let mut url = url::Url::parse("https://commons.wikimedia.org/w/api.php")?;
    url.query_pairs_mut().extend_pairs([
        ("action", "query"),
        ("format", "json"),
        ("formatversion", "2"),
        ("generator", "search"),
        ("gsrnamespace", "6"),
        ("gsrsearch", query),
        ("gsrlimit", "16"),
        ("prop", "imageinfo"),
        ("iiprop", "url|mime|size|sha1|timestamp|extmetadata"),
        ("iiurlwidth", "800"),
        (
            "iiextmetadatafilter",
            "Artist|LicenseShortName|LicenseUrl|AttributionRequired",
        ),
    ]);
    let client = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .user_agent(concat!(
            "NEXUS-Workbench/",
            env!("CARGO_PKG_VERSION"),
            " (explicit public-image search)"
        ))
        .timeout(std::time::Duration::from_secs(20))
        .build()?;
    let bytes = read(client.get(url).send().await?, 2_000_000).await?;
    parse(&serde_json::from_slice::<Value>(&bytes)?, args)
}
pub async fn handle(app: Arc<Workbench>, scope: &Scope, body: &Value) -> Result<Value> {
    let key = sha(format!(
        "{}:{}:{}",
        scope.project,
        scope.thread,
        scope.root.display()
    )
    .as_bytes());
    match body["action"].as_str() {
        Some("search") => {
            let result = search(body).await?;
            let current = Scope::resolve(&app, &scope.project, &scope.thread)?;
            ensure!(current.root == scope.root, "聊天工作目录已变化");
            app.store.put("image_search",&key,json!({"id":key,"root":scope.root,"workspace_id":scope.project,"thread_id":scope.thread,"result":result,"expires_at":(chrono::Utc::now()+chrono::Duration::minutes(30)).to_rfc3339()}))?;
            Ok(result)
        }
        Some("preview") => {
            let saved = app
                .store
                .entity("image_search", &key)?
                .ok_or_else(|| anyhow::anyhow!("请先检索图片"))?;
            let expires =
                chrono::DateTime::parse_from_rfc3339(saved["expires_at"].as_str().unwrap_or(""))?;
            ensure!(expires > chrono::Utc::now(), "图片检索已过期，请重新搜索");
            let item = saved["result"]["results"]
                .as_array()
                .and_then(|items| {
                    items
                        .iter()
                        .find(|item| item["source_id"] == body["source_id"])
                })
                .ok_or_else(|| anyhow::anyhow!("图片不属于当前聊天检索结果"))?;
            let url = safe_url(&item["preview_url"], "upload.wikimedia.org")
                .ok_or_else(|| anyhow::anyhow!("图片来源无效"))?;
            let client = reqwest::Client::builder()
                .no_proxy()
                .redirect(reqwest::redirect::Policy::none())
                .timeout(std::time::Duration::from_secs(20))
                .build()?;
            let bytes = read(client.get(url).send().await?, 2_000_000).await?;
            let format = image::guess_format(&bytes)?;
            ensure!(
                matches!(format, image::ImageFormat::Png | image::ImageFormat::Jpeg),
                "仅支持PNG/JPEG预览"
            );
            let current = Scope::resolve(&app, &scope.project, &scope.thread)?;
            ensure!(current.root == scope.root, "聊天工作目录已变化");
            let ext = if format == image::ImageFormat::Png {
                "png"
            } else {
                "jpg"
            };
            let created=crate::attachments::create(&app,scope,&json!({"files":[{"name":format!("commons-{}.{}",item["source_id"].as_str().unwrap_or("image"),ext),"data":STANDARD.encode(&bytes)}]})).await?;
            let mut preview = crate::attachments::preview(
                &app,
                scope,
                created["attachments"][0]["id"].as_str().unwrap_or(""),
            )?;
            preview["source"] = item.clone();
            preview["notice"] =
                json!("此附件冻结实际读取的800像素以内缩略图；请按来源页核对署名与许可。");
            Ok(preview)
        }
        _ => anyhow::bail!("图片检索动作无效"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn commons_metadata_is_scoped_safe_ranked_and_attributed() -> Result<()> {
        let item = json!({"index":2,"title":"File:Test","imageinfo":[{"url":"https://upload.wikimedia.org/test.jpg","thumburl":"https://upload.wikimedia.org/thumb.jpg","descriptionurl":"https://commons.wikimedia.org/wiki/File:Test","mime":"image/jpeg","sha1":"known-version","extmetadata":{"Artist":{"value":"<a href='javascript:bad'>Artist</a>"},"LicenseShortName":{"value":"CC BY 4.0"},"LicenseUrl":{"value":"https://creativecommons.org/licenses/by/4.0/"}}}]});
        let mut malicious = item.clone();
        malicious["imageinfo"][0]["thumburl"] =
            json!("https://upload.wikimedia.org.evil.invalid/pixel");
        let result = parse(
            &json!({"query":{"pages":[malicious,item.clone(),item]}}),
            &json!({"query":"test"}),
        )?;
        assert_eq!(result["results"].as_array().map(Vec::len), Some(1));
        assert_eq!(result["results"][0]["artist"], "Artist");
        assert_eq!(result["results"][0]["license"], "CC BY 4.0");
        assert!(parse(&json!({"error":{}}), &json!({"query":"test"})).is_err());
        assert!(parse(&json!({}), &json!({"max_results":100})).is_err());
        assert!(
            safe_url(
                &json!("https://user:secret@upload.wikimedia.org/a"),
                "upload.wikimedia.org"
            )
            .is_none()
        );
        Ok(())
    }
}

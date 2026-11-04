//! Explicit per-view network review; the opaque App never receives the host bridge.
use super::*;
fn origins(value: &Value, connect: bool) -> Result<Vec<String>> {
    if value.is_null() {
        return Ok(Vec::new());
    }
    let list = value
        .as_array()
        .filter(|a| a.len() <= 16)
        .ok_or_else(|| anyhow::anyhow!("App域名声明须为最多16项数组"))?;
    let mut result = Vec::new();
    for entry in list {
        let text = entry
            .as_str()
            .filter(|s| {
                s.len() <= 500
                    && !s.contains(['\'', '"', '<', '>', ';'])
                    && !s.chars().any(|c| c.is_whitespace() || c.is_control())
            })
            .ok_or_else(|| anyhow::anyhow!("App域名声明无效"))?;
        let wildcard = text.contains('*');
        let parse = if wildcard {
            ensure!(
                text.matches('*').count() == 1
                    && (text.starts_with("https://*.") || connect && text.starts_with("wss://*.")),
                "只支持明确HTTPS/WSS子域通配"
            );
            text.replacen("*.", "nexus-wildcard.", 1)
        } else {
            text.to_owned()
        };
        let url = url::Url::parse(&parse)?;
        if let Some(url::Host::Domain(host)) = url.host() {
            ensure!(
                host.len() <= 253
                    && host.split('.').all(|label| !label.is_empty()
                        && label.len() <= 63
                        && !label.starts_with('-')
                        && !label.ends_with('-')
                        && label
                            .bytes()
                            .all(|b| b.is_ascii_alphanumeric() || b == b'-')),
                "App域名须为规范DNS标签"
            );
        }
        let loopback = matches!(url.host_str(), Some("localhost" | "127.0.0.1" | "[::1]"));
        ensure!(
            (url.scheme() == "https"
                || connect && url.scheme() == "wss"
                || loopback && (url.scheme() == "http" || connect && url.scheme() == "ws"))
                && url.username().is_empty()
                && url.password().is_none()
                && url.query().is_none()
                && url.fragment().is_none()
                && url.path() == "/",
            "App域名须为规范HTTPS origin，连接可用WSS；本机服务可用HTTP/WS"
        );
        if wildcard {
            let host = url
                .host_str()
                .and_then(|h| h.strip_prefix("nexus-wildcard."))
                .ok_or_else(|| anyhow::anyhow!("通配域格式无效"))?;
            ensure!(
                host.parse::<std::net::IpAddr>().is_err()
                    && host != "localhost"
                    && !host.ends_with(".localhost")
                    && psl::domain_str(host).is_some()
                    && psl::suffix(host.as_bytes()).is_some_and(|s| s.is_known()),
                "禁止IP、loopback、公有后缀或未知后缀通配域"
            );
        }
        let mut origin = url.origin().ascii_serialization();
        if wildcard {
            origin = origin.replacen("nexus-wildcard.", "*.", 1);
        }
        ensure!(
            text.trim_end_matches('/') == origin,
            "App域名须使用规范origin"
        );
        if !result.contains(&origin) {
            result.push(origin)
        }
    }
    Ok(result)
}
pub(crate) fn permissions(resource: &Value) -> Result<Vec<String>> {
    let value = &resource["contents"][0]["_meta"]["ui"]["permissions"];
    if value.is_null() {
        return Ok(Vec::new());
    }
    let object = value
        .as_object()
        .ok_or_else(|| anyhow::anyhow!("App设备声明须为对象"))?;
    let mut permissions = Vec::new();
    for (name, value) in object {
        ensure!(
            matches!(
                name.as_str(),
                "camera" | "microphone" | "geolocation" | "clipboardWrite"
            ) && value == &json!({}),
            "仅支持标准设备能力的空对象声明"
        );
        permissions.push(name.clone());
    }
    permissions.sort();
    Ok(permissions)
}
pub fn declaration(resource: &Value) -> Result<Value> {
    let ui = &resource["contents"][0]["_meta"]["ui"];
    permissions(resource)?;
    let mut result = json!({});
    for field in [
        "connectDomains",
        "resourceDomains",
        "frameDomains",
        "baseUriDomains",
    ] {
        result[field] = json!(origins(&ui["csp"][field], field == "connectDomains")?);
    }
    Ok(result)
}
pub(crate) fn requested(item: &Value) -> Value {
    item.get("network_policy")
        .cloned()
        .unwrap_or(json!({"connectDomains":[],"resourceDomains":[],"frameDomains":[]}))
}
pub(crate) fn digest(item: &Value) -> String {
    crate::types::sha(
        json!([
            item["view_id"],
            crate::types::sha(item["html"].as_str().unwrap_or("").as_bytes()),
            requested(item),
            item["device_permissions"]
        ])
        .to_string()
        .as_bytes(),
    )
}
pub(crate) fn approved(item: &Value) -> bool {
    item["network_approval"]["view_id"] == item["view_id"]
        && item["network_approval"]["digest"] == digest(item)
        && item["network_approval"]["enabled"] == true
}
pub(crate) fn policy(item: &Value) -> Result<String> {
    let request = if approved(item) {
        requested(item)
    } else {
        json!({})
    };
    let resources = origins(&request["resourceDomains"], false)?.join(" ");
    let connects = origins(&request["connectDomains"], true)?.join(" ");
    let frames = origins(&request["frameDomains"], false)?.join(" ");
    let bases = origins(&request["baseUriDomains"], false)?.join(" ");
    Ok(format!(
        "default-src 'none'; script-src 'unsafe-inline' {resources}; style-src 'unsafe-inline' {resources}; img-src data: {resources}; font-src data: {resources}; media-src blob: data: {resources}; connect-src {}; frame-src blob: {frames}; object-src 'none'; form-action 'none'; base-uri {}",
        if connects.is_empty() {
            "'none'"
        } else {
            &connects
        },
        if bases.is_empty() { "'none'" } else { &bases }
    ))
}
pub fn network_policy(app: &Workbench, id: &str, body: &Value) -> Result<Value> {
    let item = bound(
        app,
        id,
        body["project_id"].as_str().unwrap_or(""),
        body["thread_id"].as_str().unwrap_or(""),
    )?;
    authority(app, &item)?;
    Ok(
        json!({"view_id":item["view_id"],"policy_digest":digest(&item),"requested":requested(&item),"approved":approved(&item),"requested_permissions":item["device_permissions"]}),
    )
}
pub fn approve_network(app: &Workbench, id: &str, body: &Value) -> Result<Value> {
    let mut item = bound(
        app,
        id,
        body["project_id"].as_str().unwrap_or(""),
        body["thread_id"].as_str().unwrap_or(""),
    )?;
    authority(app, &item)?;
    let expected = item.clone();
    ensure!(
        body["view_id"] == item["view_id"] && body["policy_digest"] == digest(&item),
        "App内容/域名已变化，请重新审核"
    );
    ensure!(
        body["enabled"].is_boolean() && (body["enabled"] == false || body["reviewed"] == true),
        "请审核App域名后再启用"
    );
    item["network_approval"] = json!({"view_id":item["view_id"],"digest":digest(&item),"enabled":body["enabled"],"at":crate::types::now()});
    ensure!(
        app.store.compare_and_put("mcp_app", id, &expected, &item)?,
        "App状态已变化，请重新审核"
    );
    super::devices::invalidate(app, id);
    network_policy(app, id, body)
}
/// Trusted proxy HTML and its exact response CSP. No credentials/tokens enter the frame.
pub fn proxy_html(app: &Workbench, id: &str, body: &Value) -> Result<(String, String)> {
    let item = bound(
        app,
        id,
        body["project_id"].as_str().unwrap_or(""),
        body["thread_id"].as_str().unwrap_or(""),
    )?;
    authority(app, &item)?;
    ensure!(
        item["status"] == "ready" && body["view_id"] == item["view_id"],
        "App视图已失效"
    );
    let csp = policy(&item)?;
    let csp_json = serde_json::to_string(&csp)?.replace('<', "\\u003c");
    let html = include_str!("network-proxy.html")
        .replace("__NEXUS_POLICY_JSON__", &csp_json)
        .replace("__NEXUS_META_POLICY__", &csp.replace('"', "&quot;"))
        .replace("__NEXUS_PERMISSIONS_JSON__", "[]")
        .replace("__NEXUS_DEVICE_ORIGIN_JSON__", "null")
        .replace("__NEXUS_FROZEN_HTML_JSON__", "null");
    Ok((html, csp))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn network_sources_include_wss_and_only_registrable_subdomain_wildcards() -> Result<()> {
        assert_eq!(
            origins(
                &json!([
                    "wss://stream.example.com",
                    "https://*.example.com",
                    "https://*.tenant.github.io"
                ]),
                true
            )?
            .len(),
            3
        );
        for value in [
            "https://*.com",
            "https://*.co.uk",
            "https://*.github.io",
            "https://*.localhost",
            "https://*.127.0.0.1",
            "https://*",
            "https://example.com/path",
            "https://user@example.com",
            "https://*.unknown-internal-suffix",
            "https://example.com;form-action",
        ] {
            assert!(origins(&json!([value]), true).is_err(), "{value}");
        }
        assert!(origins(&json!(["wss://stream.example.com"]), false).is_err());
        assert_eq!(
            origins(&json!(["ws://127.0.0.1:8765"]), true)?,
            vec!["ws://127.0.0.1:8765"]
        );
        let resource = json!({"contents":[{"_meta":{"ui":{"permissions":{"camera":{},"clipboardWrite":{}}}}}]});
        assert_eq!(permissions(&resource)?, vec!["camera", "clipboardWrite"]);
        assert!(
            permissions(&json!({"contents":[{"_meta":{"ui":{"permissions":{"camera":true}}}}]}))
                .is_err()
        );
        Ok(())
    }
}

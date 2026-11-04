//! Validation shared by the narrow remote OAuth callback relay. Destinations
//! come only from the native connector-owned authorization URL, never a request
//! supplied localhost URL. Callback codes and raw queries are not journal data.
use anyhow::{Result, ensure};
use std::collections::BTreeMap;
#[derive(Clone)]
pub struct Callback {
    pub target: url::Url,
    state: String,
    pub authorization_digest: String,
}
impl Callback {
    pub fn from_authorization(raw: &str) -> Result<Self> {
        ensure!(raw.len() <= 64_000, "OAuth授权地址过大");
        let authorization =
            url::Url::parse(raw).map_err(|_| anyhow::anyhow!("OAuth授权地址无效"))?;
        let local = matches!(
            authorization.host_str(),
            Some("127.0.0.1" | "localhost" | "[::1]")
        );
        ensure!(
            (authorization.scheme() == "https" || authorization.scheme() == "http" && local)
                && authorization.username().is_empty()
                && authorization.password().is_none()
                && authorization.fragment().is_none(),
            "OAuth授权地址不符合要求"
        );
        let values = authorization
            .query_pairs()
            .filter(|(key, _)| matches!(key.as_ref(), "redirect_uri" | "state"))
            .collect::<Vec<_>>();
        ensure!(
            values
                .iter()
                .filter(|(key, _)| key == "redirect_uri")
                .count()
                == 1
                && values.iter().filter(|(key, _)| key == "state").count() == 1,
            "OAuth回调或state缺失/重复"
        );
        let redirect = values
            .iter()
            .find(|(key, _)| key == "redirect_uri")
            .ok_or_else(|| anyhow::anyhow!("OAuth回调缺失"))?
            .1
            .as_ref();
        let target = url::Url::parse(redirect).map_err(|_| anyhow::anyhow!("OAuth原生回调无效"))?;
        let loopback = match target.host() {
            Some(url::Host::Ipv4(ip)) => ip == std::net::Ipv4Addr::LOCALHOST,
            Some(url::Host::Ipv6(ip)) => ip == std::net::Ipv6Addr::LOCALHOST,
            _ => false,
        };
        let path = target.path();
        let callback_path = path == "/callback"
            || path.strip_prefix("/callback/").is_some_and(|tail| {
                !tail.is_empty()
                    && tail.len() <= 200
                    && tail
                        .bytes()
                        .all(|value| value.is_ascii_alphanumeric() || b"-_".contains(&value))
            });
        ensure!(
            target.scheme() == "http"
                && loopback
                && target.port().is_some_and(|port| port >= 1024)
                && target.username().is_empty()
                && target.password().is_none()
                && target.query().is_none()
                && target.fragment().is_none()
                && callback_path
                && target.as_str() == redirect,
            "仅支持当前原生HTTP字面loopback OAuth回调"
        );
        let state = values
            .iter()
            .find(|(key, _)| key == "state")
            .ok_or_else(|| anyhow::anyhow!("OAuth state缺失"))?
            .1
            .to_string();
        ensure!(
            !state.is_empty()
                && state.len() <= 2048
                && !state
                    .chars()
                    .any(|value| value.is_control() || value.is_whitespace()),
            "OAuth state无效"
        );
        Ok(Self {
            target,
            state,
            authorization_digest: crate::types::sha(raw.as_bytes()),
        })
    }
    pub fn authority(&self) -> &str {
        &self.target[url::Position::BeforeHost..url::Position::AfterPort]
    }
    pub fn query_digest(&self, raw: &str) -> Result<String> {
        let values = parse_query(raw)?;
        ensure!(
            values.get("state") == Some(&self.state),
            "OAuth回调state不匹配"
        );
        Ok(crate::types::sha(
            serde_json::to_string(&values)?.as_bytes(),
        ))
    }
    pub fn with_query(&self, raw: &str) -> Result<url::Url> {
        self.query_digest(raw)?;
        let mut target = self.target.clone();
        target.set_query(Some(raw));
        Ok(target)
    }
}

fn parse_query(raw: &str) -> Result<BTreeMap<String, String>> {
    ensure!(
        !raw.is_empty()
            && raw.len() <= 16_384
            && !raw.chars().any(char::is_control)
            && !raw.contains('#'),
        "OAuth回调查询无效或过大"
    );
    let mut values = BTreeMap::new();
    for (key, value) in url::form_urlencoded::parse(raw.as_bytes()) {
        ensure!(
            matches!(
                key.as_ref(),
                "state" | "code" | "error" | "error_description" | "error_uri" | "iss" | "scope"
            ) && !value.chars().any(char::is_control)
                && value.len() <= 8192,
            "OAuth回调参数无效"
        );
        ensure!(
            values
                .insert(key.into_owned(), value.into_owned())
                .is_none(),
            "OAuth回调参数重复"
        );
    }
    ensure!(
        values
            .get("state")
            .is_some_and(|value| !value.is_empty() && value.len() <= 2048),
        "OAuth回调state无效"
    );
    ensure!(
        values.contains_key("code") ^ values.contains_key("error"),
        "OAuth回调须唯一code或error"
    );
    ensure!(
        values
            .get("code")
            .or_else(|| values.get("error"))
            .is_some_and(|value| !value.is_empty()),
        "OAuth回调结果缺失"
    );
    Ok(values)
}
/// Semantic identity for duplicate receipt lookup, including after the native
/// operation has finished and its authorization URL has been removed.
pub fn query_digest(raw: &str) -> Result<String> {
    Ok(crate::types::sha(
        serde_json::to_string(&parse_query(raw)?)?.as_bytes(),
    ))
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    fn authorization(redirect: &str) -> String {
        let mut url = url::Url::parse("https://provider.invalid/authorize").unwrap();
        url.query_pairs_mut()
            .append_pair("redirect_uri", redirect)
            .append_pair("state", "synthetic-state");
        url.to_string()
    }
    #[test]
    fn only_native_literal_loopback_callback_destinations_and_unique_states_are_accepted() {
        for redirect in [
            "http://127.0.0.1:43123/callback/token_123",
            "http://[::1]:43123/callback",
        ] {
            let callback = Callback::from_authorization(&authorization(redirect)).unwrap();
            assert_eq!(callback.target.as_str(), redirect);
            assert_eq!(
                callback
                    .with_query("code=secret&state=synthetic-state")
                    .unwrap()
                    .query(),
                Some("code=secret&state=synthetic-state")
            );
        }
        for redirect in [
            "http://localhost:43123/callback",
            "https://127.0.0.1:43123/callback",
            "http://127.0.0.1:80/callback",
            "http://127.0.0.2:43123/callback",
            "http://127.0.0.1:43123/private-api",
            "http://127.0.0.1:43123/callback/token?query=x",
            "http://user@127.0.0.1:43123/callback",
            "http://127.0.0.1:43123/callback#fragment",
            "http://127.0.0.1:43123/callback/%2fescape",
        ] {
            assert!(
                Callback::from_authorization(&authorization(redirect)).is_err(),
                "{redirect}"
            )
        }
        let raw = authorization("http://127.0.0.1:43123/callback");
        assert!(Callback::from_authorization(&(raw.clone() + "&state=second")).is_err());
        assert!(
            Callback::from_authorization(
                &(raw + "&redirect_uri=http%3A%2F%2F127.0.0.1%3A43123%2Fcallback")
            )
            .is_err()
        );
    }
    #[test]
    fn callback_identity_is_semantic_and_rejects_ambiguous_or_unbounded_secret_parameters() {
        let callback =
            Callback::from_authorization(&authorization("http://127.0.0.1:43123/callback"))
                .unwrap();
        let first = callback
            .query_digest("state=synthetic-state&code=secret-code")
            .unwrap();
        assert_eq!(
            first,
            callback
                .query_digest("code=secret-code&state=synthetic-state")
                .unwrap()
        );
        for raw in [
            "state=wrong&code=secret",
            "state=synthetic-state&state=synthetic-state&code=secret",
            "state=synthetic-state&code=secret&%63ode=secret",
            "state=synthetic-state&code=secret&error=",
            "state=synthetic-state&error=",
            "state=synthetic-state&code=%00secret",
            "state=synthetic-state&code=secret&arbitrary=1",
        ] {
            assert!(callback.query_digest(raw).is_err());
        }
        assert!(
            callback
                .query_digest(&format!("state=synthetic-state&code={}", "x".repeat(8193)))
                .is_err()
        );
        assert!(
            callback
                .query_digest(
                    "state=synthetic-state&error=access_denied&error_description=user+refused"
                )
                .is_ok()
        );
    }
}

use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::path::Path;

/// Operator-declared variants share the existing provider endpoint and secret.
/// Model names from a kernel/agent request must match this bounded catalog.
#[derive(Clone, Serialize, Deserialize)]
pub struct ModelVariant {
    pub model: String,
    #[serde(default)]
    pub reasoning_effort: Option<String>,
    #[serde(default)]
    pub context_tokens: Option<u64>,
    #[serde(default)]
    pub output_tokens: Option<u64>,
    #[serde(default)]
    pub supports_images: Option<bool>,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct ModelSettings {
    pub provider: String,
    pub model: String,
    pub base_url: Option<String>,
    #[serde(default)]
    pub api_key: String,
    #[serde(default = "protocol")]
    pub protocol: String,
    #[serde(default)]
    pub streaming: bool,
    #[serde(default)]
    pub stream_usage: bool,
    #[serde(default)]
    pub supports_images: bool,
    /// Omitted for providers that do not accept an explicit reasoning parameter.
    #[serde(default)]
    pub reasoning_effort: Option<String>,
    #[serde(default = "chat_output_tokens_field")]
    pub chat_output_tokens_field: String,
    #[serde(default = "context")]
    pub context_tokens: u64,
    #[serde(default = "output")]
    pub output_tokens: u64,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub variants: Vec<ModelVariant>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub agent_model_selection: bool,
}
// Serde's skip_serializing_if callback requires a reference.
#[allow(clippy::trivially_copy_pass_by_ref)]
fn is_false(value: &bool) -> bool {
    !*value
}
fn protocol() -> String {
    "chat".into()
}
fn chat_output_tokens_field() -> String {
    "max_tokens".into()
}
fn context() -> u64 {
    32000
}
fn output() -> u64 {
    8192
}
impl Default for ModelSettings {
    fn default() -> Self {
        Self {
            provider: "自定义模型".into(),
            model: String::new(),
            base_url: None,
            api_key: String::new(),
            protocol: protocol(),
            streaming: false,
            stream_usage: false,
            supports_images: false,
            reasoning_effort: None,
            chat_output_tokens_field: chat_output_tokens_field(),
            context_tokens: context(),
            output_tokens: output(),
            variants: Vec::new(),
            agent_model_selection: false,
        }
    }
}
impl ModelSettings {
    pub fn load(data: &Path) -> Result<Self> {
        let path = data.join("model-settings.json");
        if path.exists() {
            Ok(serde_json::from_slice(&std::fs::read(path)?)?)
        } else {
            Ok(Self::default())
        }
    }
    pub fn configured(&self) -> bool {
        !self.model.is_empty() && self.base_url.is_some()
    }
    pub fn public(&self) -> Value {
        json!({"provider":self.provider,"model":self.model,"base_url":self.base_url,"has_api_key":!self.api_key.is_empty(),"configured":self.configured(),"protocol":self.protocol,"streaming":self.streaming,"stream_usage":self.stream_usage,"supports_images":self.supports_images,"reasoning_effort":self.reasoning_effort,"chat_output_tokens_field":self.chat_output_tokens_field,"context_tokens":self.context_tokens,"output_tokens":self.output_tokens,"variants":self.variants,"agent_model_selection":self.agent_model_selection})
    }
    pub fn select(&self, name: Option<&str>) -> Result<Self> {
        let Some(name) = name.filter(|name| !name.is_empty()) else {
            return Ok(self.clone());
        };
        if name == self.model {
            return Ok(self.clone());
        }
        let variant = self
            .variants
            .iter()
            .find(|v| v.model == name)
            .ok_or_else(|| anyhow::anyhow!("模型未列入已配置目录：{name}"))?;
        let mut selected = self.clone();
        selected.model = variant.model.clone();
        selected.reasoning_effort = variant.reasoning_effort.clone();
        selected.context_tokens = variant.context_tokens.unwrap_or(self.context_tokens);
        selected.output_tokens = variant
            .output_tokens
            .unwrap_or(self.output_tokens)
            .min(selected.context_tokens - 1);
        selected.supports_images = variant.supports_images.unwrap_or(self.supports_images);
        // Resolve inherited caps against the configured default before rebasing
        // the catalog. A later agent selection must not inherit from this run's
        // previously selected variant instead.
        for candidate in &mut selected.variants {
            let context = candidate.context_tokens.unwrap_or(self.context_tokens);
            candidate.context_tokens = Some(context);
            candidate.output_tokens = Some(
                candidate
                    .output_tokens
                    .unwrap_or(self.output_tokens)
                    .min(context - 1),
            );
            candidate.supports_images =
                Some(candidate.supports_images.unwrap_or(self.supports_images));
        }
        // Preserve the former default in the selectable pool after switching.
        selected.variants.retain(|v| v.model != selected.model);
        selected.variants.push(ModelVariant {
            model: self.model.clone(),
            reasoning_effort: self.reasoning_effort.clone(),
            context_tokens: Some(self.context_tokens),
            output_tokens: Some(self.output_tokens),
            supports_images: Some(self.supports_images),
        });
        Ok(selected)
    }
    pub fn catalog(&self) -> Result<Vec<Self>> {
        std::iter::once(self.model.as_str())
            .chain(self.variants.iter().map(|v| v.model.as_str()))
            .map(|name| self.select(Some(name)))
            .collect()
    }
    /// Accept either an API root or the complete endpoint for this protocol.
    pub fn endpoint(&self) -> Result<String> {
        let base = self
            .base_url
            .as_deref()
            .ok_or_else(|| anyhow::anyhow!("请输入 API 地址"))?
            .trim()
            .trim_end_matches('/');
        let (suffix, other) = match self.protocol.as_str() {
            "chat" => ("/chat/completions", "/responses"),
            "responses" => ("/responses", "/chat/completions"),
            _ => anyhow::bail!("模型协议无效"),
        };
        ensure!(!base.ends_with(other), "完整 API 地址与所选模型协议不匹配");
        Ok(if base.ends_with(suffix) {
            base.into()
        } else {
            format!("{base}{suffix}")
        })
    }
    pub fn updated(&self, value: Value) -> Result<Self> {
        let mut next: Self = serde_json::from_value(value)?;
        next.model = next.model.trim().into();
        ensure!(
            !next.model.is_empty() && !next.model.chars().any(char::is_control),
            "模型名称无效"
        );
        if next.provider == "OpenAI" && next.base_url.is_none() {
            next.base_url = Some("https://api.openai.com/v1".into());
        }
        let raw = next
            .base_url
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("请输入 API 地址"))?
            .trim()
            .trim_end_matches('/');
        let url = url::Url::parse(raw)?;
        ensure!(
            matches!(url.scheme(), "http" | "https")
                && url.host_str().is_some()
                && url.username().is_empty()
                && url.password().is_none()
                && url.query().is_none()
                && url.fragment().is_none()
                && !raw.chars().any(char::is_whitespace),
            "API 地址不能包含凭据、查询或片段"
        );
        next.base_url = Some(raw.into());
        if next.api_key.is_empty() && self.base_url == next.base_url {
            next.api_key = self.api_key.clone();
        }
        ensure!(
            !next.api_key.chars().any(char::is_whitespace),
            "API Key 不能包含空白字符"
        );
        ensure!(
            matches!(next.protocol.as_str(), "chat" | "responses"),
            "模型协议无效"
        );
        if let Some(effort) = &next.reasoning_effort {
            ensure!(
                matches!(
                    effort.as_str(),
                    "none"
                        | "minimal"
                        | "low"
                        | "medium"
                        | "high"
                        | "xhigh"
                        | "max"
                        | "ultra"
                        | "persistent"
                ),
                "推理强度无效"
            );
        }
        ensure!(
            matches!(
                next.chat_output_tokens_field.as_str(),
                "max_tokens" | "max_completion_tokens"
            ),
            "Chat输出预算参数无效"
        );
        next.endpoint()?;
        ensure!(
            (8000..=2_000_000).contains(&next.context_tokens)
                && next.output_tokens >= 512
                && next.output_tokens < next.context_tokens,
            "上下文或输出上限无效"
        );
        ensure!(next.variants.len() <= 16, "附加模型最多16个");
        let mut names = std::collections::HashSet::from([next.model.clone()]);
        for variant in &mut next.variants {
            variant.model = variant.model.trim().into();
            ensure!(
                !variant.model.is_empty()
                    && variant.model.len() <= 200
                    && !variant.model.chars().any(char::is_control)
                    && names.insert(variant.model.clone()),
                "附加模型名称为空、重复或无效"
            );
            ensure!(
                variant.reasoning_effort.as_deref().is_none_or(|v| matches!(
                    v,
                    "none"
                        | "minimal"
                        | "low"
                        | "medium"
                        | "high"
                        | "xhigh"
                        | "max"
                        | "ultra"
                        | "persistent"
                )),
                "附加模型推理强度无效"
            );
            let context = variant.context_tokens.unwrap_or(next.context_tokens);
            let output = variant.output_tokens.unwrap_or(next.output_tokens);
            ensure!(
                (8000..=2_000_000).contains(&context) && output >= 512 && output < context,
                "附加模型上下文或输出上限无效"
            );
        }
        Ok(next)
    }
    pub fn save(&self, data: &Path) -> Result<()> {
        atomic_write(
            &data.join("model-settings.json"),
            &serde_json::to_vec_pretty(self)?,
            true,
        )
    }
}
pub fn atomic_write(path: &Path, bytes: &[u8], private: bool) -> Result<()> {
    use std::io::Write;
    let parent = path
        .parent()
        .ok_or_else(|| anyhow::anyhow!("文件没有父目录"))?;
    std::fs::create_dir_all(parent)?;
    let temporary = parent.join(format!(".tmp-{}", uuid::Uuid::new_v4()));
    let result = (|| -> Result<()> {
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(if private { 0o600 } else { 0o644 });
        }
        #[cfg(not(unix))]
        let _ = private;
        let mut file = options.open(&temporary)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        if !private && path.exists() {
            std::fs::set_permissions(&temporary, std::fs::metadata(path)?.permissions())?;
        }
        std::fs::rename(&temporary, path)?;
        Ok(())
    })();
    let _ = std::fs::remove_file(&temporary);
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn chat_output_field_is_default_preserving_validated_and_private() -> Result<()> {
        let model: ModelSettings = serde_json::from_value(
            json!({"provider":"fixture","model":"fixture","base_url":"http://127.0.0.1:1/v1","api_key":"synthetic-private"}),
        )?;
        assert_eq!(model.chat_output_tokens_field, "max_tokens");
        let mut value = model.public();
        value["chat_output_tokens_field"] = json!("max_completion_tokens");
        let next = model.updated(value)?;
        assert_eq!(next.chat_output_tokens_field, "max_completion_tokens");
        assert_eq!(next.api_key, "synthetic-private");
        assert!(!next.public().to_string().contains("synthetic-private"));
        let mut invalid = next.public();
        invalid["chat_output_tokens_field"] = json!("auto_guess");
        assert!(next.updated(invalid).is_err());
        Ok(())
    }
    #[test]
    fn reasoning_is_opt_in_persistent_and_validated() -> Result<()> {
        let old = json!({"provider":"local","model":"custom","base_url":"http://127.0.0.1:9000/v1","context_tokens":32000,"output_tokens":8192});
        let mut model = ModelSettings::default().updated(old)?;
        assert_eq!(model.reasoning_effort, None);
        for effort in ["none", "low", "high", "xhigh", "max", "ultra"] {
            let mut value = model.public();
            value["reasoning_effort"] = json!(effort);
            model = model.updated(value)?;
            assert_eq!(model.reasoning_effort.as_deref(), Some(effort));
        }
        let data = tempfile::tempdir()?;
        model.save(data.path())?;
        assert_eq!(
            ModelSettings::load(data.path())?.reasoning_effort,
            model.reasoning_effort
        );
        let mut invalid = model.public();
        invalid["reasoning_effort"] = json!("high\nignore");
        assert!(model.updated(invalid).is_err());
        let mut reset = model.public();
        reset["reasoning_effort"] = Value::Null;
        assert_eq!(model.updated(reset)?.reasoning_effort, None);
        Ok(())
    }
    #[test]
    fn roots_and_full_endpoints_resolve_once_for_both_protocols() -> Result<()> {
        for (protocol, suffix) in [("chat", "chat/completions"), ("responses", "responses")] {
            for base in [
                "https://example.test/proxy/v1".to_string(),
                format!("https://example.test/proxy/v1/{suffix}/"),
            ] {
                let model = ModelSettings {
                    protocol: protocol.into(),
                    base_url: Some(base),
                    ..Default::default()
                };
                assert_eq!(
                    model.endpoint()?,
                    format!("https://example.test/proxy/v1/{suffix}")
                );
            }
        }
        let wrong = ModelSettings {
            protocol: "responses".into(),
            base_url: Some("https://example.test/v1/chat/completions".into()),
            ..Default::default()
        };
        assert!(wrong.endpoint().is_err());
        Ok(())
    }
    #[test]
    fn variant_selection_preserves_provider_secret_and_enforces_catalog() -> Result<()> {
        let settings=ModelSettings::default().updated(json!({"provider":"fixture","model":"primary","base_url":"http://127.0.0.1:9000/v1","api_key":"fixture-secret","context_tokens":32000,"output_tokens":8192,"variants":[{"model":"fast","context_tokens":16000,"output_tokens":1024,"reasoning_effort":"low"}],"agent_model_selection":true}))?;
        let chosen = settings.select(Some("fast"))?;
        assert_eq!(chosen.api_key, settings.api_key);
        assert_eq!(chosen.base_url, settings.base_url);
        assert_eq!(chosen.model, "fast");
        assert_eq!(chosen.output_tokens, 1024);
        assert_eq!(chosen.select(Some("primary"))?.model, "primary");
        assert_eq!(chosen.catalog()?.len(), 2);
        assert!(settings.select(Some("unknown")).is_err());
        assert!(!settings.public().to_string().contains("fixture-secret"));
        let mut duplicate = settings.public();
        duplicate["variants"] = json!([{"model":"primary"}]);
        assert!(settings.updated(duplicate).is_err());
        let mut invalid = settings.public();
        invalid["variants"] = json!([{"model":"bad","context_tokens":8000,"output_tokens":9000}]);
        assert!(settings.updated(invalid).is_err());
        let mut pool = settings.public();
        pool["variants"] = json!([{"model":"fast","context_tokens":16000,"output_tokens":1024,"supports_images":true,"reasoning_effort":"low"},{"model":"inherited"}]);
        let original = settings.updated(pool)?;
        let direct = original.select(Some("inherited"))?;
        let via = original.select(Some("fast"))?.select(Some("inherited"))?;
        assert_eq!(
            (via.context_tokens, via.output_tokens, via.supports_images),
            (
                direct.context_tokens,
                direct.output_tokens,
                direct.supports_images
            )
        );
        Ok(())
    }
    #[test]
    fn local_models_need_no_account_and_keys_never_return() -> Result<()> {
        let s=ModelSettings::default().updated(json!({"provider":"local","model":"custom","base_url":"http://127.0.0.1:9000/v1","api_key":"secret","protocol":"chat","context_tokens":32000,"output_tokens":8192}))?;
        assert!(s.configured());
        assert!(!s.public().to_string().contains("secret"));
        let mut v = s.public();
        v["api_key"] = json!("");
        assert_eq!(s.updated(v)?.api_key, "secret");
        let mut v = s.public();
        v["base_url"] = json!("https://example.test/v1");
        assert!(s.updated(v)?.api_key.is_empty());
        Ok(())
    }
}

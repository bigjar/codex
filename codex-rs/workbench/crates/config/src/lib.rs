use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::path::Path;

/// Operator-declared variants share a provider endpoint and secret.
/// Model names from a kernel/agent request must match this bounded catalog.
#[derive(Clone, Serialize, Deserialize, PartialEq, Eq, Debug)]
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider_name: Option<String>,
}

/// A standalone model provider entry with its own endpoint, secret, protocol,
/// defaults, and enabled model list.
#[derive(Clone, Serialize, Deserialize, PartialEq, Eq, Debug)]
pub struct ModelProviderConfig {
    pub id: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preset: Option<String>,
    pub base_url: String,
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
    #[serde(default)]
    pub reasoning_effort: Option<String>,
    #[serde(default = "chat_output_tokens_field")]
    pub chat_output_tokens_field: String,
    #[serde(default = "context")]
    pub context_tokens: u64,
    #[serde(default = "output")]
    pub output_tokens: u64,
    #[serde(default)]
    pub models: Vec<ModelVariant>,
}

impl ModelProviderConfig {
    pub fn public(&self) -> Value {
        json!({
            "id": self.id,
            "name": self.name,
            "preset": self.preset,
            "base_url": self.base_url,
            "has_api_key": !self.api_key.is_empty(),
            "protocol": self.protocol,
            "streaming": self.streaming,
            "stream_usage": self.stream_usage,
            "supports_images": self.supports_images,
            "reasoning_effort": self.reasoning_effort,
            "chat_output_tokens_field": self.chat_output_tokens_field,
            "context_tokens": self.context_tokens,
            "output_tokens": self.output_tokens,
            "models": self.models,
        })
    }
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
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub providers: Vec<ModelProviderConfig>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_provider_id: Option<String>,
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
            providers: Vec::new(),
            default_provider_id: None,
        }
    }
}

pub fn validate_base_url(raw: &str) -> Result<String> {
    let trimmed = raw.trim().trim_end_matches('/');
    ensure!(!trimmed.is_empty(), "请输入 API 地址");
    let url = url::Url::parse(trimmed)?;
    ensure!(
        matches!(url.scheme(), "http" | "https")
            && url.host_str().is_some()
            && url.username().is_empty()
            && url.password().is_none()
            && url.query().is_none()
            && url.fragment().is_none()
            && !trimmed.chars().any(char::is_whitespace),
        "API 地址不能包含凭据、查询或片段"
    );
    Ok(trimmed.into())
}

pub fn resolve_endpoint(base_url: &str, protocol: &str) -> Result<String> {
    let base = validate_base_url(base_url)?;
    let (suffix, other) = match protocol {
        "chat" => ("/chat/completions", "/responses"),
        "responses" => ("/responses", "/chat/completions"),
        _ => anyhow::bail!("模型协议无效"),
    };
    ensure!(!base.ends_with(other), "完整 API 地址与所选模型协议不匹配");
    Ok(if base.ends_with(suffix) {
        base
    } else {
        format!("{base}{suffix}")
    })
}

pub fn models_list_endpoint(base_url: &str) -> Result<String> {
    let base = validate_base_url(base_url)?;
    let root = base
        .strip_suffix("/chat/completions")
        .or_else(|| base.strip_suffix("/responses"))
        .unwrap_or(&base);
    Ok(if root.ends_with("/models") {
        root.into()
    } else {
        format!("{root}/models")
    })
}

fn is_valid_reasoning_effort(effort: &str) -> bool {
    matches!(
        effort,
        "none" | "minimal" | "low" | "medium" | "high" | "xhigh" | "max" | "ultra" | "persistent"
    )
}

fn is_valid_provider_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
}

fn project_variants_for_provider_pool(
    providers: &[ModelProviderConfig],
    active_provider_id: &str,
    active_model: &str,
) -> Vec<ModelVariant> {
    let mut result = Vec::new();
    let mut seen_plain = std::collections::HashSet::from([active_model.to_string()]);
    for provider in providers {
        for variant in &provider.models {
            if provider.id == active_provider_id && variant.model == active_model {
                continue;
            }
            let context = variant.context_tokens.unwrap_or(provider.context_tokens);
            let output = variant
                .output_tokens
                .unwrap_or(provider.output_tokens)
                .min(context.saturating_sub(1));
            let key = if seen_plain.insert(variant.model.clone()) {
                variant.model.clone()
            } else {
                format!("{}::{}", provider.id, variant.model)
            };
            result.push(ModelVariant {
                model: key,
                reasoning_effort: variant
                    .reasoning_effort
                    .clone()
                    .or_else(|| provider.reasoning_effort.clone()),
                context_tokens: Some(context),
                output_tokens: Some(output),
                supports_images: Some(variant.supports_images.unwrap_or(provider.supports_images)),
                provider_id: Some(provider.id.clone()),
                provider_name: Some(provider.name.clone()),
            });
        }
    }
    result
}

fn materialize_from_provider(
    providers: &[ModelProviderConfig],
    provider: &ModelProviderConfig,
    variant: &ModelVariant,
    agent_model_selection: bool,
) -> ModelSettings {
    let context_tokens = variant.context_tokens.unwrap_or(provider.context_tokens);
    let output_tokens = variant
        .output_tokens
        .unwrap_or(provider.output_tokens)
        .min(context_tokens.saturating_sub(1));
    let variants = project_variants_for_provider_pool(providers, &provider.id, &variant.model);
    ModelSettings {
        provider: provider.name.clone(),
        model: variant.model.clone(),
        base_url: Some(provider.base_url.clone()),
        api_key: provider.api_key.clone(),
        protocol: provider.protocol.clone(),
        streaming: provider.streaming,
        stream_usage: provider.stream_usage,
        supports_images: variant.supports_images.unwrap_or(provider.supports_images),
        reasoning_effort: variant
            .reasoning_effort
            .clone()
            .or_else(|| provider.reasoning_effort.clone()),
        chat_output_tokens_field: provider.chat_output_tokens_field.clone(),
        context_tokens,
        output_tokens,
        variants,
        agent_model_selection,
        providers: providers.to_vec(),
        default_provider_id: Some(provider.id.clone()),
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
    pub fn effective_providers(&self) -> Vec<ModelProviderConfig> {
        if !self.providers.is_empty() {
            return self.providers.clone();
        }
        if !self.configured() {
            return Vec::new();
        }
        let mut models = vec![ModelVariant {
            model: self.model.clone(),
            reasoning_effort: self.reasoning_effort.clone(),
            context_tokens: Some(self.context_tokens),
            output_tokens: Some(self.output_tokens),
            supports_images: Some(self.supports_images),
            provider_id: None,
            provider_name: None,
        }];
        for variant in &self.variants {
            models.push(ModelVariant {
                model: variant.model.clone(),
                reasoning_effort: variant.reasoning_effort.clone(),
                context_tokens: variant.context_tokens,
                output_tokens: variant.output_tokens,
                supports_images: variant.supports_images,
                provider_id: None,
                provider_name: None,
            });
        }
        vec![ModelProviderConfig {
            id: self
                .default_provider_id
                .clone()
                .unwrap_or_else(|| "default".into()),
            name: self.provider.clone(),
            preset: (self.provider == "OpenAI").then(|| "openai".into()),
            base_url: self.base_url.clone().unwrap_or_default(),
            api_key: self.api_key.clone(),
            protocol: self.protocol.clone(),
            streaming: self.streaming,
            stream_usage: self.stream_usage,
            supports_images: self.supports_images,
            reasoning_effort: self.reasoning_effort.clone(),
            chat_output_tokens_field: self.chat_output_tokens_field.clone(),
            context_tokens: self.context_tokens,
            output_tokens: self.output_tokens,
            models,
        }]
    }

    pub fn resolve_stored_api_key(&self, provider_id: Option<&str>, base_url: &str) -> String {
        let target = base_url.trim().trim_end_matches('/');
        if target.is_empty() {
            return String::new();
        }
        if let Some(pid) = provider_id.filter(|v| !v.is_empty()) {
            for provider in self.effective_providers() {
                if provider.id == pid && provider.base_url.trim().trim_end_matches('/') == target {
                    return provider.api_key;
                }
            }
            return String::new();
        }
        if self
            .base_url
            .as_deref()
            .map(|url| url.trim().trim_end_matches('/'))
            == Some(target)
        {
            return self.api_key.clone();
        }
        String::new()
    }

    pub fn public(&self) -> Value {
        let providers: Vec<Value> = self
            .effective_providers()
            .iter()
            .map(ModelProviderConfig::public)
            .collect();
        let default_provider_id = self
            .default_provider_id
            .clone()
            .or_else(|| self.configured().then(|| "default".into()));
        json!({
            "provider": self.provider,
            "model": self.model,
            "base_url": self.base_url,
            "has_api_key": !self.api_key.is_empty(),
            "configured": self.configured(),
            "protocol": self.protocol,
            "streaming": self.streaming,
            "stream_usage": self.stream_usage,
            "supports_images": self.supports_images,
            "reasoning_effort": self.reasoning_effort,
            "chat_output_tokens_field": self.chat_output_tokens_field,
            "context_tokens": self.context_tokens,
            "output_tokens": self.output_tokens,
            "variants": self.variants,
            "agent_model_selection": self.agent_model_selection,
            "default_provider_id": default_provider_id,
            "providers": providers,
        })
    }
    pub fn select(&self, name: Option<&str>) -> Result<Self> {
        let Some(name) = name.filter(|name| !name.is_empty()) else {
            return Ok(self.clone());
        };
        if name == self.model {
            return Ok(self.clone());
        }
        if !self.providers.is_empty() {
            if let Some((pid, model_name)) = name.split_once("::")
                && let Some(provider) = self.providers.iter().find(|p| p.id == pid)
                && let Some(variant) = provider.models.iter().find(|m| m.model == model_name)
            {
                return Ok(materialize_from_provider(
                    &self.providers,
                    provider,
                    variant,
                    self.agent_model_selection,
                ));
            }
            if let Some(default_id) = self.default_provider_id.as_deref()
                && let Some(provider) = self.providers.iter().find(|p| p.id == default_id)
                && let Some(variant) = provider.models.iter().find(|m| m.model == name)
            {
                return Ok(materialize_from_provider(
                    &self.providers,
                    provider,
                    variant,
                    self.agent_model_selection,
                ));
            }
            for provider in &self.providers {
                if let Some(variant) = provider.models.iter().find(|m| m.model == name) {
                    return Ok(materialize_from_provider(
                        &self.providers,
                        provider,
                        variant,
                        self.agent_model_selection,
                    ));
                }
            }
            anyhow::bail!("模型未列入已配置目录：{name}");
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
            provider_id: None,
            provider_name: None,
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
            .ok_or_else(|| anyhow::anyhow!("请输入 API 地址"))?;
        resolve_endpoint(base, &self.protocol)
    }

    fn updated_multi_provider(&self, value: Value) -> Result<Self> {
        #[derive(Deserialize)]
        struct MultiProviderPayload {
            providers: Vec<ModelProviderConfig>,
            #[serde(default)]
            default_provider_id: Option<String>,
            #[serde(default)]
            default_model: Option<String>,
            #[serde(default)]
            agent_model_selection: bool,
        }

        let payload: MultiProviderPayload = serde_json::from_value(value)?;
        ensure!(
            !payload.providers.is_empty() && payload.providers.len() <= 16,
            "请至少配置 1 个、最多 16 个模型供应商"
        );

        let existing_providers = self.effective_providers();
        let mut seen_ids = std::collections::HashSet::new();
        let mut validated = Vec::with_capacity(payload.providers.len());
        let mut total_models = 0usize;

        for mut provider in payload.providers {
            provider.id = provider.id.trim().into();
            ensure!(
                is_valid_provider_id(&provider.id) && seen_ids.insert(provider.id.clone()),
                "供应商标识为空、重复或无效"
            );
            provider.name = provider.name.trim().into();
            ensure!(
                !provider.name.is_empty()
                    && provider.name.len() <= 80
                    && !provider.name.chars().any(char::is_control),
                "供应商名称无效"
            );
            if provider.preset.as_deref() == Some("openai") && provider.base_url.trim().is_empty() {
                provider.base_url = "https://api.openai.com/v1".into();
            }
            provider.base_url = validate_base_url(&provider.base_url)?;
            ensure!(
                matches!(provider.protocol.as_str(), "chat" | "responses"),
                "模型协议无效"
            );
            resolve_endpoint(&provider.base_url, &provider.protocol)?;

            if provider.api_key.is_empty() {
                if let Some(prev) = existing_providers.iter().find(|p| p.id == provider.id)
                    && prev.base_url.trim_end_matches('/') == provider.base_url
                {
                    provider.api_key = prev.api_key.clone();
                } else if existing_providers.len() == 1
                    && provider.id == "default"
                    && self.base_url.as_deref().map(|u| u.trim_end_matches('/'))
                        == Some(provider.base_url.as_str())
                {
                    provider.api_key = self.api_key.clone();
                }
            }
            ensure!(
                !provider.api_key.chars().any(char::is_whitespace),
                "API Key 不能包含空白字符"
            );
            if let Some(effort) = &provider.reasoning_effort {
                ensure!(is_valid_reasoning_effort(effort), "推理强度无效");
            }
            ensure!(
                matches!(
                    provider.chat_output_tokens_field.as_str(),
                    "max_tokens" | "max_completion_tokens"
                ),
                "Chat输出预算参数无效"
            );
            ensure!(
                (8000..=2_000_000).contains(&provider.context_tokens)
                    && provider.output_tokens >= 512
                    && provider.output_tokens < provider.context_tokens,
                "上下文或输出上限无效"
            );
            ensure!(
                !provider.models.is_empty() && provider.models.len() <= 32,
                "每个供应商需至少配置 1 个、最多 32 个模型"
            );

            let mut seen_models = std::collections::HashSet::new();
            for variant in &mut provider.models {
                variant.model = variant.model.trim().into();
                ensure!(
                    !variant.model.is_empty()
                        && variant.model.len() <= 200
                        && !variant.model.chars().any(char::is_control)
                        && !variant.model.contains("::")
                        && seen_models.insert(variant.model.clone()),
                    "模型名称为空、重复或无效"
                );
                ensure!(
                    variant
                        .reasoning_effort
                        .as_deref()
                        .is_none_or(is_valid_reasoning_effort),
                    "模型推理强度无效"
                );
                let context = variant.context_tokens.unwrap_or(provider.context_tokens);
                let output = variant.output_tokens.unwrap_or(provider.output_tokens);
                ensure!(
                    (8000..=2_000_000).contains(&context) && output >= 512 && output < context,
                    "模型上下文或输出上限无效"
                );
                variant.provider_id = None;
                variant.provider_name = None;
            }
            total_models += provider.models.len();
            ensure!(total_models <= 64, "全部供应商合计最多配置 64 个模型");
            validated.push(provider);
        }

        let default_provider = payload
            .default_provider_id
            .as_deref()
            .and_then(|id| validated.iter().find(|p| p.id == id))
            .unwrap_or(&validated[0]);
        let default_variant = payload
            .default_model
            .as_deref()
            .and_then(|name| default_provider.models.iter().find(|m| m.model == name))
            .unwrap_or(&default_provider.models[0]);

        Ok(materialize_from_provider(
            &validated,
            default_provider,
            default_variant,
            payload.agent_model_selection,
        ))
    }

    pub fn updated(&self, value: Value) -> Result<Self> {
        if value.get("multi_provider").and_then(Value::as_bool) == Some(true) {
            return self.updated_multi_provider(value);
        }
        let mut next: Self = serde_json::from_value(value)?;
        // Legacy single-provider payloads always manage the primary endpoint directly;
        // avoid stale `providers` arrays carried over from `GET /api/model-settings` spreads.
        next.providers.clear();
        next.default_provider_id = None;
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
            .as_deref()
            .ok_or_else(|| anyhow::anyhow!("请输入 API 地址"))?;
        let normalized = validate_base_url(raw)?;
        next.base_url = Some(normalized);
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
            ensure!(is_valid_reasoning_effort(effort), "推理强度无效");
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
            variant.provider_id = None;
            variant.provider_name = None;
            ensure!(
                !variant.model.is_empty()
                    && variant.model.len() <= 200
                    && !variant.model.chars().any(char::is_control)
                    && names.insert(variant.model.clone()),
                "附加模型名称为空、重复或无效"
            );
            ensure!(
                variant
                    .reasoning_effort
                    .as_deref()
                    .is_none_or(is_valid_reasoning_effort),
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

    #[test]
    fn multi_provider_selects_per_provider_credentials_and_preserves_secrets() -> Result<()> {
        let initial = ModelSettings::default().updated(json!({
            "multi_provider": true,
            "default_provider_id": "openai",
            "default_model": "gpt-5.4",
            "agent_model_selection": true,
            "providers": [
                {
                    "id": "openai",
                    "name": "OpenAI",
                    "preset": "openai",
                    "base_url": "https://api.openai.com/v1",
                    "api_key": "sk-openai-secret",
                    "protocol": "responses",
                    "streaming": true,
                    "supports_images": true,
                    "context_tokens": 128000,
                    "output_tokens": 16384,
                    "models": [
                        {"model": "gpt-5.4", "reasoning_effort": "high"},
                        {"model": "gpt-5.4-mini", "reasoning_effort": "low"}
                    ]
                },
                {
                    "id": "ollama",
                    "name": "本地 Ollama",
                    "preset": "ollama",
                    "base_url": "http://127.0.0.1:11434/v1",
                    "api_key": "",
                    "protocol": "chat",
                    "streaming": true,
                    "supports_images": false,
                    "context_tokens": 32000,
                    "output_tokens": 8192,
                    "models": [
                        {"model": "qwen3-coder"},
                        {"model": "gpt-5.4", "supports_images": false}
                    ]
                }
            ]
        }))?;

        assert_eq!(initial.provider, "OpenAI");
        assert_eq!(initial.model, "gpt-5.4");
        assert_eq!(initial.api_key, "sk-openai-secret");
        assert_eq!(initial.protocol, "responses");
        assert!(!initial.public().to_string().contains("sk-openai-secret"));
        assert_eq!(initial.providers.len(), 2);
        assert_eq!(initial.variants.len(), 3);
        assert!(
            initial
                .variants
                .iter()
                .any(|v| v.model == "ollama::gpt-5.4" && v.provider_id.as_deref() == Some("ollama"))
        );

        let local = initial.select(Some("qwen3-coder"))?;
        assert_eq!(local.provider, "本地 Ollama");
        assert_eq!(local.base_url.as_deref(), Some("http://127.0.0.1:11434/v1"));
        assert_eq!(local.api_key, "");
        assert_eq!(local.protocol, "chat");
        assert!(!local.supports_images);

        let disambiguated = initial.select(Some("ollama::gpt-5.4"))?;
        assert_eq!(disambiguated.provider, "本地 Ollama");
        assert_eq!(disambiguated.model, "gpt-5.4");
        assert_eq!(disambiguated.api_key, "");

        // Updating without resending api_key preserves secret for unchanged URL,
        // and clears secret if base_url changes.
        let mut next_payload = initial.public();
        next_payload["multi_provider"] = json!(true);
        next_payload["default_provider_id"] = json!("ollama");
        next_payload["default_model"] = json!("qwen3-coder");
        let updated = initial.updated(next_payload)?;
        assert_eq!(updated.model, "qwen3-coder");
        assert_eq!(
            updated.select(Some("gpt-5.4-mini"))?.api_key,
            "sk-openai-secret"
        );
        assert_eq!(
            updated.resolve_stored_api_key(Some("openai"), "https://api.openai.com/v1"),
            "sk-openai-secret"
        );
        assert_eq!(
            updated.resolve_stored_api_key(Some("openai"), "https://evil.invalid/v1"),
            ""
        );

        let mut moved_url = initial.public();
        moved_url["multi_provider"] = json!(true);
        moved_url["providers"][0]["base_url"] = json!("https://other-gateway.invalid/v1");
        let cleared = initial.updated(moved_url)?;
        assert_eq!(cleared.api_key, "");

        assert_eq!(
            models_list_endpoint("https://api.openai.com/v1/responses")?,
            "https://api.openai.com/v1/models"
        );
        assert_eq!(
            models_list_endpoint("http://127.0.0.1:11434/v1")?,
            "http://127.0.0.1:11434/v1/models"
        );
        Ok(())
    }
}

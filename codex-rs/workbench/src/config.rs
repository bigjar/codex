use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::path::Path;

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
    #[serde(default = "context")]
    pub context_tokens: u64,
    #[serde(default = "output")]
    pub output_tokens: u64,
}
fn protocol() -> String {
    "chat".into()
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
            context_tokens: context(),
            output_tokens: output(),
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
        json!({"provider":self.provider,"model":self.model,"base_url":self.base_url,"has_api_key":!self.api_key.is_empty(),"configured":self.configured(),"protocol":self.protocol,"streaming":self.streaming,"stream_usage":self.stream_usage,"context_tokens":self.context_tokens,"output_tokens":self.output_tokens})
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
        ensure!(
            (8000..=2_000_000).contains(&next.context_tokens)
                && next.output_tokens >= 512
                && next.output_tokens < next.context_tokens,
            "上下文或输出上限无效"
        );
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

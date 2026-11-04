use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "kebab-case")]
pub enum Permission {
    ReadOnly,
    #[default]
    WorkspaceWrite,
    FullAccess,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum ExecutionMode {
    Native,
    #[default]
    Ptc,
}
fn default_workspace() -> String {
    "default".into()
}
fn default_seconds() -> u64 {
    0
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RunOperation {
    Compact,
    McpApp {
        app_id: String,
        action_id: String,
        name: String,
        arguments: Value,
        fingerprint: String,
    },
    McpAppContext {
        app_id: String,
        action_id: String,
        method: String,
        params: Value,
        fingerprint: String,
    },
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RunRequest {
    /// Optional reviewed-scope fence; absent preserves existing clients.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected_workspace: Option<String>,
    /// Optional reviewed project-directory grant/identity fence, not a default.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected_project_fingerprint: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub operation: Option<RunOperation>,
    #[serde(default)]
    pub client_request_id: Option<String>,
    pub prompt: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub attachments: Vec<crate::attachments::AttachmentRef>,
    pub thread_id: String,
    #[serde(default)]
    pub permission_mode: Permission,
    #[serde(default)]
    pub full_access_approved: bool,
    #[serde(default)]
    pub execution_mode: ExecutionMode,
    #[serde(default = "default_workspace")]
    pub workspace_id: String,
    #[serde(default)]
    pub isolation: String,
    #[serde(default)]
    pub budget_tokens: Option<u64>,
    #[serde(default = "default_seconds")]
    pub budget_seconds: u64,
    #[serde(default)]
    pub review: bool,
    #[serde(default)]
    pub acceptance: Vec<Value>,
    #[serde(default)]
    pub workspace: String,
    #[serde(default)]
    pub workspace_source: String,
    #[serde(default)]
    pub role: Option<String>,
}
impl RunRequest {
    pub fn validate(&self) -> anyhow::Result<()> {
        anyhow::ensure!(
            self.expected_project_fingerprint
                .as_ref()
                .is_none_or(|value| {
                    value.len() == 64 && value.bytes().all(|byte| byte.is_ascii_hexdigit())
                }),
            "项目授权指纹无效"
        );
        anyhow::ensure!(
            self.role.is_none(),
            "旧版子任务入口已移除，请使用 Codex 内置多智能体工具"
        );
        anyhow::ensure!(
            self.client_request_id
                .as_ref()
                .is_none_or(|id| valid_id(id)),
            "请求标识无效"
        );
        anyhow::ensure!(
            (!self.prompt.trim().is_empty() || !self.attachments.is_empty())
                && self.prompt.len() <= 240_000,
            "请输入有效的任务内容"
        );
        crate::attachments::validate_refs(&self.attachments)?;
        anyhow::ensure!(
            !self.thread_id.is_empty()
                && self.thread_id.len() <= 100
                && self
                    .thread_id
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || "-_".contains(c)),
            "会话标识无效"
        );
        anyhow::ensure!(
            self.permission_mode != Permission::FullAccess || self.full_access_approved,
            "完全访问需要明确确认"
        );
        anyhow::ensure!(
            self.budget_tokens.is_none_or(|n| n >= 1000),
            "预算至少 1000 tokens"
        );
        anyhow::ensure!(self.acceptance.len() <= 30, "预算或验收配置无效");
        anyhow::ensure!(
            self.isolation.is_empty() || self.isolation == "shared" || self.isolation == "worktree",
            "隔离模式无效"
        );
        Ok(())
    }
}

pub fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 100
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "-_".contains(c))
}

pub fn now() -> String {
    chrono::Utc::now().to_rfc3339()
}
pub fn id(prefix: &str) -> String {
    format!("{prefix}-{}", uuid::Uuid::new_v4().simple())
}
pub fn sha(text: &[u8]) -> String {
    use sha2::Digest;
    format!("{:x}", sha2::Sha256::digest(text))
}

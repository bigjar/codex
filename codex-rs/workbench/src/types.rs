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
    1800
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RunRequest {
    pub prompt: String,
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
            !self.prompt.trim().is_empty() && self.prompt.len() <= 240_000,
            "请输入有效的任务内容"
        );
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
        anyhow::ensure!(
            self.budget_seconds > 0 && self.acceptance.len() <= 30,
            "预算或验收配置无效"
        );
        anyhow::ensure!(
            self.isolation.is_empty() || self.isolation == "shared" || self.isolation == "worktree",
            "隔离模式无效"
        );
        Ok(())
    }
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

//! Shared domain request/identity primitives and typed API contracts for the workbench workspace.

pub mod contracts;

use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashSet;
use ts_rs::TS;

pub const MAX_ATTACHMENT_FILES: usize = 5;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, TS)]
#[serde(deny_unknown_fields)]
pub struct AttachmentRef {
    pub id: String,
}

pub fn validate_attachment_refs(refs: &[AttachmentRef]) -> Result<()> {
    ensure!(refs.len() <= MAX_ATTACHMENT_FILES, "附件最多5个");
    let mut seen = HashSet::new();
    for r in refs {
        ensure!(valid_id(&r.id) && seen.insert(&r.id), "附件标识无效或重复");
    }
    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default, TS)]
#[serde(rename_all = "kebab-case")]
pub enum Permission {
    ReadOnly,
    #[default]
    WorkspaceWrite,
    FullAccess,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default, TS)]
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
    pub attachments: Vec<AttachmentRef>,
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
    pub fn validate(&self) -> Result<()> {
        ensure!(
            self.expected_project_fingerprint
                .as_ref()
                .is_none_or(|value| {
                    value.len() == 64 && value.bytes().all(|byte| byte.is_ascii_hexdigit())
                }),
            "项目授权指纹无效"
        );
        ensure!(
            self.role.is_none(),
            "旧版子任务入口已移除，请使用 Codex 内置多智能体工具"
        );
        ensure!(
            self.client_request_id
                .as_ref()
                .is_none_or(|id| valid_id(id)),
            "请求标识无效"
        );
        ensure!(
            (!self.prompt.trim().is_empty() || !self.attachments.is_empty())
                && self.prompt.len() <= 240_000,
            "请输入有效的任务内容"
        );
        validate_attachment_refs(&self.attachments)?;
        ensure!(
            !self.thread_id.is_empty()
                && self.thread_id.len() <= 100
                && self
                    .thread_id
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || "-_".contains(c)),
            "会话标识无效"
        );
        ensure!(
            self.permission_mode != Permission::FullAccess || self.full_access_approved,
            "完全访问需要明确确认"
        );
        ensure!(
            self.budget_tokens.is_none_or(|n| n >= 1000),
            "预算至少 1000 tokens"
        );
        ensure!(self.acceptance.len() <= 30, "预算或验收配置无效");
        ensure!(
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

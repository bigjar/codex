//! NEXUS-owned configuration for the official memory read extension.
//! Project facts (`memory` entities) intentionally keep their existing contract.
use crate::Workbench;
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MemoryVersion {
    #[default]
    V1,
    V2,
}
impl MemoryVersion {
    pub fn directory(self) -> &'static str {
        match self {
            Self::V1 => "memories",
            Self::V2 => "memories_v2",
        }
    }
}
fn yes() -> bool {
    true
}
fn worker_tokens() -> u64 {
    100_000
}
fn worker_seconds() -> u64 {
    600
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct MemorySettings {
    pub enabled: bool,
    #[serde(default = "yes")]
    pub use_memories: bool,
    pub generate_memories: bool,
    pub version: MemoryVersion,
    #[serde(default = "yes")]
    pub dedicated_tools: bool,
    #[serde(default = "yes")]
    pub disable_on_external_context: bool,
    pub extract_model: Option<String>,
    pub consolidation_model: Option<String>,
    #[serde(default = "worker_tokens")]
    pub budget_tokens: u64,
    #[serde(default = "worker_seconds")]
    pub budget_seconds: u64,
}
impl Default for MemorySettings {
    fn default() -> Self {
        Self {
            enabled: false,
            use_memories: true,
            generate_memories: false,
            version: MemoryVersion::V1,
            dedicated_tools: true,
            disable_on_external_context: true,
            extract_model: None,
            consolidation_model: None,
            budget_tokens: worker_tokens(),
            budget_seconds: worker_seconds(),
        }
    }
}
impl MemorySettings {
    pub fn validate(&self) -> Result<()> {
        ensure!(
            (1000..=2_000_000).contains(&self.budget_tokens)
                && (10..=3600).contains(&self.budget_seconds),
            "记忆后台预算无效"
        );
        for model in [&self.extract_model, &self.consolidation_model]
            .into_iter()
            .flatten()
        {
            ensure!(
                !model.trim().is_empty()
                    && model.len() <= 200
                    && !model.chars().any(char::is_control),
                "记忆模型名称无效"
            );
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ChatPreferences {
    pub use_memories: Option<bool>,
    pub generate_memories: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChatBinding {
    pub use_memories: bool,
    pub version: MemoryVersion,
    #[serde(default)]
    pub generate_memories: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EffectiveMemory {
    pub enabled: bool,
    pub use_memories: bool,
    pub generate_memories: bool,
    pub version: MemoryVersion,
    pub dedicated_tools: bool,
    pub disable_on_external_context: bool,
    pub dual_write: bool,
}

pub fn settings(app: &Workbench) -> Result<MemorySettings> {
    let settings = app
        .store
        .entity("config", "local_memory")?
        .map(serde_json::from_value::<MemorySettings>)
        .transpose()?
        .unwrap_or_default();
    settings.validate()?;
    Ok(settings)
}

pub fn binding(app: &Workbench, thread: &str) -> Result<ChatBinding> {
    if let Some(saved) = app.store.entity("local_memory_binding", thread)? {
        return Ok(serde_json::from_value(saved)?);
    }
    let settings = settings(app)?;
    let preferences = app
        .store
        .entity("local_memory_preferences", thread)?
        .map(serde_json::from_value::<ChatPreferences>)
        .transpose()?
        .unwrap_or_default();
    Ok(ChatBinding {
        use_memories: preferences.use_memories.unwrap_or(settings.use_memories),
        version: settings.version,
        generate_memories: preferences
            .generate_memories
            .unwrap_or(settings.generate_memories),
    })
}

pub fn effective(app: &Workbench, binding: &ChatBinding) -> Result<EffectiveMemory> {
    let settings = settings(app)?;
    Ok(EffectiveMemory {
        enabled: settings.enabled,
        use_memories: settings.enabled && binding.use_memories,
        generate_memories: binding.generate_memories,
        version: binding.version,
        dedicated_tools: settings.dedicated_tools,
        disable_on_external_context: settings.disable_on_external_context,
        dual_write: false,
    })
}

fn reject_symlink(path: &Path) -> Result<()> {
    match std::fs::symlink_metadata(path) {
        Ok(metadata) => ensure!(
            !metadata.is_symlink(),
            "本地记忆路径不能为符号链接：{}",
            path.display()
        ),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(error.into()),
    }
    Ok(())
}

/// Check the roots the official summary reader doesn't itself validate. Inner
/// retrieval paths remain subject to the official backend's scoped-path checks.
pub fn isolated_home(app: &Workbench, version: MemoryVersion) -> Result<PathBuf> {
    let home = app.data.join("kernel-home");
    reject_symlink(&home)?;
    std::fs::create_dir_all(&home)?;
    ensure!(
        home.canonicalize()?.starts_with(&app.data),
        "内核数据目录越界"
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&home, std::fs::Permissions::from_mode(0o700))?;
    }
    // Config/credentials/state must not be redirected into another Codex home.
    for entry in std::fs::read_dir(&home)? {
        reject_symlink(&entry?.path())?;
    }
    let root = home.join(version.directory());
    reject_symlink(&root)?;
    reject_symlink(&root.join("memory_summary.md"))?;
    Ok(home)
}

fn read_state(home: &Path, enabled: bool, version: MemoryVersion) -> Result<&'static str> {
    if !enabled {
        return Ok("disabled");
    }
    Ok(
        match std::fs::read_to_string(home.join(version.directory()).join("memory_summary.md")) {
            Ok(text) if !text.trim().is_empty() => "ready",
            Ok(_) => "empty",
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => "empty",
            Err(error) => return Err(error.into()),
        },
    )
}

pub fn read_home(app: &Workbench, effective: &EffectiveMemory) -> Result<PathBuf> {
    let home = isolated_home(app, effective.version)?;
    read_state(&home, effective.use_memories, effective.version)?;
    Ok(home)
}

pub fn save_settings(app: &Workbench, settings: MemorySettings) -> Result<Value> {
    settings.validate()?;
    let home = isolated_home(app, settings.version)?;
    // A failed probe must not leave a settings write behind while reporting failure.
    read_state(
        &home,
        settings.enabled && settings.use_memories,
        settings.version,
    )?;
    app.store
        .put("config", "local_memory", serde_json::to_value(settings)?)?;
    view(app, None)
}

pub fn save_preferences(
    app: &Workbench,
    thread: &str,
    preferences: ChatPreferences,
) -> Result<Value> {
    let settings = settings(app)?;
    let home = isolated_home(app, settings.version)?;
    read_state(
        &home,
        settings.enabled && preferences.use_memories.unwrap_or(settings.use_memories),
        settings.version,
    )?;
    app.store.put(
        "local_memory_preferences",
        thread,
        serde_json::to_value(preferences)?,
    )?;
    view(app, Some(thread))
}

pub fn view(app: &Workbench, thread: Option<&str>) -> Result<Value> {
    let settings = settings(app)?;
    let bound = match thread {
        Some(thread) => binding(app, thread)?,
        None => ChatBinding {
            use_memories: settings.use_memories,
            version: settings.version,
            generate_memories: settings.generate_memories,
        },
    };
    let effective = effective(app, &bound)?;
    let home = isolated_home(app, effective.version)?;
    let read_state = read_state(&home, effective.use_memories, effective.version)?;
    let mut locked = thread
        .map(|thread| app.store.entity("local_memory_binding", thread))
        .transpose()?
        .flatten()
        .is_some();
    if let Some(thread) = thread {
        locked |= !app.store.runs(Some(thread))?.is_empty();
    }
    Ok(json!({
        "settings":settings,"effective":effective,"read_state":read_state,
        "stage":"background-learning","source":{"kind":"custom","name":"nexus"},
        "home":home,"scope":"nexus-home","project_facts":"preserved",
        "chat":thread.map(|thread| json!({"id":thread,"use_memories":bound.use_memories,
            "version":bound.version,"generate_memories":bound.generate_memories,"locked":locked}))
    }))
}

/// A chat's extraction eligibility can be disabled by official external-context
/// pollution independently of its saved preference.
pub async fn current_view(app: &Workbench, thread: &str) -> Result<Value> {
    let value = view(app, Some(thread))?;
    #[cfg(feature = "app-server")]
    return crate::runtime::memory::with_generation_state(app, thread, value).await;
    #[cfg(not(feature = "app-server"))]
    Ok(value)
}

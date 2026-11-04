//! Official discovery/parsing, with Workbench's source inventory and authorization.
mod filesystem;

use crate::Workbench;
use anyhow::Result;
use codex_config::{ConfigLayerEntry, ConfigLayerSource, ConfigLayerStack};
use codex_skills_extension::{HostSkillsLoadInput, HostSkillsService};
use codex_utils_absolute_path::AbsolutePathBuf;
use serde_json::{Value, json};
use std::sync::Arc;

pub const MAX_CONTENT_BYTES: usize = 240_000;
const PROJECT_ROOTS: [&str; 3] = [".agents/skills", ".codex/skills", "skills"];

#[derive(Default)]
pub struct Catalog {
    pub skills: Vec<Value>,
    pub errors: Vec<Value>,
}

pub async fn local_catalog(app: &Workbench, workspace: &str) -> Result<Catalog> {
    let root = app
        .store
        .entity("project", workspace)?
        .and_then(|p| p["path"].as_str().map(std::path::PathBuf::from))
        .unwrap_or_else(|| app.default_workspace.clone())
        .canonicalize()?;
    let cwd = AbsolutePathBuf::from_absolute_path(&root)?;
    // Build only inventory layers, never load the user's CLI config/credentials or
    // ancestor projects. Same-precedence project layers are visited high to low.
    let mut layers = Vec::new();
    for directory in PROJECT_ROOTS.iter().rev() {
        let folder = cwd
            .join(directory)
            .parent()
            .ok_or_else(|| anyhow::anyhow!("技能目录缺少父目录"))?;
        layers.push(ConfigLayerEntry::new(
            ConfigLayerSource::Project {
                dot_codex_folder: folder,
            },
            toml::Value::Table(Default::default()),
        ));
    }
    layers.push(ConfigLayerEntry::new(
        ConfigLayerSource::SessionFlags,
        toml::from_str("project_root_markers = []\n[skills.bundled]\nenabled = false")?,
    ));
    let stack = ConfigLayerStack::new(layers, Default::default(), Default::default())?;
    let service = HostSkillsService::new(
        AbsolutePathBuf::from_absolute_path(app.data.join("kernel-home"))?,
        false,
    );
    let input = HostSkillsLoadInput::new(cwd, Vec::new(), stack);
    let snapshot = service
        .for_request()
        .snapshot_for_cwd(
            &input,
            true,
            Some(Arc::new(filesystem::ProjectFiles::new(root.clone()))),
        )
        .await;
    let mut catalog = Catalog::default();
    for error in &snapshot.outcome().errors {
        catalog
            .errors
            .push(json!({"path":error.path,"error":error.message}));
    }
    // Preserve the existing local:name identity and root precedence even though
    // the official catalog permits several same-name skills at different paths.
    let mut loaded = snapshot.outcome().skills.iter().collect::<Vec<_>>();
    loaded.sort_by_key(|skill| {
        let path = skill.path_to_skills_md.to_abs_path().ok();
        let rank = PROJECT_ROOTS
            .iter()
            .position(|directory| {
                path.as_ref()
                    .is_some_and(|p| p.as_path().starts_with(root.join(directory)))
            })
            .unwrap_or(PROJECT_ROOTS.len());
        (rank, skill.name.clone(), path)
    });
    for skill in loaded {
        let id = format!("local:{}", skill.name);
        if catalog.skills.iter().any(|s| s["id"] == id) {
            continue;
        }
        let path = skill.path_to_skills_md.to_abs_path()?;
        let content = match snapshot.read_skill_text(skill).await {
            Ok(content) => content,
            Err(error) => {
                catalog
                    .errors
                    .push(json!({"path":path,"error":error.to_string()}));
                continue;
            }
        };
        let enabled = app
            .store
            .entity("skill_state", &format!("{workspace}:{id}"))?
            .is_none_or(|v| v != false);
        catalog.skills.push(
            json!({"id":id,"name":skill.name,"description":skill.description,
            "short_description":skill.short_description,"path":path,"source":"local",
            "scope":"project","workspace_id":workspace,"enabled":enabled,
            "parent_enabled":true,"removable":false,"content":content}),
        );
    }
    Ok(catalog)
}

pub fn metadata(content: &str, fallback: &str) -> Result<(String, String)> {
    // Old imports and declarative bundles may be plain Markdown. Keep that
    // representation; frontmatter-bearing imports use the official parser.
    if content
        .lines()
        .next()
        .is_none_or(|line| line.trim() != "---")
    {
        return Ok((
            fallback.into(),
            content
                .lines()
                .find(|line| !line.is_empty())
                .unwrap_or("")
                .chars()
                .take(500)
                .collect(),
        ));
    }
    let parsed = codex_skills::parse_skill_frontmatter_metadata(content, || fallback.into())?;
    // Keep the imported catalog's existing prompt/display size ceiling.
    Ok((parsed.name, parsed.description.chars().take(500).collect()))
}

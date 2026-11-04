//! Official catalog/selection/injection; the authenticated parent owns resources.
use super::child::Callback;
use codex_skills_extension::catalog::{
    SkillAuthority, SkillCatalog, SkillCatalogEntry, SkillPackageId, SkillProviderError,
    SkillReadResult, SkillResourceId, SkillSearchResult, SkillSourceKind,
};
use codex_skills_extension::provider::{
    SkillListQuery, SkillProvider, SkillProviderFuture, SkillReadRequest, SkillSearchRequest,
};
use codex_skills_extension::{SkillProviderSource, SkillProviders, SkillsExtensionConfig};
use serde_json::json;
use std::sync::Arc;

struct Resources(Callback);
fn authority() -> SkillAuthority {
    SkillAuthority::new(SkillSourceKind::custom("workbench"), "current-run")
}
impl SkillProvider for Resources {
    fn list(&self, query: SkillListQuery) -> SkillProviderFuture<'_, SkillCatalog> {
        Box::pin(async move {
            let value = self
                .0
                .request("skill_list", json!({"turn_id":query.turn_id}))
                .await
                .map_err(|e| SkillProviderError::new(e.to_string()))?;
            let mut catalog = SkillCatalog::default();
            for item in value["skills"].as_array().into_iter().flatten() {
                let id = item["id"]
                    .as_str()
                    .ok_or_else(|| SkillProviderError::new("技能身份无效"))?;
                // Opaque resources remain bound to the turn and captured host identity.
                let package = format!("workbench/{id}");
                let resource = format!("skill://{package}/{}/SKILL.md", query.turn_id);
                catalog.push_entry(SkillCatalogEntry::new(
                    SkillPackageId(package),
                    authority(),
                    item["name"].as_str().unwrap_or(id),
                    item["description"].as_str().unwrap_or(""),
                    SkillResourceId::new(resource),
                ));
            }
            Ok(catalog)
        })
    }
    fn read<'a>(
        &'a self,
        request: SkillReadRequest<'a>,
    ) -> SkillProviderFuture<'a, SkillReadResult> {
        Box::pin(async move {
            if request.authority != authority() {
                return Err(SkillProviderError::new("技能资源来源不符"));
            }
            let id = request
                .package
                .0
                .strip_prefix("workbench/")
                .ok_or_else(|| SkillProviderError::new("技能资源身份无效"))?;
            let prefix = format!("skill://{}/", request.package.0);
            let (turn, resource) = request
                .resource
                .as_str()
                .strip_prefix(&prefix)
                .and_then(|s| s.split_once('/'))
                .filter(|(turn, resource)| !turn.is_empty() && !resource.is_empty())
                .ok_or_else(|| SkillProviderError::new("技能资源不在当前包"))?;
            let value = self
                .0
                .request(
                    "skill_read",
                    if resource == "SKILL.md" {
                        json!({"name":id,"turn_id":turn})
                    } else {
                        json!({"name":id,"turn_id":turn,"resource":resource})
                    },
                )
                .await
                .map_err(|e| SkillProviderError::new(e.to_string()))?;
            let contents = value["content"]
                .as_str()
                .ok_or_else(|| SkillProviderError::new("技能正文缺失"))?;
            Ok(SkillReadResult {
                resource: request.resource,
                contents: contents.into(),
            })
        })
    }
    fn search(&self, _: SkillSearchRequest) -> SkillProviderFuture<'_, SkillSearchResult> {
        Box::pin(async {
            Err(SkillProviderError::new(
                "技能引用文件通过当前项目只读工具访问",
            ))
        })
    }
}
pub(super) fn install(
    registry: &mut codex_extension_api::ExtensionRegistryBuilder<codex_core_api::Config>,
    callback: Callback,
) {
    codex_skills_extension::install_with_providers(
        registry,
        SkillProviders::new().with_provider(SkillProviderSource::new(
            SkillSourceKind::custom("workbench"),
            "workbench",
            Arc::new(Resources(callback)),
        )),
        |_| SkillsExtensionConfig {
            include_instructions: true,
            max_context_tokens: None,
            bundled_skills_enabled: false,
            cloud_skill_enabled: false,
            shadow_selection_enabled: false,
        },
    );
}

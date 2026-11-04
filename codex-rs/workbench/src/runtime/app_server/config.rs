use crate::config::ModelSettings;
use crate::local_memory::EffectiveMemory;
use serde_json::{Value, json};

pub(super) fn loader_overrides() -> codex_config::LoaderOverrides {
    codex_config::LoaderOverrides {
        ignore_project_config: true,
        ..Default::default()
    }
}

pub(super) fn overrides(
    model: &ModelSettings,
    memory: &EffectiveMemory,
    home: &std::path::Path,
    address: &str,
    run_id: &str,
) -> Vec<(String, toml::Value)> {
    let mut overrides = vec![
        (
            "model_provider".into(),
            toml::Value::String("workbench".into()),
        ),
        (
            "model_providers.workbench.name".into(),
            toml::Value::String("Workbench own provider".into()),
        ),
        (
            "model_providers.workbench.base_url".into(),
            toml::Value::String(format!("http://{address}/gateway/{run_id}/")),
        ),
        (
            "model_providers.workbench.requires_openai_auth".into(),
            toml::Value::Boolean(false),
        ),
        (
            "model_providers.workbench.wire_api".into(),
            toml::Value::String("responses".into()),
        ),
        (
            "model_providers.workbench.supports_websockets".into(),
            toml::Value::Boolean(false),
        ),
        (
            "model_providers.workbench.capabilities.remote_compaction".into(),
            toml::Value::String("unsupported".into()),
        ),
        ("web_search".into(), toml::Value::String("disabled".into())),
        ("features.multi_agent".into(), toml::Value::Boolean(true)),
        (
            "features.default_mode_request_user_input".into(),
            toml::Value::Boolean(true),
        ),
        (
            "tools.update_plan.enabled".into(),
            toml::Value::Boolean(true),
        ),
        (
            "tools.experimental_request_user_input.enabled".into(),
            toml::Value::Boolean(true),
        ),
        ("features.multi_agent_v2".into(), toml::Value::Boolean(true)),
        (
            "features.multi_agent_v2_dynamic_tools".into(),
            toml::Value::Boolean(true),
        ),
        ("analytics.enabled".into(), toml::Value::Boolean(false)),
        (
            "sqlite_home".into(),
            toml::Value::String(home.to_string_lossy().into()),
        ),
        (
            "features.memories".into(),
            toml::Value::Boolean(memory.enabled),
        ),
        (
            "memories.use_memories".into(),
            toml::Value::Boolean(memory.use_memories),
        ),
        (
            "memories.generate_memories".into(),
            toml::Value::Boolean(memory.generate_memories),
        ),
        (
            "memories.version".into(),
            toml::Value::String(
                match memory.version {
                    crate::local_memory::MemoryVersion::V1 => "v1",
                    crate::local_memory::MemoryVersion::V2 => "v2",
                }
                .into(),
            ),
        ),
        ("memories.dual_write".into(), toml::Value::Boolean(false)),
        (
            "memories.dedicated_tools".into(),
            toml::Value::Boolean(memory.dedicated_tools),
        ),
        (
            "memories.disable_on_external_context".into(),
            toml::Value::Boolean(memory.disable_on_external_context),
        ),
        (
            "model_context_window".into(),
            toml::Value::Integer(model.context_tokens as i64),
        ),
    ];
    if let Some(effort) = &model.reasoning_effort {
        overrides.push((
            "model_reasoning_effort".into(),
            toml::Value::String(effort.clone()),
        ));
    }
    if model.agent_model_selection {
        // Otherwise the kernel inherits the parent's explicit window even when
        // selecting a different model from our per-model catalog.
        overrides.push((
            "features.subagent_default_context_limits".into(),
            toml::Value::Boolean(true),
        ));
    }
    overrides
}

pub(super) fn model_info(model: &ModelSettings) -> anyhow::Result<Value> {
    let mut info = serde_json::to_value(codex_models_manager::model_info::model_info_from_slug(
        &model.model,
    ))?;
    info["context_window"] = json!(model.context_tokens);
    info["max_context_window"] = json!(model.context_tokens);
    info["tool_mode"] = json!("direct");
    info["use_responses_lite"] = json!(false);
    info["input_modalities"] = if model.supports_images {
        json!(["text", "image"])
    } else {
        json!(["text"])
    };
    info["supports_search_tool"] = json!(false);
    info["supports_reasoning_summary_parameter"] = json!(false);
    // This is a user-configured provider catalog, not OpenAI capability discovery.
    // The explicit host opt-in allows agents to choose validated effort values;
    // provider acceptance remains subject to its actual API/capability check.
    let efforts: Vec<&str> = if model.agent_model_selection {
        vec![
            "none",
            "minimal",
            "low",
            "medium",
            "high",
            "xhigh",
            "max",
            "ultra",
            "persistent",
        ]
    } else {
        model.reasoning_effort.as_deref().into_iter().collect()
    };
    info["supported_reasoning_levels"] = json!(efforts.iter().map(|effort|json!({"effort":effort,"description":"当前供应商的显式宿主配置；真实接口兼容性需检查"})).collect::<Vec<_>>());
    info["default_reasoning_level"] = json!(model.reasoning_effort);
    info["used_fallback_model_metadata"] = json!(false);
    info["upgrade"] = serde_json::Value::Null;
    Ok(info)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn agent_catalog_windows_replace_parent_overrides_only_after_opt_in() -> anyhow::Result<()> {
        let memory = EffectiveMemory {
            enabled: false,
            use_memories: false,
            generate_memories: false,
            version: crate::local_memory::MemoryVersion::V1,
            dedicated_tools: false,
            disable_on_external_context: true,
            dual_write: false,
        };
        let mut model=ModelSettings::default().updated(json!({"provider":"fixture","model":"large","base_url":"http://127.0.0.1:9/v1","context_tokens":32000,"output_tokens":8192,"variants":[{"model":"small","context_tokens":8000,"output_tokens":512}]}))?;
        let key = "features.subagent_default_context_limits";
        assert!(
            !overrides(
                &model,
                &memory,
                std::path::Path::new("/unused"),
                "127.0.0.1:1",
                "run"
            )
            .iter()
            .any(|(name, _)| name == key)
        );
        model.agent_model_selection = true;
        assert!(
            overrides(
                &model,
                &memory,
                std::path::Path::new("/unused"),
                "127.0.0.1:1",
                "run"
            )
            .iter()
            .any(|(name, value)| name == key && *value == toml::Value::Boolean(true))
        );
        assert_eq!(model_info(&model)?["context_window"], 32000);
        assert_eq!(
            model_info(&model.select(Some("small"))?)?["context_window"],
            8000
        );
        Ok(())
    }
}

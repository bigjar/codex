//! One feedback turn on the original thread when an edited program is about to
//! finish without the evidence required to settle its outstanding checks.
use super::RunContext;
use crate::{deliveries, types::Permission};
use serde_json::{Value, json};
use std::{path::Path, sync::Arc};

fn is_source(path: &str) -> bool {
    let path = Path::new(path);
    const EXTENSIONS: &[&str] = &[
        "rs", "go", "py", "js", "mjs", "cjs", "jsx", "ts", "tsx", "mts", "cts", "c", "h", "cpp",
        "hpp", "cc", "cs", "java", "kt", "kts", "swift", "rb", "php", "sh", "bash", "zsh", "ps1",
        "sql", "html", "css", "vue", "svelte", "scala", "lua", "dart",
    ];
    path.extension()
        .and_then(|v| v.to_str())
        .is_some_and(|ext| EXTENSIONS.contains(&ext))
        || matches!(
            path.file_name().and_then(|v| v.to_str()),
            Some("Makefile" | "Dockerfile")
        )
}

pub(super) async fn feedback(ctx: &Arc<RunContext>) -> Option<String> {
    if ctx.request.operation.is_some()
        || ctx.request.permission_mode == Permission::ReadOnly
        || ctx.cancel.is_cancelled()
        || ctx.remaining_time().is_some_and(|t| t.is_zero())
        || !ctx.budget.lock().ok().is_some_and(|b| {
            !b.user_cancelled
                && !b.main_request_denied
                && b.limit
                    .is_none_or(|limit| b.used.saturating_add(b.reserved) < limit)
        })
    {
        return None;
    }
    let progress = ctx.progress.lock().await.clone();
    // Preserve normal completion for analyses and tasks with no failed or
    // invalidated check. Unknown side effects require reconciliation by the user.
    if !progress.unknown.is_empty()
        || (progress.failures.is_empty()
            && !progress.changed_after_delivery_check
            && !progress
                .delivery_check
                .as_ref()
                .is_some_and(std::collections::BTreeMap::is_empty))
    {
        return None;
    }
    let delivery = deliveries::preview(ctx).await;
    if delivery["limited"] != false {
        return None;
    }
    let paths: Vec<_> = delivery["files"]
        .as_array()?
        .iter()
        .filter_map(|file| file["path"].as_str())
        .collect();
    let source_paths: Vec<_> = paths
        .iter()
        .copied()
        .filter(|path| is_source(path))
        .collect();
    if source_paths.is_empty() {
        return None;
    }
    let owns_source = |raw: &str| {
        let p = Path::new(raw);
        let path = p.strip_prefix(&ctx.root).unwrap_or(p);
        source_paths.iter().any(|source| path == Path::new(source))
    };
    if !progress.files.iter().any(|p| owns_source(p)) {
        // Shell writes have no typed path. A prior file-specific check binds
        // those files to this run even after a later command invalidates it.
        let calls = ctx.app.store.delivery_calls(&ctx.rid).ok()?;
        if !calls.iter().any(|c| {
            c["check"]["paths"]
                .as_array()
                .is_some_and(|paths| paths.iter().filter_map(Value::as_str).any(owns_source))
        }) {
            return None;
        }
    }
    let verification = &delivery["verification"];
    let covered = verification["covers_changes"] == true;
    let failed = super::unresolved_required(&progress, &delivery);
    if covered && failed.is_empty() {
        return None;
    }
    let lookup = &failed[..failed.len().min(8)];
    let calls: Vec<_> = if lookup.is_empty() {
        Vec::new()
    } else {
        ctx.app
            .store
            .blocked_delivery_calls(&ctx.rid, lookup)
            .unwrap_or_default()
            .into_iter()
            .map(|c| c["id"].clone())
            .collect()
    };
    let examples: Vec<_> = paths
        .iter()
        .take(12)
        .map(|p| p.chars().take(240).collect::<String>())
        .collect();
    Some(format!(
        "宿主请求一次最终代码验收。继续遵守用户原要求；用户要求跳过的操作不要执行。当前证据：{}。路径与调用编号仅供定位。\n\
         若有必要检查未通过，查看原调用，选择已有授权的可重复本地检查，验证同一要求并保留原断言。不重放生成、安装、发布、后台或已拒绝的操作。仅清理本轮创建且可确认的一次性验证文件，保留其他文件。\n\
         对最终变更运行能验证实际行为的检查，调用 run_command 时在 delivery_check.paths 中列出最终交付文件，按真实预期提供 expected_stdout 或 expected_last_line。已有有效回执时只处理剩余检查。环境或权限仍有阻塞时，请直接说明未验证项。完成验收后直接答复。",
        json!({"changed_file_count":paths.len(),"changed_files_sample":examples,
            "receipt_covers_final_changes":covered,"required_failures":failed.len(),"failed_call_ids_sample":calls})
    ))
}

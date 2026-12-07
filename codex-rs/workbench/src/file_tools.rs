//! File tool contracts and edit history over host-authorized execution.
use crate::{
    execution::files::Files, policy::safe_path, runtime::RunContext, types::Permission,
    workspace::project_roots,
};
use anyhow::{Result, ensure};
use serde_json::{Value, json};
use std::sync::Arc;

const TEXT_WINDOW_BYTES: usize = 240_000;

fn display_path(ctx: &RunContext, path: &std::path::Path) -> Result<String> {
    project_roots::display(&ctx.app, &ctx.request.workspace_id, &ctx.root, path).or_else(|error| {
        if ctx.request.permission_mode == Permission::FullAccess
            || crate::workspace::project_roots::tool_path(ctx, &path.to_string_lossy()).is_ok()
        {
            Ok(path.to_string_lossy().into_owned())
        } else {
            Err(error)
        }
    })
}

pub(crate) async fn execute(ctx: Arc<RunContext>, name: &str, args: Value) -> Result<Value> {
    if matches!(name, "list_files" | "glob" | "search_files" | "grep")
        && args["path"].as_str().is_none_or(|p| p == ".")
    {
        let roots = project_roots::scoped(&ctx.app, &ctx.request.workspace_id, &ctx.root)?;
        if roots.len() > 1 {
            let key = if matches!(name, "search_files" | "grep") {
                "matches"
            } else {
                "files"
            };
            let limit = args["max_results"]
                .as_u64()
                .unwrap_or(if key == "matches" { 100 } else { 1000 })
                .min(1000) as usize;
            let mut values = Vec::new();
            let mut truncated = false;
            for folder in roots {
                let mut selected = args.clone();
                selected["path"] = json!(folder.path);
                selected["max_results"] = json!(limit.saturating_sub(values.len()).max(1));
                let result = Box::pin(execute(ctx.clone(), name, selected)).await?;
                if let Some(items) = result[key].as_array() {
                    for item in items {
                        if values.len() < limit && !values.contains(item) {
                            values.push(item.clone());
                        }
                    }
                }
                truncated |= result["truncated"] == true;
                if values.len() >= limit {
                    truncated = true;
                    break;
                }
            }
            let mut result = json!({"truncated":truncated});
            result[key] = json!(values);
            if name == "glob" {
                result["matches"] = json!(
                    result["files"]
                        .as_array()
                        .unwrap_or(&Vec::new())
                        .iter()
                        .map(|v| v["path"].clone())
                        .collect::<Vec<_>>()
                );
                result["pattern"] = args["pattern"].clone();
            }
            return Ok(result);
        }
    }
    let files = Files::new(&ctx);
    let path = |key: &str| project_roots::tool_path(&ctx, args[key].as_str().unwrap_or("."));
    match name {
        "read_file" => {
            let p = path("path")?;
            let bytes = files.read(&p).await?;
            let content = std::str::from_utf8(&bytes)?;
            let version = crate::types::sha(&bytes);
            let start = args["start_line"].as_u64().unwrap_or(1).max(1) as usize;
            let end = args["end_line"]
                .as_u64()
                .map(|v| v as usize)
                .unwrap_or_else(|| start.saturating_add(239))
                .clamp(start, start.saturating_add(399));
            let lines = content.split_inclusive('\n').collect::<Vec<_>>();
            let selected = lines
                .iter()
                .skip(start - 1)
                .take(end - start + 1)
                .copied()
                .collect::<String>();
            ensure!(
                selected.len() <= TEXT_WINDOW_BYTES,
                "所选行超过 {TEXT_WINDOW_BYTES} 字节，请缩小行范围或用 grep 定位"
            );
            ctx.observed
                .lock()
                .await
                .insert(ctx.observed_key(&p), version.clone());
            let mut rules = Vec::new();
            let mut folder = p.parent();
            while let Some(dir) = folder.filter(|d| d.starts_with(&ctx.root)) {
                let file = dir.join("AGENTS.md");
                if safe_path(
                    &ctx.root,
                    &ctx.app.data,
                    file.to_str().unwrap_or(""),
                    Permission::ReadOnly,
                )
                .is_ok()
                    && let Ok(text) = files.read_text(&file).await
                {
                    rules.push(format!(
                        "规则 {}（更近目录优先）:\n{}",
                        dir.display(),
                        text.chars().take(16000).collect::<String>()
                    ));
                }
                folder = dir.parent();
            }
            rules.reverse();
            Ok(
                json!({"path":p,"content":selected,"version":version,"start_line":start,"end_line":end.min(lines.len()).max(start),"total_lines":lines.len(),"project_rules":rules.join("\n\n")}),
            )
        }
        "list_files" | "glob" => {
            let root = path("path")?;
            let depth = if name == "glob" {
                20
            } else {
                args["max_depth"].as_u64().unwrap_or(3).min(10) as usize
            };
            let mut files = Vec::new();
            let pattern = args["pattern"].as_str().unwrap_or("");
            let matcher = if pattern.is_empty() {
                None
            } else {
                Some(globset::Glob::new(pattern)?.compile_matcher())
            };
            let limit =
                args["max_results"]
                    .as_u64()
                    .unwrap_or(if name == "glob" { 200 } else { 1000 }) as usize;
            for entry in walkdir::WalkDir::new(&root)
                .max_depth(depth)
                .follow_links(false)
                .into_iter()
                .filter_entry(|e| {
                    project_roots::tool_path(&ctx, &e.path().to_string_lossy()).is_ok()
                        && !matches!(
                            e.file_name().to_str(),
                            Some(
                                ".git" | "node_modules" | "target" | ".agent-state" | ".agent-tmp"
                            )
                        )
                })
            {
                let e = entry?;
                if e.path() == root {
                    continue;
                }
                let raw = e.path().to_string_lossy();
                if project_roots::tool_path(&ctx, &raw).is_err() {
                    continue;
                }
                let relative = display_path(&ctx, e.path())?;
                if matcher.as_ref().is_some_and(|m| {
                    !m.is_match(e.path().strip_prefix(&root).unwrap_or(e.path()))
                        && !m.is_match(e.file_name())
                }) {
                    continue;
                }
                files.push(json!({"path":relative,"type":if e.file_type().is_dir(){"directory"}else{"file"}}));
                if files.len() >= limit {
                    break;
                }
            }
            if name == "glob" {
                Ok(
                    json!({"pattern":pattern,"matches":files.iter().map(|v|v["path"].clone()).collect::<Vec<_>>(),"truncated":files.len()>=limit,"files":files}),
                )
            } else {
                Ok(json!({"files":files,"truncated":files.len()>=limit}))
            }
        }
        "search_files" | "grep" => {
            let expression = args["query"]
                .as_str()
                .or(args["pattern"].as_str())
                .ok_or_else(|| anyhow::anyhow!("缺少检索内容"))?;
            ensure!(
                !expression.is_empty() && expression.len() <= 300,
                "搜索表达式为空或过长"
            );
            let regex = regex::RegexBuilder::new(&if name == "search_files" {
                regex::escape(expression)
            } else {
                expression.into()
            })
            .case_insensitive(name == "search_files" || args["case_sensitive"] != true)
            .build()?;
            let file_glob = args["file_glob"]
                .as_str()
                .map(|s| globset::Glob::new(s).map(|g| g.compile_matcher()))
                .transpose()?;
            let limit = args["max_results"]
                .as_u64()
                .unwrap_or(if name == "search_files" { 50 } else { 100 })
                as usize;
            let mut matches = Vec::new();
            for e in walkdir::WalkDir::new(path("path")?)
                .follow_links(false)
                .into_iter()
                .filter_entry(|e| {
                    project_roots::tool_path(&ctx, &e.path().to_string_lossy()).is_ok()
                        && !matches!(
                            e.file_name().to_str(),
                            Some(".git" | "node_modules" | "target" | ".agent-tmp")
                        )
                })
            {
                let e = e?;
                if !e.file_type().is_file()
                    || project_roots::tool_path(&ctx, &e.path().to_string_lossy()).is_err()
                {
                    continue;
                }
                if e.metadata()?.len() > crate::workspace::TEXT_LIMIT as u64 {
                    continue;
                }
                if file_glob
                    .as_ref()
                    .is_some_and(|g| !g.is_match(e.file_name()))
                {
                    continue;
                }
                if let Ok(text) = files.read_text(e.path()).await {
                    for (index, line) in text.lines().enumerate() {
                        if regex.is_match(line) {
                            matches.push(json!({"path":display_path(&ctx,e.path())?,"line":index+1,"text":line.chars().take(500).collect::<String>()}));
                            if matches.len() >= limit {
                                break;
                            }
                        }
                    }
                }
                if matches.len() >= limit {
                    break;
                }
            }
            Ok(json!({"matches":matches,"truncated":matches.len()>=limit}))
        }
        "apply_patch" => {
            ensure!(
                ctx.request.permission_mode != Permission::ReadOnly,
                "只读模式禁止修改"
            );
            let p = path("path")?;
            let old = files.read_optional(&p).await?;
            let before = old.as_ref().map(|v| crate::types::sha(v));
            if let Some(hash) = &before {
                ensure!(
                    ctx.observed.lock().await.get(&ctx.observed_key(&p)) == Some(hash),
                    "文件未读取或已被其他程序修改，请重新读取"
                );
            }
            let old_text = args["old_text"].as_str().unwrap_or("");
            let new_text = args["new_text"]
                .as_str()
                .ok_or_else(|| anyhow::anyhow!("缺少 new_text"))?;
            ensure!(
                old_text.len() <= TEXT_WINDOW_BYTES && new_text.len() <= TEXT_WINDOW_BYTES,
                "单次替换片段超过 {TEXT_WINDOW_BYTES} 字节，请拆分修改"
            );
            let output = if old.is_none() {
                ensure!(old_text.is_empty(), "新文件 old_text 必须为空");
                new_text.to_string()
            } else {
                let current = String::from_utf8(
                    old.clone()
                        .ok_or_else(|| anyhow::anyhow!("读取版本已失效"))?,
                )?;
                ensure!(
                    !old_text.is_empty() && current.matches(old_text).count() == 1,
                    "old_text 必须唯一且非空"
                );
                current.replacen(old_text, new_text, 1)
            };
            ensure!(
                output.len() <= crate::workspace::TEXT_LIMIT,
                "修改后的文件超过 1 MB"
            );
            let edit = crate::types::id("edit");
            let after = crate::types::sha(output.as_bytes());
            ctx.app.store.put("edit",&edit,json!({"id":edit,"thread_id":ctx.request.thread_id,"run_id":ctx.rid,"path":p,"before":old.as_ref().map(|v|String::from_utf8_lossy(v).into_owned()),"after_hash":after,"status":"prepared"}))?;
            files.replace(&p, output.as_bytes())?;
            ctx.observed
                .lock()
                .await
                .insert(ctx.observed_key(&p), after);
            let mut record = ctx
                .app
                .store
                .entity("edit", &edit)?
                .ok_or_else(|| anyhow::anyhow!("编辑记录不存在"))?;
            record["status"] = json!("finished");
            ctx.app.store.put("edit", &edit, record)?;
            Ok(json!({"path":p,"edit_id":edit}))
        }
        "edit_list" => Ok(
            json!({"edits":ctx.app.store.entities("edit")?.into_iter().filter(|e|e["thread_id"]==ctx.request.thread_id).collect::<Vec<_>>()}),
        ),
        "edit_restore" => {
            let id = args["edit_id"]
                .as_str()
                .ok_or_else(|| anyhow::anyhow!("缺少编辑标识"))?;
            let mut edit = ctx
                .app
                .store
                .entity("edit", id)?
                .ok_or_else(|| anyhow::anyhow!("修改记录不存在"))?;
            ensure!(
                edit["thread_id"] == ctx.request.thread_id,
                "修改不属于当前会话"
            );
            if edit["kind"] == "artifact" {
                return crate::artifacts::model_tools::restore(ctx, edit).await;
            }
            let p = project_roots::tool_path(&ctx, edit["path"].as_str().unwrap_or(""))?;
            ensure!(edit["status"] != "restored", "修改已恢复");
            if edit["kind"] == "browser_download" || edit["kind"] == "presentation_created" {
                ensure!(edit["status"] == "finished", "新文件回执尚未完成");
                ensure!(
                    edit["project_id"] == ctx.request.workspace_id
                        && edit["root"] == json!(ctx.root),
                    "文件回执不属于当前工作目录"
                );
                ensure!(
                    crate::types::sha(&files.read_artifact(&p).await?) == edit["after_hash"],
                    "文件已有后续修改，拒绝删除"
                );
                files.remove(&p).await?;
                edit["status"] = json!("restored");
                ctx.app.store.put("edit", id, edit)?;
                ctx.observed.lock().await.remove(&ctx.observed_key(&p));
                return Ok(json!({"path":p,"restored":true}));
            }
            if edit["status"] == "moved" {
                let target =
                    project_roots::tool_path(&ctx, edit["destination"].as_str().unwrap_or(""))?;
                ensure!(
                    !p.exists()
                        && crate::types::sha(&files.read(&target).await?)
                            == edit["after_hash"].as_str().unwrap_or(""),
                    "移动后文件发生变化，拒绝覆盖"
                );
                files.rename(&target, &p)?;
                edit["status"] = json!("restored");
                ctx.app.store.put("edit", id, edit)?;
                return Ok(json!({"path":p,"restored":true}));
            }
            if edit["status"] == "deleted" {
                ensure!(!p.exists(), "删除后文件重新出现，拒绝覆盖");
            } else {
                ensure!(
                    Some(crate::types::sha(&files.read(&p).await?).as_str())
                        == edit["after_hash"].as_str(),
                    "文件已有后续修改，拒绝覆盖"
                );
            }
            if let Some(before) = edit["before"].as_str() {
                files.replace(&p, before.as_bytes())?;
            } else {
                files.remove(&p).await?;
            }
            edit["status"] = json!("restored");
            ctx.app.store.put("edit", id, edit)?;
            Ok(json!({"path":p,"restored":true}))
        }
        "delete_file" => {
            let p = path("path")?;
            let bytes = files.read(&p).await?;
            let hash = crate::types::sha(&bytes);
            ensure!(
                ctx.observed.lock().await.get(&ctx.observed_key(&p)) == Some(&hash),
                "删除前必须读取当前版本"
            );
            let edit = crate::types::id("edit");
            ctx.app.store.put("edit",&edit,json!({"id":edit,"run_id":ctx.rid,"thread_id":ctx.request.thread_id,"path":p,"before":String::from_utf8(bytes)?,"after_hash":null,"status":"prepared"}))?;
            files.remove(&p).await?;
            let mut record = ctx
                .app
                .store
                .entity("edit", &edit)?
                .ok_or_else(|| anyhow::anyhow!("编辑记录不存在"))?;
            record["status"] = json!("deleted");
            ctx.app.store.put("edit", &edit, record)?;
            Ok(json!({"edit_id":edit}))
        }
        "move_file" => {
            let source = path("source")?;
            let target = path("destination")?;
            ensure!(!target.exists(), "目标已存在");
            let bytes = files.read(&source).await?;
            let hash = crate::types::sha(&bytes);
            ensure!(
                ctx.observed.lock().await.get(&ctx.observed_key(&source)) == Some(&hash),
                "移动前必须读取当前版本"
            );
            if let Some(parent) = target.parent() {
                files.create_directory(parent).await?;
            }
            let edit = crate::types::id("edit");
            ctx.app.store.put("edit",&edit,json!({"id":edit,"run_id":ctx.rid,"thread_id":ctx.request.thread_id,"path":source,"destination":target,"before":String::from_utf8(bytes)?,"after_hash":hash,"status":"prepared"}))?;
            files.rename(&source, &target)?;
            let mut record = ctx
                .app
                .store
                .entity("edit", &edit)?
                .ok_or_else(|| anyhow::anyhow!("编辑记录不存在"))?;
            record["status"] = json!("moved");
            ctx.app.store.put("edit", &edit, record)?;
            Ok(json!({"source":source,"destination":target,"edit_id":edit}))
        }
        _ => anyhow::bail!("未知文件工具：{name}"),
    }
}

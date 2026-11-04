//! Host-owned conversation search and revisioned sidebar preferences.
use crate::{Workbench, types::valid_id};
use anyhow::{Result, ensure};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};

pub fn sidebar(app: &Workbench) -> Result<Value> {
    Ok(app
        .store
        .entity("sidebar", "preferences")?
        .unwrap_or_else(|| {
            json!({
                "revision":0,"sort":"updated_at","pinned_order":[],"project_order":[],
                "thread_order":[],"sections":[],"thread_sections":{},"thread_projects":{}
            })
        }))
}
pub fn host_identity(app: &Workbench) -> Result<Value> {
    use std::io::Write;
    let path = app.data.join("host-identity.json");
    if let Ok(meta) = std::fs::symlink_metadata(&path) {
        ensure!(!meta.is_symlink() && meta.is_file(), "主机身份不能重定向");
    }
    let value = match std::fs::read(&path) {
        Ok(bytes) => serde_json::from_slice::<Value>(&bytes)?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            let value = json!({"host_id":uuid::Uuid::new_v4().to_string(),"protocol":1});
            let temporary = app
                .data
                .join(format!(".host-identity-{}", uuid::Uuid::new_v4()));
            let mut options = std::fs::OpenOptions::new();
            options.create_new(true).write(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                options.mode(0o600);
            }
            let result = (|| -> Result<Value> {
                let mut file = options.open(&temporary)?;
                file.write_all(value.to_string().as_bytes())?;
                file.sync_all()?;
                match std::fs::hard_link(&temporary, &path) {
                    Ok(()) => Ok(value),
                    Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                        ensure!(
                            !std::fs::symlink_metadata(&path)?.is_symlink(),
                            "主机身份不能重定向"
                        );
                        Ok(serde_json::from_slice(&std::fs::read(&path)?)?)
                    }
                    Err(e) => Err(e.into()),
                }
            })();
            let _ = std::fs::remove_file(temporary);
            result?
        }
        Err(e) => return Err(e.into()),
    };
    ensure!(
        !std::fs::symlink_metadata(&path)?.is_symlink(),
        "主机身份不能重定向"
    );
    uuid::Uuid::parse_str(value["host_id"].as_str().unwrap_or(""))?;
    ensure!(value["protocol"] == 1, "主机协议版本不支持");
    Ok(value)
}

pub fn save_sidebar(app: &Workbench, body: &Value) -> Result<Value> {
    let previous = sidebar(app)?;
    ensure!(
        body["revision"].as_u64() == previous["revision"].as_u64(),
        "侧栏版本冲突，请刷新后重试"
    );
    ensure!(
        matches!(body["sort"].as_str(), Some("manual" | "updated_at")),
        "排序方式无效"
    );
    let projects: HashSet<_> = app
        .store
        .entities("project")?
        .into_iter()
        .filter_map(|v| v["id"].as_str().map(str::to_owned))
        .collect();
    let threads: HashSet<_> = app
        .store
        .entities("thread")?
        .into_iter()
        .filter(|v| v["role"].is_null())
        .filter_map(|v| v["id"].as_str().map(str::to_owned))
        .collect();
    let mut next = body.clone();
    ensure!(
        next.as_object().is_some_and(|o| o.keys().all(|k| matches!(
            k.as_str(),
            "revision"
                | "sort"
                | "pinned_order"
                | "project_order"
                | "thread_order"
                | "sections"
                | "thread_sections"
                | "thread_projects"
                | "rename_section"
        ))),
        "侧栏字段无效"
    );
    for field in ["pinned_order", "project_order", "thread_order"] {
        let values = body[field]
            .as_array()
            .ok_or_else(|| anyhow::anyhow!("侧栏顺序须为数组"))?;
        ensure!(values.len() <= 10000, "侧栏项目过多");
        let mut seen = HashSet::new();
        for value in values {
            let id = value
                .as_str()
                .ok_or_else(|| anyhow::anyhow!("侧栏标识无效"))?;
            ensure!(seen.insert(id), "侧栏标识重复");
            let known = match field {
                "project_order" => projects.contains(id),
                "thread_order" => threads.contains(id),
                _ => {
                    id.strip_prefix("project:")
                        .is_some_and(|id| projects.contains(id))
                        || id
                            .strip_prefix("thread:")
                            .is_some_and(|id| threads.contains(id))
                }
            };
            ensure!(known, "侧栏包含未知项目或聊天");
        }
    }
    let sections = body["sections"]
        .as_array()
        .ok_or_else(|| anyhow::anyhow!("分区须为数组"))?;
    ensure!(sections.len() <= 100, "分区过多");
    let mut names = HashSet::new();
    for section in sections {
        let name = section
            .as_str()
            .ok_or_else(|| anyhow::anyhow!("分区名称无效"))?;
        ensure!(
            !name.trim().is_empty()
                && name != "项目"
                && name.trim() == name
                && name.chars().count() <= 60
                && !name.chars().any(char::is_control)
                && names.insert(name),
            "分区名称无效或重复"
        );
    }
    let bindings = body["thread_sections"]
        .as_object()
        .ok_or_else(|| anyhow::anyhow!("聊天分区无效"))?;
    ensure!(bindings.len() <= 10000, "聊天分区过多");
    for (id, section) in bindings {
        ensure!(
            valid_id(id)
                && threads.contains(id)
                && section
                    .as_str()
                    .is_some_and(|s| s.is_empty() || names.contains(s)),
            "聊天分区引用无效"
        );
    }
    // Sidebar project assignments organize chats without changing their execution
    // workspace, native cwd, permissions or worktree binding. Old clients omit
    // this field; preserve the existing assignments in that case.
    next["thread_projects"] = body.get("thread_projects").cloned().unwrap_or_else(|| {
        previous
            .get("thread_projects")
            .cloned()
            .unwrap_or(json!({}))
    });
    let assignments = next["thread_projects"]
        .as_object()
        .ok_or_else(|| anyhow::anyhow!("聊天项目归类无效"))?;
    ensure!(assignments.len() <= 10000, "聊天项目归类过多");
    for (id, project) in assignments {
        ensure!(
            valid_id(id)
                && threads.contains(id)
                && project
                    .as_str()
                    .is_some_and(|p| p.is_empty() || projects.contains(p)),
            "聊天项目归类引用无效"
        );
    }
    next["revision"] = json!(previous["revision"].as_u64().unwrap_or(0) + 1);
    let mut records = Vec::new();
    if let Some(rename) = body.get("rename_section") {
        let from = rename["from"]
            .as_str()
            .filter(|s| !s.is_empty())
            .ok_or_else(|| anyhow::anyhow!("原分区名称无效"))?;
        let to = rename["to"]
            .as_str()
            .ok_or_else(|| anyhow::anyhow!("目标分区名称无效"))?;
        ensure!(to.is_empty() || names.contains(to), "目标分区尚未登记");
        for mut project in app.store.entities("project")? {
            if project["section"] == from {
                project["section"] = json!(to);
                let id = project["id"]
                    .as_str()
                    .ok_or_else(|| anyhow::anyhow!("项目标识缺失"))?
                    .to_owned();
                records.push(("project".into(), id, project));
            }
        }
    }
    next.as_object_mut().map(|o| o.remove("rename_section"));
    records.push(("sidebar".into(), "preferences".into(), next.clone()));
    app.store
        .insert_if_absent("sidebar", "preferences", &previous)?;
    ensure!(
        app.store
            .compare_and_put_entities("sidebar", "preferences", &previous, &records)?,
        "侧栏版本冲突，请刷新后重试"
    );
    Ok(next)
}

pub fn search(app: &Workbench, query: &str, limit: usize) -> Result<Value> {
    let query = query.trim();
    ensure!(
        !query.is_empty() && query.chars().count() <= 200 && !query.contains('\0'),
        "搜索内容须为1–200字符"
    );
    ensure!((1..=100).contains(&limit), "搜索上限须为1–100");
    let (candidates, mut truncated) = app.store.message_search_candidates(query)?;
    let candidates: HashMap<_, _> = candidates.into_iter().collect();
    let needle = query.to_lowercase();
    let mut matches = Vec::new();
    let mut threads = app.store.entities("thread")?;
    threads.sort_by(|a, b| b["updated_at"].as_str().cmp(&a["updated_at"].as_str()));
    for thread in threads {
        if !thread["role"].is_null() {
            continue;
        }
        let Some(id) = thread["id"].as_str() else {
            continue;
        };
        let title = thread["title"].as_str().unwrap_or("");
        let snippet = if title.to_lowercase().contains(&needle) {
            Some(title.chars().take(240).collect::<String>())
        } else {
            // Search the visible view, including fork prefixes and excluding rewound turns.
            app.store
                .visible_run_ids(id)?
                .iter()
                .rev()
                .find_map(|rid| candidates.get(rid).cloned())
        };
        if let Some(snippet) = snippet {
            if matches.len() == limit {
                truncated = true;
                break;
            }
            matches.push(json!({"thread_id":id,"snippet":snippet}));
        }
    }
    Ok(json!({"matches":matches,"truncated":truncated}))
}

pub fn attention(app: &Workbench) -> Result<Value> {
    let threads: HashMap<_, _> = app
        .store
        .entities("thread")?
        .into_iter()
        .filter(|t| t["role"].is_null() && t["archived"] != true)
        .filter_map(|t| t["id"].as_str().map(|id| (id.to_owned(), t.clone())))
        .collect();
    let mut items = Vec::new();
    for run in app.store.runs(None)? {
        let Some(tid) = run["thread_id"]
            .as_str()
            .filter(|id| threads.contains_key(*id))
        else {
            continue;
        };
        if matches!(
            run["status"].as_str(),
            Some("completed" | "failed" | "interrupted" | "cancelled" | "paused")
        ) {
            items.push(json!({"id":format!("run:{}:{}",run["id"].as_str().unwrap_or(""),run["status"].as_str().unwrap_or("")),"kind":"completion","thread_id":tid,"title":threads[tid]["title"],"body":format!("任务状态：{}",run["status"].as_str().unwrap_or(""))}));
        }
    }
    for item in app.store.entities("interaction")? {
        if item["status"] != "pending" {
            continue;
        }
        let Ok(run) = app.store.run(item["run_id"].as_str().unwrap_or("")) else {
            continue;
        };
        let Some(tid) = run["thread_id"]
            .as_str()
            .filter(|id| threads.contains_key(*id))
        else {
            continue;
        };
        let approval = item["kind"] == "approval_request";
        items.push(json!({"id":format!("interaction:{}",item["id"].as_str().unwrap_or("")),"kind":if approval{"approval"}else{"question"},"thread_id":tid,"title":threads[tid]["title"],"body":if approval{"需要你审批工具操作"}else{"需要你回答问题"}}));
    }
    for item in app.store.entities("schedule_notice")? {
        let Some(tid) = item["thread_id"]
            .as_str()
            .filter(|id| threads.contains_key(*id))
        else {
            continue;
        };
        if item["read"] == true || item["resolved"] == true {
            continue;
        }
        items.push(json!({"id":format!("notice:{}",item["id"].as_str().unwrap_or("")),"kind":"scheduled","thread_id":tid,"title":item["name"],"body":"定时任务有新的结果或需要处理"}));
    }
    Ok(json!({"items":items}))
}

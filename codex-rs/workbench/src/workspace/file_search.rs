//! Bounded, read-only file-panel filename filtering and content search.
use super::*;
use std::time::{Duration, Instant};

pub(super) fn search(
    app: &Workbench,
    scope: &Scope,
    query: &HashMap<String, String>,
) -> Result<Value> {
    let text = query.get("q").map(String::as_str).unwrap_or("").trim();
    ensure!(
        !text.is_empty() && text.len() <= 500,
        "搜索内容须为1–500字节"
    );
    let contents = query.get("kind").map(String::as_str) == Some("content");
    ensure!(
        query
            .get("kind")
            .is_none_or(|v| v == "path" || v == "content"),
        "搜索类型无效"
    );
    let limit = query
        .get("limit")
        .map(|v| v.parse::<usize>())
        .transpose()?
        .unwrap_or(200);
    ensure!((1..=500).contains(&limit), "搜索条数须为1–500");
    let pattern = if query.get("regex").is_some_and(|v| v == "true") {
        text.to_owned()
    } else {
        regex::escape(text)
    };
    let pattern = if query.get("word").is_some_and(|v| v == "true") {
        format!(r"\b(?:{pattern})\b")
    } else {
        pattern
    };
    let matcher = regex::RegexBuilder::new(&pattern)
        .case_insensitive(query.get("case_sensitive").is_none_or(|v| v != "true"))
        .size_limit(1_000_000)
        .build()?;
    let mask = query
        .get("glob")
        .filter(|value| !value.is_empty())
        .map(|value| {
            ensure!(value.len() <= 500, "文件掩码过长");
            Ok::<_, anyhow::Error>(globset::Glob::new(value)?.compile_matcher())
        })
        .transpose()?;
    let started = Instant::now();
    let mut results = Vec::new();
    let mut scanned = 0usize;
    let mut bytes = 0u64;
    let mut limited = false;
    let mut skipped = 0usize;
    'roots: for folder in project_roots::scoped(app, &scope.project, &scope.root)? {
        let walker = walkdir::WalkDir::new(&folder.path)
            .max_depth(40)
            .follow_links(false)
            .into_iter()
            .filter_entry(|entry| {
                entry.depth() == 0
                    || (!entry.file_type().is_symlink()
                        && !matches!(
                            entry.file_name().to_str(),
                            Some(
                                ".git" | "node_modules" | "target" | ".agent-state" | ".agent-tmp"
                            )
                        )
                        && project_roots::display(app, &scope.project, &scope.root, entry.path())
                            .ok()
                            .is_some_and(|raw| scope.path(app, &raw).is_ok()))
            });
        for entry in walker {
            if scanned >= 30_000
                || bytes >= 32_000_000
                || started.elapsed() >= Duration::from_secs(2)
            {
                limited = true;
                break 'roots;
            }
            scanned += 1;
            let Ok(entry) = entry else {
                skipped += 1;
                continue;
            };
            if entry.file_type().is_dir() && entry.depth() == 40 {
                limited = true;
            }
            if !entry.file_type().is_file() {
                continue;
            }
            let Ok(raw) = project_roots::display(app, &scope.project, &scope.root, entry.path())
            else {
                continue;
            };
            let Ok(path) = scope.path(app, &raw) else {
                continue;
            };
            if mask
                .as_ref()
                .is_some_and(|mask| !mask.is_match(&raw) && !mask.is_match(entry.file_name()))
            {
                continue;
            }
            if !contents {
                let haystack = raw.to_lowercase();
                let fuzzy = text.to_lowercase().split_whitespace().all(|part| {
                    let mut haystack = haystack.chars();
                    part.chars()
                        .all(|needle| haystack.by_ref().any(|c| c == needle))
                });
                if fuzzy {
                    results.push(json!({"path":raw,"name":entry.file_name().to_string_lossy()}));
                }
            } else {
                let Ok(metadata) = path.metadata() else {
                    skipped += 1;
                    continue;
                };
                if metadata.len() > 240_000 {
                    skipped += 1;
                    continue;
                }
                bytes += metadata.len();
                let Ok(data) = read_text(&path) else {
                    skipped += 1;
                    continue;
                };
                let Ok(value) = std::str::from_utf8(&data) else {
                    skipped += 1;
                    continue;
                };
                for (index, line) in value.lines().enumerate() {
                    if let Some(hit) = matcher.find(line) {
                        let from = line[..hit.start()].encode_utf16().count() + 1;
                        let to = line[..hit.end()].encode_utf16().count() + 1;
                        results.push(json!({"path":raw,"line":index+1,"column":from,"end_column":to,"text":line.chars().take(600).collect::<String>()}));
                        if results.len() >= limit {
                            limited = true;
                            break 'roots;
                        }
                    }
                }
            }
            if results.len() >= limit {
                limited = true;
                break 'roots;
            }
        }
    }
    results.sort_by(|a, b| {
        a["path"]
            .as_str()
            .cmp(&b["path"].as_str())
            .then_with(|| a["line"].as_u64().cmp(&b["line"].as_u64()))
    });
    Ok(
        json!({"root":scope.root,"query":text,"kind":if contents{"content"}else{"path"},"results":results,"limited":limited,"scanned":scanned,"skipped":skipped}),
    )
}

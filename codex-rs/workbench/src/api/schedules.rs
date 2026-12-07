//! Scheduled tasks HTTP routes, cron parser, tool adapter, and background ticker.

use super::extract::{OptionalJson, reply};
use crate::{Workbench, error::AppResult, runtime::RunContext};
use anyhow::{Result, ensure};
use axum::{
    Router,
    extract::{Path, State},
    response::Response,
    routing::{get, patch, post},
};
use serde_json::{Value, json};
use std::sync::Arc;

pub(super) fn router() -> Router<Arc<Workbench>> {
    Router::new()
        .route("/scheduled-tasks", get(list_tasks).post(create_task))
        .route(
            "/scheduled-tasks/{id}",
            patch(update_task).delete(delete_task),
        )
        .route("/scheduled-tasks/{id}/cancel", post(cancel_task))
        .route("/schedule-notices", get(list_notices))
        .route("/schedule-notices/{id}/read", post(read_notice))
}

async fn list_tasks(State(app): State<Arc<Workbench>>) -> AppResult<Response> {
    Ok(reply(json!({"tasks": app.store.entities("schedule")?})))
}

async fn create_task(
    State(app): State<Arc<Workbench>>,
    OptionalJson(body): OptionalJson,
) -> AppResult<Response> {
    let task = crate::schedules::save(&app, None, &body, None).await?;
    app.runtime
        .events
        .publish_domain("schedules_changed", task["id"].as_str());
    Ok(reply(json!({"task": task})))
}

async fn update_task(
    State(app): State<Arc<Workbench>>,
    Path(id): Path<String>,
    OptionalJson(body): OptionalJson,
) -> AppResult<Response> {
    let task = crate::schedules::save(&app, Some(&id), &body, None).await?;
    app.runtime
        .events
        .publish_domain("schedules_changed", Some(&id));
    Ok(reply(json!({"task": task})))
}

async fn delete_task(
    State(app): State<Arc<Workbench>>,
    Path(id): Path<String>,
) -> AppResult<Response> {
    crate::schedules::remove(&app, &id, None).await?;
    app.runtime
        .events
        .publish_domain("schedules_changed", Some(&id));
    Ok(reply(json!({"deleted": true})))
}

async fn cancel_task(
    State(app): State<Arc<Workbench>>,
    Path(id): Path<String>,
) -> AppResult<Response> {
    let task = crate::schedules::cancel(&app, &id).await?;
    app.runtime
        .events
        .publish_domain("schedules_changed", Some(&id));
    Ok(reply(json!({"task": task})))
}

async fn list_notices(State(app): State<Arc<Workbench>>) -> AppResult<Response> {
    Ok(reply(
        json!({"notices": app.store.entities("schedule_notice")?}),
    ))
}

async fn read_notice(
    State(app): State<Arc<Workbench>>,
    Path(id): Path<String>,
) -> AppResult<Response> {
    let notice = crate::schedules::acknowledge(&app, &id).await?;
    app.runtime
        .events
        .publish_domain("schedules_changed", Some(&id));
    Ok(reply(json!({"notice": notice})))
}

pub async fn schedule_tool(ctx: Arc<RunContext>, name: &str, mut args: Value) -> Result<Value> {
    match name {
        "list_scheduled_tasks" => Ok(json!({
            "tasks": ctx
                .app
                .store
                .entities("schedule")?
                .into_iter()
                .filter(|t| t["workspace_binding"]["workspace_id"] == ctx.request.workspace_id)
                .collect::<Vec<_>>()
        })),
        "delete_scheduled_task" => {
            crate::schedules::remove(&ctx.app, args["task_id"].as_str().unwrap_or(""), Some(&ctx))
                .await?;
            Ok(json!({"deleted": true}))
        }
        "update_scheduled_task" => {
            let id = args["task_id"].as_str().unwrap_or("").to_owned();
            if let Some(obj) = args.as_object_mut() {
                obj.remove("task_id");
            }
            crate::schedules::save(&ctx.app, Some(&id), &args, Some(&ctx)).await
        }
        _ => crate::schedules::save(&ctx.app, None, &args, Some(&ctx)).await,
    }
}

pub(crate) fn next_schedule(kind: &str, args: &Value, timezone: &str) -> Result<String> {
    if kind == "once" {
        let date = chrono::DateTime::parse_from_rfc3339(
            args["run_at"]
                .as_str()
                .ok_or_else(|| anyhow::anyhow!("一次性任务需要带时区 run_at"))?,
        )?;
        ensure!(date > chrono::Utc::now(), "执行时间必须在未来");
        return Ok(date.with_timezone(&chrono::Utc).to_rfc3339());
    }
    ensure!(kind == "cron", "调度类型无效");
    let raw = args["cron"]
        .as_str()
        .ok_or_else(|| anyhow::anyhow!("缺少 cron"))?;
    let tz: chrono_tz::Tz = timezone.parse()?;
    Ok(unix_cron(raw)?
        .iter()
        .filter_map(|s| s.upcoming(tz).next())
        .min()
        .ok_or_else(|| anyhow::anyhow!("cron 没有下次执行时间"))?
        .with_timezone(&chrono::Utc)
        .to_rfc3339())
}

fn unix_cron(raw: &str) -> Result<Vec<cron::Schedule>> {
    let fields = raw.split_whitespace().collect::<Vec<_>>();
    ensure!(fields.len() == 5, "cron 必须为5字段");
    let names = ["SUN", "MON", "TUE", "WED", "THU", "FRI", "SAT"];
    let ordinal = |s: &str| -> Result<u8> {
        if let Some(i) = names.iter().position(|n| n.eq_ignore_ascii_case(s)) {
            return Ok(i as u8);
        }
        let value = s.parse::<u8>()?;
        ensure!(value <= 7, "cron 星期范围为0至7");
        Ok(value)
    };
    let weekday = if fields[4] == "*" {
        "*".into()
    } else {
        let mut days = std::collections::BTreeSet::new();
        for part in fields[4].split(',') {
            let (range, step) = part
                .split_once('/')
                .map(|(r, s)| Ok::<_, anyhow::Error>((r, s.parse::<usize>()?)))
                .transpose()?
                .unwrap_or((part, 1));
            ensure!(step > 0 && step <= 7, "cron 星期步长无效");
            let (start, end) = if range == "*" {
                (0, 6)
            } else if let Some((a, b)) = range.split_once('-') {
                (ordinal(a)?, ordinal(b)?)
            } else {
                let start = ordinal(range)?;
                (
                    start,
                    if part.contains('/') {
                        6.max(start)
                    } else {
                        start
                    },
                )
            };
            let sequence = if start <= end {
                (start..=end).collect::<Vec<_>>()
            } else {
                (start..=6).chain(0..=end).collect()
            };
            for day in sequence.into_iter().step_by(step) {
                days.insert(day % 7);
            }
        }
        days.into_iter()
            .map(|d| names[d as usize])
            .collect::<Vec<_>>()
            .join(",")
    };
    let expression =
        |dom: &str, dow: &str| format!("0 {} {} {dom} {} {dow}", fields[0], fields[1], fields[3]);
    // Unix cron uses OR when both day fields are constrained; cron's native API uses AND.
    if fields[2] != "*" && fields[4] != "*" {
        Ok(vec![
            expression(fields[2], "*").parse()?,
            expression("*", &weekday).parse()?,
        ])
    } else {
        Ok(vec![expression(fields[2], &weekday).parse()?])
    }
}

pub async fn scheduler(app: Arc<Workbench>) {
    loop {
        tokio::time::sleep(std::time::Duration::from_secs(1)).await;
        if let Err(error) = crate::schedules::tick(&app).await {
            eprintln!("schedule pass failed: {error}");
        }
    }
}

#[cfg(test)]
mod schedule_tests {
    use super::*;

    #[test]
    fn unix_weekdays_and_day_field_or_semantics() -> Result<()> {
        let start = chrono::DateTime::parse_from_rfc3339("2026-10-10T00:00:00+08:00")?;
        let weekday = unix_cron("0 9 * * 1-5")?
            .iter()
            .filter_map(|s| s.after(&start).next())
            .min()
            .ok_or_else(|| anyhow::anyhow!("no date"))?;
        assert_eq!(weekday.format("%a").to_string(), "Mon");
        let sunday = unix_cron("0 9 * * 0")?
            .iter()
            .filter_map(|s| s.after(&start).next())
            .min()
            .ok_or_else(|| anyhow::anyhow!("no date"))?;
        assert_eq!(sunday.format("%a").to_string(), "Sun");
        let start = chrono::DateTime::parse_from_rfc3339("2026-08-31T10:00:00+08:00")?;
        let either = unix_cron("0 9 1 * MON")?
            .iter()
            .filter_map(|s| s.after(&start).next())
            .min()
            .ok_or_else(|| anyhow::anyhow!("no date"))?;
        assert_eq!(either.format("%F").to_string(), "2026-09-01");
        Ok(())
    }
}

//! Opt-in local AX observations, separate from computer tasks and first-party services.
use crate::{
    Workbench,
    types::{now, sha},
    workspace::Scope,
};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::BTreeSet,
    path::PathBuf,
    sync::{Arc, Mutex, Weak},
    time::Duration,
};
use tokio_util::sync::CancellationToken;
mod driver;
mod references;
#[cfg(all(test, target_os = "macos"))]
mod tests;
use driver::Driver;
pub use references::{attachment_provenance, has_external_context, validate_attachment};
const HOURS: i64 = 48;
const EVENT_LIMIT: usize = 2000;
const BYTE_LIMIT: usize = 8_000_000;
pub const REFERENCE_MARKER: &str = "NEXUS_LOCAL_COMPUTER_HISTORY_V1\n";
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Application {
    pub app_id: String,
    pub name: String,
    #[serde(default)]
    pub browser: bool,
    #[serde(default)]
    pub hosts: Vec<String>,
}
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Configuration {
    revision: u64,
    enabled: bool,
    paused: bool,
    applications: Vec<Application>,
    generation: Option<String>,
    last_error: Option<String>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Observation {
    app_id: String,
    name: String,
    trigger: String,
    observed_at: String,
    #[serde(default)]
    url: Option<String>,
    text: String,
    title: String,
    is_browser: bool,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
struct Event {
    id: String,
    capture_revision: u64,
    capture_generation: String,
    source_version: String,
    received_at: String,
    #[serde(flatten)]
    observation: Observation,
}
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
struct Timeline {
    revision: u64,
    epoch: u64,
    events: Vec<Event>,
}
struct Worker {
    cancel: CancellationToken,
    task: tokio::task::JoinHandle<()>,
}
pub struct Service {
    control: tokio::sync::Semaphore,
    active: Mutex<Option<Worker>>,
    maintenance: Mutex<Option<Worker>>,
    commit: Mutex<()>,
    program: Option<PathBuf>,
    shutting_down: std::sync::atomic::AtomicBool,
}
impl Default for Service {
    fn default() -> Self {
        Self {
            control: tokio::sync::Semaphore::new(1),
            active: Mutex::new(None),
            maintenance: Mutex::new(None),
            commit: Mutex::new(()),
            program: None,
            shutting_down: std::sync::atomic::AtomicBool::new(false),
        }
    }
}
impl Drop for Service {
    fn drop(&mut self) {
        for slot in [&mut self.active, &mut self.maintenance] {
            if let Ok(Some(worker)) = slot.get_mut() {
                worker.cancel.cancel();
                worker.task.abort();
            }
        }
    }
}
fn configuration(app: &Workbench) -> Result<Configuration> {
    Ok(app
        .store
        .entity("computer_history_config", "current")?
        .map(serde_json::from_value)
        .transpose()?
        .unwrap_or_default())
}
fn write_config(app: &Workbench, value: &Configuration) -> Result<()> {
    app.store.put(
        "computer_history_config",
        "current",
        serde_json::to_value(value)?,
    )
}
fn timeline(app: &Workbench) -> Result<Timeline> {
    Ok(app
        .store
        .entity("computer_history_timeline", "current")?
        .map(serde_json::from_value)
        .transpose()?
        .unwrap_or_default())
}
fn write_timeline(app: &Workbench, value: &Timeline) -> Result<()> {
    app.store.put(
        "computer_history_timeline",
        "current",
        serde_json::to_value(value)?,
    )
}
fn next(value: u64) -> Result<u64> {
    value.checked_add(1).context("本地历史版本溢出")
}
fn clean_text(value: &str, limit: usize) -> bool {
    value.len() <= limit
        && !value
            .chars()
            .any(|c| c.is_control() && !matches!(c, '\n' | '\t' | '\r'))
}
fn app_id(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 200
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_'))
        && !value.starts_with("com.nexus.workbench")
}
fn browser_id(value: &str) -> bool {
    [
        "com.apple.Safari",
        "com.google.Chrome",
        "com.google.Chrome.beta",
        "com.microsoft.edgemac",
        "com.brave.Browser",
        "org.mozilla.firefox",
        "company.thebrowser.Browser",
        "com.vivaldi.Vivaldi",
    ]
    .contains(&value)
}
fn host(value: &str) -> Result<String> {
    let value = value.trim_end_matches('.').to_ascii_lowercase();
    ensure!(
        !value.is_empty()
            && value.len() <= 253
            && value.is_ascii()
            && value.split('.').all(|part| !part.is_empty()
                && part.len() <= 63
                && part
                    .as_bytes()
                    .first()
                    .is_some_and(u8::is_ascii_alphanumeric)
                && part
                    .as_bytes()
                    .last()
                    .is_some_and(u8::is_ascii_alphanumeric)
                && part.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')),
        "网站须为精确ASCII主机名；不接受路径、端口、通配符或IPv6"
    );
    let parsed = url::Host::parse(&value)?;
    ensure!(parsed.to_string() == value, "网站须为规范主机名或IPv4");
    Ok(value)
}
fn safe_url(value: &str) -> Result<String> {
    ensure!(value.len() <= 4096, "历史URL过长");
    let mut url = url::Url::parse(value)?;
    ensure!(
        matches!(url.scheme(), "http" | "https")
            && url.username().is_empty()
            && url.password().is_none()
            && url.host_str().is_some(),
        "历史仅接受无凭据HTTP(S)网页"
    );
    url.set_query(None);
    url.set_fragment(None);
    let value = url.to_string();
    ensure!(value.len() <= 2048, "历史URL过长");
    Ok(value)
}
fn applications(value: &Value) -> Result<Vec<Application>> {
    let mut apps: Vec<Application> = serde_json::from_value(value.clone())?;
    ensure!(apps.len() <= 32, "最多允许32个应用");
    let mut ids = BTreeSet::new();
    let mut count = 0;
    for app in &mut apps {
        ensure!(
            app_id(&app.app_id)
                && ids.insert(app.app_id.clone())
                && clean_text(&app.name, 200)
                && !app.name.trim().is_empty(),
            "应用标识/名称无效或重复"
        );
        app.browser |= browser_id(&app.app_id);
        ensure!(app.hosts.len() <= 32, "单个应用最多32个精确网站");
        app.hosts = app
            .hosts
            .iter()
            .map(|v| host(v))
            .collect::<Result<BTreeSet<_>>>()?
            .into_iter()
            .collect();
        count += app.hosts.len();
        ensure!(
            app.browser || app.hosts.is_empty(),
            "网站须绑定到浏览器应用"
        );
        ensure!(
            !app.browser || !app.hosts.is_empty(),
            "浏览器必须明确允许至少一个网站"
        );
    }
    ensure!(
        count <= 128
            && serde_json::to_vec(&json!({"action":"history_start","applications":&apps}))?.len()
                <= 48_000,
        "允许规则过大"
    );
    Ok(apps)
}
fn prune(value: &mut Timeline) -> Result<bool> {
    let cutoff = chrono::Utc::now() - chrono::Duration::hours(HOURS);
    let before = value.events.len();
    value.events.retain(|event| {
        chrono::DateTime::parse_from_rfc3339(&event.observation.observed_at)
            .is_ok_and(|time| time >= cutoff)
    });
    let sizes = value
        .events
        .iter()
        .map(|event| serde_json::to_vec(event).map(|v| v.len()))
        .collect::<std::result::Result<Vec<_>, _>>()?;
    let mut bytes = sizes.iter().sum::<usize>() + 2 + sizes.len().saturating_sub(1);
    let mut remove = 0;
    while value.events.len() - remove > EVENT_LIMIT || bytes > BYTE_LIMIT {
        let Some(size) = sizes.get(remove) else { break };
        bytes = bytes.saturating_sub(*size + usize::from(value.events.len() - remove > 1));
        remove += 1;
    }
    value.events.drain(..remove);
    if value.events.len() != before {
        value.revision = next(value.revision)?;
        return Ok(true);
    }
    Ok(false)
}
fn clean_timeline(app: &Workbench) -> Result<Timeline> {
    let mut value = timeline(app)?;
    if prune(&mut value)? {
        write_timeline(app, &value)?;
    }
    Ok(value)
}
/// Saved consent never silently restarts the observer after a cold start.
pub fn recover(app: &Workbench) -> Result<()> {
    let mut config = configuration(app)?;
    if config.enabled && !config.paused || config.generation.is_some() {
        config.paused = true;
        config.generation = None;
        config.last_error = Some("上次采集已中断；冷启动保持暂停，请明确开始".into());
        config.revision = next(config.revision)?;
        write_config(app, &config)?;
    }
    let _ = clean_timeline(app)?;
    Ok(())
}
fn response(app: &Workbench) -> Result<Value> {
    let _guard = app
        .computer_history
        .commit
        .lock()
        .map_err(|_| anyhow::anyhow!("历史存储锁损坏"))?;
    let config = configuration(app)?;
    let data = clean_timeline(app)?;
    let active = app
        .computer_history
        .active
        .lock()
        .map_err(|_| anyhow::anyhow!("历史进程锁损坏"))?
        .as_ref()
        .is_some_and(|w| !w.task.is_finished() && !w.cancel.is_cancelled());
    Ok(
        json!({"configuration":config,"state":if active{"running"}else if config.enabled{"paused"}else{"off"},"collector_active":active,"helper_available":cfg!(target_os="macos")&&crate::computer::helper_path().is_file(),"permissions":"not_checked","timeline_revision":data.revision,"timeline_epoch":data.epoch,"count":data.events.len(),"retention_hours":HOURS,"event_limit":EVENT_LIMIT,"byte_limit":BYTE_LIMIT,"notice":"独立NEXUS本地AX变化观察，非第一方Computer History。默认关闭；不截屏、录音、存键击或可编辑输入。仅前台允许应用/网站，AX通知与有界变化采样不保证所有交互。48小时保留只适用于此时间线，已发送聊天/导出副本不能追溯收回，不承诺磁盘安全擦除。聊天不自动读取。"}),
    )
}
async fn stop_worker(app: &Workbench) -> Result<()> {
    let worker = app
        .computer_history
        .active
        .lock()
        .map_err(|_| anyhow::anyhow!("历史进程锁损坏"))?
        .take();
    if let Some(mut worker) = worker {
        {
            let _guard = app
                .computer_history
                .commit
                .lock()
                .map_err(|_| anyhow::anyhow!("历史存储锁损坏"))?;
            worker.cancel.cancel();
        }
        if tokio::time::timeout(Duration::from_secs(8), &mut worker.task)
            .await
            .is_err()
        {
            *app.computer_history
                .active
                .lock()
                .map_err(|_| anyhow::anyhow!("历史进程锁损坏"))? = Some(worker);
            anyhow::bail!("历史后台停止尚未确认，保留所有权；请重试");
        }
    }
    Ok(())
}
fn validate_observation(
    mut observation: Observation,
    config: &Configuration,
) -> Result<Observation> {
    let policy = config
        .applications
        .iter()
        .find(|app| app.app_id == observation.app_id)
        .context("历史驱动返回未允许应用")?;
    ensure!(
        clean_text(&observation.name, 200)
            && clean_text(&observation.title, 512)
            && clean_text(&observation.text, 12_000)
            && [
                "initial",
                "application",
                "focus",
                "window",
                "layout",
                "title",
                "poll_changed"
            ]
            .contains(&observation.trigger.as_str()),
        "历史观察格式无效"
    );
    let observed = chrono::DateTime::parse_from_rfc3339(&observation.observed_at)?;
    let current = chrono::Utc::now();
    ensure!(
        observed <= current + chrono::Duration::seconds(2)
            && observed >= current - chrono::Duration::seconds(20),
        "历史观察时间已过期"
    );
    ensure!(
        !policy.browser || observation.is_browser,
        "浏览器观察缺少网站边界"
    );
    if policy.browser || observation.is_browser {
        let raw = observation
            .url
            .as_deref()
            .context("浏览器观察缺少可核对网页URL")?;
        let sanitized = safe_url(raw)?;
        let parsed = url::Url::parse(&sanitized)?;
        ensure!(
            policy
                .hosts
                .iter()
                .any(|h| Some(h.as_str()) == parsed.host_str().map(|h| h.trim_end_matches('.'))),
            "历史驱动返回未允许网站"
        );
        observation.url = Some(sanitized);
    } else {
        ensure!(observation.url.is_none(), "普通应用不能绕过网站允许规则");
    }
    Ok(observation)
}
fn append(
    app: &Workbench,
    cancel: &CancellationToken,
    generation: &str,
    epoch: u64,
    observations: Vec<Observation>,
) -> Result<()> {
    let _guard = app
        .computer_history
        .commit
        .lock()
        .map_err(|_| anyhow::anyhow!("历史存储锁损坏"))?;
    if cancel.is_cancelled()
        || app
            .computer_history
            .shutting_down
            .load(std::sync::atomic::Ordering::Acquire)
    {
        return Ok(());
    }
    let config = configuration(app)?;
    if !config.enabled || config.paused || config.generation.as_deref() != Some(generation) {
        return Ok(());
    }
    let mut data = clean_timeline(app)?;
    if data.epoch != epoch {
        return Ok(());
    }
    let observations = observations
        .into_iter()
        .map(|v| validate_observation(v, &config))
        .collect::<Result<Vec<_>>>()?;
    let mut changed = false;
    for observation in observations {
        let version = sha(&serde_json::to_vec(&serde_json::to_value(&observation)?)?);
        if data
            .events
            .last()
            .is_some_and(|e| e.source_version == version)
        {
            continue;
        }
        data.events.push(Event {
            id: crate::types::id("history"),
            capture_revision: config.revision,
            capture_generation: generation.into(),
            source_version: version,
            received_at: now(),
            observation,
        });
        changed = true;
    }
    if changed {
        data.revision = next(data.revision)?;
        prune(&mut data)?;
        write_timeline(app, &data)?;
    }
    Ok(())
}
async fn collect(
    app: Weak<Workbench>,
    mut driver: Driver,
    cancel: CancellationToken,
    generation: String,
) {
    let result=async{loop{let epoch={let Some(app)=app.upgrade()else{break};let _guard=app.computer_history.commit.lock().map_err(|_|anyhow::anyhow!("历史存储锁损坏"))?;clean_timeline(&app)?.epoch};let result=driver.request(json!({"action":"history_poll"}),&cancel).await?;ensure!(result["accessibility"]==true,"Accessibility授权已撤销，采集暂停");let raw=result["observations"].as_array().filter(|v|v.len()<=8).context("历史响应超过8项或格式无效")?;let observations=raw.iter().map(|v|serde_json::from_value(v.clone()).map_err(Into::into)).collect::<Result<Vec<Observation>>>()?;if let Some(app)=app.upgrade(){append(&app,&cancel,&generation,epoch,observations)?;}else{break}tokio::select!{biased;_=cancel.cancelled()=>break,_=tokio::time::sleep(Duration::from_secs(1))=>{}}}Ok::<(),anyhow::Error>(())}.await;
    driver.stop().await;
    if let Err(error) = result
        && !cancel.is_cancelled()
        && let Some(app) = app.upgrade()
        && let Ok(_guard) = app.computer_history.commit.lock()
        && let Ok(mut config) = configuration(&app)
        && config.generation.as_deref() == Some(&generation)
    {
        config.paused = true;
        config.generation = None;
        config.last_error = Some(
            if error.to_string().contains("Accessibility") {
                "Accessibility授权不可用，已暂停；没有请求权限"
            } else {
                "只读驱动、协议或允许规则校验失败，已暂停；请检查设置后明确开始"
            }
            .into(),
        );
        if let Ok(revision) = next(config.revision) {
            config.revision = revision;
            let _ = write_config(&app, &config);
        }
    }
}
impl Service {
    pub async fn shutdown(&self, app: &Workbench) -> Result<()> {
        self.shutting_down
            .store(true, std::sync::atomic::Ordering::Release);
        {
            let _guard = self
                .commit
                .lock()
                .map_err(|_| anyhow::anyhow!("历史存储锁损坏"))?;
            if let Some(worker) = self
                .active
                .lock()
                .map_err(|_| anyhow::anyhow!("历史进程锁损坏"))?
                .as_ref()
            {
                worker.cancel.cancel();
            }
        }
        let _permit = self.control.acquire().await?;
        stop_worker(app).await?;
        let worker = self
            .maintenance
            .lock()
            .map_err(|_| anyhow::anyhow!("历史保留任务锁损坏"))?
            .take();
        if let Some(worker) = worker {
            worker.cancel.cancel();
            worker.task.await?;
        }
        let _guard = self
            .commit
            .lock()
            .map_err(|_| anyhow::anyhow!("历史存储锁损坏"))?;
        let mut config = configuration(app)?;
        if config.enabled && !config.paused {
            config.paused = true;
            config.generation = None;
            config.revision = next(config.revision)?;
            write_config(app, &config)?;
        }
        Ok(())
    }
}
pub fn start_maintenance(app: &Arc<Workbench>) -> Result<()> {
    let mut slot = app
        .computer_history
        .maintenance
        .lock()
        .map_err(|_| anyhow::anyhow!("历史保留任务锁损坏"))?;
    ensure!(slot.is_none(), "历史保留任务已启动");
    let weak = Arc::downgrade(app);
    let cancel = CancellationToken::new();
    let token = cancel.clone();
    let task = tokio::spawn(async move {
        loop {
            tokio::select! {biased;_=token.cancelled()=>break,_=tokio::time::sleep(Duration::from_secs(60))=>{}}
            if let Some(app) = weak.upgrade() {
                if let Ok(_guard) = app.computer_history.commit.lock() {
                    let _ = clean_timeline(&app);
                }
            } else {
                break;
            }
        }
    });
    *slot = Some(Worker { cancel, task });
    Ok(())
}
fn query(app: &Workbench, body: &Value) -> Result<Value> {
    let q = body["q"].as_str().unwrap_or("");
    ensure!(q.len() <= 300, "历史搜索最多300字节");
    let number = |key: &str, default: usize| -> Result<usize> {
        if let Some(s) = body[key].as_str() {
            Ok(s.parse()?)
        } else {
            Ok(body[key].as_u64().map(|v| v as usize).unwrap_or(default))
        }
    };
    let offset = number("offset", 0)?;
    let limit = number("limit", 50)?;
    ensure!(
        offset <= EVENT_LIMIT && limit > 0 && limit <= 50,
        "历史分页超出范围"
    );
    let _guard = app
        .computer_history
        .commit
        .lock()
        .map_err(|_| anyhow::anyhow!("历史存储锁损坏"))?;
    let data = clean_timeline(app)?;
    let needle = q.to_lowercase();
    let events = data
        .events
        .iter()
        .rev()
        .filter(|e| {
            needle.is_empty()
                || format!(
                    "{}\n{}\n{}\n{}",
                    e.observation.name,
                    e.observation.title,
                    e.observation.text,
                    e.observation.url.as_deref().unwrap_or("")
                )
                .to_lowercase()
                .contains(&needle)
        })
        .collect::<Vec<_>>();
    Ok(
        json!({"revision":data.revision,"epoch":data.epoch,"events":events.iter().skip(offset).take(limit).collect::<Vec<_>>(),"next_offset":if offset+limit<events.len(){Some(offset+limit)}else{None},"total":events.len(),"retention_hours":HOURS}),
    )
}
async fn control(app: Arc<Workbench>, action: &str, body: &Value) -> Result<Value> {
    ensure!(body["reviewed"] == true, "请明确审核本地历史操作");
    let _permit = app.computer_history.control.acquire().await?;
    ensure!(
        !app.computer_history
            .shutting_down
            .load(std::sync::atomic::Ordering::Acquire),
        "历史服务正在关闭"
    );
    let before = configuration(&app)?;
    ensure!(
        body["revision"] == before.revision,
        "历史设置版本已变化，请刷新后核对"
    );
    if action == "inspect" {
        let cancel = CancellationToken::new();
        let mut driver = Driver::spawn(&app, &cancel).await?;
        let result = driver
            .request(json!({"action":"history_status"}), &cancel)
            .await;
        driver.stop().await;
        return result;
    }
    let allowed = if action == "configure" {
        Some(applications(&body["applications"])?)
    } else {
        None
    };
    if matches!(action, "delete" | "clear") {
        let _guard = app
            .computer_history
            .commit
            .lock()
            .map_err(|_| anyhow::anyhow!("历史存储锁损坏"))?;
        ensure!(
            body["timeline_revision"] == clean_timeline(&app)?.revision,
            "历史时间线刚变化，请刷新后核对"
        );
    }
    if action == "start" {
        ensure!(!before.applications.is_empty(), "请先审核允许应用和网站");
    }
    stop_worker(&app).await?;
    ensure!(
        configuration(&app)?.revision == before.revision,
        "采集状态已变化，已停止旧观察器；请刷新核对"
    );
    let mut after = before.clone();
    after.revision = next(before.revision)?;
    after.generation = None;
    after.last_error = None;
    if action == "start" {
        let cancel = CancellationToken::new();
        let mut driver = Driver::spawn(&app, &cancel).await?;
        let started = driver
            .request(
                json!({"action":"history_start","applications":before.applications}),
                &cancel,
            )
            .await;
        if !started
            .as_ref()
            .is_ok_and(|v| v["accessibility"] == true && v["running"] == true)
        {
            driver.stop().await;
            after.paused = after.enabled;
            after.last_error = Some("已有Accessibility授权或只读驱动不可用；没有请求权限".into());
            write_config(&app, &after)?;
            anyhow::bail!("无法开始本地历史；请检查已有Accessibility授权，没有自动请求权限");
        }
        if app
            .computer_history
            .shutting_down
            .load(std::sync::atomic::Ordering::Acquire)
        {
            driver.stop().await;
            anyhow::bail!("历史服务正在关闭，未开始采集");
        }
        let generation = uuid::Uuid::new_v4().to_string();
        after.enabled = true;
        after.paused = false;
        after.generation = Some(generation.clone());
        {
            let _guard = app
                .computer_history
                .commit
                .lock()
                .map_err(|_| anyhow::anyhow!("历史存储锁损坏"))?;
            write_config(&app, &after)?;
        }
        let weak = Arc::downgrade(&app);
        let token = cancel.clone();
        let task = tokio::spawn(collect(weak, driver, token, generation));
        *app.computer_history
            .active
            .lock()
            .map_err(|_| anyhow::anyhow!("历史进程锁损坏"))? = Some(Worker { cancel, task });
    } else {
        match action {
            "configure" => {
                after.applications = allowed.context("缺少允许规则")?;
                after.paused = after.enabled;
            }
            "pause" => {
                after.paused = after.enabled;
            }
            "stop" => {
                after.enabled = false;
                after.paused = false;
            }
            "delete" | "clear" => {
                after.paused = after.enabled;
            }
            _ => anyhow::bail!("未知历史控制操作"),
        }
        let _guard = app
            .computer_history
            .commit
            .lock()
            .map_err(|_| anyhow::anyhow!("历史存储锁损坏"))?;
        if matches!(action, "delete" | "clear") {
            let mut data = clean_timeline(&app)?;
            ensure!(
                body["timeline_revision"] == data.revision,
                "历史时间线刚变化，已停止采集；请刷新核对"
            );
            if action == "clear" {
                data.events.clear();
            } else {
                let ids = body["ids"]
                    .as_array()
                    .filter(|v| !v.is_empty() && v.len() <= 50)
                    .context("请选择1–50条记录")?;
                let set = ids
                    .iter()
                    .map(|v| v.as_str().context("历史标识无效"))
                    .collect::<Result<BTreeSet<_>>>()?;
                ensure!(
                    set.len() == ids.len()
                        && set
                            .iter()
                            .all(|id| data.events.iter().any(|e| e.id.as_str() == *id)),
                    "历史记录已删除或无效"
                );
                data.events.retain(|event| !set.contains(event.id.as_str()));
            }
            data.revision = next(data.revision)?;
            data.epoch = next(data.epoch)?;
            write_timeline(&app, &data)?;
        }
        write_config(&app, &after)?;
    }
    response(&app)
}
pub async fn handle(
    app: Arc<Workbench>,
    method: &str,
    parts: &[&str],
    body: &Value,
    query: &Value,
) -> Result<Value> {
    match (method, parts) {
        ("GET", []) => response(&app),
        ("PUT", []) => control(app, "configure", body).await,
        ("GET", ["timeline"]) => self::query(&app, query),
        ("GET", ["grant"]) => references::grant_view(&app, query),
        ("PUT", ["grant"]) => references::save_grant(&app, body).await,
        ("POST", ["export"]) => references::export(&app, body),
        ("POST", ["reference"]) => references::reference(&app, body).await,
        ("POST", [action @ ("inspect" | "start" | "pause" | "stop" | "clear" | "delete")]) => {
            control(app, action, body).await
        }
        _ => anyhow::bail!("本地历史请求无效"),
    }
}

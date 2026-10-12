use anyhow::{Result, ensure};
use fs2::FileExt;
use std::path::PathBuf;

fn main() -> Result<()> {
    #[cfg(feature = "embedded")]
    let _arg0_guard = codex_arg0::arg0_dispatch();
    tokio::runtime::Builder::new_multi_thread()
        .thread_stack_size(8 * 1024 * 1024)
        .enable_all()
        .build()?
        .block_on(serve())
}
async fn serve() -> Result<()> {
    let mut data = PathBuf::from("workbench-data");
    let mut workspace = std::env::current_dir()?;
    let mut web = PathBuf::from("../workbench/web/dist");
    let mut port = 8001u16;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--data" => {
                data = PathBuf::from(
                    args.next()
                        .ok_or_else(|| anyhow::anyhow!("--data 缺少参数"))?,
                )
            }
            "--workspace" => {
                workspace = PathBuf::from(
                    args.next()
                        .ok_or_else(|| anyhow::anyhow!("--workspace 缺少参数"))?,
                )
            }
            "--web" => {
                web = PathBuf::from(
                    args.next()
                        .ok_or_else(|| anyhow::anyhow!("--web 缺少参数"))?,
                )
            }
            "--port" => {
                port = args
                    .next()
                    .ok_or_else(|| anyhow::anyhow!("--port 缺少参数"))?
                    .parse()?
            }
            "--help" => {
                println!(
                    "codex-workbench [--data DIR] [--workspace DIR] [--web DIST] [--port 8001]"
                );
                return Ok(());
            }
            "--build-info" => {
                println!(
                    "{}",
                    serde_json::json!({"name":"codex-workbench","version":env!("CARGO_PKG_VERSION"),"embedded":cfg!(feature="embedded")})
                );
                return Ok(());
            }
            _ => anyhow::bail!("未知参数 {arg}"),
        }
    }
    std::fs::create_dir_all(&data)?;
    let lock = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(data.join("worker.lock"))?;
    ensure!(
        lock.try_lock_exclusive().is_ok(),
        "工作台已启动，请勿使用多个 worker"
    );
    let app = codex_workbench::Workbench::open(data, workspace)?;
    let listener = tokio::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, port)).await?;
    *app.runtime.address.lock().await = listener.local_addr()?.to_string();
    tokio::spawn(codex_workbench::api::scheduler(app.clone()));
    println!("Codex 工作台：http://{}", listener.local_addr()?);
    axum::serve(listener, codex_workbench::api::router(app.clone(), web))
        .with_graceful_shutdown(async move {
            let _ = tokio::signal::ctrl_c().await;
            let runs: Vec<_> = app.runtime.active.lock().await.values().cloned().collect();
            for ctx in &runs {
                ctx.cancel.cancel();
            }
            for job in app.runtime.jobs.lock().await.values() {
                job.cancel.cancel();
            }
            for _ in 0..100 {
                if app.runtime.active.lock().await.is_empty() {
                    break;
                }
                tokio::time::sleep(std::time::Duration::from_millis(50)).await;
            }
        })
        .await?;
    drop(lock);
    Ok(())
}

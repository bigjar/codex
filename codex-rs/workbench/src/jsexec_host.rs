//! Dedicated stdio-only official code-mode host. No Workbench API is started.
#[tokio::main(flavor = "current_thread")]
async fn main() -> anyhow::Result<()> {
    v8::V8::set_flags_from_string("--max-old-space-size=256");
    codex_code_mode_runtime::initialize_v8(codex_code_mode_runtime::V8JitMode::Disabled)
        .map_err(anyhow::Error::msg)?;
    codex_code_mode_host::run_stdio().await
}

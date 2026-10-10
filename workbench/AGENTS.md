# Embedded workbench

The existing `/Users/wangjie/Documents/code/langgraph` project is a read-only
behavioral reference. Never write to its source, credentials, or databases.

The workbench is Rust + TypeScript. No Python runtime and no external Codex
app-server process are permitted. The official kernel is embedded through a
single runtime facade. Keep upstream core sources unchanged wherever possible.

Durable runtime and API contracts belong in `docs/runtime.md`; verification
commands and coverage belong in `docs/testing.md`. `docs/migration.md` records
remaining work and must not label unimplemented or unverified behavior complete.

Use temporary workspaces and fake model endpoints for tests. Live model checks
must be explicitly reported; a passing build is not proof of feature parity.

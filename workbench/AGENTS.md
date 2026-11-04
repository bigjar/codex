# Workbench

The existing `/Users/wangjie/Documents/code/langgraph` project is a read-only
behavioral reference. Never write to its source, credentials, or databases.

The workbench is Rust + TypeScript. No Python product runtime is permitted.
The user explicitly requested migration to a supervised local official Codex
app-server process on 2026-10-20. Keep UI, data, authorization/approval, evidence,
budgets and recovery in the host adapter; preserve existing data/configuration.
Use the official app-server protocol for conversations. Keep necessary upstream
host-extension interfaces minimal, default-preserving and exact-patch checked.

Durable runtime and API contracts belong in `docs/runtime.md`; verification
commands and coverage belong in `docs/testing.md`. `docs/migration.md` records
remaining work and must not label unimplemented or unverified behavior complete.

Use temporary workspaces and fake model endpoints for tests. Live model checks
must be explicitly reported; a passing build is not proof of feature parity.

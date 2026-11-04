# Command hooks and App context

Status: complete for this batch (2026-10-27). Gap item 3 remains partial.

1. Extend explicit content trust to synchronous command PreToolUse/PostToolUse.
   Keep official matching/input/output semantics, but adapt execution through the
   host command sandbox, per-call approval, cancellation, evidence and unknown
   outcome rules. Never enable the engine's direct process launcher.
2. Add scoped, idempotent App context and message operations. Approve context
   publication before replacing its durable snapshot; only future ordinary turns
   use the latest approved context. App messages use the official conversation
   path after approval. Preserve provenance and external-context memory rules.
3. Extend the existing bridge/panel and fixtures. Verify normal and denied paths,
   approval refresh, execution cancellation/deadline, revocation, cold recovery,
   cross-scope rejection and no replay with real local fixtures.
4. Run focused checks, shared Rust/Web/Electron regression and builds serializing
   Cargo binaries used by integration tests. Update runtime/testing/migration and
   save evidence. No installed-app replacement or live paid models.

Async/prompt/agent hooks, remaining native events and network/device App abilities
remain outside this batch.

Acceptance: 206 Workbench Rust tests passed with four test threads, 27 Web groups,
11 shell-state tests, 4 desktop unit tests and the real Electron lifecycle passed.
Clippy, formatting, no-default library check, upstream boundary and development
builds passed. Includes scratch symlink rejection and ordinary queued turns after
App operations. Failures and their fixes are retained in the
[evidence report](../../analysis/plugin-command-context-20261027/report.md).

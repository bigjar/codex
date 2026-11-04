# Prompt and agent hook evaluators

Status: complete (2026-10-28).

Implement host-owned synchronous prompt/agent handlers for the existing four
supported events. The official engine currently skips these placeholders, so
adapt them to the existing private executor while preserving official matching
and control-output parsing. No upstream patch, async model handler or arbitrary
native events.

1. Validate complete reviewed definitions, reuse per-call approval, atomically
   claim durable evaluation receipts and refuse unconfirmed replay.
2. Prompt reuses provider transport/reservations. Agent uses an isolated official
   app-server session with only read/list/search tools, no product chat binding,
   nested hooks, collaboration, memory, writes or external connectors.
3. Share parent budgets and cancellation, bound evaluation time/turns/output, keep
   all model/tool evidence under the owning run. Require strict boolean verdicts,
   map rejection through existing event semantics, clean up scoped processes.
4. Show evaluation status and restore existing approval/evidence after refresh;
   cold receipts become interrupted, never resubmitted automatically. Verify real
   local fake-provider flows, cancellation, timeout, denial/revocation, budget,
   no replay and isolation; run focused/shared gates and save evidence.

Keep runtime/testing/migration current. Preserve existing changes and installation;
no paid-model or external account checks.

Verified: 36 focused Rust, 218 full Rust, 30 Web groups, 11 state tests,
4 desktop unit tests and real Electron; format, Clippy, no-default, upstream
boundary and builds passed. Evidence: [report](../../analysis/plugin-model-hooks-20261028/report.md).
First-load macOS loader delay is preserved separately; no paid model or installation check.

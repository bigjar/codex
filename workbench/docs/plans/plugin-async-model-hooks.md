# Async prompt/agent hooks

Status: resolved (2026-10-28).

Completed after the host first-start fix restored 223/0 at the default four-thread
Rust gate. Keep the symbol policy and all original startup deadlines/assertions.

1. Permit boolean async on prompt/agent definitions. Reuse the existing background
   registry, model evaluator identity, per-call approval, provider reservations,
   read-only official agent session and owned cleanup; no new scheduler/transport.
2. Keep strict verdicts and bounded time/output/agent turns. Background negatives
   require attention but cannot veto an already delivered input, trigger revision
   or inject context. Correlate async and model receipts and all child evidence.
3. Cancel/revoke/time/budget propagation must drain provider/agent work before
   terminal/queue advancement. Cold receipts never reissue inference; read-only
   evaluations must not invent unknown filesystem mutations.
4. Verify normal/negative/invalid/denied, concurrent claim/queue, pending/running
   cancel/deadline/revoke/budget and cold/refresh recovery with local fixtures;
   run focused/shared Rust, Web and Electron gates and update durable docs.

Result: 227/0 full Rust (four threads), 34 shared Apps/hooks, 32 browser groups,
11 shell-state tests, four desktop unit tests and real Electron passed. Format,
Clippy all targets, no-default library, upstream boundary and builds passed.
No startup deadline/assertion changes or host prewarm. Durable contracts are in
[runtime.md](../runtime.md), check selection in [testing.md](../testing.md),
evidence in [the report](../../analysis/plugin-async-model-hooks-20261028/report.md).

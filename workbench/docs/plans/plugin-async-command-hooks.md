# Asynchronous command hooks

Status: complete (2026-10-27).

Add async:true command handlers for the four host-supported events. Reuse official
schema/matching and event templates, adapting scheduling in the host; never enable
the hook engine's direct process launcher. MCP async and prompt/agent handlers stay
unsupported. Async output is evidence only, never a retroactive control decision.

1. Extend validated configuration and content trust. Atomically claim a scoped
   background receipt before scheduling; duplicate/cold receipts cannot execute again.
2. Run through the existing command dispatch, approval, sandbox, mutation ordering,
   shared run budget/cancellation and unknown-outcome evidence. Permit model/read-only
   work to continue, then drain jobs before acceptance, terminal state or queue advance.
3. Expose durable status and scoped cancellation in the existing conversation/evidence
   UI. Refresh reconnects to existing jobs/approvals; cold recovery records interrupted
   or unknown work and does not automatically relaunch commands.
4. Test normal/nonblocking completion, ignored control output, approval denial,
   cancellation, timeout, revocation, budget, concurrent claims, crash/refresh recovery
   and post-hook acceptance with real local fixtures. Run focused and shared gates
   against fixed development binaries, update current docs and save evidence.

No installation replacement, external account or paid model checks.

Acceptance: final single-pass 214 Workbench Rust tests, 29 Web groups, 11 shell-state
checks, four desktop unit tests and real Electron passed. Clippy all-targets,
format, no-default library check, upstream boundary and development builds passed.
Includes shared-budget pause, scoped cancellation, unknown evidence, queue drain,
ignored control output, Stop mutation revalidation and narrow controls. Earlier
failures and exact limits are retained in the
[evidence report](../../analysis/plugin-async-hooks-20261027/report.md).

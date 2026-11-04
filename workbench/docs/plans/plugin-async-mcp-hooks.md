# Async MCP hooks

Status: implemented; scoped flows verified; shared Rust gate limitation recorded (2026-10-28).

Extend the existing four-event host adapter with mcp_tool async:true/false.
Reuse the async command registry, normal external dispatch, connection authority,
approval, shared budgets, durable receipts, cancellation and final drain. No
upstream schema/engine patch or new transport/scheduler. Background control output
stays evidence only; an unconfirmed remote mutation stays unknown, never retried.

1. Adapt reviewed asynchronous MCP definitions to a private executor identity,
   preserving official argument expansion and exact remote target. Generalize
   existing scheduler receipts/success/unknown evidence without breaking commands.
2. Verify HTTP/stdio real fixtures: nonblocking reads/model, approval, same-handler
   dedup, failures, cancellation/deadline/revocation/budgets, cleanup and cold
   recovery without replay. Cover external unknown identity and read-only policy.
3. Reuse UI controls; verify approval/running refresh, queue drain, no late replay
   and narrow layout through real host/kernel/browser. Preserve current changes.
4. Run focused and shared gates against stable preflighted artifacts; update
   runtime/testing/migration and save logs/checks. No paid provider or installation.

Evidence: [report](../../analysis/async-mcp-hooks-20261028/report.md). Four focused Rust
and all 30 Apps/hooks cases pass; final 31 Web groups, 11 state tests, 4 desktop
unit tests and real Electron pass. Full Rust package: 221 passed, 1 existing
attachment-host startup deadline failure, still non-green; no timeout relaxation.

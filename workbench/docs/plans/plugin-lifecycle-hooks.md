# User submission and completion hooks

Status: complete (2026-10-27).

Continue gap item 3 with synchronous UserPromptSubmit and Stop hooks. Reuse the
official engine, existing MCP/command executor, reviewed project content, normal
runs, approvals, evidence, budgets and cancellation. Do not enable the hook engine's
direct process launcher or async/agent/prompt handlers.

1. Extend validation and standard command-event input adaptation. Add durable
   lifecycle phase receipts so refresh/restart cannot repeat a hook phase.
2. Run submission hooks after native identity exists and before initial model
   input, covering ordinary/queued turns and approved App messages. Steers and
   internal review/correction feedback do not count as new user submissions.
3. Run Stop against the final model text, allowing one bounded correction in the
   same permission/token/time scope. After every executed Stop (including a pass),
   recheck final evidence and any requested independent review; repeated blocking pauses instead of looping.
4. Verify real local command/MCP fixtures and browser approval/refresh/cancel/
   timeout/no-replay, then shared Rust/Web/Electron gates and development builds.
   Keep runtime/testing/migration current and save evidence. Preserve installation.

Acceptance: 210 Workbench Rust tests passed (four test threads), 28 Web groups,
11 shell-state tests, four desktop unit tests and real Electron passed. Clippy,
formatting, no-default library compilation, upstream boundary and development
builds passed. Includes passing Stop mutations invalidating old acceptance.
Earlier deadlines and fixes are preserved in the
[evidence report](../../analysis/plugin-lifecycle-hooks-20261027/report.md).
This completes this bounded slice, not all plugin Apps/hooks capabilities.

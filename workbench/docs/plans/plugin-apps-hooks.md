# Plugin Apps and hooks

Status: complete for the bounded slice below (2026-10-27). Gap-list item 3 remains
partial; command/async/native hooks and broader App capabilities are not enabled.

This is the first batch's historical scope. The subsequent command/context work
is tracked in [plugin-command-context.md](plugin-command-context.md).

Next gap-list item after attachments and elicitation. Reuse the existing connector,
RMCP, host tool dispatch, approvals, run lifecycle, evidence, shell and snapshots.

1. Add explicit per-project, content-bound hook trust. Use official hook schema,
   matching, argument expansion and result semantics for synchronous PreToolUse /
   PostToolUse MCP-tool handlers around host tools. Revalidate trust on execution;
   nested hook calls must not recurse. Command/prompt/agent, native-core events and
   arbitrary filesystem hook discovery remain disabled rather than bypass policy.
2. Preserve MCP App metadata and app/model tool visibility. Fetch bounded ui:// HTML
   using the official client; isolate views with a CSP-constrained sandbox proxy.
   Implement the standard initialize/input/result bridge, approved tool calls,
   cancellation, timeout and persisted request identities. Reuse ordinary runs for
   App operations; no automatic replay after browser/host restart.
3. Reuse the content panel for Apps and plugin settings for hook review/trust.
   Restore snapshots/results and action status on refresh, with explicit retry of
   read-only resource loading; unknown mutable outcomes require review.
4. Verify real local MCP HTTP/stdio fixtures, host/fake-model integration, security
   boundaries and browser lifecycle. Run focused checks first, then shared gates.

Current contracts belong in runtime.md, testing rules in testing.md, and completed
scope/remaining gaps in migration.md. No installed-app replacement or paid models.

Acceptance: 201 Workbench Rust tests, 27 Web browser groups, 11 shell-state tests,
4 desktop unit tests plus the real Electron lifecycle passed. Clippy, format,
no-default-feature library check, upstream boundary check and development builds
passed. See [evidence report](../../analysis/plugin-apps-hooks-20261027/report.md),
including the visually discovered iframe placement fix and final rerun.

# Switch NEXUS delegation to the embedded Codex agent controller

## Scope

Remove the workbench-owned `subagent*` tools and child-run scheduler. Enable the
kernel's multi-agent V2 tools for creation, messaging, interruption and waiting.
Keep workbench tools, approval, evidence, project boundaries and run budgets as
host integration, without implementing another agent scheduler.

## Sequence

1. Enable native tools and bridge kernel-created threads to the existing tool host.
2. Remove legacy delegation/catalog/runtime branches; reject legacy role-based
   child creation without altering saved history.
3. Verify actual embedded-kernel delegation, child tool execution, inherited
   tool policy, cancellation, persistence and native/PTC behavior with fake models.
4. Update current runtime/testing/delivery docs and record remaining limits.

## Risks and checks

Children must inherit the host's startup tool ceiling, including on cold reload,
so builtin commands cannot bypass approvals. If the current kernel does not
propagate this policy, keep the compatibility change as a narrow checked-in
upstream patch. Tool response routing must use the issuing child thread; child
text must not enter the main answer. Shutdown must stop all kernel threads and
in-flight host tools before committing the run terminal state.

Focused checks: workbench contracts, host_contracts and embedded tests; relevant
kernel policy inheritance checks if core changes; workbench format and Clippy;
Web conversation-segments regression if event projection changes. No paid models.

## Status

Complete. Current behavior is in ../runtime.md and the check map in ../testing.md.
Verified: 95 workbench tests, 2 focused core tests, all-target workbench Clippy,
format, Web build and 2 UI suites, plus exact upstream patch matching.
Evidence and limits: ../../analysis/native-agents-20261015/report.md.

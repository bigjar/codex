# Remaining native hook events

Status: complete (2026-10-28).

Baseline: async prompt/agent batch restored 227/0 Rust and 32 browser groups.
Preserve startup symbol policy, deadlines, assertions and ordinary upstream defaults.

1. Add the ten remaining official events using an explicit host-only Hooks override
   carried by existing thread extension data. Native SessionStart/End, SubagentStart/
   Stop, Pre/PostCompact, Interrupt and Pre/PostModelRequest come from real core
   dispatch. PermissionRequest also covers host-owned tool approval, never grants
   approval on behalf of the user. Keep existing four host phases unchanged.
2. Convert trusted snapshot handlers to private MCP delegate calls, preserving official
   matching, event input and control parsing. Delegate to existing host Executor,
   async registry, command/model/MCP execution, approval, budget and evidence.
   Never enable arbitrary project/native command discovery or nested evaluator hooks.
3. Bind native callback identity to owning process/thread, plugin digest, handler and
   unique invocation; durable claim/result, no replay after cold recovery. Cancelled
   owners cannot begin new effects. Bound SessionEnd by existing shutdown deadline;
   drain callbacks/tasks and revalidate before terminal state or queue advancement.
4. Test actual native boundaries, matching/control and approval isolation, sync/async
   handlers, cancellation/timeouts/budgets/revocation, warm/cold recovery and cleanup.
   Run focused and full shared gates, upstream defaults/patch boundary, Web/Electron;
   document exact semantics and any remaining boundary without claiming parity.


Validation complete: Workbench Rust233/0 (one OAuth child entry exercised by
parent), native focused6/0 including final strengthened family/deadline assertions,
Web33 groups, shell-state11, desktop4 units and realElectron. Upstream hooks182,
core hook runtime6 and inherited native child policy1 pass. Format, all-target
Clippy, no-default lib, exact upstream patches, launcher, build and byte identity
pass. Original unexecuted-copy15s gate passes7.08s; no deadline/assertion relaxation.

Durable behavior is in runtime.md/testing.md. Evidence, historical failed probes
and remaining boundaries are in
[the report](../../analysis/plugin-native-hook-events-20261028/report.md).

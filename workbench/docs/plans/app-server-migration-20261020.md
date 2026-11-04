# Local app-server migration

Status: complete (source/runtime and regression; installed application unchanged).

The user's current architecture instruction supersedes the former embedded-only
restriction. Target: Electron -> Workbench UI/policy adapter -> supervised local
official app-server -> Codex core. Preserve data/config, model gateway, dynamic
tools/PTC, approval/grants, evidence, file versions/restore, sandbox, native agents,
Todo/questions, memory, steering/queue/cancellation and recovery. No installed app
replacement without a verified package; this task first changes source/runtime.

1. Establish the official protocol/client boundary and the smallest explicit
   host-extension startup interface. Default upstream behavior must be unchanged.
2. Run official stdio app-server in an owned child. Reapply host tool ceilings on
   start/resume/delegation; bridge native lifecycle back over authenticated local
   callbacks. Keep providers/credentials in the existing gateway.
3. Adapt notifications, dynamic/server requests, steering and memory mode. Drain
   or interrupt all work before releasing process/data ownership; fail closed on
   transport loss without replaying effects. Retain rollout mappings/history.
4. Update launcher/health/build/package contracts, docs and exact patch checks.
5. Verify protocol/child-exit boundaries and all Workbench, official host-policy,
   Web and desktop lifecycle regressions using isolated fixtures. Report scope
   and remaining limits truthfully.

Current contracts are folded into runtime.md/testing.md. Validation and limits:
[report](../../analysis/app-server-migration-20261020/report.md).

# Todo and user question convergence

Status: complete (source and regression; no installed update).

Use the embedded kernel's real `update_plan` and `request_user_input` handlers.
Keep host Todo entities, unfinished-Todo completion gating, question UI/API and
pending/answered/interrupted persistence. Retain legacy/PTC names and free-text
questions through a shared compatibility adapter; the official synchronous
question tool requires options. Do not replace approvals with questions or open
other builtin tools. No production data/configuration changes or installed update.

1. Map official protocol types to the current host records. Capture native tool
   lifecycle evidence and progress; fail closed on host persistence/policy errors.
2. Advertise official controls and bridge their events/responses. Preserve root
   question isolation, shared budgets, cancellation, refresh and cold recovery.
3. Verify real embedded Chat/Responses and PTC/legacy paths using local fixtures,
   invalid inputs, cancellation/time limits, pending interaction reloads and
   approval separation. Run Workbench regressions, focused Web regressions,
   formatting/Clippy and exact upstream boundary checks.
4. Update runtime/test docs and a report with measured results and limitations.

The separately requested REA investigation inspects the installed official Codex
App's app-server launch and transport evidence read-only. Its observations do not
change Workbench's embedded-kernel architecture.

Results: 156 Workbench Rust cases, 20 official question cases, and six focused Web
groups passed. Final control tests cover ten scenarios. Web build, all-target
Clippy, format, no-embedded library check and exact upstream boundary passed.
Current behavior and check selection are in runtime.md/testing.md. Evidence and
limits: ../../analysis/todo-question-convergence-20261020/report.md. The separate
REA result is in that directory's rea/report.md; full-package graph recovery is
explicitly incomplete, and app-server attribution also uses observed processes
and direct packaged-source inspection.

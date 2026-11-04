# Host first-start timeout

Status: resolved and verified (2026-10-28).

Locate the original 15-second attachment-host readiness deadline failure and
loader-stage stalls. Preserve all existing assertions/deadlines and normal official
app-server startup/cleanup policy. Distinguish pre-main launch delay from Rust
initialization, and compare existing launch implementations before changing code.

1. Reproduce the first child launch with phase/PID evidence and controlled launch
   comparisons; identify the concrete cause rather than using prewarming/retries.
2. Fix the existing startup path and add a meaningful first-launch regression.
   Preserve authorization, descriptor/process ownership, cancellation and cleanup.
3. Run focused checks and full Workbench Rust to green without prewarm or skipped
   cases. Update runtime/testing/migration and retain prior failure evidence.
4. Only after that gate passes, resume the next priority from the current gap list.

Result: local Workbench dev/test symbol stripping restores first-start readiness.
Full standard Cargo regression: 223/0 at four threads, no prewarming. Fresh-copy
startup, original attachment checks, three browser groups and actual Electron pass.
Evidence: [report](../../analysis/host-first-start-20261028/report.md).

# Session protocol and state convergence

Status: complete. Source, development binary and regression verified; installed app/data/config preserved.
Evidence and remaining scope: [report](../../analysis/session-convergence-20261020/report.md).

1. Reuse version-matched official app-server protocol request/response types for
   current conversation calls. Validate initialize and response identity; never
   retry an ambiguous submitted request.
2. Make official thread/read authoritative for existing native binding and resume
   by id, never by a path that overrides id. Validate returned paths against the
   isolated NEXUS home. Do not rewrite/import legacy host messages or native history.
3. Provide native metadata/list/turn-pagination through read-only owned app-server
   queries, or the active run connection. Preserve UI responses and host run/
   approval/evidence/budget state; expose native metadata separately. Read-only
   connections must refuse inference starts and cannot run tools or call models.
4. Persist only native metadata/protocol receipts needed for binding and UI state,
   not another reconstructed native transcript. Native status cannot mark host
   acceptance complete or resolve unknown effects. A lost connection never resumes
   a run, sends a turn or replays a tool.
5. Add explicit custom-source listing to the official protocol/filter with a
   bounded exact patch; preserve default interactive-source filtering.
6. Validate real subprocess + local fake model cold/live history, identity/path
   mismatch, pagination, host/child cleanup, legacy data, cancellation and unknown
   effects. Run focused and full product regressions, Clippy/format/no-feature gates.

User-facing fork/revert and worktree handoff are separate product actions for the
later development-workflow batch. This batch does not erase audit data or change
what archival, approvals, acceptance or queue resumption authorize.

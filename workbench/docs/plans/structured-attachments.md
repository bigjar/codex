# Structured attachments

Status: implemented and attachment-specific/API/Web/Electron verification complete (2026-10-27).
Evidence and full-gate limitation: [report](../../analysis/structured-attachments-20261027/report.md).

Reuse scoped project-file snapshots, typed Codex image inputs, durable composer drafts,
queue revisions/idempotency and existing developer API authorization. Keep existing
plain-text clients and persisted records compatible; do not change upstream schemas.

1. Store immutable scoped PNG/JPEG and UTF-8 snapshots; expose metadata and safe previews.
   New-chat attachments belong to the project draft until atomically claimed by an
   accepted initial run. Existing-chat snapshots remain bound to their root/chat.
2. Carry attachment IDs through initial turns, steer, durable queue, drafts and history;
   revalidate scope/integrity/model modality before sending. Queues keep their own
   attachments rather than inheriting the previous run's attachments.
3. Add file selection, project selection, preview/removal and queue editing using existing
   components and persistence. Clear only accepted submissions; preserve later draft edits.
4. Verify API isolation/integrity/dedup/restart and real app-server Chat/Responses image/text
   projection, steer and queues using fake models; run focused and full Workbench gates.

PDF/Office parsing, rich document editors, remote uploads and installed release are separate
work. No live provider or user-data migration is needed for this stage. Durable contracts
and verification commands will be folded into runtime.md/testing.md at completion.

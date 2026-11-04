# MCP elicitation

Status: completed (2026-10-27).

1. Reuse the official RMCP typed callback and active-time timeout pause. Enable bounded
   form/URL elicitation only during an already authorized tool call, for HTTP and stdio.
   Discovery/initialization remain noninteractive; no upstream protocol changes.
2. Extend the existing interaction store/oneshot lifecycle with request identity,
   bounded deadlines, cancellation/drop cleanup and form draft revisions. Keep question,
   approval and elicitation responses distinct. Revalidate submitted values and authority;
   never replay a tool or reply after cancellation/restart.
3. Reuse question/approval card styles, render supported flat typed forms, persist partial
   edits, and restore pending requests/drafts through existing run snapshots/events.
4. Verify real MCP HTTP/stdio request/reply/cancel paths, schema rejection, duplicate and
   stale replies, timeout/drop/restart and real host/UI refresh with local fake services.
   Run focused checks and applicable regression gates; keep broader failures explicit.

Durable contracts and commands belong in runtime.md/testing.md. User-verification
cryptographic challenges and arbitrary nested/custom form widgets are separate work.

Evidence: [implementation and acceptance report](../../analysis/mcp-elicitation-20261027/report.md).
Current contracts and test-selection rules have been folded into runtime.md/testing.md.

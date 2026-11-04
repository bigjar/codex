# Git review and user terminal context

Preserve the embedded official runtime facade and upstream core. Extend user panels in this order:

1. Canonical server-generated hunks, stale snapshot checks, and isolated index transactions for staging/unstaging. Never accept arbitrary client patches or modify working files.
2. Merge-base branch comparison and individual commit comparison, resolved commit identities and separate local comment scopes.
3. Persist GitHub PR associations and bounded read-only API snapshots with head/base identity; expose review context to the Agent. No remote review/comment publication.
4. Read-only user PTY listing/output tools scoped to the active project, chat, and canonical root; explicit terminal reference from the composer. Retain output cursors and truncation evidence.

Verify real temporary Git repositories and PTYs, protected/foreign scopes, stale references, index locks, fake GitHub transport, native/PTC tool registration, web flows, and packaged desktop. Fold current behavior into runtime/testing docs after completion.

Completed 2026-10-13. Current contracts and limits are folded into ../runtime.md;
focused evidence and commands into ../testing.md. Verified 73 Rust tests across the
library/developer panels/native+PTC review context/contract/embedded/host/interactive
suites, five Web suites, all-target Clippy, formatting, Web build, and the packaged
macOS arm64 Electron app with minimal PATH. GitHub uses a local HTTP fixture and
models use local fake endpoints; no live/private GitHub or paid model validation.
Upstream kernel sources remain unchanged.

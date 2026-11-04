# Local memory P0/P1

Scope: opt-in official memory reading in NEXUS, isolated from the user's Codex
home. Preserve the existing project-fact records, API, tools and UI. The source
of original UI behavior is `analysis/local-memory-20261015/report.md` and its
byte-verified REA evidence. No new UI in this stage; original Personalization
and `/memories` controls belong to P3.

1. P0: typed host settings and effective per-chat/read configuration; freeze
   chat use/version at first accepted run, force generation/dual-write off,
   truthful NEXUS source, validate isolated home and selected memory tree.
2. P1: install the official read extension; allow only its list/read/search
   tools and map namespaced tools through the Chat adapter without changing
   Responses semantics. Preserve the old project facts as a separate source.
3. Verify with temporary homes and fake Chat/Responses endpoints: opt-in,
   summary injection into a subsequent chat, no injection when disabled,
   retrieval and citations, V1/V2 selection, path/symlink rejection, no writes,
   old fact compatibility, restart and immutable chat bindings.
4. Run focused Rust checks and the existing embedded/host/contracts regressions.
   Update runtime/testing/migration docs with proven scope. P2 generation and
   installation are outside this stage.

Status: P0/P1 completed and verified. 76 focused Rust tests, the expanded memory
scope fixture, format and all-targets Clippy pass. Original UI evidence, exact
input hashes, logs and limitations are in
`analysis/local-memory-p01-20261015/verification.json` and `result.md`.
No actual user memory or paid model calls. P2+ and installation remain subsequent work.

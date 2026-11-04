# Workbench capability convergence

## Scope and sequence

Keep Workbench's approval, evidence, budgets, project overrides and saved data as
host policy. Reuse official capability implementations behind those boundaries.
Do not modify unrelated working-tree changes. Keep upstream behavior unchanged;
small necessary compatibility interfaces must be exact, checked patches.

1. Skills: replace local discovery and YAML parsing with the official host skill
   loader/parser. Keep existing IDs, project/global switches, imported records,
   declarative plugin skills and the native/PTC `wb_skill` evidence path. Restrict
   discovery to the current project's three existing roots, report load errors,
   and revalidate the live catalog before returning a captured skill.
2. Plugins/MCP: adapt official discovery/client primitives to the existing
   connector records, authorization snapshots, approval and unknown-outcome
   rules. Verify HTTP/session/cancellation behavior before replacing the client.
3. Files/commands: compare official executors with Workbench's version checks,
   restore/evidence and sandbox rules. Replace compatible primitives behind host
   policy; preserve behavior where the official interface cannot express it.

Each batch has its own implementation and verification boundary. Complete and
report batch 1 before expanding the protocol/execution boundary in later batches.

## Verification

Batch 1: temporary project discovery/parser parity and isolation tests, API
import/override/error tests, native/PTC dispatch evidence and revocation tests,
embedded fake-model skill loading, Workbench format/Clippy and upstream boundary
check. No real credentials, user data migration or paid model calls.

## Status

Batch 1 complete: official project discovery and frontmatter parsing, with the
existing Workbench invocation/evidence adapter retained. The initial focused
suite passed 88 tests; final catalog/API tests and the added embedded native/PTC
skill scenario passed, as did all-target Clippy, format, upstream boundary and
Web build/integrations regression. Evidence and limits:
../../analysis/skills-convergence-20261019/report.md.

Batch 2 complete: official RMCP client and typed plugin manifest adapter,
with endpoint-bound credentials, bounded streaming, no tool-call replay,
cancellation cleanup, live authority revalidation and compare-and-set discovery
publication. A small HTTP body-stream constructor is the only new upstream
compatibility interface; existing behavior remains unchanged.
Verified: 100 distinct Workbench cases across the focused suite and protocol
extensions, 10 official HTTP stream regressions, final native/PTC kernel loop,
Clippy/format/upstream checks and Web build/integrations/plugin-picker. The SDK's
stricter rejection of mismatched response IDs is documented; host failure and
unknown-effect rules remain intact. Evidence and delivery limits:
../../analysis/mcp-convergence-20261019/report.md.

Batch 3 complete: official bounded file reads, deletion and directory creation,
with exact text edits, atomic replacement, rename, version/restore and pruning
kept behind the host policy. Foreground commands and managed jobs share one
official request/sandbox execution path. Timeout outputs and signal termination
retain unknown-effect evidence. The explicit macOS profile adds only the official
literal root-inode read needed by dyld, retaining protected file/network bounds.
Verified: 101 distinct Workbench cases across the focused suite and final
execution extensions, 10 official local filesystem regressions, all-target
Clippy, format, no-embedded library build and upstream boundary checks. No new
upstream patch, dependency or installed delivery. Evidence and limits:
../../analysis/execution-convergence-20261019/report.md.

Combined product regression and installed desktop delivery completed on
2026-10-20; see capability-regression-install-20261020.md and its evidence report.
Official skill selection/injection and full CLI parity remain unclaimed.
Durable behavior and test commands are in runtime.md/testing.md.

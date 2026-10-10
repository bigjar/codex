# Embedded workbench migration

Baseline: openai/codex `c3d3b142d10f4316b46e35aad7e5317e7e506cb7`, and the
current LangGraph workbench's runtime, recovery, quality and integration contracts.
All new implementation lives in this fork. The reference project stays untouched.

## Sequence

1. Embed the official kernel in a Rust host; port the React UI and API contracts.
2. Implement provider configuration and Responses/Chat compatibility, without
   requiring an OpenAI account.
3. Port workspace tools, approvals, PTC, safe edits and objective check evidence.
4. Port persistent runs, reconnect, cancellation, unknown-outcome recovery,
   acceptance, goals and bounded child tasks.
5. Port projects/worktrees, skills/plugins/MCP, scheduled tasks and memories.
6. Verify contracts with fake models, filesystem/sandbox tests and UI integration.
7. Add upstream synchronization and reproducible build/distribution commands.

## Acceptance boundaries

- No runtime import from the reference repository and no reference data writes.
- Browser disconnect is independent of run cancellation.
- One active run per conversation; configuration changes are rejected while busy.
- All tools, including PTC nested calls, cross the same policy and evidence boundary.
- Read-only children cannot mutate, run commands or expand their tool authority.
- Edits validate the observed version and restoration rejects later modifications.
- Unknown external effects are never blindly replayed and block completion.
- Finishing a model turn is distinct from passing objective acceptance.
- Old data imports are explicit, and a source database is never opened for writing.
- Upstream source and local extension differences remain reviewable.

Implementation and evidence status is maintained alongside the runtime and tests.

## Current delivery

The embedded host, copied TypeScript workbench, provider boundary, filesystem
tools, PTC, approvals, persistence, recovery, acceptance/review, goals, child
lifecycle, projects/worktrees, MCP/plugins/skills, jobs, schedules and sourced
memories are implemented. Current behavior is documented in `runtime.md` and
the checks in `testing.md`; passing builds alone are not the migration gate.

The latest official baseline was fetched and merged while the workbench remained
an extension crate. No official kernel source patch is required for own models.

## Remaining validation and limits

- No paid/live model evaluation was performed. Each real provider must pass the
  function-calling and protocol checks; only compatible text APIs are declared.
- Review refinement, asynchronous child follow-up, scheduler restart, service
  port binding, interrupted rollout resumption and worktree initialization have
  implementation paths, but not all have dedicated end-to-end regression tests.
- macOS arm64 is the verified host. Linux/Windows packaging and sandbox behavior
  have not been verified on those hosts; Linux service ingress is not forwarded.
- Legacy LangGraph databases/checkpoints and secret configurations are not
  automatically imported. Existing state remains in the original project.
- General semantic/vector memory retrieval, arbitrary Python PTC execution,
  native image tools and every toolchain's global cache are outside the declared
  current runtime. PTC is a constrained Rust interpreter and memory retrieval is
  project-scoped keyword retrieval.

Keep these limits explicit when deciding to switch business traffic. The old
workbench remains available until the real-model and business-task evaluation
meets the user's requirements.

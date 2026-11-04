# Development workflow convergence

Status: complete. Source and regression only; installed app/data/config preserved.
Full verification and final Web/Desktop supplements passed; evidence and remaining
limits are recorded in [the report](../../analysis/development-workflow-20261020/report.md).

1. Add explicit preview/confirm workflows for chat fork, context rewind and
   worktree handoff, using version-matched official thread/fork and worktree
   management. Current Legacy history cannot use thread/revert: rewind forks
   before a run's first native turn and rebinds the host chat, preserving the
   original rollout. Never hand-edit history or undo filesystem effects.
2. Keep host messages/runs/calls/events immutable. Store lineage/projection and
   binding receipts separately; inherited messages retain original evidence IDs.
   Preserve acceptance/review/progress on the next explicit run, with fresh tool
   grants and current permission checks. Reject unknown effects and active work.
3. Journal an operation before native/Git mutation. Idempotent completed retries
   return the saved result; ambiguous or abandoned operations block mutation and
   inference, never resubmit. Bind successful metadata changes atomically.
4. Reuse official WorktreeManager for new allocations/identity/removal, retaining
   existing flat bindings and preview/cleanup rules. Worktree handoff preserves
   files, uses a reviewed committed base, retains the old checkout, and requires
   fresh panel/draft/terminal scopes. No automatic merge/setup/cleanup.
5. Add controls within the current conversation UI; previews must state source,
   target, checkpoint, history/evidence and file effects before confirmation.
6. Test real owned app-server + local fake model, Git/worktree and browser paths:
   fork/cutoff/cold resume, lineage and audit identity, no inference during mutation,
   stale preview, idempotency/fault/restart, unknown effects, policy/approval/budget,
   old bindings, dirty sources, drafts, terminals and cleanup. Run full product
   regression and focused upstream worktree tests, format/Clippy/host-only gates.

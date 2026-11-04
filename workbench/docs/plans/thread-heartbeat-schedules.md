# 原聊天定时续办

Status: complete (2026-10-29).

Original gap4 follows the completed attachment, elicitation and controlled plugins
batches. Reuse existing cron/timezone parsing, schedule entities, start_run,
permissions/approval, budgets, per-chat exclusion, queue precedence and recovery.

1. Extract the current scheduler behind shared API/model-tool CRUD. Preserve legacy
   standalone read-only once/cron tasks. Add explicit target chat, finite budgets,
   read-only/workspace-write ceiling, complete editing and optimistic revision.
2. Claim a durable occurrence before start_run, use its idempotency key, defer busy
   chats without consuming the due slot, wait for owned cleanup before completion.
   Pause failures/interruption; cancel drains the original run; cold recovery never
   retries an uncertain occurrence. Preserve original startup/cancel deadlines.
3. Add durable in-app notices with changes/errors/all policy, attention notices,
   acknowledgement and stop-on-success; keep notifications outside model prompts.
   Add UI creation/editing, target/result links, cancellation and refresh recovery.
4. Prove real same-chat context, approvals, busy/queue handling, deadlines, cancellation,
   cold recovery/no replay, late completion/deletion, policy and UI. Run focused then
   shared Rust/Web/Electron and static/patch gates. Document local awake-host-only
   scheduling and explicit notification semantics; do not claim OS wake/remote service.


Verification also exposed a pre-existing shared model-hook deadline race: the
parent budget could expire before its timer cancellation, incorrectly yielding
timed_out. Use the existing absolute parent budget and add a no-outer-timer
regression, preserving the original1s/2s/3s assertions. Rerun shared Rust/Web.


Closed with complete Workbench Rust240/0 (one OAuth child entry exercised by
parent), schedule focused6/0, shared no-outer-timer budget regression1/0 and
Apps/hooks41/0. Final Web34 groups, shell-state11, desktop4 and realElectron pass;
format, Clippy, no-default lib, exact upstream, launcher, build/signature/byte
identity pass. Original15s fresh-image gate retained; final case13.71s.

Current semantics: runtime.md; test selection: testing.md. Evidence and unverified
boundaries: [report](../../analysis/thread-heartbeat-schedules-20261029/report.md).

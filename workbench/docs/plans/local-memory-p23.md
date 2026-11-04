# Local memory P2/P3

P2 must pass before P3 UI implementation begins. Preserve manual project facts,
NEXUS-owned home/state and truthful Custom(nexus) rollout identity. No implicit
imports from original Codex, no background calls before explicit opt-in.

1. Add a small backward-compatible official writer option for exact sources and
   an awaitable full pipeline (including consolidation completion). Keep the old
   entry point's defaults and lease/retry/validation semantics.
2. Own a host-level worker with independent provider route, model selection,
   token/time limits, cancellation and persisted outcomes. Schedule only while
   no foreground runs are active; stop/join before foreground/config/reset/exit.
3. Persist real chat generation eligibility independently of immutable use/version.
   Reuse official extraction/consolidation/read modules; do not fake file output.
4. Prove real source rollout → strict extraction → actual agent tool writes →
   validated consolidation → next-chat injection with fake model endpoints.
   Cover source/idle/generation filtering, failures/backoff, budget/cancel/reset
   and manual facts/home preservation. Review the scoped upstream patch.
5. Only after P2 passes, implement P3 from original static REA evidence: global
   Settings → Personalization rows and /memories dialog, original ordering,
   labels, locks, reset confirmation and real failures. No invented dashboard.
6. Run focused Rust/Web regressions; keep current contracts and testing maps in
   sync. Installation rollout is not requested in this stage.

Status: P2 and P3 implementation and focused Rust/Web verification passed. Final
evidence is in `../../analysis/local-memory-p23-20261015/result.md`. The separate
native-agent migration shares some files; its upstream patch and checks are recorded
independently; final all-targets Clippy is still blocked by that changing test scope,
while production and memory/host focused Clippy passes. No original GUI pixel parity, real-provider quality or installation
rollout is claimed by this memory delivery.

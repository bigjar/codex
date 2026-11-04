# Browser service, phase one

Implement browser control in the workbench extension without changing upstream
core. Rust owns a lazily started, authenticated loopback TypeScript/Playwright
service. Browser contexts are isolated by workspace and chat; commands in a
context are serial. Navigation and UI actions use the existing approval and
evidence boundary. Snapshot references require the current revision.

1. Add the service and real-browser protocol tests (authentication, isolation,
   stale references, serial commands, cancellation and unknown outcomes).
2. Add Rust lifecycle management and `browser_*` tools, including cancellation,
   evidence and read-only/child restrictions.
3. Exercise the real embedded kernel with a local deterministic model and form
   endpoint: navigate, inspect, fill, submit, inspect the observed result.
4. Update build/start/package scripts and current runtime/testing documentation.

Phase one returns bounded text snapshots and uses an independent visible
Chromium window. Vision/model image forwarding, embedded browser preview,
persistent sign-ins, external browser attachment and iframe/multi-tab workflows are
later phases. Tests use temporary state, headless Chromium and fake models;
they must not be described as live model quality verification.

Implementation is complete; current contracts and verification commands are
maintained in `../runtime.md` and `../testing.md`. The form loop and cancellation
passed real Chromium tests with the embedded kernel in native/PTC modes.

The long-page follow-up preserves actionable snapshot metadata during model
projection, adds filtered snapshots and keyboard submission, follows an
action-created popup as the main page, and verifies terminal details for failed
model requests. Root/full provider endpoint parsing is shared with review.

The later Web panel phase changes the default to headless and adds same-page
preview/manual input. See `browser-panel.md` and the current runtime contract;
the independent visible window above describes the original first-phase delivery.

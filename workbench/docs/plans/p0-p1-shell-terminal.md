# P0/P1 shell and terminal migration

Requested 2026-10-15. Preserve current user changes and embedded Rust runtime.

1. Freeze the current reference version/digests and current source/installed build.
   Supplement shell, terminal, pane and CSS evidence using original shipped code.
   Runtime access to the original Codex window was denied by Computer Use safety
   policy; do not bypass that restriction. Keep runtime-only appearance unknown.
2. Define scoped shell state, content registration, pane/tab ownership and legacy
   preference migration before replacing individual view flags.
3. Integrate terminal sessions with shared pane/tab lifecycle: reuse on open,
   explicit new tab, session close versus pane hide, focus, supported docking,
   size/order persistence and honest stale-session restoration.
4. Connect other existing content only to destinations established by evidence;
   preserve dirty drafts, current browser/computer leases and unknown reference
   behavior. Do not implement P2/P3 features during this migration.
5. Run focused state/real-PTY/UI regressions, then independent read-only review,
   desktop unit/lifecycle and packaged candidate checks. Current behavior and
   verification map remain in runtime.md/testing.md/desktop.md.
6. Back up the installed NEXUS app; update it only after candidate checks pass.
   Preserve its user-data binding and native helper identity. Verify the actual
   installed build manifest, signatures and launch/lifecycle; retain rollback.

Evidence and acceptance ledger: `../../analysis/p0-p1-20261015/`.
Status: implementation, reference-byte verification, full Web and installed-path
isolated Electron checks passed; app and cold data backed up and package replaced.
Original-profile launch, history/draft restoration and both native permissions
now pass after user OS authentication and standard System Settings removal and
re-addition of the current installed app. Its About build matches the verified
manifest; helper bytes, signatures and source fingerprint match the candidate.
This scoped shell/terminal implementation and production update are complete.
The broader original-runtime/global-navigation gaps remain in state-baseline.md.

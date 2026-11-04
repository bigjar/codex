# Combined capability regression and installed update — 2026-10-20

## Delivery sequence

1. Record current installed identity, bound data/profile paths and native helper
   identity. Run complete verify.sh plus the official filesystem/HTTP regressions
   for the three capability batches. Fix failures with current contract evidence;
   repeat affected gates and then complete any interrupted regression stages.
2. Build the tested source into an isolated desktop candidate. Keep the installed
   app running until the candidate passes manifest/signature and isolated minimal
   PATH lifecycle checks. Preserve native helper signed bytes where its sources
   are unchanged. Record source/compiled artifact identities.
3. Quit the installed app normally so drafts/config settle and owned workers stop.
   Cold-back up its app, bound data directory and complete Electron user profile
   with private permissions. Verify integrity and record preservation hashes,
   counts and settings identities without printing credentials or user content.
4. Stage/verify the candidate on the installation volume, replace the app with a
   retained rollback copy, and run isolated lifecycle tests at the actual installed
   path. Reopen the unchanged original profile/data binding and verify build,
   history/drafts/settings, permission readback and startup. Do not submit a real
   model request or reset user data/configuration.
5. Roll back if the installed candidate cannot start or corrupts persisted state.
   Keep backups and exact evidence; do not claim TCC permissions survive a new
   signature without actual readback. Stop before any OS authentication that
   requires the user, with a concrete result ready for review.

## Status

Complete. Full product regression, supplementary official execution checks,
candidate/installed minimal-PATH lifecycles, signatures/source identity and
original-profile preservation passed. User completed macOS authentication;
normal rebind/restart restored the same two native permissions, verified by
actual readback. Private cold rollback backup retained. Evidence:
../../analysis/capability-regression-install-20261020/report.md.

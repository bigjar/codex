# Changes panel reconstruction

Completed 2026-11-04. Version0.6.16 is installed in the original application
directory, verified using isolated and preserved-profile Electron acceptance,
and reopened for the user. Original business records and model configuration
match the pre-upgrade hashes. [Delivery report](../../analysis/git-review-parity-20261104/report.md)
records source identity, REA provenance, test segments, cold backup and limits.
Durable contracts and test entry points are in runtime.md and testing.md.

Reference: user screenshots and verified installed Electron members from the
2026-11-04 Git review audit. Preserve all existing user changes and data.

1. Recover the original source controls, tree layout, diff presentation,
   loading/error/empty states and large-diff selection rules using REA. Record
   exact source ranges and remaining unknowns; do not invent replacement flows.
2. Replace the review surface with the original compact toolbar, right-hand
   searchable/resizable tree, file headers, supported diff display controls and
   appropriate state handling. Retain real scoped staging/comments/PR actions,
   moving secondary configuration out of the default content layout.
3. Extend only host Git adaptation needed for genuine metrics/repository
   selection; retain root, index, stale-diff and comment isolation guarantees.
4. Verify focused Rust and browser flows, original-layout assertions, populated
   and empty/error states, narrow/light views, keyboard and stale-response
   isolation. Reconcile current runtime/testing documentation.
5. Build and sign the desktop package, run candidate and installed-path isolated
   acceptance, gracefully close the original idle app, cold-backup and verify
   original app/data/profile, replace the installed bundle with rollback, and
   verify data binding and original records after normal startup.

Deployment is authorized by the user's 2026-11-04 request. Stop a data swap if
the installed app has active work or cannot close gracefully. An inability to
observe the original runtime remains a stated evidence limit; build success
alone is never proof of visual or behavioral parity.

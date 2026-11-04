# Automatic desktop permission guidance

Opening desktop controls or first using approved native controls should guide
missing Accessibility and Screen Recording permissions, one page at a time.
Opening the app or background status polling alone must not prompt. Automatic
guidance should open each missing permission once per helper lifetime; explicit
retry remains available. Permission switches and authentication remain OS-owned.

Implement a fixed native settings-page guide, an automatic flag on the existing
permissions endpoint, and a panel effect keyed by helper PID/missing permission.
Verify permission combinations/dedup without OS mutations, API validation, real
React transitions and packaged behavior. Update runtime/testing docs and package
the result. Previous virtual-pointer installed acceptance remains a separate
pending check; do not relabel it passed.

Implementation, focused fixture tests, packaged lifecycle checks and installation
are complete. Both installed automatic page transitions are verified. Following
user authentication, the actual installed main app's records were refreshed;
both native checks are true after macOS's requested restart. Separate installed
virtual-input acceptance then passed all 16 checks on 2026-10-15 with the same
helper bytes; see `../../analysis/automatic-permissions-20261015/report.md`.

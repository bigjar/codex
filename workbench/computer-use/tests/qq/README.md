# Explicit live QQ acceptance

This test requires direct user authorization to interact with their real QQ app.
Run only from the installed NEXUS terminal so native permission attribution uses
the actual installed app. It uses the installed production helper, not the CUA
driver, for tested actions. Build the separate read-only observer first:

```sh
sh workbench/computer-use/tests/qq/build.sh
node /absolute/repository/workbench/computer-use/tests/qq/live-qq.cjs inspect
node /absolute/repository/workbench/computer-use/tests/qq/live-qq.cjs run
```

Inspect verifies existing OS privileges, QQ capture, an empty search field and
native AX selection support. Run accepts synthetic text only in QQ search,
checks independent AX values/selection after click/type/chords/text drag, clears
the query using Command+A/Backspace, then moves the blank title bar slightly and
drags it back. It never presses Return, clicks Send or a recipient, or writes to
chat drafts. If an action fails it stops without replay; an interrupted test
query may need explicit cleanup before a new run.

The observer never posts input, changes AX attributes, prompts for privileges or
reads message values. The test reads system CG/AppKit pointer and global
button/modifier state before, during and after input; no test probe moves the
pointer. A static baseline requires a short user-confirmed idle period. Incoming
QQ updates can invalidate a snapshot: only failed read-only captures receive up
to two fresh retries; actions are never replayed automatically.

Reports under `workbench/analysis/qq-input-20261015/` persist accepted-test metrics,
window/search geometry and pointer samples, without screenshots or chat text.
The helper AX projection did not identify QQ search by label in this version.
Depth versus label-attribute coverage has not been established. Its public
coordinate input is exercised using independently observed native AX geometry;
this is a documented projection limitation, not an AX-index acceptance claim.

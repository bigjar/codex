# Official Codex upstream sync, 2026-10-20

Target: merge official main e18a20d6eb6f5ede32a69fb56e3fe276d5e9d914
from c3d3b142d10f4316b46e35aad7e5317e7e506cb7 (309 commits).

1. Preserve the original working tree, including untracked source, in Git stash
   9d5362cff1c54bd14ad13f243e72a33e66e434b1; retain the backup after restoration.
2. Merge upstream on the existing product branch, restore local work, resolve
   lockfile and host-extension integration, and regenerate protocol exports.
3. Compile CLI and Workbench, exercise protocol/host-policy/memory and Workbench
   regression checks, and verify exact upstream patches and source formatting.
4. Record actual evidence and limits in testing.md and keep upstream.lock current.

Rollback evidence: pre-sync HEAD ca1c69ebf and the retained stash. Do not reset or
replace user work automatically. Installed applications and live user data are
outside this source-update task.

Source integration is complete. CLI and all Workbench targets compile, four
protocol consistency tests pass, and exact patch/format checks pass. Full runtime
regression and packaging/installation are owned by the authorized original
Workbench chat. Evidence and commands: [report](../../analysis/upstream-sync-20261020/report.md).

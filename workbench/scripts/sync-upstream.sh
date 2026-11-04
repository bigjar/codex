#!/usr/bin/env bash
# status only fetches. merge updates the current product branch and verifies before committing.
set -euo pipefail
repo=$(cd "$(dirname "$0")/../.." && pwd)
mode=${1:-status}
case "$mode" in status|merge) ;; *) echo "usage: sync-upstream.sh [status|merge]" >&2; exit 2;; esac
cd "$repo"
git fetch upstream main
baseline=$(cat workbench/upstream.lock)
next=$(git rev-parse upstream/main)
printf 'Pinned upstream: %s\nLatest upstream: %s\n' "$baseline" "$next"
if [[ "$mode" == status || "$baseline" == "$next" ]]; then exit 0; fi
[[ -n $(git branch --show-current) ]] || { echo "Select your product branch first." >&2; exit 1; }
if [[ -n $(git status --porcelain) ]]; then echo "Commit or stash local work before merging upstream." >&2; exit 1; fi
"$repo/workbench/scripts/check-upstream.sh"
git merge --no-ff --no-commit upstream/main
printf '%s\n' "$next" > workbench/upstream.lock
# Re-check exact reviewed patches, including code-mode V1 timing roundtrip,
# before an expensive build; changed upstream wire schemas require review.
"$repo/workbench/scripts/check-upstream.sh"
export CARGO_NET_GIT_FETCH_WITH_CLI=true CARGO_PROFILE_DEV_DEBUG=0 CARGO_PROFILE_DEV_INCREMENTAL=false
(cd codex-rs && cargo check -p codex-workbench -j "${WB_BUILD_JOBS:-2}")
workbench/scripts/verify.sh
git add workbench/upstream.lock codex-rs/Cargo.lock
git commit -m "chore(workbench): sync official Codex ${next:0:12}"
# On a conflict or failed gate, leave the merge available for review. Never reset local work.

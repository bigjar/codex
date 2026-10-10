#!/usr/bin/env bash
set -euo pipefail
repo=$(cd "$(dirname "$0")/../.." && pwd)
profile=${1:-debug}
case "$profile" in debug|release) ;; *) echo "usage: build.sh [debug|release]" >&2; exit 2;; esac
export CARGO_NET_GIT_FETCH_WITH_CLI=true
export CARGO_PROFILE_DEV_DEBUG=0 CARGO_PROFILE_DEV_INCREMENTAL=false
export CARGO_PROFILE_TEST_DEBUG=0 CARGO_PROFILE_TEST_INCREMENTAL=false
(cd "$repo/workbench/web" && npm ci && npm run build)
args=(build --locked -p codex-workbench -j "${WB_BUILD_JOBS:-2}")
if [[ "$profile" == release ]]; then args+=(--release); fi
(cd "$repo/codex-rs" && cargo "${args[@]}")
"$repo/codex-rs/target/$profile/codex-workbench" --help

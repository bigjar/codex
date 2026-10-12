#!/usr/bin/env bash
set -euo pipefail
repo=$(cd "$(dirname "$0")/../.." && pwd)
export CARGO_NET_GIT_FETCH_WITH_CLI=true
export CARGO_PROFILE_DEV_DEBUG=0 CARGO_PROFILE_DEV_INCREMENTAL=false
export CARGO_PROFILE_TEST_DEBUG=0 CARGO_PROFILE_TEST_INCREMENTAL=false
baseline=$(cat "$repo/workbench/upstream.lock")
"$repo/workbench/scripts/test-launcher.sh"
git -C "$repo" diff --exit-code "$baseline" -- codex-rs ':!codex-rs/workbench' ':!codex-rs/Cargo.toml' ':!codex-rs/Cargo.lock'
(cd "$repo/codex-rs" && cargo fmt -p codex-workbench --check)
(cd "$repo/codex-rs" && cargo clippy --locked -p codex-workbench --all-targets --no-deps -j "${WB_BUILD_JOBS:-2}" -- -D warnings)
(cd "$repo/codex-rs" && cargo test --locked -p codex-workbench -j "${WB_BUILD_JOBS:-2}")
(cd "$repo/workbench/web" && npm ci && npm run build && npm run test:browser)

#!/usr/bin/env bash
set -euo pipefail
repo=$(cd "$(dirname "$0")/../.." && pwd)
export CARGO_NET_GIT_FETCH_WITH_CLI=true
export CARGO_PROFILE_DEV_DEBUG=0 CARGO_PROFILE_DEV_INCREMENTAL=false
export CARGO_PROFILE_TEST_DEBUG=0 CARGO_PROFILE_TEST_INCREMENTAL=false
"$repo/workbench/scripts/test-launcher.sh"
"$repo/workbench/scripts/check-upstream.sh"
(cd "$repo/workbench/browser" && npm ci && npm test)
(cd "$repo/codex-rs" && cargo fmt -p codex-workbench -p codex-exec-server -p codex-memories-write -p codex-core -p codex-app-server -p codex-app-server-protocol -p codex-hooks -p codex-rmcp-client -p codex-code-mode-protocol --check)
(cd "$repo/codex-rs" && cargo test --locked -p codex-rmcp-client --lib stdio_server_launcher -j "${WB_BUILD_JOBS:-2}")
(cd "$repo/codex-rs" && cargo test --locked -p codex-rmcp-client --test process_group_cleanup -j "${WB_BUILD_JOBS:-2}")
(cd "$repo/codex-rs" && RUST_MIN_STACK=33554432 cargo test --locked -p codex-memories-write --lib -j "${WB_BUILD_JOBS:-2}")
(cd "$repo/codex-rs" && RUST_MIN_STACK=33554432 cargo test --locked -p codex-hooks --lib -j "${WB_BUILD_JOBS:-2}")
(cd "$repo/codex-rs" && RUST_MIN_STACK=33554432 cargo test --locked -p codex-core --lib hook_runtime -j "${WB_BUILD_JOBS:-2}")
(cd "$repo/codex-rs" && RUST_MIN_STACK=33554432 cargo test --locked -p codex-core --lib native_children_and_cold_reloads_inherit_host_tools_without_relaxing_policy -j "${WB_BUILD_JOBS:-2}")
(cd "$repo/codex-rs" && RUST_MIN_STACK=33554432 cargo test --locked -p codex-app-server --lib custom_sources_are_explicit_and_do_not_widen_default_filters -j "${WB_BUILD_JOBS:-2}")
(cd "$repo/codex-rs" && RUST_MIN_STACK=33554432 cargo test --locked -p codex-app-server-protocol --lib schema_fixtures_tests -j "${WB_BUILD_JOBS:-2}")
(cd "$repo/codex-rs" && cargo test --locked -p codex-worktree -j "${WB_BUILD_JOBS:-2}")
(cd "$repo/codex-rs" && cargo test --locked -p codex-code-mode-protocol --lib host:: -j "${WB_BUILD_JOBS:-2}")
# Host-dependent native JS is explicit; absence is never counted as runtime acceptance.
if [[ "${WORKBENCH_VERIFY_JS_HOST:-0}" == 1 ]]; then
  (cd "$repo/codex-rs" && cargo test --locked -p codex-workbench --test jsexec -j "${WB_BUILD_JOBS:-2}" -- --include-ignored --test-threads=1)
fi
(cd "$repo/codex-rs" && cargo clippy --locked -p codex-workbench --all-targets --no-deps -j "${WB_BUILD_JOBS:-2}" -- -D warnings)
(cd "$repo/codex-rs" && SHELL=/bin/sh cargo test --locked -p codex-workbench -j "${WB_BUILD_JOBS:-2}")
(cd "$repo/workbench/web" && npm ci && npm run build && npm run test:state && npm run test:browser)
if [[ $(uname -s) == Darwin && $(uname -m) == arm64 ]]; then
  "$repo/workbench/computer-use/build.sh"
  node "$repo/workbench/computer-use/tests/helper.test.cjs"
  (cd "$repo/workbench/desktop" && npm ci && SHELL=/bin/sh npm test)
fi

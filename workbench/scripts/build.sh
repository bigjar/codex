#!/usr/bin/env bash
set -euo pipefail
repo=$(cd "$(dirname "$0")/../.." && pwd)
profile=${1:-debug}
case "$profile" in debug|release) ;; *) echo "usage: build.sh [debug|release]" >&2; exit 2;; esac
export CARGO_NET_GIT_FETCH_WITH_CLI=true
export CARGO_PROFILE_DEV_DEBUG=0 CARGO_PROFILE_DEV_INCREMENTAL=false
export CARGO_PROFILE_TEST_DEBUG=0 CARGO_PROFILE_TEST_INCREMENTAL=false
receipt_input=$(mktemp)
trap 'rm -f "$receipt_input" "${temporary:-}"' EXIT
node "$repo/workbench/desktop/scripts/build-receipt.cjs" begin "$repo" "$receipt_input"
if [[ $(uname -s) == Darwin ]]; then "$repo/workbench/computer-use/build.sh"; fi
(cd "$repo/workbench/browser" && npm ci && npm run build)
(cd "$repo/workbench/web" && npm ci && npm run build)
features=app-server
case "${WORKBENCH_JS_RUNTIME:-1}" in 0) ;; 1) features+=,js-runtime ;; *) echo 'WORKBENCH_JS_RUNTIME must be 0 or 1' >&2; exit 2;; esac
case "${WORKBENCH_JS_BUNDLED_HOST:-0}" in 0) ;; 1) [[ "${WORKBENCH_JS_RUNTIME:-1}" == 1 ]] || { echo 'Bundled JS host requires JS runtime' >&2; exit 2; }; features+=,bundled-js-host ;; *) echo 'WORKBENCH_JS_BUNDLED_HOST must be 0 or 1' >&2; exit 2;; esac
args=(build --no-default-features --locked -p codex-workbench --bins --features "$features" -j "${WB_BUILD_JOBS:-2}")
if [[ "$profile" == release ]]; then args+=(--release); fi
(cd "$repo/codex-rs" && cargo "${args[@]}")
source_binary="$repo/codex-rs/target/$profile/codex-workbench"
info=$("$source_binary" --build-info)
case "$info" in *'"app_server":true'*) ;; *) echo "Build did not include the local Codex app-server." >&2; exit 1;; esac
destination="$repo/workbench/bin/$profile"
mkdir -p "$destination"
temporary=$(mktemp "$destination/.codex-workbench.XXXXXX")
cp "$source_binary" "$temporary"
chmod +x "$temporary"
mv "$temporary" "$destination/codex-workbench"
if [[ "${WORKBENCH_JS_BUNDLED_HOST:-0}" == 1 ]]; then
  js_host="$repo/codex-rs/target/$profile/codex-workbench-js-host"
  install -m 755 "$js_host" "$destination/codex-workbench-js-host"
else
  rm -f "$destination/codex-workbench-js-host"
fi
node "$repo/workbench/desktop/scripts/build-receipt.cjs" finish "$repo" "$receipt_input" "$destination/codex-workbench" "$profile" "$info"
printf 'Built: %s\n' "$destination/codex-workbench"

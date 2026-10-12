#!/usr/bin/env bash
set -euo pipefail
repo=$(cd "$(dirname "$0")/../.." && pwd)
profile=${1:-debug}
case "$profile" in debug|release) ;; *) echo "usage: build.sh [debug|release]" >&2; exit 2;; esac
export CARGO_NET_GIT_FETCH_WITH_CLI=true
export CARGO_PROFILE_DEV_DEBUG=0 CARGO_PROFILE_DEV_INCREMENTAL=false
export CARGO_PROFILE_TEST_DEBUG=0 CARGO_PROFILE_TEST_INCREMENTAL=false
(cd "$repo/workbench/web" && npm ci && npm run build)
args=(build --locked -p codex-workbench --bin codex-workbench --features embedded -j "${WB_BUILD_JOBS:-2}")
if [[ "$profile" == release ]]; then args+=(--release); fi
(cd "$repo/codex-rs" && cargo "${args[@]}")
source_binary="$repo/codex-rs/target/$profile/codex-workbench"
info=$("$source_binary" --build-info)
case "$info" in *'"embedded":true'*) ;; *) echo "Build did not include the Codex kernel." >&2; exit 1;; esac
destination="$repo/workbench/bin/$profile"
mkdir -p "$destination"
temporary=$(mktemp "$destination/.codex-workbench.XXXXXX")
trap 'rm -f "$temporary"' EXIT
cp "$source_binary" "$temporary"
chmod +x "$temporary"
mv "$temporary" "$destination/codex-workbench"
printf 'Built: %s\n' "$destination/codex-workbench"

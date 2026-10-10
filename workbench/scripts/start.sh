#!/usr/bin/env bash
set -euo pipefail
repo=$(cd "$(dirname "$0")/../.." && pwd)
binary=${WORKBENCH_BIN:-"$repo/codex-rs/target/debug/codex-workbench"}
if [[ ! -x "$binary" ]]; then echo "Run workbench/scripts/build.sh first." >&2; exit 1; fi
exec "$binary" --data "$repo/workbench/data" --workspace "$repo" --web "$repo/workbench/web/dist" "$@"

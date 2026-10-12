#!/usr/bin/env bash
set -euo pipefail
repo=$(cd "$(dirname "$0")/../.." && pwd)
binary=${WORKBENCH_BIN:-"$repo/workbench/bin/debug/codex-workbench"}
if [[ ! -x "$binary" ]]; then echo "Run workbench/scripts/build.sh first." >&2; exit 1; fi
info=$("$binary" --build-info 2>/dev/null) || { echo "Rebuild with workbench/scripts/build.sh: this binary has no supported kernel information." >&2; exit 1; }
case "$info" in *'"embedded":true'*) ;; *) echo "Refusing to start a build without the Codex kernel. Run workbench/scripts/build.sh." >&2; exit 1;; esac
exec "$binary" --data "$repo/workbench/data" --workspace "$repo" --web "$repo/workbench/web/dist" "$@"

#!/usr/bin/env bash
set -euo pipefail
repo=$(cd "$(dirname "$0")/../.." && pwd)
binary=${WORKBENCH_BIN:-"$repo/workbench/bin/debug/codex-workbench"}
if [[ ! -x "$binary" ]]; then echo "Run workbench/scripts/build.sh first." >&2; exit 1; fi
info=$("$binary" --build-info 2>/dev/null) || { echo "Rebuild with workbench/scripts/build.sh: this binary has no supported kernel information." >&2; exit 1; }
case "$info" in *'"app_server":true'*) ;; *) echo "Refusing to start a build without the local Codex app-server. Run workbench/scripts/build.sh." >&2; exit 1;; esac
export WORKBENCH_BROWSER_SERVICE=${WORKBENCH_BROWSER_SERVICE:-"$repo/workbench/browser/dist/server.js"}
exec "$binary" --data "$repo/workbench/data" --workspace "$repo" --web "$repo/workbench/web/dist" "$@"

#!/usr/bin/env bash
set -euo pipefail
repo=$(cd "$(dirname "$0")/../.." && pwd)
cd "$repo/workbench/desktop"
if [[ ! -d node_modules/electron ]]; then npm ci; fi
exec ./node_modules/.bin/electron . "$@"

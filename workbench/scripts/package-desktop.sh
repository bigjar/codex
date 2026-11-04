#!/usr/bin/env bash
set -euo pipefail
repo=$(cd "$(dirname "$0")/../.." && pwd)
profile=${1:-debug}
"$repo/workbench/scripts/build.sh" "$profile"
cd "$repo/workbench/desktop"
npm ci
WORKBENCH_DESKTOP_PROFILE="$profile" npm run package

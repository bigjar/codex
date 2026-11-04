#!/usr/bin/env bash
# Invalid artifacts must be rejected before a host can start or touch its data.
set -euo pipefail
repo=$(cd "$(dirname "$0")/../.." && pwd)
temporary=$(mktemp -d)
trap 'rm -rf "$temporary"' EXIT
cat > "$temporary/no-kernel" <<'FAKE'
#!/usr/bin/env bash
if [[ "$1" == --build-info ]]; then printf '%s\n' '{"embedded":false}'; exit 0; fi
touch "$LAUNCH_MARKER"
FAKE
cat > "$temporary/old-binary" <<'FAKE'
#!/usr/bin/env bash
if [[ "$1" == --build-info ]]; then exit 2; fi
touch "$LAUNCH_MARKER"
FAKE
cat > "$temporary/old-embedded" <<'FAKE'
#!/usr/bin/env bash
if [[ "$1" == --build-info ]]; then printf '%s\n' '{"embedded":true,"desktop_host":true}'; exit 0; fi
touch "$LAUNCH_MARKER"
FAKE
chmod +x "$temporary/no-kernel" "$temporary/old-binary" "$temporary/old-embedded"
for binary in no-kernel old-binary old-embedded; do
  if LAUNCH_MARKER="$temporary/launched" WORKBENCH_BIN="$temporary/$binary" "$repo/workbench/scripts/start.sh" > "$temporary/output" 2>&1; then
    echo "Launcher accepted $binary" >&2; exit 1
  fi
  [[ ! -e "$temporary/launched" ]] || { echo "Invalid host was executed" >&2; exit 1; }
done
echo 'PASS: launcher rejects kernel-free and stale binaries before startup'

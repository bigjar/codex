#!/usr/bin/env bash
set -euo pipefail
repo=$(cd "$(dirname "$0")/../.." && pwd)
profile=${1:-release}
"$repo/workbench/scripts/build.sh" "$profile"
platform=$(uname -s | tr '[:upper:]' '[:lower:]')
arch=$(uname -m)
destination="$repo/workbench/dist/codex-workbench-$platform-$arch"
mkdir -p "$destination/web"
mkdir -p "$destination/browser/dist"
cp "$repo/workbench/bin/$profile/codex-workbench" "$destination/"
if [[ -f "$repo/workbench/bin/$profile/codex-workbench-js-host" ]]; then
  cp "$repo/workbench/bin/$profile/codex-workbench-js-host" "$destination/"
else
  rm -f "$destination/codex-workbench-js-host"
fi
cp -R "$repo/workbench/web/dist/." "$destination/web/"
cp "$repo/workbench/browser/package.json" "$repo/workbench/browser/package-lock.json" "$destination/browser/"
cp -R "$repo/workbench/browser/dist/." "$destination/browser/dist/"
if [[ "$platform" == darwin ]]; then
  mkdir -p "$destination/computer-use"
  cp -R "$repo/workbench/computer-use/bin/NEXUS Computer Use.app" "$destination/computer-use/"
fi
(cd "$destination/browser" && npm ci --omit=dev)
cp "$repo/LICENSE" "$repo/NOTICE" "$destination/"
mkdir -p "$destination/licenses"
cp -R "$repo/workbench/licenses/." "$destination/licenses/"
cp "$repo/workbench/README.md" "$destination/README.md"
cp "$repo/workbench/upstream.lock" "$destination/upstream.lock"
cat > "$destination/start.sh" <<'LAUNCH'
#!/usr/bin/env bash
set -euo pipefail
root=$(cd "$(dirname "$0")" && pwd)
info=$("$root/codex-workbench" --build-info)
case "$info" in *'"app_server":true'*) ;; *) echo "Package does not include the local Codex app-server." >&2; exit 1;; esac
export WORKBENCH_BROWSER_SERVICE=${WORKBENCH_BROWSER_SERVICE:-"$root/browser/dist/server.js"}
if [[ -f "$root/computer-use/NEXUS Computer Use.app/Contents/MacOS/nexus-computer-use" ]]; then
  export WORKBENCH_COMPUTER_HELPER="$root/computer-use/NEXUS Computer Use.app/Contents/MacOS/nexus-computer-use"
fi
exec "$root/codex-workbench" --web "$root/web" --data "$root/data" --workspace "$PWD" "$@"
LAUNCH
chmod +x "$destination/start.sh"
tar -czf "$destination.tar.gz" -C "$(dirname "$destination")" "$(basename "$destination")"
printf 'Package: %s.tar.gz\n' "$destination"

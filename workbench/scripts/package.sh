#!/usr/bin/env bash
set -euo pipefail
repo=$(cd "$(dirname "$0")/../.." && pwd)
profile=${1:-release}
"$repo/workbench/scripts/build.sh" "$profile"
platform=$(uname -s | tr '[:upper:]' '[:lower:]')
arch=$(uname -m)
destination="$repo/workbench/dist/codex-workbench-$platform-$arch"
mkdir -p "$destination/web"
cp "$repo/codex-rs/target/$profile/codex-workbench" "$destination/"
cp -R "$repo/workbench/web/dist/." "$destination/web/"
cp "$repo/LICENSE" "$repo/NOTICE" "$destination/"
cp "$repo/workbench/README.md" "$destination/README.md"
cp "$repo/workbench/upstream.lock" "$destination/upstream.lock"
cat > "$destination/start.sh" <<'LAUNCH'
#!/usr/bin/env bash
set -euo pipefail
root=$(cd "$(dirname "$0")" && pwd)
exec "$root/codex-workbench" --web "$root/web" --data "$root/data" --workspace "$PWD" "$@"
LAUNCH
chmod +x "$destination/start.sh"
tar -czf "$destination.tar.gz" -C "$(dirname "$destination")" "$(basename "$destination")"
printf 'Package: %s.tar.gz\n' "$destination"

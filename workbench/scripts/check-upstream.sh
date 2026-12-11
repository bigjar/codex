#!/usr/bin/env bash
# Verify the exact reviewed exceptions without building or fetching upstream.
set -euo pipefail
repo=$(cd "$(dirname "$0")/../.." && pwd)
baseline=$(cat "$repo/workbench/upstream.lock")
git -C "$repo" diff --exit-code "$baseline" -- codex-rs ':!codex-rs/workbench' ':!codex-rs/app-server-protocol/src/protocol/v2/thread.rs' ':!codex-rs/app-server-protocol/schema' ':!codex-rs/app-server/src/filters.rs' ':!codex-rs/Cargo.toml' ':!codex-rs/Cargo.lock' ':!codex-rs/memories/write' ':!codex-rs/core/src/thread_manager.rs' ':!codex-rs/core/src/thread_manager_tests.rs' ':!codex-rs/exec-server/src/client/http_response_body_stream.rs' ':!codex-rs/app-server/src/host_runtime.rs' ':!codex-rs/app-server/src/lib.rs' ':!codex-rs/app-server/src/message_processor.rs' ':!codex-rs/app-server/src/request_processors/turn_processor.rs' ':!codex-rs/hooks/src/mcp.rs' ':!codex-rs/hooks/src/registry.rs' ':!codex-rs/hooks/src/lib.rs' ':!codex-rs/hooks/src/engine/mcp_runner.rs' ':!codex-rs/hooks/src/engine/mod.rs' ':!codex-rs/hooks/src/engine/discovery.rs' ':!codex-rs/core/src/session/session.rs' ':!codex-rs/rmcp-client/src/local_stdio_transport.rs' ':!codex-rs/rmcp-client/src/stdio_server_launcher.rs' ':!codex-rs/rmcp-client/tests/process_group_cleanup.rs' ':!codex-rs/code-mode-protocol/src/host/payload.rs' ':!codex-rs/code-mode-protocol/src/host/host_tests.rs'
writer_patch=$(mktemp)
agent_patch=$(mktemp)
stream_patch=$(mktemp)
session_patch=$(mktemp)
server_patch=$(mktemp)
native_hook_patch=$(mktemp)
stdio_patch=$(mktemp)
code_mode_patch=$(mktemp)
code_mode_roundtrip=$(mktemp -d)
trap 'rm -f "$writer_patch" "$agent_patch" "$stream_patch" "$server_patch" "$session_patch" "$native_hook_patch" "$stdio_patch" "$code_mode_patch"; rm -rf "$code_mode_roundtrip"' EXIT
git -C "$repo" diff --binary --abbrev=9 "$baseline" -- codex-rs/memories/write > "$writer_patch"
cmp "$repo/workbench/upstream-patches/memory-writer-options.patch" "$writer_patch"
git -C "$repo" diff --binary --abbrev=9 "$baseline" -- codex-rs/core/src/thread_manager.rs codex-rs/core/src/thread_manager_tests.rs > "$agent_patch"
cmp "$repo/workbench/upstream-patches/native-agent-host-policy.patch" "$agent_patch"
git -C "$repo" diff --binary --abbrev=9 "$baseline" -- codex-rs/exec-server/src/client/http_response_body_stream.rs > "$stream_patch"
cmp "$repo/workbench/upstream-patches/mcp-body-stream.patch" "$stream_patch"
git -C "$repo" diff --binary --abbrev=9 "$baseline" -- codex-rs/app-server/src/lib.rs codex-rs/app-server/src/message_processor.rs codex-rs/app-server/src/request_processors/turn_processor.rs > "$server_patch"
if git -C "$repo" ls-files --error-unmatch codex-rs/app-server/src/host_runtime.rs > /dev/null 2>&1; then
  git -C "$repo" diff --binary --abbrev=9 "$baseline" -- codex-rs/app-server/src/host_runtime.rs >> "$server_patch"
elif git -C "$repo" diff --no-index --binary --abbrev=9 -- /dev/null codex-rs/app-server/src/host_runtime.rs >> "$server_patch"; then
  echo "Host runtime module must be nonempty." >&2; exit 1
else
  [[ $? == 1 ]] || exit 1
fi
cmp "$repo/workbench/upstream-patches/app-server-host-runtime.patch" "$server_patch"
git -C "$repo" diff --binary --abbrev=9 "$baseline" -- codex-rs/app-server-protocol/src/protocol/v2/thread.rs codex-rs/app-server-protocol/schema codex-rs/app-server/src/filters.rs > "$session_patch"
cmp "$repo/workbench/upstream-patches/session-source-filter.patch" "$session_patch"
git -C "$repo" diff --binary --abbrev=9 "$baseline" -- codex-rs/hooks/src/mcp.rs codex-rs/hooks/src/registry.rs codex-rs/hooks/src/lib.rs codex-rs/hooks/src/engine/mcp_runner.rs codex-rs/core/src/session/session.rs codex-rs/hooks/src/engine/mod.rs codex-rs/hooks/src/engine/discovery.rs > "$native_hook_patch"
cmp "$repo/workbench/upstream-patches/native-hook-host-delegation.patch" "$native_hook_patch"
git -C "$repo" diff --binary --abbrev=9 "$baseline" -- codex-rs/rmcp-client/src/local_stdio_transport.rs codex-rs/rmcp-client/src/stdio_server_launcher.rs codex-rs/rmcp-client/tests/process_group_cleanup.rs > "$stdio_patch"
cmp "$repo/workbench/upstream-patches/mcp-stdio-shutdown.patch" "$stdio_patch"
git -C "$repo" diff --binary --abbrev=9 "$baseline" -- codex-rs/code-mode-protocol/src/host/payload.rs codex-rs/code-mode-protocol/src/host/host_tests.rs > "$code_mode_patch"
cmp "$repo/workbench/upstream-patches/code-mode-v1-buffered-timing.patch" "$code_mode_patch"
git init -q "$code_mode_roundtrip"
for file in codex-rs/code-mode-protocol/src/host/payload.rs codex-rs/code-mode-protocol/src/host/host_tests.rs; do
  mkdir -p "$code_mode_roundtrip/$(dirname "$file")"
  git -C "$repo" show "$baseline:$file" > "$code_mode_roundtrip/$file"
done
git -C "$code_mode_roundtrip" apply --check "$code_mode_patch"
git -C "$code_mode_roundtrip" apply "$code_mode_patch"
for file in codex-rs/code-mode-protocol/src/host/payload.rs codex-rs/code-mode-protocol/src/host/host_tests.rs; do
  cmp "$repo/$file" "$code_mode_roundtrip/$file"
done
while IFS= read -r file; do
  [[ "$file" == codex-rs/app-server/src/host_runtime.rs ]] || { echo "Unreviewed upstream file: $file" >&2; exit 1; }
done < <(git -C "$repo" ls-files --others --exclude-standard -- codex-rs ':!codex-rs/workbench')

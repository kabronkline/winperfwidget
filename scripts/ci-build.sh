#!/usr/bin/env bash
# Shared by release.yml (tag builds) and release-cache.yml (cache warming on main)
# so both workflows produce identical cache keys and artifacts.
set -euo pipefail

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$REPO_ROOT"

export CARGO_PROFILE_DEV_DEBUG=0

cargo test
cargo build --release --target x86_64-pc-windows-msvc --no-default-features --bin winperfwidget
cargo build --release --target x86_64-pc-windows-msvc --features ui --bin winperfwidget-ui

DAEMON_EXE="target/x86_64-pc-windows-msvc/release/winperfwidget.exe"
UI_EXE="target/x86_64-pc-windows-msvc/release/winperfwidget-ui.exe"
PS_BIN="$(command -v pwsh || command -v powershell.exe || command -v powershell)"

"$PS_BIN" -NoProfile -NonInteractive -ExecutionPolicy Bypass \
  -File scripts/verify-win-imports.ps1 \
  -Path "$DAEMON_EXE"

"$PS_BIN" -NoProfile -NonInteractive -ExecutionPolicy Bypass \
  -File scripts/verify-win-imports.ps1 \
  -Path "$UI_EXE"

DAEMON_BYTES=$(stat -c%s "$DAEMON_EXE")
UI_BYTES=$(stat -c%s "$UI_EXE")
echo "$DAEMON_EXE size: $DAEMON_BYTES bytes"
echo "$UI_EXE size: $UI_BYTES bytes"

if [ "$DAEMON_BYTES" -ge 3145728 ]; then
  echo "ERROR: $DAEMON_EXE exceeds 3 MB daemon size budget ($DAEMON_BYTES bytes)" >&2
  exit 1
fi
if [ "$UI_BYTES" -ge 10485760 ]; then
  echo "ERROR: $UI_EXE exceeds 10 MB UI size budget ($UI_BYTES bytes)" >&2
  exit 1
fi

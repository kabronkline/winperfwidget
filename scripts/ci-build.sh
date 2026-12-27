#!/usr/bin/env bash
# Shared by release.yml (tag builds) and release-cache.yml (cache warming on main)
# so both workflows produce identical cache keys and artifacts.
set -euo pipefail

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$REPO_ROOT"

export CARGO_PROFILE_DEV_DEBUG=0

cargo test
cargo build --release --target x86_64-pc-windows-msvc

EXE="target/x86_64-pc-windows-msvc/release/winperfwidget.exe"
PS_BIN="$(command -v pwsh || command -v powershell.exe || command -v powershell)"
"$PS_BIN" -NoProfile -NonInteractive -ExecutionPolicy Bypass \
  -File scripts/verify-win-imports.ps1 \
  -Path "$EXE"

SIZE_BYTES=$(stat -c%s "$EXE")
echo "$EXE size: $SIZE_BYTES bytes"
if [ "$SIZE_BYTES" -ge 10485760 ]; then
  echo "ERROR: $EXE exceeds 10 MB size budget ($SIZE_BYTES bytes)" >&2
  exit 1
fi

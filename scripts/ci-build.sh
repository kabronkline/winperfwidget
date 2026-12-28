#!/usr/bin/env bash
# Shared by release.yml (tag builds) and release-cache.yml (cache warming on main)
# so both workflows produce identical cache keys and artifacts.
set -euo pipefail

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$REPO_ROOT"

export CARGO_PROFILE_DEV_DEBUG=0

cargo test
cargo build --release --target x86_64-pc-windows-msvc --no-default-features --bin winperfwidget --bin winperfwidget-widget
cargo build --release --target x86_64-pc-windows-msvc --features ui --bin winperfwidget-ui

RELEASE_DIR="target/x86_64-pc-windows-msvc/release"
PS_BIN="$(command -v pwsh || command -v powershell.exe || command -v powershell)"

# Checks one program: only DLLs that every Windows has, and a size below the budget in MB.
check_exe() {
  local exe="$RELEASE_DIR/$1" budget_mb="$2" bytes
  "$PS_BIN" -NoProfile -NonInteractive -ExecutionPolicy Bypass \
    -File scripts/verify-win-imports.ps1 \
    -Path "$exe"
  bytes=$(stat -c%s "$exe")
  echo "$exe size: $bytes bytes"
  if [ "$bytes" -ge $((budget_mb * 1048576)) ]; then
    echo "ERROR: $exe exceeds its $budget_mb MB size budget ($bytes bytes)" >&2
    exit 1
  fi
}

check_exe winperfwidget.exe 3
check_exe winperfwidget-widget.exe 3
check_exe winperfwidget-ui.exe 10

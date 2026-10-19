#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."

dest="${1:-$HOME/.local/bin}"
echo "building..."
cargo build --release
install -Dm755 target/release/proxytui "$dest/proxytui"
echo "installed: $dest/proxytui"

if ! command -v sing-box >/dev/null && ! command -v xray >/dev/null && ! command -v mihomo >/dev/null; then
  echo "warning: 未检测到任何 core，请先安装 sing-box / xray / mihomo"
fi

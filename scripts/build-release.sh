#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."

cargo build --release --locked
mkdir -p dist
cp target/release/proxytui dist/proxytui
cp README.md dist/README.md
cp scripts/proxytui.service dist/proxytui.service
strip dist/proxytui 2>/dev/null || true

ver="$(grep -m1 '^version' Cargo.toml | sed -E 's/.*"(.*)"/\1/')"
name="proxytui-${ver}-linux-x86_64"
mkdir -p "dist/${name}"
mv dist/proxytui dist/README.md dist/proxytui.service "dist/${name}/"
tar -C dist -czf "dist/${name}.tar.gz" "${name}"
echo "built dist/${name}.tar.gz"

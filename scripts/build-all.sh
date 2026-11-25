#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"

echo "==> [1/3] Building quire-wasm (wasm32-unknown-unknown)"
cd "$ROOT_DIR/web"
pnpm install --frozen-lockfile
pnpm build:wasm

echo "==> [2/3] Building Quire Studio frontend (web/dist)"
pnpm build

echo "==> [3/3] Building single-file native quire executable with embedded Studio UI"
cd "$ROOT_DIR"
cargo build --release -p quire-cli

echo ""
echo "Build complete:"
echo "  Browser PWA bundle: $ROOT_DIR/web/dist"
echo "  Native executable:  $ROOT_DIR/target/release/quire"

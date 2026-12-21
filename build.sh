#!/usr/bin/env bash
# Cross-compiles from WSL (needs: rustup target x86_64-pc-windows-gnu, gcc-mingw-w64-x86-64).
set -euo pipefail
cd "$(dirname "$0")"
export CARGO_TARGET_DIR="$HOME/.cache/vitals-target"
[ -f assets/app.ico ] || python3 assets/make_icon.py
cargo clippy --release --target x86_64-pc-windows-gnu -- -D warnings
cargo build --release --target x86_64-pc-windows-gnu
cp "$CARGO_TARGET_DIR/x86_64-pc-windows-gnu/release/vitals.exe" .
ls -l vitals.exe

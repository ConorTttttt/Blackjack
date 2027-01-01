#!/usr/bin/env bash
# Build the practice dealer, which the UI runs in the page. The result is checked in, so
# that the UI can be built without Rust. Run this after changing the rules.
set -euo pipefail
cd "$(dirname "$0")/.."
# Without symbols or the paths of whoever builds it.
RUSTFLAGS="-C strip=symbols --remap-path-prefix=$HOME=~ --remap-path-prefix=$(pwd)=." cargo build --release --target wasm32-unknown-unknown -p practice \
  --target-dir target/practice
cp target/practice/wasm32-unknown-unknown/release/practice.wasm ../ui/src/lib/practice.wasm

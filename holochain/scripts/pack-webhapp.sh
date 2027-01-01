#!/usr/bin/env bash
# Build everything and produce holochain/workdir/blackjack.webhapp — the bundle
# Kangaroo (or any Holochain runtime) installs.
#
#   cd holochain && nix develop -c ./scripts/pack-webhapp.sh
set -euo pipefail
cd "$(dirname "$0")/.."          # -> holochain/
ROOT="$(cd .. && pwd)"

echo "› zomes -> wasm"
RUSTFLAGS='--cfg getrandom_backend="custom"' \
  cargo build --release --target wasm32-unknown-unknown -p table_integrity -p table \
  -p coup_integrity -p coup -p holdem_integrity -p holdem

echo "› pack dna + happ"
hc dna pack dnas/table/workdir
hc dna pack dnas/coup/workdir
hc dna pack dnas/holdem/workdir
hc app pack workdir --recursive

echo "› build the practice dealer"
./scripts/build-practice.sh

echo "› build + zip the UI"
( cd "$ROOT/ui" && npm ci --silent && npm run package )

echo "› pack web-happ"
hc web-app pack workdir

echo "✓ $(pwd)/workdir/blackjack.webhapp"

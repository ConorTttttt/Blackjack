#!/usr/bin/env bash
# Build the zomes (including the test-only `cheat` zome), pack, run every test.
#
#   cd holochain && nix develop -c ./scripts/test.sh
set -euo pipefail
cd "$(dirname "$0")/.."

RUSTFLAGS='--cfg getrandom_backend="custom"' \
  cargo build --release --target wasm32-unknown-unknown -p table_integrity -p table -p table_cheat
hc dna pack dnas/table/workdir
hc dna pack tests/cheat_dna

cargo test -p blackjack-core
# Each test runs two conductors; keep the parallelism modest.
cargo test -p table_tests -- --test-threads="${TEST_THREADS:-2}"

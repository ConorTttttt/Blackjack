#!/usr/bin/env bash
# Build the zomes (including the test-only `cheat` zome), pack, run every test.
#
#   cd holochain && nix develop -c ./scripts/test.sh
set -euo pipefail
cd "$(dirname "$0")/.."

RUSTFLAGS='--cfg getrandom_backend="custom"' \
  cargo build --release --target wasm32-unknown-unknown -p table_integrity -p table -p table_cheat \
  -p coup_integrity -p coup -p coup_cheat
for dna in dnas/table/workdir dnas/coup/workdir tests/cheat_dna tests/coup/cheat_dna; do
  hc dna pack "$dna"
done

cargo test -p blackjack-core -p coup-core -p holdem-core

# Each test runs two conductors, so: groups side by side, one test at a time in
# each. Set JOBS=1 to run the groups one after another on a small machine.
cargo test -p table_tests -p coup_tests --no-run
logs="$(mktemp -d)"
printf '%s\n' {table,coup}_tests\ {playing,cheating,forfeits} | xargs -P "${JOBS:-3}" -L1 sh -c \
  'cargo test -p "$1" --test "$2" -- --test-threads=1 >"$0/$1-$2.log" 2>&1 || touch "$0/failed"' "$logs"
cat "$logs"/*.log
[ ! -e "$logs/failed" ]

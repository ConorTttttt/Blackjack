# Blackjack on Holochain

A re-implementation of the Blackjack game as a Holochain hApp. Design notes are
in the root `README` discussion; this tree is the build.

## Shape

Two DNAs:

- **`table`** (this phase) — cloned per table, `network_seed = <table id>`, two
  members. **Every move is an entry**, and the integrity zome's `validate`
  callback enforces the Blackjack rules on each one as it lands. A `Deal` whose
  Merkle proof does not open the committed root is *invalid*, not merely
  ignored, so a cheating dealer forks their own source chain.
- **`casino`** (next phase) — one shared network: table discovery, the
  countersigned points ledger (buy-in / cash-out / session settle), and dealer
  reputation.

## Layout

```
crates/blackjack-core/     pure rules + shoe Merkle commitment, ported from the
                           TypeScript `src/deck.ts` / `deck-commit.ts` / the
                           replay core of `game-state.ts`. Plain `cargo test`.
dnas/table/
  zomes/integrity/table_integrity/   entry + link types, validate()
  zomes/coordinator/table/           the mechanical dealer + player moves
  workdir/dna.yaml
workdir/happ.yaml
tests/                     sweettest scenarios (two agents, real DHT)
```

## Entry types (`table` DNA)

| Entry | Author | Validation |
| --- | --- | --- |
| `ShoeCommit` | dealer | declares 52 cards |
| `Bet` | player | amount in `1..=1_000_000`, references a `ShoeCommit`, author ≠ dealer; carries the player's random `cut_seed` |
| `Deal` | dealer | face-up: `deal_index == deal_order(root, cut_seed)[seq]` **and** the Merkle proof opens the committed root; face-down only for the hole card |
| `PlayerMove` | player | references the `Bet`, author is the bettor |
| `SettleClaim` | either seat | replays *the claim's own* transcript (`blackjack_core::replay`); the claimed outcome/delta/totals must match that replay, and it must reach `Settled` (an incomplete transcript is rejected). Must cite a valid `ShoeReveal` of the same shoe the bet was placed on |
| `ShoeReveal` | dealer | rebuilds the committed root from the full shoe **and** the shoe is a legal 52-card deck |
| `SealedShoe` | dealer | *private* — the shoe order + salt, kept locally so a restarted dealer can still deal and reveal |

Every rule is checked on **both** DHT ops an entry travels as (`StoreEntry` and
`StoreRecord`); `must_get_valid_record` relies on the second. References are
decoded by declared entry type, never by shape. Entries and links are
append-only, and a `RoundToEntry` link must be the entry author's own, under the
entry's own round.

### Fair shuffle

The dealer seals its deck first (`ShoeCommit`). Only then does the player publish
32 random bytes in the `Bet`, and `deal_order(root, cut_seed)` permutes the whole
deck. The dealer cannot stack against an order it does not know, and the player
cannot steer cards it cannot see, so the deal is uniform if either seat is honest.

### Duplicates

`resolve_hand` picks one hand per round whatever order gossip arrives in: the
first bet the dealer dealt to is locked in, and the first move on the player's
own chain for a step stands.

Phase-1 identity: the dealer is whoever authored the round's `ShoeCommit`; the
player is whoever authored its `Bet`. Binding the two seats to DNA properties,
and enforcing bet limits / chip balances, is phase 2 (needs the casino DNA).

### The computer dealer

`dealer_advance(round)` is the whole of the dealer's brain: it reads the round,
runs `blackjack_core::replay`, and does the single next thing the protocol
obliges the dealer to do — seal a shoe, place an opening card, feed the player a
hit, reveal the hole, draw to 17, reveal the shoe, publish the dealer's
`SettleClaim`. It is idempotent (every branch checks the target entry does not already
exist), so a bot just loops it while the returned `DealerStep.acted()`, then
waits for a signal or a poll tick. A human dealer never needs it; a bot needs
nothing else. `commit_shoe` / `deal_card` / `settle_claim` / `reveal_shoe` are
kept as thin wrappers over the same `do_*` helpers for a scripted/manual dealer.

## Build & test

All commands run inside the Nix dev shell. `Cargo.lock` is vendored from the
`holochain-0.6.3` release tag and must be kept — a fresh resolve pulls
`sha1 0.11.0` / `digest 0.11.3`, which breaks `curve25519-dalek 5.0.0-pre.1`
in the iroh transport stack. The pinned lock uses `digest 0.11.0-rc.3`.

```bash
cd holochain
nix develop

# pure rules — fast, no Holochain
cargo test -p blackjack-core

# everything: zomes -> wasm, pack, core tests, sweettests
./scripts/test.sh
```

## Status

- [x] `blackjack-core`: rules + commitment ported, 11 vector tests pass
- [x] `table` integrity + coordinator zomes compile to wasm
- [x] `table.dna` / `blackjack.happ` pack
- [x] sweettest: two agents play a hand to a settled result + clean audit, with
      the dealer driven entirely by `dealer_advance` (`tests/one_hand.rs`, two
      shoes / two player strategies)
- [x] **computer dealer** — `dealer_advance(round)` extern: the full mechanical
      dealer, idempotent, drivable by a bot loop with no bookkeeping
- [x] **private games** — the client clones `table` with `network_seed = <game
      code>` (`clone_limit: 1000` in `happ.yaml`), so each game is its own
      2-member DHT. Base cell = "quick play". `tests/one_hand.rs ::
      two_agents_share_a_private_game` proves same-seed clones reach the same
      network. Zome code is unchanged — calls just route to the clone.
- [x] **credits / history** — `get_history()` derives a per-cell bankroll
      (`1000 + Σ` your settled-hand deltas) by walking your source chain, and a
      per-hand log. Not a ledger (no buy-in/transfer, per-clone) — that stays the
      casino DNA. `place_bet` rejects a bet above the derived balance (advisory).
- [x] `validate_settle_claim` requires every referenced `Deal`/`PlayerMove` to
      carry `bet == claim.bet`; `settle_claim` / `get_round` filter to the bet
- [x] `get_round` splits the shared deal sequence into the two hands via
      `blackjack_core::replay` instead of guessing seq positions
- [x] **#1 — settlement no longer trusts one seat.** `HandResult` (dealer-only)
      is replaced by `SettleClaim`, authored independently by *each* seat from
      the transcript it can see. Validation re-runs the replay over the claim's
      own lists and rejects anything that is not a complete, self-consistent
      `Settled` hand — so a doctored transcript cannot pass. `get_round` reports
      `settled` only when a claim from **both** seats exists and they agree
      (`settle_dispute` when they don't). The player authored every one of its
      own moves, so it will not produce a claim that matches a dealer claim with
      one dropped. A dealer that dislikes the result can only decline to claim,
      which leaves the hand unsettled (an abandonment case — next item).

      *Upgrade path:* when `unstable-countersigning` is stable (and shipping a
      custom conductor is acceptable), collapse the two `SettleClaim`s into one
      player-countersigned `HandResult` for atomicity and a single canonical
      entry. The `SettleClaim` replay/validation logic ports over unchanged.
- [x] per-round dedup, and validation on `RoundToEntry` links
- [x] joint shuffle (`deal_order`), settlement requires an audited shoe
- [x] cheat sweettests (`tests/cheating.rs`), driven by the test-only
      `tests/cheat_zome`, which is never bundled in the happ
- [ ] the quick-play table is one open network: anyone running the app can join
      it. Use a private game with people you know
- [ ] abandonment / disconnect-claim entries + resolution rules
- [ ] `casino` DNA: countersigned points ledger + table discovery
- [ ] client: swap `@holochain/client` in behind `web/ui.ts`

### Cross-agent consistency

Every zome call whose `validate` must `must_get` an entry authored by the *other*
seat needs that entry to have gossiped first. `tests/one_hand.rs` calls
`await_consistency_s` after each such step; a real client retries on
`IncompleteCommit` / `DepMissingFromDht` instead.

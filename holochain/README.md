# Card tables on Holochain

Blackjack, Dragon Tiger and Baccarat as a Holochain hApp. Design notes are
in the root `README` discussion; this tree is the build.

## Shape

Three DNAs:

- **`table`** — Blackjack. One DNA, two parts, told apart by its properties:
  - *lobby* (no properties): the provisioned cell, or a clone seeded with a code
    shared between friends. Agents post and accept offers; no cards are dealt.
  - *table* (`TableProps { dealer, players, move_timeout_secs }`): cloned per
    match for one dealer and up to five players, seeded with the `Match` action
    hash. The seats are part of the DNA hash, and nothing authored by anyone else
    is valid, so nobody can join once a table has opened.

  **Every move is an entry**, and the integrity zome's `validate` callback
  enforces the Blackjack rules on each one as it lands. A `Deal` whose Merkle
  proof does not open the committed root is *invalid*, not merely ignored, so a
  cheating dealer forks their own source chain.
- **`coup`** — Dragon Tiger and Baccarat, in the same two parts. See
  [below](#dragon-tiger-and-baccarat).
- **`casino`** (next phase) — one shared network: table discovery, the
  countersigned points ledger (buy-in / cash-out / session settle), and dealer
  reputation.

## Layout

```
crates/blackjack-core/     pure rules + shoe Merkle commitment, ported from the
                           TypeScript `src/deck.ts` / `deck-commit.ts` / the
                           replay core of `game-state.ts`. Plain `cargo test`.
crates/coup-core/          pure Dragon Tiger and Baccarat rules
dnas/coup/                 laid out like dnas/table
dnas/table/
  zomes/integrity/table_integrity/   entry + link types, validate()
  zomes/coordinator/table/           the mechanical dealer + player moves
  workdir/dna.yaml
workdir/happ.yaml
tests/                     sweettest scenarios (real DHT); tests/coup for the coup DNA
```

## A round of Blackjack

```text
ShoeCommit <- Bet (hidden seed) <- RoundOpen <- SeedReveal <- RoundStart
  <- Deal / PlayerMove / Timeout ... <- ShoeReveal <- Settlement
```

| Entry | Author | Validation |
| --- | --- | --- |
| `Offer` / `Accept` / `Match` | lobby | the dealer offers, players accept, the dealer opens the table |
| `ShoeCommit` | dealer | declares 52 cards |
| `Bet` | player | in range, on this round's shoe; carries `seed_hash`, not the seed |
| `RoundOpen` | dealer | closes betting: distinct bets on this shoe, in seat order |
| `SeedReveal` | bettor | matches the bet's `seed_hash` |
| `RoundStart` | dealer | every seed, or the time to reveal has passed |
| `Deal` | dealer | the right sealed index, and the Merkle proof opens the root; face-down only for the hole |
| `PlayerMove` | player | has a live hand |
| `Timeout` | dealer | the cited evidence waits on that decision and its deadline has passed; the player stands |
| `ShoeReveal` | dealer | rebuilds the root **and** is a legal 52-card deck |
| `Settlement` | anyone seated | the cited round was played out and audited, or the dealer's time has run out. Carries no result: `verdict` recomputes it |
| `SealedShoe` / `SecretSeed` | private | the shoe behind a commit, the seed behind a bet |

Every rule is checked on **both** DHT ops an entry travels as (`StoreEntry` and
`StoreRecord`); `must_get_valid_record` relies on the second. References are
decoded by declared entry type, never by shape. Entries and links are
append-only, and a link must be the entry author's own, in the entry's own place.
Where an author publishes duplicates, the first on their own chain stands.

### Fair shuffle

The deck is sealed first, players lock in hidden seeds with their bets, the
dealer fixes which bets are in, and only then are the seeds opened. The deal
order is `deal_order(root, joint_seed(seeds))`. Nobody can pick their part after
learning the others', so it is uniform if any one participant is honest.

### Lanes

Each hand, the dealer's included, draws from its own eight positions of the deal
order (`round.rs`). With one shared draw pile, a dealer who knows the deck could
tip off an accomplice to hit or stand just to change what others are dealt. With
lanes no choice touches another hand, so everybody also plays at once.

### Going quiet

`play` gives every combination of entries an answer, so a round cannot get stuck.

- A player out of time **stands** and keeps the real result.
- A player who never opens their seed loses the stake; the rest play on.
- A dealer out of time, or who deals a card nobody asked for, pays every live
  bet at least its full stake (3:2 on a natural). Any player can collect for all.
- Nobody confirms results, so refusing to confirm gains nothing.

### Limits

`validate` sees only what an entry cites. Readers catch omissions against the
records they hold (`judge`), reject entries dated ahead of their own clock, and
report a contradiction as **disputed**: nothing settles. That leaves:

- Holochain has no shared clock, so a cheat who backdates an entry can still turn
  a loss into a dispute. Closing that needs witnesses.
- A dealer and a player working together can learn the outcome before that
  player opens their seed, and withhold it to get one redraw, at the cost of a
  publicly forfeited stake.
- Nothing is enforced beyond the score until there is a ledger (casino DNA).

### The computer dealer

`dealer_advance(round)` does the single next thing the protocol obliges the dealer
to do, and says what it was. It is idempotent, so a bot loops it until it returns
`WaitingOnPlayers` or `Idle`, then polls. `player_advance(round)` is the player's
counterpart: it opens the seed when betting closes.

### Nudges and presence

`live.rs` in each coordinator does two things, neither of which a round depends on:

- After each commit at a table, `post_commit` sends the other seats a `changed`
  signal. It carries no data: whoever gets it looks sooner. Signals can be lost or
  outrun the entry they are about, so clients keep polling too.
- `dealer_online` pings the dealer. It answers no only after the call times out.

They are in the coordinators, so the DNA hashes are unaffected. An older version at
the same table sends no nudges, and counts as online.

## Dragon Tiger and Baccarat

You back one of two hands, or a tie, and the cards decide. Nobody chooses
anything after the bet, so the round is much shorter than Blackjack's:

```text
ShoeCommit <- Bet (hidden seed, side) <- RoundOpen <- SeedReveal <- Deal
                                                                 \- or Claim
```

| Entry | Author | Validation |
| --- | --- | --- |
| `Offer` / `Accept` / `Match` | lobby | as in Blackjack; the offer names the game |
| `ShoeCommit`, `Bet`, `RoundOpen`, `SeedReveal` | | as in Blackjack; a bet's side must belong to the game |
| `Deal` | dealer | the whole deck: legal, and the one sealed before the bets; every seed, or the time to reveal has passed |
| `Claim` | any player | the dealer's time has run out |

One `Deal` replaces the dealing, the audit and the settlement. It carries no
result: `deal_result` computes it from the deck and the seeds. If there is both a
`Deal` and a `Claim`, whichever is dated first stands.

| | Dragon Tiger | Baccarat |
| --- | --- | --- |
| Deck | one, reshuffled every round | the same |
| Winner | higher card, ace low, suits ignored | closest to 9, standard third-card table |
| Either hand pays | 1:1 | 1:1, Banker less 5% |
| Tie pays | 8:1 | 8:1 |
| On a tie, the other bets | lose half | are returned |

Chips are whole and fractions go to the house, so a winning Banker bet of 10 pays
9. A dealer that quits pays every bet as if it had won, a tie bet 8:1 included: it
can work out the result before anyone else, so anything less would make walking
away from a bad one worthwhile. The limits above apply here too, and everyone's
bet rides on the same cards, so a player colluding with the dealer who withholds
their seed redraws the hand for the whole table.

The lobby and seating code is a copy of `table_integrity`'s. Sharing it would
change that zome's wasm, and with it the Blackjack DNA hash. For the same reason,
leave `blackjack-core` alone when working on these games: `coup-core` uses its
deck, commitment and shuffle as they are.

## Build & test

All commands run inside the Nix dev shell. `Cargo.lock` is vendored from the
`holochain-0.6.3` release tag and must be kept — a fresh resolve pulls
`sha1 0.11.0` / `digest 0.11.3`, which breaks `curve25519-dalek 5.0.0-pre.1`
in the iroh transport stack. The pinned lock uses `digest 0.11.0-rc.3`.

```bash
cd holochain
nix develop

# pure rules — fast, no Holochain
cargo test -p blackjack-core -p coup-core

# everything: zomes -> wasm, pack, core tests, sweettests
./scripts/test.sh
```

## Status

- [x] rules, commitment, joint shuffle and lanes (`crates/blackjack-core`)
- [x] lobby, private codes, tables of one dealer and up to five players
- [x] timeouts and dealer default (`tests/tests/forfeits.rs`)
- [x] cheating scenarios (`tests/tests/cheating.rs`), driven by the test-only
      `tests/cheat_zome`, which is never bundled in the happ
- [x] Dragon Tiger and Baccarat, with the same coverage in `tests/coup`
- [x] credits / history, derived per table
- [ ] witnesses for disputes
- [ ] joining a table that is already open
- [ ] `casino` DNA: countersigned points ledger + table discovery

### Cross-agent consistency

Every zome call whose `validate` must `must_get` an entry authored by *another*
seat needs that entry to have gossiped first. The tests await consistency after
each such step; a real client retries on
`IncompleteCommit` / `DepMissingFromDht` instead.

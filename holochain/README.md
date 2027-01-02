# Card tables on Holochain

Blackjack, Dragon Tiger, Baccarat, Andar Bahar, Roulette, Sic Bo, Three Card
Poker and Texas Hold'em as a Holochain hApp. Design notes are in the root `README` discussion; this tree is the build.

## Shape

Four DNAs:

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
- **`coup`** — the other six games, in the same two parts.
  See [below](#dragon-tiger-baccarat-andar-bahar-and-roulette).
- **`holdem`** — Texas Hold'em, in the same two parts but with no dealer.
  See [below](#texas-holdem).
- **`casino`** (next phase) — one shared network: table discovery, the
  countersigned points ledger (buy-in / cash-out / session settle), and dealer
  reputation.

## Layout

```
crates/blackjack-core/     pure rules + shoe Merkle commitment, ported from the
                           TypeScript `src/deck.ts` / `deck-commit.ts` / the
                           replay core of `game-state.ts`. Plain `cargo test`.
crates/coup-core/          pure rules of the other games
crates/practice/           a computer dealer for one player, which the UI runs in the page
crates/holdem-core/        Hold'em: the encrypted deck, betting and hand values
dnas/coup/, dnas/holdem/   laid out like dnas/table
dnas/table/
  zomes/integrity/table_integrity/   entry + link types, validate()
  zomes/coordinator/table/           the mechanical dealer + player moves
  workdir/dna.yaml
workdir/happ.yaml
tests/                     sweettest scenarios (real DHT); tests/coup and
                           tests/holdem for the other DNAs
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
append-only, and a link must be the entry author's own, in the entry's own place. The one
exception is in the lobby: whoever posted an offer may take it off the list again.

An entry counts once it is linked, and an author's links are dated in the order of
their chain. Where an author publishes duplicates, the first one linked stands, and
an entry linked more than five seconds after it was written was held back and does
not count. So nobody can keep a spare and bring it out once the result is known.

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
- A player who opens their seed too late sits the round out and gets the bet back,
  since a dealer could have shut them out on purpose. One who never opens it loses
  the stake. Either way the rest play on.
- A dealer out of time, or who deals a card nobody asked for, pays every live
  bet at least its full stake (3:2 on a natural). Any player can collect for all.
- Nobody confirms results, so refusing to confirm gains nothing.

### Limits

`validate` sees only what an entry cites. Readers catch omissions against the
records they hold (`judge`), reject entries dated ahead of their own clock, and
report a contradiction as **disputed**: nothing settles. A claim against the dealer
that leaves something out, or cites something never published, is ignored. Only a
seat's first links in a round count (32 for a player, 128 for the dealer), so
flooding a round neither holds up the dealer nor stops anyone collecting.

Nobody bets again at a table where a round they played was disputed. That leaves:

- A modified dealer can get out of a losing round by leaving out a seed or decision
  that arrived in time: the round is disputed and nobody is paid. It works once per
  table. Paying the bets instead would let a player hold a seed back, produce it
  afterwards and always win; two parties alone cannot prove which of them did it.
  Closing that needs witnesses.
- Holochain has no shared clock, so a cheat whose modified conductor backdates both
  an entry and its link can still turn a loss into a dispute, or make another seat
  look as if it never decided in time. Closing that needs witnesses. A bet is safe
  from this until the cards are out, because one shut out by the clock is returned.
- A dealer and a player working together can learn the outcome before that
  player opens their seed, and withhold it to get one redraw. It costs them nothing, but
  everybody sees that the seed was late.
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

## The other games

You put chips on one spot or several, and the cards decide. Except at poker (below),
nobody chooses anything after the bet, so the round is much shorter than Blackjack's:

```text
ShoeCommit <- Bet (hidden seed, stakes) <- RoundOpen <- SeedReveal <- Deal
                                                                 \- or Claim
```

| Entry | Author | Validation |
| --- | --- | --- |
| `Offer` / `Accept` / `Match` | lobby | as in Blackjack; the offer names the game |
| `ShoeCommit`, `Bet`, `RoundOpen`, `SeedReveal` | | as in Blackjack; a bet is a list of stakes, each on a different spot that belongs to the game |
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

**Andar Bahar.** The first card is the joker. Cards then go to Andar and Bahar in
turn until one matches its rank. Andar goes first and so wins 51.5% of the time;
it pays 1:1 less 10%, Bahar 1:1. There is no tie.

**Roulette.** A single-zero wheel, spun with the same sealed deck, so it needs no
other source of chance. The first 37 cards in canonical order stand for the
pockets 0 to 36, and the first of those to come out of the shuffled deck is where
the ball lands. A number pays 35:1, a dozen or column 2:1, red, black, even, odd,
1 to 18 and 19 to 36 pay 1:1, and zero loses all but a bet on zero. The house keeps
1/37 on every spot. Splits, streets and corners are not offered.

**Sic Bo.** Three dice, thrown with the deck too. Cards 1 to 6 in canonical order
stand for the faces of one die, 7 to 12 for the second and 13 to 18 for the third;
whichever of its six comes out first is what that die shows. The three groups are
shuffled independently of each other, so all 216 throws are equally likely.

| Spot | Pays | House keeps |
| --- | --- | --- |
| Small (4 to 10), Big (11 to 17); both lose to a triple | 1:1 | 2.8% |
| A number | 1:1 for each die that shows it | 7.9% |
| Two different numbers | 5:1 | 16.7% |
| A double, a triple, any triple | 10:1, 180:1, 30:1 | 18.5%, 16.2%, 13.9% |
| A total of 4/17, 5/16, 6/15, 7/14, 8/13, 9/12, 10/11 | 60, 30, 17, 12, 8, 6, 6:1 | 9.7% to 19.0% |

**Three Card Poker.** You ante, see your three cards, then fold or play by staking
the ante again. A dealer without a queen or better pays the ante and returns the
play bet; otherwise the better hand wins both. A straight or better earns an ante
bonus (1, 4 or 5:1), and Pair Plus is a side bet on your own cards (1, 4, 6, 30 or
40:1, lost if you fold). With the right play the house keeps 3.4% of the ante, and
2.3% of Pair Plus. The choice adds two steps:

```text
... SeedReveal <- Show (the players' cards) <- Decision (play or fold) <- Deal
                                                                     \- or Claim
```

| Entry | Author | Validation |
| --- | --- | --- |
| `Show` | dealer | every seed, or the time to reveal has passed; each card proved against the sealed deck, at the place the joint shuffle gives that seat |
| `Decision` | a player with a hand | in time |
| `Deal` | dealer | also cites the `Show` and every decision, or the time to decide has passed |

- A silent hand is played by the book: played with Q-6-4 or better, else folded.
  The dealer can work out the result before showing the cards, so if silence meant
  folding it could hold them back until it was too late to play a winning hand.
- As with seeds, an ignored decision makes the round disputed, and only the first
  `Show` and each player's first `Decision` count.
- Everyone at the table can see the players' cards. They play against the dealer,
  not each other, but players who share what they see have a slightly better guess
  at the dealer's hand.
- A dealer that quits once the cards are out owes each hand the most it could have
  won. Hands already folded stay folded.

Chips are whole and fractions go to the house, so a winning Banker bet of 10 pays
9. A dealer that quits pays each player the most their stakes could have won
together, 35:1 on a number included: it
can work out the result before anyone else, so anything less would make walking
away from a bad one worthwhile. The limits above apply here too, and everyone's
bet rides on the same cards, so a player colluding with the dealer who withholds
their seed redraws the hand for the whole table.

## Texas Hold'em

Two to six players against each other, no limit, blinds 5 and 10, 1,000 chips each.
There is no dealer. The players shuffle and encrypt the deck in turn, and a card
can be read only with a share from everybody dealt in, so each player's own cards
are known to nobody else, whoever else works together. It has a DNA of its own,
`dnas/holdem`; the cryptography and the rules are in `crates/holdem-core`.

```text
HandKey (everybody) <- HandOpen <- DeckShuffle (each seat in turn)
  <- HoleShares (everybody) <- Move <- Move ... <- BoardShares (everybody still in)
  <- Move ... <- Show (everybody still in) <- HandEnd
```

| Entry | Author | Validation |
| --- | --- | --- |
| `HandKey` | anyone who wants cards | a fresh key for this hand, with a proof that its author knows the secret |
| `HandOpen` | whoever opened the table | follows the last `HandEnd`; the button moves on one place |
| `DeckShuffle` | each seat in turn | a proof that it is the same cards, reordered and encrypted again |
| `HoleShares`, `BoardShares` | everybody dealt in; everybody still in | each share proved right for that card, and due now |
| `Move` | whoever is to act | legal; a fold brings the shares of the cards still to come |
| `Show` | everybody still in at the end | their two cards, or nothing to give up the pot unseen |
| `HandEnd` | anyone | the stacks everybody has now, worked out again from what it cites |

- Every step but betting is done by `advance`, which the app calls on a timer.
- **Leaving.** A hand cannot go on without everybody's shares. A player who goes
  silent past the time limit loses what they bet and up to the size of the pot
  again, shared among those still in. A lost connection looks the same, so it costs
  the same. With 15 seconds to go the app checks or folds for a player who has not
  decided, so only an app that has gone counts as leaving.
- A claim that somebody left is ignored if they had done their part by then.
- The one who opened the table has to start each hand. If they go, the hand can
  finish but the table is over.
- **The cryptography is our own code for published protocols (ElGamal over
  Ristretto, the Terelius-Wikström shuffle proof, Chaum-Pedersen shares), and nobody
  else has reviewed it.** Have that done before playing for anything of value.
- As in the other games, a modified conductor can backdate an entry and its link
  together, which can make somebody else look late. Players who tell each other
  their cards cannot be detected either.

The lobby and seating code of these DNAs is a copy of `table_integrity`'s. Sharing it would
change that zome's wasm, and with it the Blackjack DNA hash. For the same reason,
leave `blackjack-core` alone when working on these games: `coup-core` uses its
deck, commitment and shuffle as they are.

## Build & test

All commands run inside the Nix dev shell. `Cargo.lock` starts from the one of
the `holochain-0.7.2` release tag. Keep it, so that the tests run the conductor as released.

```bash
cd holochain
nix develop

# pure rules — fast, no Holochain
cargo test -p blackjack-core -p coup-core -p holdem-core -p practice

# everything: zomes -> wasm, pack, core tests, sweettests
./scripts/test.sh
```

## Status

- [x] rules, commitment, joint shuffle and lanes (`crates/blackjack-core`)
- [x] lobby, private codes, tables of one dealer and up to five players
- [x] timeouts and dealer default (`tests/tests/forfeits.rs`)
- [x] cheating scenarios (`tests/tests/cheating.rs`, `publishing.rs`), driven by the test-only
      `tests/cheat_zome`, which is never bundled in the happ
- [x] Dragon Tiger, Baccarat, Andar Bahar, Roulette, Sic Bo and Three Card Poker,
      covered in `tests/coup`
- [x] credits / history, derived per table
- [x] Texas Hold'em between players, with nobody trusted to deal, covered in
      `tests/holdem`
- [ ] an outside review of the Hold'em cryptography
- [ ] Hold'em: carrying on when whoever opened the table leaves
- [ ] witnesses for disputes
- [ ] joining a table that is already open
- [ ] `casino` DNA: countersigned points ledger + table discovery

### Cross-agent consistency

Every zome call whose `validate` must `must_get` an entry authored by *another*
seat needs that entry to have gossiped first. The tests await consistency after
each such step; a real client retries on
`IncompleteCommit` / `DepMissingFromDht` instead.

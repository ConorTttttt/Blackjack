# Blackjack on Peerkit

Single-player Blackjack against a dealer peer, played peer-to-peer over
[Peerkit](https://github.com/holochain/peerkit) with no game server. The dealer
seals the whole shoe as a Merkle tree before a bet is placed, then deals each
card with a proof that opens its one leaf — so a lie about a card is caught on
the turn it is dealt, and the full shoe is revealed at the end of every round
for a composition audit.

Built on the reusable core of the sibling **Battleship on Peerkit** project:
`crypto.ts`, `peerkit-client.ts`, `observable-blob-store.ts`, `relay.ts`,
`compat.ts`, `args.ts` are lifted almost unchanged; `deck-commit.ts` is that
project's `merkle.ts` retargeted from a 100-square board to a 52-card deck.

Pure TypeScript, Node.js, terminal UI.

## Quick start

```bash
npm install

# Terminal 1 — the relay both seats bootstrap through
npm run relay -- --game g1

# Terminal 2 — you are the house
npm run deal -- --game g1 --profile house

# Terminal 3 — you are the player
npm run play -- --game g1 --profile me
```

Both seats must pass the same `--game`. The dealer opens the table (default
500 chips, bets 10–100; override with `--chips` / `--min` / `--max`). On your
turn the player enters a bet, then `h`/`s`/`d` to hit, stand, or double.

Add `--auto` to the player to let a cautious bot bet flat and hit below 17.
Across machines, pass the address the relay prints as `--relay /ip4/...`.

## Play in the browser

The player seat also runs in a browser, against the same Node dealer over the
same Peerkit network — no game server is added. The dealer and relay still run
in a terminal.

```bash
# Terminal 1 — the relay (prints a ready-made browser URL)
npm run relay -- --game g1

# Terminal 2 — the dealer
npm run deal -- --game g1 --profile house

# Terminal 3 — the web dev server
npm run web
```

Open the `http://localhost:5173/?game=g1&relay=…` link the relay printed. The
relay multiaddr is remembered in `localStorage`, so later visits only need
`?game=g1`. `npm run web:build` produces a static bundle in `web-dist/`.

The browser build swaps two Node-only seams — the libp2p node is built with
WebRTC + circuit-relay-v2 (`web/table-client.ts`) and the identity is kept in
`localStorage` (`web/keystore.ts`) — and reuses `deck.ts`, `deck-commit.ts`,
`game-state.ts`, `table-engine.ts` and `crypto.ts` unchanged. Every card proof
and the end-of-round shoe audit run in the browser exactly as in the terminal.

## How it works

### Blobs

Every move is a signed JSON blob published into Peerkit's blob store and
replicated to the other seat. Nothing enters game state until its Ed25519
signature verifies against the stated author.

| Blob | Author | When |
| --- | --- | --- |
| `game_open` | dealer | Once — names both seats and the stakes |
| `shoe_commit` | dealer | Once per round, before the bet — the Merkle root over 52 cards |
| `bet` | player | Once per round — wager plus a `cutOffset` |
| `deal` | dealer | Per card — face-up cards carry the card and its Merkle proof; the hole card is a face-down marker until showdown |
| `player_action` | player | Per decision — `hit` / `stand` / `double`, ordered by `step` |
| `round_result` | dealer | Once the round is decided — recomputed and checked by replay |
| `shoe_reveal` | dealer | After the result — the full 52 cards plus master salt |
| `leave` | either | Once — ends the table after the current round |

### The shoe commitment

The commitment is a Merkle tree over the 52 cards of a shuffled deck
([`deck-commit.ts`](src/deck-commit.ts)). Each leaf is
`SHA-256(tag ‖ index ‖ rank ‖ suit ‖ cardSalt)`, with a per-card salt derived
from one 32-byte master salt so the dealer keeps only that one secret.
`shoe_commit` publishes the root before the player bets.

Every face-up `deal` opens its leaf: the card, its `cardSalt`, and the sibling
hashes up to the root. `game-state.ts` checks, on the turn the card arrives,
that the proof folds to the committed root and that the card sits at the sealed
position `(seq + cutOffset) % 52`. A card that fails either check — or a
`round_result` that a replay of the round contradicts — is rejected there and
then.

The player's `cutOffset` rotates the deal sequence, the way cutting a physical
deck does. It does **not** prove the dealer shuffled fairly — the dealer chose
the order, and a proof only binds them to it — but it de-correlates that order
from the positions cards actually land in.

### The reveal audit

A per-card proof cannot speak to the shoe as a whole, so at `shoe_reveal` the
revealed 52 cards must:

1. rebuild the committed root from the cards plus master salt, and
2. be a legal 52-card deck — one of each rank/suit, no duplicates, none
   missing — and
3. contain exactly the cards that were dealt, at the positions they were dealt
   from.

This is what catches an illegal shoe composition, or a card quietly dealt from
the wrong place that happened to carry a valid proof for that wrong place.

### State is derived, never accumulated

`buildTableState` rebuilds the whole table from the blob set on every arrival:
verify signatures, replay each round in order, thread the chip balance through.
Because it is a pure function of the blobs, gossip's unordered, duplicate
delivery does not matter — rounds are keyed by number, deals by `seq`, actions
by `step`.

A blob's `timestamp` is only its author's claim, so it never decides anything.
Signing two different versions of one decision is cheating instead:

- two different bets for a round, or two different moves for a step, cost the
  player every chip they have and close the table;
- two different shoes for a round cost the dealer twice the player's stake;
- two different `game_open` blobs from the dealer close the table, on
  whichever terms are best for the player. Only the dealer
  a `game_open` names can sign it, and each seat keeps to the first dealer it
  meets.

A double counts only on two cards, with chips to cover it. A `leave` counts only
if no later round was bet on.

A seat keeps its blobs in memory, so restarting or reloading during a round
loses that round's moves. The seat then stops rather than risk contradicting
itself, and that table has to be started again.

### Turn order

The dealer's duties are entirely mechanical (seal, deal the opening four, feed
the player cards as they hit, reveal the hole and draw to 17, settle, reveal
the shoe), so [`table-engine.ts`](src/table-engine.ts) just `react()`s to the
blob set — no strategy, no prompts. The player supplies bets and moves from the
terminal, or a strategy callback does.

House rules: single 52-card deck re-shuffled and re-committed each round; dealer
stands on all 17; blackjack pays 3:2; hit / stand / double, no split or
insurance.

## Tests

```bash
npm test              # everything below, in order
npm run test:rules    # deck rules, the shoe commitment, replay and audit (no network)
npm run smoke         # relay + two nodes: connect, replicate, reject outsiders
npm run test:play     # a dealer bot and a player bot play six rounds over a real relay
npm run test:cheat    # a dealer that swaps a card is caught on that deal, before the reveal
npm run typecheck
```

`npm run web:smoke` is a headless check of the browser player's networking
path: it builds the browser libp2p client in Node, connects to a running relay
and dealer, and plays one round to a clean shoe audit.

## Layout

```
src/
  main.ts               CLI entry point
  relay.ts              local relay/bootstrap node          (from battleship-peerkit)
  peerkit-client.ts     node setup, access rules, publish   (from battleship-peerkit)
  observable-blob-store.ts  store wrapper                    (from battleship-peerkit)
  compat.ts / args.ts   Node 20 shim, arg parser            (from battleship-peerkit)
  crypto.ts             canonical JSON, SHA-256, signing     (from battleship-peerkit)
  deck.ts               canonical deck, hand values, dealer policy, settlement
  deck-commit.ts        per-card shoe commitment: build the tree, prove a card, verify
  blob-types.ts         wire types and structural guards
  game-state.ts         replays the table from blobs; per-deal and reveal auditing
  table-engine.ts       the dealer's mechanical duties and the player's bet/act duties
  secret-store.ts       the dealer's local persistence of each round's sealed shoe
  paths.ts              on-disk locations
  ui/terminal.ts        the terminal front-end
web/
  main.ts               browser entry point for the player seat
  table-client.ts       the browser's Peerkit seat (WebRTC + circuit-relay libp2p)
  keystore.ts           the player's identity, kept in localStorage
  ui.ts                 the "Cyan Royale" felt-table view
  shims/                node:net / node:crypto / secret-store stubs for the bundle
```

## Limitations

- The dealer chose the shoe order. What is proven is that they cannot lie about
  a card's value, deal out of the committed order, misreport an outcome, or
  reveal an illegal deck — not that the shuffle was unbiased. A mutual-shuffle
  protocol would fix that but cannot keep the hole card hidden without a full
  mental-poker layer.
- Blobs are append-only and held in memory; a restarted dealer reloads each
  round's sealed shoe from `~/.blackjack/<profile>/`, and a restarted player
  rebuilds history by pulling from the peer.
- Two seats only. Everything replicates to everyone on the network, which is
  closed by the gameId.

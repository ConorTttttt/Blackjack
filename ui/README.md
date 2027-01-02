# Card tables UI

Svelte 5 client for the `table` (Blackjack) and `coup` (Dragon Tiger, Baccarat, Andar Bahar, Roulette, Sic Bo, Three Card Poker) and `holdem` (Texas Hold'em) DNAs, built to `../holochain-ui-design-brief.md`.

## Layout

```
src/
  app.css                    Inter (bundled) + the kit, imported once
  main.ts                    mount(App)
  App.svelte                 header + workspace shell (table view lands in Phase C)
  components/
    Header.svelte            brief §6 header: status dot, nav, peer indicator,
                             theme toggle, self AgentBadge, "+ New table"
    Identicon.svelte         mirrored 5×5 blockie (aria-hidden)
    AgentBadge.svelte        identicon + shortHash label, click-to-copy
  lib/
    holochain-ui-kit.css     the brief's token layer + component classes (§2, §4)
    casino.css               the look: retints those tokens, plus a felt per game
    identicon.ts             dependency-free blockie SVG (§5.1)
    theme.svelte.ts          localStorage, dark by default, header toggle
    hash.ts                  shortHash + copy (§5.2)
    types.ts                 wire types mirroring the coordinator zomes
    party.svelte.ts          the party in Game Hub: its connection and its names
    matchmaking.mjs          the games on offer, finding a table, running a house
    client.svelte.ts         AppWebsocket wrapper: typed zome calls, debounced
                             signal -> refresh, peer poll, IncompleteCommit retry
```

## Versions

`@holochain/client ^0.21.1` (the 0.21 line speaks the Holochain **0.7.x** admin/app
API — the `holochain/` tree targets 0.7.2). Svelte 5, Vite 6.

## Dev

The client connects from the `hc-spin` / launcher environment, so run it inside
one. `hc-spin` is a dev dependency here; it needs the `holochain` + `lair-keystore`
binaries on PATH, which the `holochain/` nix shell provides.

```bash
# once (and after any zome change) — build the happ
cd holochain && nix develop -c bash -c '
  RUSTFLAGS="--cfg getrandom_backend=\"custom\"" \
    cargo build --release --target wasm32-unknown-unknown -p table_integrity -p table \
    -p coup_integrity -p coup -p holdem_integrity -p holdem &&
  hc dna pack dnas/table/workdir && hc dna pack dnas/coup/workdir &&
  hc dna pack dnas/holdem/workdir && hc app pack workdir --recursive'

# terminal 1 — vite
cd ui && npm install && npm run dev            # http://localhost:5188

# terminal 2 — two agents against the .happ, pointed at vite
cd ui && nix develop ../holochain -c npm run app
```

Two Electron windows open, both in the lobby (`-n 3` for a second player). In one,
**New table → Private game → Deal from this window** and pick how many players;
in the others, **Join with a code**. Pick the game at the top of the dialog; a code
starting with an extra `D`, `B`, `A`, `R`, `S`, `T` or `H` is for Dragon Tiger, Baccarat,
Andar Bahar, Roulette, Sic Bo, Three Card Poker or Texas Hold'em, so joining needs no choice. Or use the public lobby: **Run the house** in
one (or append `?house`; it deals every game that has a dealer), **New table → Quick play** in the others.

The table opens when it is full, or when the dealer presses Start; nobody can join
after that. In Blackjack everyone plays their hand at the same time against one dealer hand. A
player who is silent for a minute stands automatically. The dealer's window must
stay open: a dealer that goes quiet pays every bet.

Texas Hold'em has no dealer: **Private game → Open a table** seats you too, and
**Quick play** finds other players rather than a house. Each window shuffles and
decrypts for its player, so it must stay open during a hand. Going missing costs
your bets and up to the size of the pot again; **Leave table** folds first.

Windows are nudged by a signal when anything changes at their table, and poll on a
1.5 s timer in case one is lost. If the dealer misses two checks in a row, about
10 s, the table says so.

Every table and private lobby is a clone cell that keeps syncing while enabled, and
a role can have 1000. So cells are disabled when done with: a player's on leaving
(once any live bet is over), and the house's after 10 minutes without a bet
(`idleMs`). Leftovers from an earlier run are tidied away on start.

Across machines you also need a bootstrap + relay server both can reach: pass
`hc-spin --bootstrap-url <url> --relay-url <url>`, or use a Kangaroo build.

Credits and the History tab are **per table**: each match starts a fresh stack (a
real cross-table balance is the casino ledger, not built yet).

`npm run smoke` plays two rounds of each game with two players and the real house bot
against a throwaway conductor, and checks that every table is closed afterwards (run it inside the `holochain/` nix shell). Name games to play only those: `npm run smoke -- baccarat`.

## In Game Hub

[Game Hub](https://github.com/ConorTttttt/Game_Hub) installs the webhapp in a party, which has a
network of its own. `lib/party.svelte.ts` connects through its API, and the app then differs in
this:

- Players go by the names they have in the party.
- The public lobby is the party, so there are no codes. The lobby shows who is dealing or wants
  to play, and whoever opened the table says when it starts (`hold` in `matchmaking.mjs`).
- At a table with others no computer deals: one player picks a game and **Deal for the party**.
  Hold'em needs no dealer.

## Practice alone

Every game can be played alone against the computer, also in a plain web page with no Holochain at
all. At Hold'em that is against one to five computer players, who each go by their own cards and
what is on the table (`src/bot.rs`). `holochain/crates/practice` deals by the same rules as the zomes and answers
the same calls. It runs in the page as `lib/practice.wasm`, which is checked in: run
`holochain/scripts/build-practice.sh` after changing the rules. Nothing is kept: every practice
table starts afresh.

Headless dealer (CI / the Electron main process in Phase E):

```bash
HC_ADMIN_URL=ws://127.0.0.1:<admin-port> npm run bot   # HC_GAMES=baccarat to deal just that
```

`npm run check` type-checks; `npm run build` emits `dist/` for the webhapp (Phase E).

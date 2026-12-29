# Blackjack UI

Svelte 5 client for the `table` DNA, built to `../holochain-ui-design-brief.md`.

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
    identicon.ts             dependency-free blockie SVG (§5.1)
    theme.svelte.ts          localStorage / prefers-color-scheme, header toggle (§2.3)
    hash.ts                  shortHash + copy (§5.2)
    types.ts                 wire types mirroring the `table` coordinator zome
    client.svelte.ts         AppWebsocket wrapper: typed zome calls, debounced
                             signal -> refresh, peer poll, IncompleteCommit retry
```

## Versions

`@holochain/client ^0.20.8` (the 0.20 line speaks the Holochain **0.6.x** admin/app
API — the `holochain/` tree targets 0.6.3). Svelte 5, Vite 6.

## Dev

The client connects from the `hc-spin` / launcher environment, so run it inside
one. `hc-spin` is a dev dependency here; it needs the `holochain` + `lair-keystore`
binaries on PATH, which the `holochain/` nix shell provides.

```bash
# once (and after any zome change) — build the happ
cd holochain && nix develop -c bash -c '
  RUSTFLAGS="--cfg getrandom_backend=\"custom\"" \
    cargo build --release --target wasm32-unknown-unknown -p table_integrity -p table &&
  hc dna pack dnas/table/workdir && hc app pack workdir --recursive'

# terminal 1 — vite
cd ui && npm install && npm run dev            # http://localhost:5188

# terminal 2 — two agents against the .happ, pointed at vite
cd ui && nix develop ../holochain -c npm run app
```

Two Electron windows open. Play in one; in the **other** click "Deal from this
window" (or append `?house`) — that window becomes the computer dealer
(`HouseBot`, an auto-advancing `dealer_advance` loop). The zome emits no signals
yet, so both windows poll `get_round` on a 1.5 s timer.

### Private games (two humans)

**New table → Create a private game** clones the `table` DNA with a random
`network_seed` and shows a code + an `?join=CODE` invite link. The other player
opens the link (or **Join with a code**) → their client clones the same seed →
you're alone together on that game's network. One deals, the other plays.

On **one machine** (`hc-spin -n 2`) that's it — both agents share hc-spin's local
bootstrap. **Across machines** you also need a bootstrap + signal/relay server
both can reach: run one and pass `hc-spin --bootstrap-url <url> --relay-url
<url>`, or use a Kangaroo build pointed at Holochain's public infra.

Credits and the History tab are **per cell** — the quick-play table and each
private game keep their own derived bankroll (a real cross-table balance is the
casino ledger, not built yet).

Headless dealer (CI / the Electron main process in Phase E):

```bash
HC_ADMIN_URL=ws://127.0.0.1:<admin-port> npm run bot
```

`npm run check` type-checks; `npm run build` emits `dist/` for the webhapp (Phase E).

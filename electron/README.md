# Desktop packaging (Kangaroo)

> **Just want to test the game?** Don't build the desktop app — use the dev loop
> in `../ui/README.md` (`vite` + `hc-spin -n 2`, with `?house` on the second
> window as the dealer). Same happ, same UI, same `dealer_advance`; minutes to
> stand up. Come here only for an installable `.AppImage` / `.dmg` / `.exe`.

The desktop build wraps `blackjack.webhapp` with **Holochain Kangaroo**
(`github.com/holochain/kangaroo-electron`, branch `main-0.6` — targets
Holochain 0.6.x, matching the `holochain/` tree). Kangaroo bundles a conductor +
lair keystore + the webhapp and serves the UI in an Electron window.

Kangaroo is a template you *fork*, not a dependency. **All three sections below
are required, in order** — the house-bot wire-up is not optional: the packaged
app has a single window (the player), so without it "Play the house" does nothing
and no hand gets past the bet.

This directory holds only the pieces to drop into that fork:

| File | Goes to |
| --- | --- |
| `kangaroo.config.ts` | replaces the fork's `kangaroo.config.ts` |
| `dealer-loop.mjs` | the "Play the house" bot for the fork's Electron **main** process |

## 1. Build the webhapp

Run this first — "Set up the fork" copies the artifact it produces.

```bash
cd holochain && nix develop -c ./scripts/pack-webhapp.sh
# -> holochain/workdir/blackjack.webhapp
```

## 2. Set up the fork

```bash
git clone -b main-0.6 https://github.com/holochain/kangaroo-electron blackjack-kangaroo
cd blackjack-kangaroo
cp ../electron/kangaroo.config.ts .
cp ../electron/dealer-loop.mjs .
cp ../holochain/workdir/blackjack.webhapp pouch/
yarn setup
yarn dev                 # run locally
# yarn build:linux | build:mac-arm64 | build:mac-x64 | build:windows
```

## 3. Wire the house bot into the fork's main process  (required)

`dealer-loop.mjs` installs a **second** app instance (`blackjack-house`) with its
own fresh agent — the dealer must be a distinct Holochain agent — and loops
`dealer_advance` against it.

In the fork's Electron main, after the conductor is up and the admin port is
known:

```ts
import { startHouseBot } from "./dealer-loop.mjs";
ipcMain.handle("start-house", () =>
  startHouseBot({
    adminUrl: `ws://127.0.0.1:${adminPort}`,
    happPath: /* path to the plain .happ Kangaroo unpacked from the webhapp */,
  }),
);
```

In the preload:

```ts
contextBridge.exposeInMainWorld("house", {
  start: () => ipcRenderer.invoke("start-house"),
});
```

The UI's `NewTableDialog` "Play the house" then calls `window.house?.start()`
(guarded — it is `undefined` in the browser / `hc-spin` dev loop, which uses the
`?house` window instead).

## Fairness note

In the bundled build the dealer bot runs in a process the player owns, so a
determined player could read the dealer agent's private `SealedShoe`. Fine for
solo play — the commit / reveal / audit still all run. Full enforcement needs
the dealer on a machine the player does not control (a hosted house, or a real
peer via "Play a friend").

/**
 * Kangaroo config for the desktop build. Copy this into a checkout of
 * `holochain/kangaroo-electron` (branch `main-0.6`) — see ./README.md.
 */
import { defineConfig } from "./src/main/defineConfig";

export default defineConfig({
  appId: "org.blackjack.cyanroyale",
  productName: "Cyan Royale",
  version: "0.1.0",

  // The bundled hApp lives in `pouch/` inside the Kangaroo checkout; drop
  // `blackjack.webhapp` (from `holochain/scripts/pack-webhapp.sh`) there.
  // Optionally set `webhapp` to a URL for CI builds instead.
  webhapp: undefined,

  // Kangaroo defaults: bundle a conductor + lair, mdns networking for local play.
  // Leave bootstrap/signal at the Kangaroo defaults unless you run your own.
  bootstrapUrl: undefined,
  signalUrl: undefined,

  // Single-window app.
  windowWidth: 1180,
  windowHeight: 820,
});

import { resolve } from "node:path";
import { defineConfig } from "vite";
import { nodePolyfills } from "vite-plugin-node-polyfills";

const root = resolve(__dirname, "web");

/**
 * The browser build of the player seat.
 *
 * The game core (`src/deck.ts`, `deck-commit.ts`, `game-state.ts`,
 * `table-engine.ts`, `crypto.ts`) is isomorphic and bundled as-is. The two
 * seams that are not:
 *
 *  - `table-engine.ts` statically imports `./secret-store.js` for the dealer's
 *    on-disk shoe cache. The player never calls it, so it is aliased to a stub.
 *  - `@peerkit/transport-libp2p` re-exports its relay/certificate helpers, which
 *    reach for `node:net` and `node:crypto`. Nothing on the browser node path
 *    calls them; the aliases below just satisfy the imports.
 */
export default defineConfig({
  root,
  resolve: {
    alias: [
      { find: /^\.\/secret-store\.js$/, replacement: resolve(root, "shims/secret-store.ts") },
      { find: /^node:net$/, replacement: resolve(root, "shims/node-net.ts") },
      { find: /^node:crypto$/, replacement: resolve(root, "shims/node-crypto.ts") },
    ],
  },
  plugins: [
    nodePolyfills({
      exclude: ["crypto", "net"],
      globals: { Buffer: true, global: true, process: true },
    }),
  ],
  server: { port: 5173 },
  build: { outDir: resolve(__dirname, "web-dist"), emptyOutDir: true, target: "es2022" },
});

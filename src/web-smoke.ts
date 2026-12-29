import "./compat.js";
/**
 * Headless check of the browser player's networking path: build
 * `BrowserTableClient` (the WebRTC + circuit-relay libp2p stack the browser
 * uses) in Node, point it at a running relay + dealer, and play one honest
 * round to completion. Not a browser, but it exercises every non-DOM seam.
 *
 *   npm run relay -- --game websmoke
 *   npm run deal  -- --game websmoke --profile house
 *   npm run web:smoke
 */

// Minimal browser globals the browser client reaches for.
const store = new Map<string, string>();
(globalThis as unknown as { localStorage: unknown }).localStorage = {
  getItem: (k: string) => store.get(k) ?? null,
  setItem: (k: string, v: string) => void store.set(k, v),
  removeItem: (k: string) => void store.delete(k),
};

import { readFile } from "node:fs/promises";
import { relayAddressPath } from "./paths.js";
import { TableEngine } from "./table-engine.js";
import { BrowserTableClient } from "../web/table-client.js";

const GAME = process.argv[2] ?? "websmoke";

const wait = (ms: number) => new Promise((r) => setTimeout(r, ms));

async function until<T>(label: string, fn: () => T | null, timeoutMs = 45_000): Promise<T> {
  const start = Date.now();
  for (;;) {
    const v = fn();
    if (v !== null && v !== undefined && v !== false) return v as T;
    if (Date.now() - start > timeoutMs) throw new Error(`timed out waiting for: ${label}`);
    await wait(250);
  }
}

async function main(): Promise<void> {
  const relay = (await readFile(relayAddressPath(GAME), "utf8")).trim();
  console.log(`  relay: ${relay.slice(0, 60)}…`);

  const client = await BrowserTableClient.start({
    gameId: GAME,
    relays: [relay],
    keyStorageKey: `blackjack:key:${GAME}`,
    logLevel: "silent",
  });
  console.log(`  player agent: ${client.agentId.slice(0, 16)}…`);

  const engine = new TableEngine(client as never, GAME, { role: "player" }, {
    onIssue: (i) => console.log(`  ! ${i}`),
  });
  client.onChange(() => engine.react());
  engine.react();

  await until("dealer connected", () => client.connectedAgents().length > 0);
  console.log("  ✓ connected to the dealer");

  await until("betting phase", () => engine.state().phase === "betting");
  const bet = engine.state().minBet;
  const placed = engine.placeBet(bet);
  if (!placed.ok) throw new Error(`placeBet refused: ${placed.reason}`);
  console.log(`  ✓ bet ${bet} placed`);

  await until("player turn or settle", () => {
    const p = engine.state().phase;
    return p === "player_turn" || p === "round_over" || p === "closed";
  });

  // Cautious auto-play: stand once we have a turn.
  for (let guard = 0; guard < 12; guard++) {
    const s = engine.state();
    if (s.phase === "round_over" || s.phase === "closed") break;
    if (s.phase === "player_turn" && s.active?.needsPlayerDecision) {
      if (s.active.playerTotal < 17) engine.hit();
      else engine.stand();
    }
    await wait(400);
  }

  const settled = await until("round settled", () => {
    const r = engine.state().rounds.find((x) => x.round === 0);
    return r && r.phase === "settled" ? r : null;
  });

  console.log(
    `  ✓ round 0 settled: ${settled.outcome} (${settled.delta! >= 0 ? "+" : ""}${settled.delta}), ` +
      `balance ${engine.state().balance}`,
  );
  console.log(`  ✓ shoe audit: ${settled.shoeRevealed ? (settled.auditClean ? "clean" : "FAILED") : "pending"}`);

  const issues = engine.state().issues;
  if (issues.length) {
    console.log(`\n  issues:\n${issues.map((i) => `   - ${i}`).join("\n")}`);
    process.exitCode = 1;
  } else {
    console.log("\n  web networking path OK");
  }

  await client.shutdown();
  process.exit(process.exitCode ?? 0);
}

main().catch((err) => {
  console.error("\n  web smoke failed:", err);
  process.exit(1);
});

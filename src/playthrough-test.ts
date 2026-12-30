import "./compat.js";
/**
 * A dealer bot and a player bot play several rounds over a real relay.
 *
 *   npm run test:play
 *
 * Checks the whole stack: gossiped blobs, the dealer's mechanical duties, the
 * player's bet-and-hit loop, settlement, and the shoe audit at the end of every
 * round.
 */

import { mkdtemp, rm } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { TableClient } from "./peerkit-client.js";
import { TableEngine, simpleStrategy } from "./table-engine.js";
import { buildTableState } from "./game-state.js";
import { shoePath } from "./paths.js";

const ROUNDS = 6;

let failures = 0;
function check(label: string, ok: boolean): void {
  console.log(`${ok ? "  ok  " : "  FAIL"}  ${label}`);
  if (!ok) failures++;
}

async function main(): Promise<void> {
  const gameId = `play-${Date.now()}`;
  const dir = await mkdtemp(join(tmpdir(), "blackjack-play-"));
  console.log(`\nplaythrough test — game ${gameId}\n`);

  const { startRelay } = await import("./relay.js");
  const relay = await startRelay(gameId, "127.0.0.1:0");
  const relays = relay.transport.getListenAddresses();

  const dealerClient = await TableClient.start({ gameId, relays, keyPath: join(dir, "dealer.key") });
  const playerClient = await TableClient.start({ gameId, relays, keyPath: join(dir, "player.key") });

  const connected = await until(
    () => dealerClient.connectedAgents().includes(playerClient.agentId),
    20_000,
  );
  check("dealer and player connected", connected);

  const dealer = new TableEngine(dealerClient, gameId, {
    role: "dealer",
    isCreator: true,
    tableConfig: { startingChips: 500, minBet: 10, maxBet: 50 },
    shoePathFor: (r) => shoePath(join(dir, "shoes"), gameId, r),
  });
  const player = new TableEngine(playerClient, gameId, {
    role: "player",
    autoBet: 10,
    strategy: simpleStrategy,
  });

  let playing = true;
  for (const [c, e] of [
    [dealerClient, dealer],
    [playerClient, player],
  ] as const) {
    c.onChange(() => {
      if (playing) e.react();
    });
  }
  dealer.react();
  player.react();

  const done = await until(() => {
    const s = buildTableState(gameId, playerClient.agentId, playerClient.getBlobs());
    const settled = s.rounds.filter((r) => r.phase === "settled").length;
    return settled >= ROUNDS || s.closed;
  }, 120_000);

  // Stop there and let the last blobs arrive, or one seat may be a step ahead.
  playing = false;
  let last = "";
  let since = Date.now();
  await until(() => {
    const now = `${playerClient.getBlobs().length}/${dealerClient.getBlobs().length}`;
    if (now !== last) since = Date.now();
    last = now;
    const [p, d] = now.split("/");
    return p === d && Date.now() - since > 1_000;
  }, 20_000);

  const ps = buildTableState(gameId, playerClient.agentId, playerClient.getBlobs());
  const ds = buildTableState(gameId, dealerClient.agentId, dealerClient.getBlobs());
  const settled = ps.rounds.filter((r) => r.phase === "settled");

  check("played the target number of rounds", done && (settled.length >= ROUNDS || ps.closed));
  console.log(
    `  ${settled.length} rounds settled, player balance ${ps.balance} (started 500)` +
      (ps.closed ? ` — closed: ${ps.closedReason}` : ""),
  );

  check("both seats agree on the balance", ps.balance === ds.balance);
  check(
    "both seats replayed the same rounds",
    ps.rounds.length === ds.rounds.length &&
      settled.length === ds.rounds.filter((r) => r.phase === "settled").length,
  );
  check("every settled round revealed its shoe", settled.every((r) => r.shoeRevealed));
  check("every shoe audit is clean", settled.every((r) => r.auditClean));
  check("no verification issues on the player side", ps.issues.length === 0);
  check("no verification issues on the dealer side", ds.issues.length === 0);
  if (ps.issues.length) console.log(ps.issues);

  const outcomes = new Map<string, number>();
  for (const r of settled) outcomes.set(r.outcome ?? "?", (outcomes.get(r.outcome ?? "?") ?? 0) + 1);
  console.log(`  outcomes: ${[...outcomes].map(([k, v]) => `${k}×${v}`).join(", ")}`);

  check(
    "the balance equals starting chips plus every round delta",
    ps.balance === 500 + settled.reduce((sum, r) => sum + (r.delta ?? 0), 0),
  );

  await Promise.all([dealerClient.shutdown(), playerClient.shutdown()]);
  await relay.shutDown();
  await rm(dir, { recursive: true, force: true });

  console.log(failures === 0 ? "\nplaythrough passed\n" : `\n${failures} check(s) failed\n`);
  process.exit(failures === 0 ? 0 : 1);
}

async function until(pred: () => boolean, timeoutMs: number): Promise<boolean> {
  const deadline = Date.now() + timeoutMs;
  while (Date.now() < deadline) {
    if (pred()) return true;
    await new Promise((r) => setTimeout(r, 200));
  }
  return pred();
}

main().catch((error) => {
  console.error("playthrough crashed:", error);
  process.exit(1);
});

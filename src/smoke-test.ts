/**
 * End-to-end check of the Peerkit wiring, with no game logic involved.
 *
 *   npm run smoke
 */

import "./compat.js";
import { mkdtemp, rm } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { TableClient } from "./peerkit-client.js";
import { startRelay } from "./relay.js";
import { verifyBlobSignature } from "./crypto.js";
import { buildTableState } from "./game-state.js";
import type { GameOpen } from "./blob-types.js";

const GAME_ID = `smoke-${Date.now()}`;

let failures = 0;
function check(label: string, ok: boolean): void {
  console.log(`${ok ? "  ok  " : "  FAIL"}  ${label}`);
  if (!ok) failures++;
}

async function waitFor(label: string, predicate: () => boolean, timeoutMs = 30_000): Promise<boolean> {
  const deadline = Date.now() + timeoutMs;
  while (Date.now() < deadline) {
    if (predicate()) return true;
    await new Promise((r) => setTimeout(r, 200));
  }
  console.log(`  (timed out waiting for ${label})`);
  return false;
}

async function main(): Promise<void> {
  const dir = await mkdtemp(join(tmpdir(), "blackjack-smoke-"));
  console.log(`\nsmoke test — game ${GAME_ID}\n`);

  const relay = await startRelay(GAME_ID, "127.0.0.1:0");
  const relays = relay.transport.getListenAddresses();
  check("relay is listening", relays.length > 0);

  const dealer = await TableClient.start({ gameId: GAME_ID, relays, keyPath: join(dir, "dealer.key") });
  const player = await TableClient.start({ gameId: GAME_ID, relays, keyPath: join(dir, "player.key") });

  check("agents have distinct identities", dealer.agentId !== player.agentId);

  const connected = await waitFor(
    "peers to connect",
    () => dealer.connectedAgents().includes(player.agentId) && player.connectedAgents().includes(dealer.agentId),
  );
  check("dealer and player connected", connected);

  const open = dealer.publish<GameOpen>({
    type: "game_open",
    gameId: GAME_ID,
    agentId: dealer.agentId,
    dealerId: dealer.agentId,
    playerId: player.agentId,
    startingChips: 500,
    minBet: 10,
    maxBet: 100,
    timestamp: Date.now(),
  });
  check("published game_open verifies", verifyBlobSignature(open));

  const replicated = await waitFor(
    "game_open to reach the player",
    () => player.getBlobs().some((b) => b.type === "game_open"),
  );
  check("blob replicated dealer -> player", replicated);

  const playerState = buildTableState(GAME_ID, player.agentId, player.getBlobs());
  check("the player derives its seat from the table", playerState.role === "player");
  check("the player sees the dealer as opponent", playerState.opponentId === dealer.agentId);

  const tampered = { ...open, startingChips: 999_999 };
  check("a tampered blob fails its signature", !verifyBlobSignature(tampered));
  const tamperedState = buildTableState(GAME_ID, player.agentId, [tampered]);
  check("a tampered blob is kept out of state", tamperedState.open === null && tamperedState.issues.some((i) => i.includes("bad signature")));

  const late = await TableClient.start({ gameId: GAME_ID, relays, keyPath: join(dir, "late.key") });
  const backfilled = await waitFor("the late peer to receive existing blobs", () => late.getBlobs().length >= 1, 15_000);
  check("a peer joining late receives blobs published before it existed", backfilled);
  await late.shutdown();

  const intruder = await TableClient.start({ gameId: `${GAME_ID}-wrong`, relays, keyPath: join(dir, "intruder.key") });
  const admitted = await waitFor("intruder to be admitted", () => dealer.connectedAgents().includes(intruder.agentId), 6_000);
  check("a peer without the game key is refused", !admitted);

  await Promise.all([dealer.shutdown(), player.shutdown(), intruder.shutdown()]);
  await relay.shutDown();
  await rm(dir, { recursive: true, force: true });

  console.log(failures === 0 ? "\nall smoke checks passed\n" : `\n${failures} smoke check(s) failed\n`);
  process.exit(failures === 0 ? 0 : 1);
}

main().catch((error) => {
  console.error("smoke test crashed:", error);
  process.exit(1);
});

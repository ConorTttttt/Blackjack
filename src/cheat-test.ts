import "./compat.js";
/**
 * A live game against a dealer running modified software.
 *
 *   npm run test:cheat
 *
 * The cheating dealer swaps the value of one card it deals itself, keeping the
 * (now wrong) Merkle proof for the real card. Because every face-up deal is
 * checked against the shoe commitment the moment it arrives, the honest player
 * rejects that card on the turn it is dealt — long before the round's
 * shoe_reveal.
 */

import { mkdtemp, rm } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { TableClient } from "./peerkit-client.js";
import { startRelay } from "./relay.js";
import { TableEngine, simpleStrategy } from "./table-engine.js";
import { buildTableState } from "./game-state.js";
import { shoePath } from "./paths.js";
import { isDeal, type GameBlob, type Unsigned } from "./blob-types.js";
import { cardLabel, type Card } from "./deck.js";

let failures = 0;
function check(label: string, ok: boolean): void {
  console.log(`${ok ? "  ok  " : "  FAIL"}  ${label}`);
  if (!ok) failures++;
}

/** Swap the value of the first face-up dealer up-card (seq 1) exactly once. */
function riggedPublish(client: TableClient) {
  const real = client.publish.bind(client);
  let lied: { round: number; seq: number; was: Card; now: Card } | null = null;
  const better: Card = { rank: "A", suit: "S" };
  (client as unknown as { publish: typeof client.publish }).publish = ((unsigned: Unsigned<GameBlob>) => {
    if (
      lied === null &&
      isDeal({ ...unsigned, signature: "x" }) &&
      (unsigned as { seq?: number }).seq === 1 &&
      (unsigned as { card?: Card }).card
    ) {
      const u = unsigned as unknown as { round: number; seq: number; card: Card };
      lied = { round: u.round, seq: u.seq, was: u.card, now: better };
      u.card = better; // proof still opens the real card -> the check fails
    }
    return real(unsigned as never);
  }) as typeof client.publish;
  return () => lied;
}

async function main(): Promise<void> {
  const gameId = `cheat-${Date.now()}`;
  const dir = await mkdtemp(join(tmpdir(), "blackjack-cheat-"));
  console.log(`\ncheating-dealer test — game ${gameId}\n`);

  const relay = await startRelay(gameId, "127.0.0.1:0");
  const relays = relay.transport.getListenAddresses();

  const dealerClient = await TableClient.start({ gameId, relays, keyPath: join(dir, "dealer.key") });
  const playerClient = await TableClient.start({ gameId, relays, keyPath: join(dir, "player.key") });
  const getLie = riggedPublish(dealerClient);

  const deadline = Date.now() + 20_000;
  while (Date.now() < deadline && !dealerClient.connectedAgents().includes(playerClient.agentId)) {
    await new Promise((r) => setTimeout(r, 200));
  }
  check("dealer and player connected", dealerClient.connectedAgents().includes(playerClient.agentId));

  const dealer = new TableEngine(dealerClient, gameId, {
    role: "dealer",
    isCreator: true,
    tableConfig: { startingChips: 500, minBet: 10, maxBet: 50 },
    shoePathFor: (r) => shoePath(join(dir, "shoes"), gameId, r),
  });
  const player = new TableEngine(playerClient, gameId, { role: "player", autoBet: 10, strategy: simpleStrategy });

  dealerClient.onChange(() => dealer.react());
  playerClient.onChange(() => player.react());
  dealer.react();
  player.react();

  const until = Date.now() + 60_000;
  while (Date.now() < until) {
    const s = buildTableState(gameId, playerClient.agentId, playerClient.getBlobs());
    if (s.issues.some((i) => i.includes("not backed by the shoe commitment"))) break;
    await new Promise((r) => setTimeout(r, 200));
  }

  const view = buildTableState(gameId, playerClient.agentId, playerClient.getBlobs());
  const lie = getLie();
  check("the dealer did swap a card", lie !== null);
  if (lie) console.log(`  dealer dealt seq ${lie.seq} of round ${lie.round} as ${cardLabel(lie.now)} instead of ${cardLabel(lie.was)}`);

  check(
    "the player rejects the card the moment it is dealt",
    view.issues.some((i) => i.includes("not backed by the shoe commitment")),
  );

  const cheatedRound = view.rounds.find((r) => r.round === lie?.round);
  check("the cheated round does not settle for the player", cheatedRound?.phase !== "settled");
  check(
    "the catch happened during play, before that round's shoe reveal",
    cheatedRound?.shoeRevealed !== true,
  );
  for (const i of view.issues) console.log(`  -> ${i}`);

  await Promise.all([dealerClient.shutdown(), playerClient.shutdown()]);
  await relay.shutDown();
  await rm(dir, { recursive: true, force: true });

  console.log(failures === 0 ? "\ncheat detection passed\n" : `\n${failures} check(s) failed\n`);
  process.exit(failures === 0 ? 0 : 1);
}

main().catch((error) => {
  console.error("cheat test crashed:", error);
  process.exit(1);
});

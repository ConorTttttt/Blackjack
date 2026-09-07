import "./compat.js";
/**
 * CLI entry point.
 *
 *   npm run relay -- --game g1
 *   npm run deal  -- --game g1 --profile house           (you are the dealer)
 *   npm run play  -- --game g1 --profile you              (you are the player)
 *
 * Add --auto to the player to let a cautious bot bet and play. Add --relay
 * <multiaddr> to reach a relay on another machine.
 */

import { readFile } from "node:fs/promises";
import { parseArgs, parseLogLevel } from "./args.js";
import { agentKeyPath, relayAddressPath, shoePath } from "./paths.js";
import { TableClient } from "./peerkit-client.js";
import { TableEngine, simpleStrategy } from "./table-engine.js";
import { runTerminal } from "./ui/terminal.js";

async function resolveRelays(args: Record<string, string | undefined>, gameId: string): Promise<string[]> {
  if (args.relay && args.relay !== "true") return [args.relay];
  try {
    const addr = (await readFile(relayAddressPath(gameId), "utf8")).trim();
    if (addr) return [addr];
  } catch {
    // fall through
  }
  console.error(
    "no relay: start one with `npm run relay -- --game " + gameId + "`, or pass --relay <multiaddr>",
  );
  process.exit(1);
}

async function main(): Promise<void> {
  const args = parseArgs(process.argv.slice(2));
  const role = args.role;
  const gameId = args.game;
  const profile = args.profile;
  if ((role !== "dealer" && role !== "player") || !gameId || !profile) {
    console.error("usage: --role dealer|player --game <id> --profile <name> [--auto] [--relay <addr>]");
    process.exit(1);
  }

  const relays = await resolveRelays(args, gameId);
  const client = await TableClient.start({
    gameId,
    relays,
    keyPath: agentKeyPath(profile),
    logLevel: parseLogLevel(args.log),
  });

  console.log(`\n  ${role} — ${client.agentId.slice(0, 16)}…  game "${gameId}"`);
  console.log("  waiting for the other seat…\n");

  const auto = args.auto === "true";
  const engine =
    role === "dealer"
      ? new TableEngine(
          client,
          gameId,
          {
            role: "dealer",
            isCreator: true,
            tableConfig: {
              startingChips: Number(args.chips ?? 500),
              minBet: Number(args.min ?? 10),
              maxBet: Number(args.max ?? 100),
            },
            shoePathFor: (r) => shoePath(profile, gameId, r),
          },
          {
            onIssue: (i) => console.log(`  ! ${i}`),
            onRoundSettled: (r) => console.log(`  round ${r} settled`),
            onClosed: (why) => console.log(`  table closed — ${why}`),
          },
        )
      : new TableEngine(
          client,
          gameId,
          {
            role: "player",
            ...(auto ? { autoBet: Number(args.bet ?? args.min ?? 10), strategy: simpleStrategy } : {}),
          },
          { onIssue: (i) => console.log(`  ! ${i}`) },
        );

  await engine.primeShoes();
  client.onChange(() => engine.react());
  engine.react();

  const stop = async () => {
    await client.shutdown();
    process.exit(0);
  };
  process.on("SIGINT", () => void stop());
  process.on("SIGTERM", () => void stop());

  await runTerminal(engine, { interactive: role === "player" && !auto });
}

main().catch((error) => {
  console.error(error);
  process.exit(1);
});

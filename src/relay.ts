/**
 * A local relay/bootstrap node.
 *
 * Peerkit peers find each other through a relay: each node registers its
 * dialable addresses there, and the relay hands that list to everyone else who
 * connects. The relay carries the access and agents protocols only — it never
 * sees a game blob.
 *
 * It presents the same game-derived access bytes as the players, which keeps
 * the network closed: the relay is part of one table's network, not a public
 * service.
 */

import "./compat.js";
import { mkdir, rm, writeFile } from "node:fs/promises";
import { dirname } from "node:path";
import { pathToFileURL } from "node:url";
import { PeerkitRelayBuilder } from "@peerkit/peerkit";
import { localDevRelayListenAddr } from "@peerkit/transport-libp2p";
import { networkKeyFor } from "./access.js";
import {
  RELAY_ACCESS_BYTES,
  configureLogging,
  relayAccessHandler,
} from "./peerkit-client.js";
import { parseArgs, parseLogLevel } from "./args.js";
import { relayAddressPath } from "./paths.js";

export async function startRelay(gameId: string, listen: string) {
  return new PeerkitRelayBuilder(relayAccessHandler(networkKeyFor(gameId)))
    .withNetworkAccessBytes(RELAY_ACCESS_BYTES)
    .withAddresses([listen])
    .build();
}

async function main(): Promise<void> {
  const args = parseArgs(process.argv.slice(2));
  const gameId = args.game;
  if (!gameId) {
    console.error("usage: npm run relay -- --game <gameId> [--listen 0.0.0.0:9000]");
    process.exit(1);
  }
  await configureLogging(parseLogLevel(args.log));

  const listen = args.listen ?? localDevRelayListenAddr;
  const relay = await startRelay(gameId, listen);
  const addresses = relay.transport.getListenAddresses();

  const addressFile = relayAddressPath(gameId);
  await mkdir(dirname(addressFile), { recursive: true });
  if (addresses[0]) await writeFile(addressFile, addresses[0], "utf8");

  console.log(`\n  Blackjack relay for game "${gameId}"`);
  console.log("  On this machine you can just run:\n");
  console.log(`    npm run deal -- --game ${gameId} --profile house`);
  console.log(`    npm run play -- --game ${gameId} --profile you\n`);
  console.log("  From another machine, pass one of these as --relay:\n");
  for (const address of addresses) console.log(`    ${address}`);

  const webAddr = addresses.find((a) => a.includes("/127.0.0.1/")) ?? addresses[0];
  if (webAddr) {
    const url = `http://localhost:5173/?game=${encodeURIComponent(gameId)}&relay=${encodeURIComponent(webAddr)}`;
    console.log("\n  To play in the browser, run `npm run web` in another terminal and open:\n");
    console.log(`    ${url}`);
  }
  console.log("\n  Ctrl-C to stop.\n");

  const stop = () => {
    void rm(addressFile, { force: true })
      .catch(() => undefined)
      .then(() => relay.shutDown())
      .finally(() => process.exit(0));
  };
  process.on("SIGINT", stop);
  process.on("SIGTERM", stop);
}

const invokedDirectly =
  process.argv[1] !== undefined &&
  import.meta.url === pathToFileURL(process.argv[1]).href;

if (invokedDirectly) {
  main().catch((error) => {
    console.error("relay failed to start:", error);
    process.exit(1);
  });
}

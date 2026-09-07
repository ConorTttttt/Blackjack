/**
 * Where the app keeps its files on disk.
 *
 * A profile owns an identity. The dealer additionally keeps, per round, the
 * shoe it built and the salt behind its commitment — those cannot be rebuilt
 * from the peer once the commitment is published, so they are written locally
 * the moment the shoe is shuffled.
 */

import { homedir } from "node:os";
import { join } from "node:path";

export const BASE_DIR = join(homedir(), ".blackjack");

/** Keep a gameId or profile name from escaping its directory. */
export function sanitize(name: string): string {
  return name.replace(/[^a-zA-Z0-9._-]/g, "_");
}

export function profileDir(profile: string): string {
  return join(BASE_DIR, sanitize(profile));
}

export function agentKeyPath(profile: string): string {
  return join(profileDir(profile), "agent-key.bin");
}

/** The dealer's sealed shoe for one round: `{ cards, salt }`. */
export function shoePath(profile: string, gameId: string, round: number): string {
  return join(profileDir(profile), `shoe-${sanitize(gameId)}-r${round}.json`);
}

/** Where a locally started relay advertises its dial address. */
export function relayAddressPath(gameId: string): string {
  return join(BASE_DIR, "relays", `${sanitize(gameId)}.addr`);
}

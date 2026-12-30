/**
 * Who may join a table's network. Shared by the terminal and browser clients.
 *
 * Players present the game-derived key. A relay presents bytes too short to
 * carry an agent key, which Peerkit hands over as an empty array, so an empty
 * answer is accepted only from the relays this node was told to use: libp2p has
 * already authenticated their peer ids.
 */

import { sha256Bytes } from "./crypto.js";

/**
 * The shared secret that closes the network. Peers that cannot present the
 * same bytes are rejected during the `/peerkit/access/v1` handshake.
 */
export function networkKeyFor(gameId: string): Uint8Array {
  return sha256Bytes(new TextEncoder().encode(`blackjack:${gameId}`));
}

export function bytesEqual(a: Uint8Array, b: Uint8Array): boolean {
  return a.length === b.length && a.every((byte, i) => byte === b[i]);
}

/** The peer id a relay's address ends in. */
export function relayPeerId(address: string): string {
  const id = /\/p2p\/([^/]+)\/?$/.exec(address.trim())?.[1];
  if (!id) throw new Error("the relay address must end in /p2p/<peer id>");
  return id;
}

export function nodeAccessHandler(gameKey: Uint8Array, relays: string[]) {
  const relayIds = new Set(relays.map(relayPeerId));
  return async (nodeId: string, bytes: Uint8Array): Promise<boolean> =>
    bytes.length === 0 ? relayIds.has(nodeId) : bytesEqual(bytes, gameKey);
}

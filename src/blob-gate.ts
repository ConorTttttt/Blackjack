/**
 * Decides which incoming blobs are worth keeping.
 *
 * The store replicates whatever a peer sends, so without limits one peer could
 * fill memory and make every rebuild of the table slow. An honest seat signs
 * well under 64 small blobs a round.
 */

import type { GameBlob } from "./blob-types.js";
import { verifyBlobSignature } from "./crypto.js";
import { decodeBlob } from "./game-state.js";

export const MAX_BLOB_BYTES = 8 * 1024;
export const MAX_BLOBS_PER_ROUND = 64;
export const MAX_BLOBS_PER_AGENT = 10_000;

const roundOf = (b: GameBlob): number =>
  b.type === "game_open" ? -1 : b.type === "leave" ? b.afterRound : b.round;

export class BlobGate {
  private readonly perAgent = new Map<string, number>();
  private readonly perRound = new Map<string, number>();

  constructor(private readonly gameId: string) {}

  /** Call once per distinct blob: an admitted blob counts against its author. */
  admit(bytes: Uint8Array, author: string): boolean {
    const blob = decodeBlob(bytes);
    if (blob === null || blob.gameId !== this.gameId || blob.agentId !== author) return false;

    const slot = `${author}:${roundOf(blob)}`;
    const total = this.perAgent.get(author) ?? 0;
    const inRound = this.perRound.get(slot) ?? 0;
    if (total >= MAX_BLOBS_PER_AGENT || inRound >= MAX_BLOBS_PER_ROUND) return false;
    // Checked last: it is by far the most expensive test.
    if (!verifyBlobSignature(blob)) return false;

    this.perAgent.set(author, total + 1);
    this.perRound.set(slot, inRound + 1);
    return true;
  }
}

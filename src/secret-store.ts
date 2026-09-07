/**
 * Local persistence for the dealer's one secret per round: the shoe order and
 * the master salt behind its commitment.
 *
 * The commitment is public the moment it is published, and neither the order
 * nor the salt can be recovered from the peer — so a dealer that restarts
 * mid-round must be able to reload them to keep dealing and, later, to reveal.
 */

import { mkdir, readFile, writeFile } from "node:fs/promises";
import { dirname } from "node:path";
import type { Card } from "./deck.js";
import { isLegalDeck } from "./deck.js";

export type SealedShoe = {
  cards: Card[];
  salt: string;
};

export async function loadShoe(path: string): Promise<SealedShoe | null> {
  try {
    const parsed: unknown = JSON.parse(await readFile(path, "utf8"));
    if (typeof parsed !== "object" || parsed === null) return null;
    const { cards, salt } = parsed as { cards: unknown; salt: unknown };
    if (typeof salt !== "string") return null;
    if (!Array.isArray(cards) || !isLegalDeck(cards as Card[])) return null;
    return { cards: cards as Card[], salt };
  } catch {
    return null;
  }
}

export async function saveShoe(path: string, shoe: SealedShoe): Promise<void> {
  await mkdir(dirname(path), { recursive: true });
  // Owner-only: the salt is what keeps the sealed leaves from being brute-forced.
  await writeFile(path, JSON.stringify(shoe, null, 2), { mode: 0o600 });
}

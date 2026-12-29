/**
 * Browser stub for `src/secret-store.ts`.
 *
 * `table-engine.ts` imports this at module load for the dealer's on-disk cache
 * of each round's sealed shoe. The browser only ever drives the player seat,
 * which passes no `shoePathFor` and never calls either function.
 */
import type { Card } from "../../src/deck.js";

export type SealedShoe = { cards: Card[]; salt: string };

export async function loadShoe(_path: string): Promise<SealedShoe | null> {
  return null;
}

export async function saveShoe(_path: string, _shoe: SealedShoe): Promise<void> {
  throw new Error("saveShoe: the browser build drives the player seat only");
}

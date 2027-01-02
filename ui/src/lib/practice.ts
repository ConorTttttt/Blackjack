/*
 * A table for one: the computer deals, or plays at Hold'em, here in the page, by the
 * same rules as the zomes. It answers the calls that a table's zome does, so the rest
 * of the app need not know the difference. Source: `holochain/crates/practice`.
 */
import type { GameId } from "./types";
import wasmUrl from "./practice.wasm?url";

type Exports = {
  memory: WebAssembly.Memory;
  alloc: (len: number) => number;
  call: () => number;
};

let loading: Promise<Exports> | null = null;

async function load(): Promise<Exports> {
  const answer = await fetch(wasmUrl);
  if (!answer.ok) throw new Error("the practice table could not be loaded");
  const { instance } = await WebAssembly.instantiate(await answer.arrayBuffer());
  return instance.exports as Exports;
}

async function call(fn: string, payload: unknown): Promise<unknown> {
  loading ??= load().catch((e) => {
    loading = null; // try again next time
    throw e;
  });
  const wasm = await loading;
  const input = new TextEncoder().encode(JSON.stringify({ fn, payload }));
  // First of all: making room can replace `memory.buffer`.
  const room = wasm.alloc(input.length);
  new Uint8Array(wasm.memory.buffer, room, input.length).set(input);
  const at = wasm.call();
  const size = new DataView(wasm.memory.buffer).getUint32(at, true);
  const text = new TextDecoder().decode(new Uint8Array(wasm.memory.buffer, at + 4, size));
  const result = JSON.parse(text) as { Ok: unknown } | { Err: string };
  if ("Err" in result) throw new Error(result.Err);
  return result.Ok;
}

/** What needs the time, and mostly something to shuffle or to take chances by. */
const TIMED = new Set(["place_bet", "advance", "act"]);

/**
 * Sit down at a fresh table. `me` is how the views name the player, and `bots` how many
 * computer players to have at Hold'em.
 */
export async function openPractice(game: GameId, me: Uint8Array, bots = 1) {
  await call("open", { game, bots });
  return async (fn: string, payload: unknown): Promise<unknown> => {
    if (TIMED.has(fn)) {
      const seed = Array.from(crypto.getRandomValues(new Uint8Array(32)));
      return call(fn, { ...(payload as object), seed, at: Date.now() });
    }
    const answer = await call(fn, payload);
    if (fn === "get_round") {
      for (const seat of (answer as { seats: { player?: Uint8Array }[] }).seats) seat.player = me;
    }
    return answer;
  };
}

/*
 * Finding a table, and running a house that deals to everyone who asks.
 *
 * Plain JS with no dependencies: the browser UI, the headless dev bot and the
 * Electron main process all use this one file.
 */

export const ROLE = "table";
export const MAX_PLAYERS = 5;
const ZOME = "table";
const MOVE_TIMEOUT_SECS = 60;

const POLL_MS = 1500;
/** Public offers this old are from a house that has gone. */
const PUBLIC_OFFER_SECS = 300;
/** Private lobbies are only friends; an offer there stays good all day. */
const PRIVATE_OFFER_SECS = 86_400;
/** After the first player turns up, how long a public table waits for more. */
const FILL_MS = 10_000;
/** A public house that has not seated us by now has probably gone. */
const SEAT_WAIT_MS = 40_000;

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const id = (hash) => Array.from(hash).join(",");
const isOver = (view) => view.phase === "settled" || view.phase === "disputed";

/** Zome calls against one cell (a role name or clone id). */
export const caller = (client, cell) => (fn_name, payload) =>
  client.callZome({ role_name: cell, zome_name: ZOME, fn_name, payload });

async function clones(client) {
  const info = await client.appInfo();
  return (info?.cell_info?.[ROLE] ?? []).filter((c) => c.type === "cloned").map((c) => c.value);
}

/** Clone the cell for `modifiers`, or find the clone made earlier. */
async function openCell(client, name, modifiers) {
  const existing = (await clones(client)).find((c) => c.name === name);
  if (existing) return existing.clone_id;
  const clone = await client.createCloneCell({ role_name: ROLE, modifiers, name });
  return clone.clone_id;
}

/** The lobby to meet in: private for a shared code, public without one. */
export const openLobby = (client, code) =>
  code ? openCell(client, `lobby:${code}`, { network_seed: code }) : ROLE;

/** Sit down at an opened table. */
export function openTable(client, spec) {
  // Every clone must hash identically, so spell the fields out in a fixed order.
  const { dealer, players, move_timeout_secs } = spec.properties;
  return openCell(client, `table:${spec.network_seed}`, {
    network_seed: spec.network_seed,
    properties: { dealer, players, move_timeout_secs },
  });
}

/** The first round at a table that has not finished. */
export async function currentRound(call) {
  let round = 0;
  while (isOver(await call("get_round", round))) round += 1;
  return round;
}

/**
 * As a player: ask for a seat at each table on offer until one deals us in.
 * Resolves to its spec, or null if cancelled.
 *
 * @param call  zome caller for the lobby cell
 * @param me    our agent key, `uhCAk…`
 * @param code  set in a private lobby, where we wait as long as it takes
 */
export async function findTable({ call, me, code = null, cancelled = () => false }) {
  const tried = new Set();
  let asked = null;
  let askedAt = 0;
  while (!cancelled()) {
    if (asked) {
      const spec = await call("table_for_offer", asked);
      if (spec?.properties.players.includes(me)) return spec;
      // It opened without us, or its dealer has gone quiet: try another.
      if (spec || (!code && Date.now() - askedAt > SEAT_WAIT_MS)) asked = null;
    } else {
      const offers = await call("open_offers", code ? PRIVATE_OFFER_SECS : PUBLIC_OFFER_SECS);
      const offer = offers.find(
        (o) => !o.mine && o.waiting < o.max_players && !tried.has(id(o.hash)),
      );
      if (offer) {
        tried.add(id(offer.hash));
        await call("accept_offer", offer.hash);
        asked = offer.hash;
        askedAt = Date.now();
      }
    }
    await sleep(POLL_MS);
  }
  return null;
}

/** Do everything the dealer owes on one table, then move on if it is over. */
async function tend(table, log) {
  for (let i = 0; i < 60; i++) {
    const s = await table.call("dealer_advance", table.round);
    if (s.step === "idle" || s.step === "waiting_on_players") break;
    if (s.step !== "dealt") log(`${table.cell} · round ${table.round}: ${s.step.replace("_", " ")}`);
  }
  const view = await table.call("get_round", table.round);
  if (isOver(view)) table.round += 1;
}

/**
 * Deal until cancelled. In the public lobby, keep opening tables for whoever
 * turns up. With a `code`, open one table there once `size` players are in, or
 * when `startNow()` says so.
 *
 * Unfinished rounds are picked up again after a restart: walking away from them
 * would mean paying every bet on the table.
 *
 * Outside a launcher nothing signs zome calls for us, so a Node host must pass
 * `authorize`, which is given each cell id before it is first called.
 */
export async function runHouse({
  client,
  code = null,
  size = MAX_PLAYERS,
  startNow = () => false,
  onWaiting = () => {},
  log = () => {},
  cancelled = () => false,
  authorize = async () => {},
}) {
  const authorizeAll = async () => {
    const info = await client.appInfo();
    for (const c of info.cell_info[ROLE]) {
      if (c.type !== "cloned" || c.value.enabled !== false) await authorize(c.value.cell_id);
    }
  };
  const lobbyCell = await openLobby(client, code);
  await authorizeAll();
  const lobby = caller(client, lobbyCell);

  const tables = [];
  for (const c of await clones(client)) {
    if (!c.name?.startsWith("table:")) continue;
    const call = caller(client, c.clone_id);
    const round = await currentRound(call);
    const view = await call("get_round", round);
    if (view.i_am_dealer && view.seats.some((s) => s.bet != null)) {
      log(`resuming ${c.clone_id}`);
      tables.push({ cell: c.clone_id, call, round });
    }
  }

  let offer = null;
  let postedAt = 0;
  let firstAt = 0;
  let done = false; // a private house opens just one table

  const meet = async () => {
    const stale = !code && Date.now() - postedAt > (PUBLIC_OFFER_SECS - 60) * 1000;
    const waiting = offer ? await lobby("players_waiting", offer) : 0;
    onWaiting(waiting);
    if (!offer || (stale && waiting === 0)) {
      offer = await lobby("post_offer", {
        max_players: size,
        move_timeout_secs: MOVE_TIMEOUT_SECS,
      });
      postedAt = Date.now();
      firstAt = 0;
      return;
    }
    if (waiting === 0) return;
    firstAt ||= Date.now();
    const ready = waiting >= size || startNow() || (!code && Date.now() - firstAt > FILL_MS);
    if (!ready) return;
    const spec = await lobby("open_table", offer);
    if (!spec) return;
    const cell = await openTable(client, spec);
    await authorizeAll();
    tables.push({ cell, call: caller(client, cell), round: 0 });
    log(`${cell} opened with ${spec.properties.players.length} player(s)`);
    offer = null;
    done = Boolean(code);
  };

  while (!cancelled()) {
    // One slow or broken table must not make the house default on the others.
    await Promise.all([
      done ? null : meet().catch((e) => log(`lobby: ${e?.message ?? e}`)),
      ...tables.map((t) => tend(t, log).catch((e) => log(`${t.cell}: ${e?.message ?? e}`))),
    ]);
    await sleep(POLL_MS);
  }
}

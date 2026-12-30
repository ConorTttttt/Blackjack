/*
 * Finding a table, and running a house that deals to everyone who asks.
 *
 * Plain JS with no dependencies: the browser UI, the headless dev bot and the
 * Electron main process all use this one file.
 */

export const MAX_PLAYERS = 5;

/**
 * The games on offer. Blackjack has a DNA (role) to itself; the games with
 * nothing to decide after the bet share `coup`, whose offers and tables name the
 * game. A role's coordinator zome has the same name as the role.
 *
 * `code` is the letter that marks a private game's code, so that a friend needs
 * nothing else to join. Blackjack codes came first and have none.
 */
export const GAMES = {
  blackjack: { name: "Blackjack", role: "table", code: "" },
  dragon_tiger: { name: "Dragon Tiger", role: "coup", code: "D" },
  baccarat: { name: "Baccarat", role: "coup", code: "B" },
};
export const CODE_LENGTH = 12;

/** The game a private code is for. */
export const gameOfCode = (code) =>
  code.length <= CODE_LENGTH
    ? "blackjack"
    : (Object.keys(GAMES).find((g) => GAMES[g].code === code[0]) ?? null);

/** The role a cell belongs to: clone ids are `role.N`. */
const roleOf = (cell) => cell.split(".")[0];

/** Which game a `get_round` view is of. */
export const gameOfView = (view) => view.game ?? "blackjack";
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

/** What this process remembers per client, see `inTurn`, `authorizeOnce`. */
const perClient = () => {
  const maps = new WeakMap();
  return (client) => maps.get(client) ?? maps.set(client, new Map()).get(client);
};
const queues = perClient();
const authorized = perClient();
const cellIds = perClient();

/** Run `job` once everything queued earlier under `key` has finished. */
function inTurn(client, key, job) {
  const queue = queues(client);
  const result = (queue.get(key) ?? Promise.resolve()).then(job);
  queue.set(key, result.catch(() => {}));
  return result;
}

/**
 * Read the app's cells, or add one: never both at once. While the conductor is
 * adding a clone, `appInfo` fails with `CellMissing`.
 */
const withApp = (client, job) => inTurn(client, "app", job);

const cellsOf = (info, role) => (info?.cell_info?.[role] ?? []).map((c) => c.value);

/** The id behind a role name or clone id. It never changes, so look it up once. */
export async function cellIdOf(client, cell) {
  const known = cellIds(client);
  if (!known.has(cell)) {
    const role = roleOf(cell);
    const info = await withApp(client, () => client.appInfo());
    const found = cellsOf(info, role).find((c) => (c.clone_id ?? role) === cell);
    if (!found) throw new Error(`no such cell: ${cell}`);
    known.set(cell, found.cell_id);
  }
  return known.get(cell);
}

/**
 * Zome calls against one cell (a role name or clone id), one at a time: two
 * writes to a source chain at once make the second fail, and games that share a
 * role also share its public lobby.
 *
 * Called by cell id, since given a role name the client may read `appInfo` at any
 * moment (see `withApp`).
 */
export const caller = (client, cell) => (fn_name, payload) =>
  inTurn(client, cell, async () =>
    client.callZome({
      cell_id: await cellIdOf(client, cell),
      zome_name: roleOf(cell),
      fn_name,
      payload,
    }),
  );

/** Authorizing writes to the chain too, so do it once, before anything else. */
function authorizeOnce(client, cellId, authorize) {
  const done = authorized(client);
  const key = cellId.map(id).join("|");
  if (!done.has(key)) {
    const attempt = authorize(cellId);
    done.set(key, attempt);
    attempt.catch(() => done.delete(key));
  }
  return done.get(key);
}

const clones = (info, role) => cellsOf(info, role).filter((c) => c.clone_id);

/** Clone the cell for `modifiers`, or find the clone made earlier. */
const openCell = (client, role, name, modifiers) =>
  withApp(client, async () => {
    const existing = clones(await client.appInfo(), role).find((c) => c.name === name);
    if (existing) return existing.clone_id;
    const clone = await client.createCloneCell({ role_name: role, modifiers, name });
    return clone.clone_id;
  });

/** The lobby to meet in: private for a shared code, public without one. */
export const openLobby = (client, code, game = "blackjack") => {
  const { role } = GAMES[game];
  return code ? openCell(client, role, `lobby:${code}`, { network_seed: code }) : role;
};

/** Sit down at an opened table. */
export function openTable(client, spec) {
  // Every clone must hash identically, so spell the fields out in a fixed order.
  const { game, dealer, players, move_timeout_secs } = spec.properties;
  return openCell(client, GAMES[game ?? "blackjack"].role, `table:${spec.network_seed}`, {
    network_seed: spec.network_seed,
    properties: game
      ? { game, dealer, players, move_timeout_secs }
      : { dealer, players, move_timeout_secs },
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
 * @param game  what we want to play; a lobby may carry offers for several games
 */
export async function findTable({ call, me, code = null, game = "blackjack", cancelled = () => false }) {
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
        (o) => gameOfView(o) === game && !o.mine && o.waiting < o.max_players && !tried.has(id(o.hash)),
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
 * One call deals one `game`; run several side by side to offer more.
 *
 * Outside a launcher nothing signs zome calls for us, so a Node host must pass
 * `authorize`, which is given each cell id before it is first called.
 */
export async function runHouse({
  client,
  game = "blackjack",
  code = null,
  size = MAX_PLAYERS,
  startNow = () => false,
  onWaiting = () => {},
  log = () => {},
  cancelled = () => false,
  authorize = async () => {},
}) {
  const { role } = GAMES[game];
  const authorizeCell = async (cell) =>
    authorizeOnce(client, await cellIdOf(client, cell), authorize);
  const lobbyCell = await openLobby(client, code, game);
  await authorizeCell(lobbyCell);
  const lobby = caller(client, lobbyCell);

  const tables = [];
  for (const c of clones(await withApp(client, () => client.appInfo()), role)) {
    if (!c.name?.startsWith("table:") || c.enabled === false) continue;
    await authorizeCell(c.clone_id);
    const call = caller(client, c.clone_id);
    if (gameOfView(await call("get_round", 0)) !== game) continue; // another house's table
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
        ...(role === "coup" && { game }),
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
    await authorizeCell(cell);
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

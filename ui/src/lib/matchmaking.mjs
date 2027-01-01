/*
 * Finding a table, and running a house that deals to everyone who asks.
 *
 * Plain JS with no dependencies: the browser UI, the headless dev bot and the
 * Electron main process all use this one file.
 */

export const MAX_PLAYERS = 5;

/**
 * The games on offer. Blackjack has a DNA (role) to itself; the others
 * share `coup`, whose offers and tables name the
 * game. A role's coordinator zome has the same name as the role.
 *
 * `code` is the letter that marks a private game's code, so that a friend needs
 * nothing else to join. Blackjack codes came first and have none.
 *
 * With `peers`, there is no dealer: whoever opens the table plays at it too.
 */
export const GAMES = {
  blackjack: { name: "Blackjack", role: "table", code: "" },
  dragon_tiger: { name: "Dragon Tiger", role: "coup", code: "D" },
  baccarat: { name: "Baccarat", role: "coup", code: "B" },
  andar_bahar: { name: "Andar Bahar", role: "coup", code: "A" },
  roulette: { name: "Roulette", role: "coup", code: "R" },
  sic_bo: { name: "Sic Bo", role: "coup", code: "S" },
  three_card_poker: { name: "Three Card Poker", role: "coup", code: "T" },
  holdem: { name: "Texas Hold'em", role: "holdem", code: "H", peers: true },
};
export const CODE_LENGTH = 12;

/** The games a house can deal. */
export const HOUSE_GAMES = Object.keys(GAMES).filter((g) => !GAMES[g].peers);

/** The game a private code is for. */
export const gameOfCode = (code) =>
  code.length <= CODE_LENGTH
    ? "blackjack"
    : (Object.keys(GAMES).find((g) => GAMES[g].code === code[0]) ?? null);

const roles = [...new Set(Object.values(GAMES).map((g) => g.role))];

/** The role a cell belongs to: clone ids are `role.N`. */
const roleOf = (cell) => cell.split(".")[0];
const isPeers = (role) => Object.values(GAMES).some((g) => g.role === role && g.peers);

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
/** A table with nothing at stake for this long is over: its players have left. */
const IDLE_MS = 600_000;
/** From a nudge to looking, so that a burst is one look and the data is here. */
const NUDGE_MS = 150;
/** For the last things we published to reach the others. */
const LINGER_MS = 5_000;

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const id = (hash) => Array.from(hash).join(",");
/** Hashes in an order everybody agrees on. */
const encode = (hash) => Array.from(hash, (b) => b.toString(16).padStart(2, "0")).join("");
const isOver = (view) => view.phase === "settled" || view.phase === "disputed";

/** What this process remembers per client, see `inTurn`, `authorizeOnce`. */
const perClient = () => {
  const maps = new WeakMap();
  return (client) => maps.get(client) ?? maps.set(client, new Map()).get(client);
};
const queues = perClient();
const authorized = perClient();
const cellIds = perClient();
/** Tables some house here is dealing, so that two never share one. */
const dealing = perClient();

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

const clonesNow = async (client, role) =>
  clones(await withApp(client, () => client.appInfo()), role);

const cloneRef = (cell) => ({ clone_cell_id: { type: "clone_id", value: cell } });

/** Clone the cell for `modifiers`, or find (and reopen) the clone made earlier. */
const openCell = (client, role, name, modifiers) =>
  withApp(client, async () => {
    const existing = clones(await client.appInfo(), role).find((c) => c.name === name);
    if (existing) {
      if (!existing.enabled) await client.enableCloneCell(cloneRef(existing.clone_id));
      return existing.clone_id;
    }
    const clone = await client.createCloneCell({ role_name: role, modifiers, name });
    return clone.clone_id;
  });

/**
 * Stop running a clone, once the calls already made to it are done. An open one
 * keeps syncing for good, and a role can only have so many (`clone_limit`).
 * Its data stays, and `openCell` brings it back.
 */
export const closeCell = (client, cell) =>
  inTurn(client, cell, () => withApp(client, () => client.disableCloneCell(cloneRef(cell))));

/**
 * Is our seed still wanted? Opening it is our half of the shuffle, and a bet
 * lost for want of it is returned once it is open.
 */
export function owesSeed(view) {
  const mine = view.seats[view.my_seat];
  if (mine?.bet == null) return false;
  return view.phase === "shuffling" || mine.outcome === "player_forfeit";
}

/**
 * Get up from a table: open our seed if a bet is riding on it, so that nobody
 * has to wait for us, then close the cell when the round is over.
 */
export async function leaveSeat(client, cell, round) {
  if (isPeers(roleOf(cell))) return leavePeers(client, cell, round);
  const call = caller(client, cell);
  const giveUp = Date.now() + IDLE_MS; // a dealer that has gone may never finish
  while (Date.now() < giveUp) {
    try {
      const view = await call("get_round", round);
      if (owesSeed(view)) await call("player_advance", round);
      if (isOver(view) || view.seats[view.my_seat]?.bet == null) break;
    } catch {
      /* not gossiped yet; look again */
    }
    await sleep(POLL_MS);
  }
  await closeCell(client, cell);
}

/**
 * Do whatever we owe a table without a dealer, and say whether that was
 * anything. `dealMeIn` asks for cards if the round has not started.
 */
export async function takeTurns(call, round, dealMeIn) {
  let did = false;
  for (let i = 0; i < 20; i++) {
    if (!(await call("advance", { round, deal_me_in: dealMeIn }))) break;
    did = true;
  }
  return did;
}

/**
 * Get up from a table without a dealer. Until our hand is over the others need
 * us, and going quiet costs far more than folding, so fold as soon as we can.
 */
async function leavePeers(client, cell, round) {
  const call = caller(client, cell);
  const giveUp = Date.now() + IDLE_MS;
  const startBy = Date.now() + SEAT_WAIT_MS;
  while (Date.now() < giveUp) {
    try {
      await takeTurns(call, round, false);
      const view = await call("get_round", round);
      const mine = view.seats[view.my_seat];
      if (isOver(view) || !mine?.in_hand) break;
      // We asked for cards, but nobody has dealt them.
      if (view.phase === "waiting" && Date.now() > startBy) break;
      if (view.options) await call("act", { round, action: "fold" });
    } catch {
      /* not gossiped yet; look again */
    }
    await sleep(POLL_MS);
  }
  await sleep(LINGER_MS);
  await closeCell(client, cell);
}

/** Close the private lobbies an earlier run left open. */
export async function closeOldLobbies(client) {
  for (const role of roles) {
    for (const c of await clonesNow(client, role)) {
      if (c.enabled && c.name?.startsWith("lobby:")) await closeCell(client, c.clone_id);
    }
  }
}

/** Leave the tables an earlier run left us sitting at, except the one at `keep`. */
export async function leaveOldSeats(client, keep = null) {
  for (const role of roles) {
    for (const c of await clonesNow(client, role)) {
      if (!c.enabled || c.clone_id === keep || !c.name?.startsWith("table:")) continue;
      const call = caller(client, c.clone_id);
      const view = await call("get_round", 0);
      if (view.i_am_dealer && !isPeers(role)) continue; // for `runHouse` to deal with
      await leaveSeat(client, c.clone_id, await currentRound(call));
    }
  }
}

/**
 * Ask whether the dealer is there. Skips the queue `caller` keeps: this writes
 * nothing, and with the dealer gone it can take a minute to say so.
 */
export const dealerOnline = async (client, cell) =>
  client.callZome({
    cell_id: await cellIdOf(client, cell),
    zome_name: roleOf(cell),
    fn_name: "dealer_online",
    payload: null,
  });

/** Every public offer in the lobby that is not ours: which game, and whose. */
export async function offersAround(client) {
  const found = [];
  for (const role of roles) {
    const offers = await caller(client, role)("open_offers", PUBLIC_OFFER_SECS);
    const only = Object.keys(GAMES).find((g) => GAMES[g].role === role);
    for (const o of offers) if (!o.mine) found.push({ game: o.game ?? only, by: o.by });
  }
  return found;
}

/** The lobby to meet in: private for a shared code, public without one. */
export const openLobby = (client, code, game = "blackjack") => {
  const { role } = GAMES[game];
  return code ? openCell(client, role, `lobby:${code}`, { network_seed: code }) : role;
};

/** Sit down at an opened table. Only `coup` tables say themselves what is played. */
export function openTable(client, spec, lookedFor = "blackjack") {
  // Every clone must hash identically, so spell the fields out in a fixed order.
  const { game, dealer, players, move_timeout_secs } = spec.properties;
  return openCell(client, GAMES[game ?? lookedFor].role, `table:${spec.network_seed}`, {
    network_seed: spec.network_seed,
    properties: game
      ? { game, dealer, players, move_timeout_secs }
      : { dealer, players, move_timeout_secs },
  });
}

/** The first round at a table that has not finished. */
export async function currentRound(call) {
  if (GAMES[gameOfView(await call("get_round", 0))].peers) return call("current_round", null);
  let round = 0;
  while (isOver(await call("get_round", round))) round += 1;
  return round;
}

/** Whether an offer we answered is still on the list. */
const stillOpen = async (call, offer) =>
  (await call("open_offers", PUBLIC_OFFER_SECS)).some((o) => id(o.hash) === id(offer));

/**
 * As a player: ask for a seat at each table on offer until one deals us in.
 * Resolves to its spec, or null if cancelled.
 *
 * @param call  zome caller for the lobby cell
 * @param me    our agent key, `uhCAk…`
 * @param code  set in a private lobby, where we wait as long as it takes
 * @param game  what we want to play; a lobby may carry offers for several games
 * @param hold  the players know each other, as in a party: the dealer says when to
 *              start, so wait for as long as the offer stands
 * @param onAsked  told whose table we have asked to join, or null if that is off
 */
export async function findTable({
  call,
  me,
  code = null,
  game = "blackjack",
  hold = false,
  onAsked = () => {},
  cancelled = () => false,
}) {
  const tried = new Set();
  let asked = null;
  let askedAt = 0;
  while (!cancelled()) {
    if (asked) {
      const spec = await call("table_for_offer", asked);
      if (spec?.properties.players.includes(me)) return spec;
      // It opened without us, or its dealer has gone quiet: try another.
      const gone = hold
        ? !(await stillOpen(call, asked))
        : !code && Date.now() - askedAt > SEAT_WAIT_MS;
      if (spec || gone) {
        asked = null;
        onAsked(null);
      }
    } else {
      const offers = await call("open_offers", code ? PRIVATE_OFFER_SECS : PUBLIC_OFFER_SECS);
      const offer = offers.find(
        (o) => (o.game ?? game) === game && !o.mine && o.waiting < o.max_players && !tried.has(id(o.hash)),
      );
      if (offer) {
        tried.add(id(offer.hash));
        await call("accept_offer", offer.hash);
        asked = offer.hash;
        askedAt = Date.now();
        onAsked(offer.by);
      }
    }
    await sleep(POLL_MS);
  }
  return null;
}

/**
 * For a game without a dealer: fill a table from the lobby and open it, or join
 * somebody else's. With a `code`, the one with `size` (players in all) opens the
 * table and the others use `findTable`. Without, everybody both offers a table
 * and looks at the others' offers, and the one whose offer sorts first stays put.
 * With `hold`, that one also says when to start (see `findTable`).
 * Resolves to the table's spec, or null if cancelled.
 */
export async function gatherPeers({
  call,
  me,
  code = null,
  size = MAX_PLAYERS + 1,
  hold = false,
  startNow = () => false,
  onWaiting = () => {},
  onAsked = () => {},
  cancelled = () => false,
}) {
  const tried = new Set();
  let asked = null;
  let askedAt = 0;
  let offer = null;
  let postedAt = 0;
  let firstAt = 0;
  while (!cancelled()) {
    if (asked) {
      const spec = await call("table_for_offer", asked);
      if (spec?.properties.players.includes(me)) return spec;
      const gone = hold
        ? !(await stillOpen(call, asked))
        : Date.now() - askedAt > SEAT_WAIT_MS;
      if (spec || gone) {
        asked = null;
        onAsked(null);
      } else {
        await sleep(POLL_MS);
        continue;
      }
    }
    const waiting = offer ? await call("players_waiting", offer) : 0;
    onWaiting(waiting);
    if (waiting === 0 && !code) {
      const better = (await call("open_offers", PUBLIC_OFFER_SECS)).find(
        (o) =>
          !o.mine &&
          o.waiting < o.max_players &&
          !tried.has(id(o.hash)) &&
          (!offer || encode(o.hash) < encode(offer)),
      );
      if (better) {
        tried.add(id(better.hash));
        if (offer) await call("withdraw_offer", offer);
        offer = null;
        await call("accept_offer", better.hash);
        asked = better.hash;
        askedAt = Date.now();
        onAsked(better.by);
        continue;
      }
    }
    const stale = !code && Date.now() - postedAt > (PUBLIC_OFFER_SECS - 60) * 1000;
    // Whoever waits on a stale offer that is being held finds the new one.
    if (!offer || (stale && (waiting === 0 || hold))) {
      if (offer) await call("withdraw_offer", offer);
      offer = await call("post_offer", {
        max_players: size - 1,
        move_timeout_secs: MOVE_TIMEOUT_SECS,
      });
      postedAt = Date.now();
      firstAt = 0;
    } else if (waiting > 0) {
      firstAt ||= Date.now();
      const full = waiting >= size - 1;
      if (full || startNow() || (!code && !hold && Date.now() - firstAt > FILL_MS)) {
        const spec = await call("open_table", offer);
        if (spec) return spec;
      }
    }
    await sleep(POLL_MS);
  }
  if (offer) await call("withdraw_offer", offer);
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
  if (isOver(view) || view.seats.some((s) => s.bet != null)) table.busyAt = Date.now();
}

/**
 * Deal until cancelled. In the public lobby, keep opening tables for whoever
 * turns up. With a `code`, open one table there once `size` players are in, or
 * when `startNow()` says so.
 *
 * Tables are picked up again after a restart: walking away from an unfinished
 * round would mean paying every bet in it. One that nobody bets at for `idleMs`
 * is closed.
 *
 * With `hold`, a table opens when it is full or `startNow()` says so, and the next
 * one is then on offer.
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
  hold = false,
  startNow = () => false,
  onWaiting = () => {},
  log = () => {},
  cancelled = () => false,
  authorize = async () => {},
  idleMs = IDLE_MS,
}) {
  const { role } = GAMES[game];
  const authorizeCell = async (cell) =>
    authorizeOnce(client, await cellIdOf(client, cell), authorize);
  const lobbyCell = await openLobby(client, code, game);
  await authorizeCell(lobbyCell);
  const lobby = caller(client, lobbyCell);

  let tables = [];
  const taken = dealing(client);
  const deal = async (cell, call, round) => {
    if (taken.has(cell)) return;
    taken.set(cell, true);
    const cellId = id((await cellIdOf(client, cell))[0]);
    tables.push({ cell, cellId, call, round, busyAt: Date.now() });
  };

  // Told of a change at one of our tables, look at once; otherwise poll.
  const nudged = new Set();
  let wake = () => {};
  const unsubscribe = client.on("signal", (s) => {
    const from = s.type === "app" && id(s.value.cell_id[0]);
    if (!tables.some((t) => t.cellId === from)) return;
    nudged.add(from);
    wake();
  });

  for (const c of await clonesNow(client, role)) {
    if (!c.enabled || !c.name?.startsWith("table:")) continue;
    try {
      await authorizeCell(c.clone_id);
      const call = caller(client, c.clone_id);
      const first = await call("get_round", 0);
      if (!first.i_am_dealer || gameOfView(first) !== game) continue;
      const round = await currentRound(call);
      log(`resuming ${c.clone_id}`);
      await deal(c.clone_id, call, round);
    } catch (e) {
      log(`${c.clone_id}: ${e?.message ?? e}`);
    }
  }

  let offer = null;
  let postedAt = 0;
  let firstAt = 0;
  let done = false; // a private house opens just one table
  let lobbyClosed = false;

  const meet = async () => {
    const stale = !code && Date.now() - postedAt > (PUBLIC_OFFER_SECS - 60) * 1000;
    const waiting = offer ? await lobby("players_waiting", offer) : 0;
    onWaiting(waiting);
    if (!offer || (stale && (waiting === 0 || hold))) {
      if (offer) await lobby("withdraw_offer", offer);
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
    const ready = waiting >= size || startNow() || (!code && !hold && Date.now() - firstAt > FILL_MS);
    if (!ready) return;
    const spec = await lobby("open_table", offer);
    if (!spec) return;
    const cell = await openTable(client, spec);
    await authorizeCell(cell);
    await deal(cell, caller(client, cell), 0);
    log(`${cell} opened with ${spec.properties.players.length} player(s)`);
    offer = null;
    done = Boolean(code);
  };

  const closeIdle = async () => {
    for (const t of tables.filter((t) => Date.now() - t.busyAt > idleMs)) {
      // Last look: a bet may just have come in.
      if ((await t.call("get_round", t.round)).seats.some((s) => s.bet != null)) continue;
      await closeCell(client, t.cell);
      tables = tables.filter((other) => other !== t);
      taken.delete(t.cell);
      log(`${t.cell} closed: nobody is playing`);
    }
    // Nobody is left to fetch the table from a private lobby either.
    if (done && tables.length === 0 && !lobbyClosed) {
      lobbyClosed = true;
      await closeCell(client, lobbyCell);
    }
  };

  // One slow or broken table must not make the house default on the others.
  const tendAll = (some) =>
    Promise.all(some.map((t) => tend(t, log).catch((e) => log(`${t.cell}: ${e?.message ?? e}`))));

  try {
    let pollAt = 0;
    while (!cancelled()) {
      if (Date.now() >= pollAt) {
        nudged.clear();
        await Promise.all([
          done ? null : meet().catch((e) => log(`lobby: ${e?.message ?? e}`)),
          tendAll(tables),
        ]);
        await closeIdle().catch((e) => log(`closing: ${e?.message ?? e}`));
        pollAt = Date.now() + POLL_MS;
      } else {
        const some = tables.filter((t) => nudged.has(t.cellId));
        nudged.clear();
        await tendAll(some);
      }
      if (nudged.size === 0) {
        await Promise.race([
          sleep(Math.max(0, pollAt - Date.now())),
          new Promise((r) => (wake = r)),
        ]);
      }
      if (nudged.size > 0) await sleep(NUDGE_MS);
    }
  } finally {
    unsubscribe();
    if (offer) await lobby("withdraw_offer", offer).catch(() => {});
    for (const t of tables) taken.delete(t.cell);
  }
}

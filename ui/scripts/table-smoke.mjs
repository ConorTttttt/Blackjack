/*
 * End-to-end check of matchmaking and the house bot against a real conductor:
 * for every game, two players and a house bot meet by game code, clone the same
 * table, and play two rounds. In a game without a dealer the players meet each
 * other instead. The games run side by side. Then the players leave,
 * and every cell opened along the way has to be closed again.
 *
 *   cd ui && nix develop ../holochain -c npm run smoke [-- baccarat ...]
 */
import { spawn } from "node:child_process";
import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { AdminWebsocket, AppWebsocket, encodeHashToBase64 } from "@holochain/client";
import {
  GAMES,
  caller,
  cellIdOf,
  closeCell,
  dealerOnline,
  findTable,
  gatherPeers,
  gameOfCode,
  leaveSeat,
  openLobby,
  openTable,
  runHouse,
  takeTurns,
} from "../src/lib/matchmaking.mjs";

const games = process.argv.length > 2 ? process.argv.slice(2) : Object.keys(GAMES);
const happ = resolve(import.meta.dirname, "../../holochain/workdir/blackjack.happ");
const root = mkdtempSync(join(tmpdir(), "bj-smoke-"));
// By default the players find each other through a public server, which
// BOOTSTRAP_URL replaces: a `kitsune2-bootstrap-srv` also works without the internet.
const server = process.env.BOOTSTRAP_URL;
const network = server ? ["network", "--bootstrap", server, "quic", server] : [];
const sandbox = spawn("hc", ["sandbox", "--piped", "generate", "--in-process-lair", "--root", root, "--run", "0", happ, ...network], {
  stdio: ["pipe", "pipe", "pipe"],
  detached: true,
});
sandbox.stdin.end("smoke-test-passphrase\n");

const stop = (code) => {
  try {
    process.kill(-sandbox.pid);
  } catch {}
  rmSync(root, { recursive: true, force: true });
  process.exit(code);
};
const fail = (e) => {
  console.error("FAILED:", e?.message ?? e);
  stop(1);
};
setTimeout(() => fail("timed out after 150 s"), 150_000);

const adminPort = await new Promise((ok) => {
  let out = "";
  const read = (d) => {
    out += d;
    const m = out.match(/"?admin_port"?:\s*(\d+)/);
    if (m) ok(Number(m[1]));
  };
  sandbox.stdout.on("data", read);
  sandbox.stderr.on("data", read);
  sandbox.on("exit", (c) => fail(`hc sandbox exited (${c})\n${out.slice(-1500)}`));
});

async function agent(admin, port, id) {
  await admin.installApp({ installed_app_id: id, source: { type: "path", value: happ } });
  await admin.enableApp({ installed_app_id: id });
  const { token } = await admin.issueAppAuthenticationToken({ installed_app_id: id });
  const client = await AppWebsocket.connect({
    url: new URL(`ws://127.0.0.1:${port}`),
    wsClientOptions: { origin: "smoke" },
    token,
  });
  return client;
}

async function until(what, check) {
  const giveUp = Date.now() + 60_000;
  while (!(await check())) {
    if (Date.now() > giveUp) throw new Error(`gave up waiting for ${what}`);
    await new Promise((r) => setTimeout(r, 500));
  }
}

/** Clones still running. */
const openClones = async (client, prefix) =>
  Object.values((await client.appInfo()).cell_info)
    .flat()
    .map((c) => c.value)
    .filter((c) => c.clone_id && c.enabled && c.name.startsWith(prefix));

try {
  const admin = await AdminWebsocket.connect({
    url: new URL(`ws://127.0.0.1:${adminPort}`),
    wsClientOptions: { origin: "smoke" },
  });
  const { port } = await admin.attachAppInterface({ allowed_origins: "*" });
  const authorize = (cellId) => admin.authorizeSigningCredentials(cellId);
  const house = await agent(admin, port, "house");
  const players = { alice: await agent(admin, port, "alice"), bob: await agent(admin, port, "bob") };

  async function play(game, code, who) {
    const client = players[who];
    const name = `${game} · ${who}`;
    const me = encodeHashToBase64(client.myPubKey);
    const open = async (cell) => {
      await authorize(await cellIdOf(client, cell));
      return caller(client, cell);
    };
    const lobby = await open(await openLobby(client, code, game));
    const spec = await findTable({ call: lobby, me, code, game });
    const cell = await openTable(client, spec);
    const call = await open(cell);
    const [dna] = await cellIdOf(client, cell);
    let nudges = 0;
    client.on("signal", (s) => {
      if (s.type === "app" && String(s.value.cell_id[0]) === String(dna)) nudges += 1;
    });
    if (!(await dealerOnline(client, cell))) throw new Error(`${name}: the dealer is not there`);
    for (let round = 0; round < 2; round++) {
      let bet = false;
      for (;;) {
        const v = await call("get_round", round);
        const seat = v.seats[v.my_seat];
        if (v.phase === "disputed") throw new Error("disputed");
        if (v.phase === "settled") {
          console.log(`${name} round ${round}:`, seat.outcome, seat.delta);
          break;
        }
        if (v.phase === "betting" && !bet) {
          const side = {
            dragon_tiger: ["dragon", "tie"],
            baccarat: ["player", "banker"],
            andar_bahar: ["andar", "bahar"],
            roulette: ["red", { straight: 17 }],
            sic_bo: ["small", { combo: [2, 5] }],
            three_card_poker: ["ante", "ante"],
          }[game];
          await call("place_bet", {
            round,
            ...(side
              ? { stakes: [{ on: side[who === "alice" ? 0 : 1], amount: 10 }] }
              : { amount: 10 }),
          });
          bet = true;
        } else if (v.phase === "shuffling") {
          await call("player_advance", round);
        } else if (v.phase === "deciding" && seat.cards && seat.played == null) {
          await call("decide", { round, play: who === "alice" });
        } else if (v.phase === "playing" && seat.status === "deciding") {
          await call("player_move", { round, step: seat.step, action: "stand" });
        }
        await new Promise((r) => setTimeout(r, 400));
      }
    }
    const { rounds } = await call("get_history", null);
    if (rounds.length !== 2 || !rounds.every((r) => r.settled && r.outcome)) {
      throw new Error(`${name}: history is wrong`);
    }
    if (nudges === 0) throw new Error(`${name}: never told of a change`);
    if (who === "bob") {
      await until(`${name}: the idle table to close`, async () => !(await dealerOnline(client, cell)));
    }
    await leaveSeat(client, cell, 1);
    return spec.network_seed;
  }

  /** Hold'em: alice opens the table, bob joins, and both call or check. */
  async function playPeers(game, code, who) {
    const client = players[who];
    const name = `${game} · ${who}`;
    const me = encodeHashToBase64(client.myPubKey);
    const open = async (cell) => {
      await authorize(await cellIdOf(client, cell));
      return caller(client, cell);
    };
    const lobby = await openLobby(client, code, game);
    const meet = { call: await open(lobby), me, code, game };
    const spec = await (who === "alice" ? gatherPeers({ ...meet, size: 2 }) : findTable(meet));
    const cell = await openTable(client, spec, game);
    const call = await open(cell);
    for (let round = 0; round < 2; round++) {
      for (;;) {
        await takeTurns(call, round, true);
        const v = await call("get_round", round);
        if (v.phase === "settled") {
          console.log(`${name} round ${round}:`, v.seats[v.my_seat].delta, v.board.length);
          break;
        }
        if (v.options) await call("act", { round, action: v.options.call > 0 ? "call" : "check" });
        await new Promise((r) => setTimeout(r, 400));
      }
    }
    await until(`${name}: both rounds in the history`, async () => {
      await takeTurns(call, 1, false);
      return (await call("get_history", null)).rounds.length === 2;
    });
    await leaveSeat(client, cell, 1);
    await closeCell(client, lobby);
    return spec.network_seed;
  }

  await Promise.all(
    games.map(async (game) => {
      const code = `${GAMES[game].code}SMOKETEST234`;
      if (gameOfCode(code) !== game) throw new Error(`${code} does not say ${game}`);
      if (GAMES[game].peers) {
        const [a, b] = await Promise.all([playPeers(game, code, "alice"), playPeers(game, code, "bob")]);
        if (a !== b) throw new Error("the players sat at different tables");
        return;
      }
      const log = (l) => console.log(`  ${game} house:`, l);
      runHouse({ client: house, game, code, size: 2, authorize, log, idleMs: 15_000 }).catch(fail);
      const [a, b] = await Promise.all([play(game, code, "alice"), play(game, code, "bob")]);
      if (a !== b) throw new Error("the players sat at different tables");
    }),
  );
  for (const [client, prefix] of [[house, ""], [players.alice, "table:"], [players.bob, "table:"]]) {
    await until("every cell to close", async () => (await openClones(client, prefix)).length === 0);
  }
  // Coming back with the same code finds the same lobby, running again.
  const code = `${GAMES[games[0]].code}SMOKETEST234`;
  const again = caller(house, await openLobby(house, code, games[0]));
  await authorize(await cellIdOf(house, await openLobby(house, code, games[0])));
  if ((await again("open_offers", 600)).length !== 0) throw new Error("the offer is still open");
  console.log(`OK — two players settled two rounds of ${games.join(", ")}`);
  stop(0);
} catch (e) {
  fail(e);
}

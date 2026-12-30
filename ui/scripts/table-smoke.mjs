/*
 * End-to-end check of matchmaking and the house bot against a real conductor:
 * two players and a house bot meet by game code, clone the same table, and play
 * two rounds at once.
 *
 *   cd ui && nix develop ../holochain -c npm run smoke
 */
import { spawn } from "node:child_process";
import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { AdminWebsocket, AppWebsocket, encodeHashToBase64 } from "@holochain/client";
import { ROLE, caller, findTable, openLobby, openTable, runHouse } from "../src/lib/matchmaking.mjs";

const happ = resolve(import.meta.dirname, "../../holochain/workdir/blackjack.happ");
const root = mkdtempSync(join(tmpdir(), "bj-smoke-"));
const sandbox = spawn("hc", ["sandbox", "--piped", "generate", "--in-process-lair", "--root", root, "--run", "0", happ], {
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

try {
  const admin = await AdminWebsocket.connect({
    url: new URL(`ws://127.0.0.1:${adminPort}`),
    wsClientOptions: { origin: "smoke" },
  });
  const { port } = await admin.attachAppInterface({ allowed_origins: "*" });
  const authorize = (cellId) => admin.authorizeSigningCredentials(cellId);
  const house = await agent(admin, port, "house");
  const code = "SMOKETEST234";
  runHouse({ client: house, code, size: 2, authorize, log: (l) => console.log("  house:", l) }).catch(fail);

  async function play(name) {
    const client = await agent(admin, port, name);
    const me = encodeHashToBase64((await client.appInfo()).agent_pub_key);
    const open = async (cell) => {
      const cells = (await client.appInfo()).cell_info[ROLE];
      await authorize(cells.find((c) => c.value.clone_id === cell).value.cell_id);
      return caller(client, cell);
    };
    const lobby = await open(await openLobby(client, code));
    const spec = await findTable({ call: lobby, me, code });
    const call = await open(await openTable(client, spec));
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
          await call("place_bet", { round, amount: 10 });
          bet = true;
        } else if (v.phase === "shuffling") {
          await call("player_advance", round);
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
    return spec.network_seed;
  }

  const [a, b] = await Promise.all([play("alice"), play("bob")]);
  if (a !== b) throw new Error("the players sat at different tables");
  console.log("OK — two players settled two rounds against one dealer");
  stop(0);
} catch (e) {
  fail(e);
}

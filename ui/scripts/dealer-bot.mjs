/*
 * Headless computer dealer for dev / CI.
 *
 * Connects to a conductor as the dealer agent and deals to everyone who asks in
 * the public lobby, each at their own table. This is the same logic
 * as the `?house` UI window, without a browser — and the shape the Electron
 * main process will run in the packaged app (Phase E).
 *
 *   HC_ADMIN_URL=ws://127.0.0.1:PORT  node ui/scripts/dealer-bot.mjs
 *
 * Optional: HC_APP_ID (default "blackjack"); HC_GAMES, a comma-separated subset
 * of "blackjack,dragon_tiger,baccarat,andar_bahar,roulette,
 * sic_bo,three_card_poker" (default: all).
 */

import { AdminWebsocket, AppWebsocket } from "@holochain/client";
import { HOUSE_GAMES, runHouse } from "../src/lib/matchmaking.mjs";

const APP_ID = process.env.HC_APP_ID ?? "blackjack";

async function main() {
  const adminUrl = process.env.HC_ADMIN_URL;
  if (!adminUrl) throw new Error("set HC_ADMIN_URL");
  const admin = await AdminWebsocket.connect({ url: new URL(adminUrl), wsClientOptions: { origin: APP_ID } });
  const ifaces = await admin.listAppInterfaces();
  const port = ifaces[0]?.port ?? (await admin.attachAppInterface({ allowed_origins: "*" })).port;
  const { token } = await admin.issueAppAuthenticationToken({ installed_app_id: APP_ID });
  const client = await AppWebsocket.connect({ url: new URL(`ws://127.0.0.1:${port}`), wsClientOptions: { origin: APP_ID }, token });
  console.log(`house open — app "${APP_ID}"`);
  const games = process.env.HC_GAMES?.split(",") ?? HOUSE_GAMES;
  const unknown = games.filter((g) => !HOUSE_GAMES.includes(g));
  if (unknown.length) throw new Error(`HC_GAMES: no such game to deal: ${unknown.join(", ")}`);
  await Promise.all(
    games.map((game) =>
      runHouse({
        client,
        game,
        log: (line) => console.log(`${game}: ${line}`),
        authorize: (cellId) => admin.authorizeSigningCredentials(cellId),
      }),
    ),
  );
}

main().catch((e) => {
  console.error(e);
  process.exit(1);
});

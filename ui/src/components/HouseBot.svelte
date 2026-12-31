<script lang="ts">
  import { onMount } from "svelte";
  import { copy } from "../lib/hash";
  import type { Table } from "../lib/client.svelte";
  import { GAMES, HOUSE_GAMES, runHouse } from "../lib/matchmaking.mjs";
  import type { GameId, HouseGame } from "../lib/types";

  let {
    table,
    game = null,
    onLeave,
  }: {
    table: Table;
    /** a private game to deal; without one, deal every game that has a dealer to the public lobby */
    game?: HouseGame | null;
    onLeave?: () => void;
  } = $props();

  let log = $state<string[]>([]);
  /** per game, as each has its own offer out */
  let queues = $state<Partial<Record<GameId, number>>>({});
  let waiting = $derived(Object.values(queues).reduce((a, b) => a + b, 0));
  let startNow = $state(false);
  let opened = $state(false);
  let copied = $state(false);

  function note(s: string) {
    if (s.includes(" opened with ")) opened = true;
    log = [`${new Date().toLocaleTimeString()}  ${s}`, ...log].slice(0, 40);
  }

  async function copyLink() {
    if (game?.code && (await copy(table.shareLink(game.code)))) {
      copied = true;
      setTimeout(() => (copied = false), 1200);
    }
  }

  // Once per mount, not an effect: `note` reads and writes `log`, which would
  // restart the house on every line.
  onMount(() => {
    let alive = true;
    note("house open");
    for (const g of game ? [game.game] : HOUSE_GAMES) {
      const tell = (line: string) => note(`${GAMES[g].name}: ${line}`);
      runHouse({
        client: table.client,
        game: g,
        code: game?.code,
        size: game?.size,
        startNow: () => startNow,
        onWaiting: (n) => (queues[g] = n),
        cancelled: () => !alive,
        log: tell,
      }).catch((e) => tell(`error: ${String((e as Error)?.message ?? e)}`));
    }
    return () => {
      alive = false;
    };
  });
</script>

<div class="panel">
  <div class="row" style="justify-content:space-between">
    <div class="row">
      <span class="dot"></span>
      <strong>You are the house</strong>
      {#if !opened || !game}<span class="pill accent">{waiting} waiting</span>{/if}
    </div>
    {#if onLeave}
      <button class="tiny ghost" type="button" onclick={onLeave}>Close the house</button>
    {/if}
  </div>

  {#if game && !opened}
    <div class="share">
      <span class="field-label">Share this {GAMES[game.game].name} code with your players:</span>
      <div class="code">{game.code}</div>
      <div class="row">
        <button class="chip" type="button" onclick={copyLink}>
          {copied ? "copied" : "copy invite link ⧉"}
        </button>
        <button
          class="primary"
          type="button"
          disabled={waiting === 0 || startNow}
          onclick={() => (startNow = true)}
        >
          Start with {waiting} of {game.size}
        </button>
      </div>
      <p class="sub">The table opens by itself when all {game.size} are in. Nobody can join after that.</p>
    </div>
  {/if}

  <p class="sub" style="color:var(--text-dim)">
    This window deals by fixed house rules. Keep it open while a round is running: a
    dealer that goes quiet past the time limit pays every bet on the table.
  </p>
  <div class="feed">
    {#each log as line, i (i)}
      <div class="line mono">{line}</div>
    {/each}
  </div>
</div>

<style>
  .share {
    display: flex;
    flex-direction: column;
    gap: 0.6rem;
    align-items: flex-start;
    margin: 1rem 0;
  }
  .code {
    font-family: var(--mono);
    font-size: 1.5rem;
    font-weight: 800;
    letter-spacing: 0.1em;
    color: var(--accent-2);
  }
  .feed {
    margin-top: 0.6rem;
    max-height: 320px;
    overflow: auto;
    border-top: 1px solid var(--border);
    padding-top: 0.5rem;
  }
  .line {
    font-size: 0.8rem;
    color: var(--text-dim);
    padding: 0.15rem 0;
  }
</style>

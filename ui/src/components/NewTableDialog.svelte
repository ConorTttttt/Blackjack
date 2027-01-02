<script lang="ts">
  import { newCode, type Table } from "../lib/client.svelte";
  import { GAMES, MAX_PLAYERS } from "../lib/matchmaking.mjs";
  import { party } from "../lib/party.svelte";
  import type { GameId, HouseGame } from "../lib/types";

  let {
    table,
    onDeal,
    onClose,
  }: {
    table: Table;
    /** deal a private game from this window */
    onDeal: (game: HouseGame) => void;
    onClose: () => void;
  } = $props();

  /** The desktop app can run a dealer alongside the player. */
  const house = (window as unknown as { house?: { start: (game: HouseGame) => void } }).house;

  let el: HTMLDialogElement;
  let joinCode = $state("");
  let size = $state(2);
  // svelte-ignore state_referenced_locally — start from the last game played
  let game = $state<GameId>(table.game);
  /** computer players to practise Hold'em with */
  let bots = $state(3);
  const games = Object.entries(GAMES) as [GameId, (typeof GAMES)[GameId]][];

  $effect(() => {
    el.showModal();
  });

  /** Everybody plays, whoever opens the table included. */
  let peers = $derived(GAMES[game].peers ?? false);
  let sizes = $derived(Array.from({ length: MAX_PLAYERS }, (_, i) => i + (peers ? 2 : 1)));

  function choose(key: GameId) {
    game = key;
    if (!sizes.includes(size)) size = 2;
  }

  function openPeers() {
    table.leaveTable();
    const code = newCode(game);
    void table.find(game, code, size).catch((e) => (table.lastError = String(e?.message ?? e)));
    el.close();
  }

  // The search runs on after the dialog closes; the lobby shows the wait.
  function find(code: string | null) {
    table.leaveTable();
    const search = code ? table.joinGame(code) : table.find(game);
    void search.catch((e) => (table.lastError = String(e?.message ?? e)));
    el.close();
  }

  function quickPlay() {
    if (!peers) house?.start({ game });
    find(null);
  }

  function playPrivate() {
    const code = newCode(game);
    house?.start({ game, code, size });
    find(code);
  }

  function practise() {
    table.leaveTable();
    void table.practise(game, bots).catch((e) => (table.lastError = String(e?.message ?? e)));
    el.close();
  }

  function dealParty() {
    table.leaveTable();
    table.cancelSearch();
    onDeal({ game });
    el.close();
  }

  function dealPrivate() {
    table.leaveTable();
    onDeal({ game, code: newCode(game), size });
    el.close();
  }
</script>

{#snippet practice()}
  {#if peers}
    <div class="card choice join">
      <strong>Practice alone</strong>
      <span class="sub">
        Against computer players, who do not see your cards. Everybody starts with a fresh 1,000,
        which stays out of your other games. How many?
      </span>
      <div class="row" role="group" aria-label="Computer players">
        {#each Array.from({ length: MAX_PLAYERS }, (_, i) => i + 1) as n (n)}
          <button
            class="tiny"
            class:primary={bots === n}
            aria-pressed={bots === n}
            type="button"
            onclick={() => (bots = n)}
          >
            {n}
          </button>
        {/each}
      </div>
      <div class="row">
        <button class="primary" type="button" onclick={practise}>Play the computer</button>
      </div>
    </div>
  {:else}
    <button class="card choice" type="button" onclick={practise}>
      <strong>Practice alone</strong>
      <span class="sub">
        The computer deals, and nobody else is at the table. You start with a fresh 1,000, which
        stays out of your other games.
      </span>
    </button>
  {/if}
{/snippet}

<dialog bind:this={el} onclose={onClose}>
  <div class="dialog-head">
    <div>
      <h3>New table</h3>
      <span class="field-label">{peers ? "Two to six players against each other." : "Up to five players against one dealer."}</span>
    </div>
    <button class="ghost" style="white-space: nowrap" type="button" onclick={() => el.close()}>Close ✕</button>
  </div>

  <div class="row games" role="group" aria-label="Game">
    {#each games as [key, g] (key)}
      <button
        class:primary={game === key}
        aria-pressed={game === key}
        type="button"
        onclick={() => choose(key)}
      >
        {g.name}
      </button>
    {/each}
  </div>

  {#if !table.online}
    <div class="choices">{@render practice()}</div>
  {:else if party.here}
    <div class="choices">
      <button class="card choice" type="button" onclick={quickPlay}>
        <strong>Play</strong>
        <span class="sub">
          {peers
            ? "Sit down with everybody in your party who wants to play."
            : "Take a seat at the table of whoever is dealing."}
        </span>
      </button>
      {#if !peers}
        <button class="card choice" type="button" onclick={dealParty}>
          <strong>Deal for the party</strong>
          <span class="sub">
            Your app deals by fixed rules and the others play against it. You don't play yourself.
          </span>
        </button>
      {/if}
      {@render practice()}
    </div>
  {:else}
  <div class="choices">
    <button class="card choice" type="button" onclick={quickPlay}>
      <strong>Quick play</strong>
      <span class="sub">Sit down with whoever is around, at the next public {GAMES[game].name} table.</span>
    </button>

    <div class="card choice join">
      <strong>Private game</strong>
      <span class="sub">You get a code to share. How many players, {peers ? "counting you" : "not counting the dealer"}?</span>
      <div class="row">
        {#each sizes as n (n)}
          <button class="tiny" class:primary={size === n} type="button" onclick={() => (size = n)}>
            {n}
          </button>
        {/each}
      </div>
      <div class="row">
        {#if peers}
          <button class="primary" type="button" onclick={openPeers}>Open a table</button>
        {:else}
          {#if house}
            <button class="primary" type="button" onclick={playPrivate}>Computer deals, I play</button>
          {/if}
          <button type="button" onclick={dealPrivate}>Deal from this window</button>
        {/if}
      </div>
    </div>

    <div class="card choice join">
      <strong>Join with a code</strong>
      <span class="sub">The code also says which game it is.</span>
      <div class="row">
        <input
          placeholder="ABCD2345EFGH"
          bind:value={joinCode}
          oninput={() => (joinCode = joinCode.toUpperCase())}
          maxlength="13"
        />
        <button
          class="primary"
          type="button"
          onclick={() => find(joinCode)}
          disabled={!joinCode.trim()}
        >
          Join
        </button>
      </div>
    </div>
    {@render practice()}
  </div>
  {/if}
</dialog>

<style>
  .games {
    flex-wrap: wrap;
    margin-bottom: 0.8rem;
  }
  .choices {
    display: grid;
    gap: 0.6rem;
  }
  .choice {
    text-align: left;
    display: flex;
    flex-direction: column;
    gap: 0.35rem;
  }
  .choice.join {
    cursor: default;
  }
  .choice .sub {
    color: var(--text-dim);
    font-size: 0.85rem;
  }
  input:not([type]) {
    text-transform: uppercase;
    letter-spacing: 0.1em;
  }
</style>

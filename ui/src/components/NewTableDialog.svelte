<script lang="ts">
  import { newCode, type Table } from "../lib/client.svelte";
  import { MAX_PLAYERS } from "../lib/matchmaking.mjs";

  type Game = { code: string; size: number };

  let {
    table,
    onDeal,
    onClose,
  }: {
    table: Table;
    /** deal a private game from this window */
    onDeal: (game: Game) => void;
    onClose: () => void;
  } = $props();

  /** The desktop app can run a dealer alongside the player. */
  const house = (window as unknown as { house?: { start: (game?: Game) => void } }).house;

  let el: HTMLDialogElement;
  let joinCode = $state("");
  let size = $state(2);

  $effect(() => {
    el.showModal();
  });

  // The search runs on after the dialog closes; the lobby shows the wait.
  function find(code: string | null) {
    table.leaveTable();
    const search = code ? table.joinGame(code) : table.find();
    void search.catch((e) => (table.lastError = String(e?.message ?? e)));
    el.close();
  }

  function quickPlay() {
    house?.start();
    find(null);
  }

  function playPrivate() {
    const code = newCode();
    house?.start({ code, size });
    find(code);
  }

  function dealPrivate() {
    table.leaveTable();
    onDeal({ code: newCode(), size });
    el.close();
  }
</script>

<dialog bind:this={el} onclose={onClose}>
  <div class="dialog-head">
    <div>
      <h3>New table</h3>
      <span class="field-label">Up to five players against one dealer.</span>
    </div>
    <button class="ghost" type="button" onclick={() => el.close()}>Close ✕</button>
  </div>

  <div class="choices">
    <button class="card choice" type="button" onclick={quickPlay}>
      <strong>Quick play</strong>
      <span class="sub">Sit down with whoever is around, at the next public table.</span>
    </button>

    <div class="card choice join">
      <strong>Private game</strong>
      <span class="sub">You get a code to share. How many players, not counting the dealer?</span>
      <div class="row">
        {#each Array.from({ length: MAX_PLAYERS }, (_, i) => i + 1) as n (n)}
          <button class="tiny" class:primary={size === n} type="button" onclick={() => (size = n)}>
            {n}
          </button>
        {/each}
      </div>
      <div class="row">
        {#if house}
          <button class="primary" type="button" onclick={playPrivate}>Computer deals, I play</button>
        {/if}
        <button type="button" onclick={dealPrivate}>Deal from this window</button>
      </div>
    </div>

    <div class="card choice join">
      <strong>Join with a code</strong>
      <div class="row">
        <input
          placeholder="ABCD2345EFGH"
          bind:value={joinCode}
          oninput={() => (joinCode = joinCode.toUpperCase())}
          maxlength="12"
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
  </div>
</dialog>

<style>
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

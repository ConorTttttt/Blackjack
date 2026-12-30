<script lang="ts">
  /* Pick a chip to put on the table, take chips back, and place the bet. */
  import Chip from "./Chip.svelte";
  import type { Purse } from "../lib/purse.svelte";
  import type { Stake } from "../lib/types";

  let {
    purse,
    busy,
    closes,
    place,
    ready = purse.placed.length > 0,
    prompt = "Click the table to bet",
  }: {
    purse: Purse;
    busy: boolean;
    /** time left to bet, if it is running */
    closes: string | null;
    place: (stakes: Stake[]) => void;
    ready?: boolean;
    /** what the button says until then */
    prompt?: string;
  } = $props();

  const chips = [1, 5, 10, 25, 100];
</script>

<div class="rail">
  <div class="tray" role="group" aria-label="Chip to place">
    {#each chips as c (c)}
      <button
        class="pick"
        type="button"
        aria-label="Chip of {c}"
        aria-pressed={purse.chip === c}
        onclick={() => (purse.chip = c)}
      >
        <Chip value={c} size="3rem" />
      </button>
    {/each}
  </div>
  <button class="ghost" type="button" disabled={!purse.placed.length} onclick={() => purse.placed.pop()}>
    Undo
  </button>
  <button class="ghost" type="button" disabled={!purse.placed.length} onclick={() => (purse.placed = [])}>
    Clear
  </button>
  <button
    class="play go"
    type="button"
    disabled={busy || !ready}
    onclick={() => place(purse.stakes)}
  >
    {ready ? `Bet ${purse.total}` : prompt}
  </button>
  {#if closes}<span class="note">betting closes in {closes}</span>{/if}
</div>

<style>
  .rail {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    justify-content: center;
    gap: 0.6rem 1rem;
  }
  .tray {
    display: flex;
    gap: 0.5rem;
    padding: 0.45rem 0.7rem;
    border-radius: var(--radius-pill);
    background: linear-gradient(#2c150d, #47271a);
    box-shadow: inset 0 2px 6px rgba(0, 0, 0, 0.5);
  }
  .pick {
    padding: 0;
    border: 0;
    border-radius: 50%;
    background: none;
    line-height: 0;
    transition: transform var(--t-fast);
  }
  .pick[aria-pressed="true"] {
    transform: translateY(-4px);
    box-shadow: 0 0 0 3px #ecd08a;
  }
  .go {
    padding: 0.7rem 1.4rem;
    font-size: 1.05rem;
  }
  .note {
    color: var(--text-dim);
    font-size: 0.9rem;
  }
  @media (max-width: 760px) {
    .rail {
      gap: 0.5rem;
    }
    .go {
      padding: 0.7rem 0.9rem;
      font-size: 1rem;
    }
  }
</style>

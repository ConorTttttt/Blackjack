<script lang="ts">
  /* Your chips: click to add them to the bet, or type an amount. */
  import Chip from "./Chip.svelte";

  let {
    amount = $bindable(),
    action,
    ready = true,
    closes = null,
    onBet,
  }: {
    amount: number;
    /** what the button says */
    action: string;
    ready?: boolean;
    /** time left to bet, if it is running */
    closes?: string | null;
    onBet: () => void;
  } = $props();

  const chips = [10, 25, 50, 100];
</script>

<div class="rail">
  <div class="tray" role="group" aria-label="Add chips to your bet">
    {#each chips as c (c)}
      <button class="add" type="button" aria-label="Add {c}" onclick={() => (amount = (amount || 0) + c)}>
        <Chip value={c} />
      </button>
    {/each}
  </div>
  <label class="stake">
    <span class="field-label">Bet</span>
    <input aria-label="Bet" type="number" min="1" step="1" bind:value={amount} />
  </label>
  <button class="ghost" type="button" onclick={() => (amount = 0)}>Clear</button>
  <button
    class="play go"
    type="button"
    disabled={!ready || !Number.isInteger(amount) || amount < 1}
    onclick={onBet}
  >
    {action}
  </button>
  {#if closes}<span class="note">betting closes in {closes}</span>{/if}
</div>

<style>
  .rail {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    justify-content: center;
    gap: 0.7rem 1rem;
  }
  .tray {
    display: flex;
    gap: 0.5rem;
    padding: 0.5rem 0.7rem;
    border-radius: var(--radius-pill);
    background: linear-gradient(#2c150d, #47271a);
    box-shadow: inset 0 2px 6px rgba(0, 0, 0, 0.5);
  }
  .add {
    padding: 0;
    border: 0;
    border-radius: 50%;
    background: none;
    line-height: 0;
    transition: transform var(--t-fast);
  }
  .add:hover {
    background: none;
    transform: translateY(-4px);
  }
  .add:active {
    transform: translateY(0);
  }
  .stake {
    display: flex;
    align-items: center;
    gap: 0.5rem;
  }
  .stake input {
    width: 6rem;
    font-size: 1.1rem;
    font-weight: 700;
    font-variant-numeric: tabular-nums;
  }
  .go {
    padding: 0.7rem 1.4rem;
    font-size: 1.05rem;
  }
  .note {
    color: var(--text-dim);
    font-size: 0.9rem;
  }
  /* two rows on a phone: the chips, then the bet */
  @media (max-width: 760px) {
    .rail {
      gap: 0.5rem;
    }
    .tray {
      padding: 0.3rem 0.7rem;
    }
    .stake .field-label {
      display: none;
    }
    .stake input {
      width: 5rem;
    }
    .go {
      padding: 0.7rem 0.9rem;
      font-size: 1rem;
    }
  }
</style>

<script lang="ts">
  /* What is on one spot: your chip in the middle, the others' tucked in a corner. */
  import Chip from "./Chip.svelte";

  let { own, rest }: { own: number; rest: number } = $props();

  /** The colour of the biggest chip that fits in an amount. */
  const colour = (amount: number) => [100, 50, 25, 10, 5, 1].find((c) => c <= amount) ?? 1;
  const short = (n: number) => (n < 1000 ? String(n) : `${Math.floor(n / 100) / 10}k`);
</script>

{#if rest}<span class="rest">{short(rest)}</span>{/if}
{#if own}
  <span class="own"><Chip value={colour(own)} text={short(own)} size="1.9rem" /></span>
{/if}

<style>
  .own {
    position: absolute;
    inset: 0;
    display: grid;
    place-items: var(--chip-at, center);
    padding: var(--chip-pad, 0);
    pointer-events: none;
  }
  .rest {
    position: absolute;
    top: 1px;
    right: 1px;
    z-index: 1;
    padding: 0 0.25rem;
    border-radius: var(--radius-pill);
    background: #fbf4e2;
    color: #211503;
    font-size: 0.62rem;
    line-height: 1.4;
  }
</style>

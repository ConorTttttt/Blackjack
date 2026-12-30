<script lang="ts">
  /* A bet, as a pile of chips. */
  import Chip from "./Chip.svelte";

  let { amount, label = "", ghost = false }: { amount: number; label?: string; ghost?: boolean } =
    $props();

  const VALUES = [100, 50, 25, 10, 5, 1];
  const MOST = 7;
  /** Biggest at the bottom; a pile taller than `MOST` keeps its biggest chips. */
  let chips = $derived.by(() => {
    const out: number[] = [];
    let rest = Math.max(0, Math.floor(amount));
    for (const v of VALUES) {
      while (rest >= v && out.length < MOST) {
        out.push(v);
        rest -= v;
      }
    }
    return out;
  });
</script>

<span class="bet" class:ghost>
  <span class="pile" style="--n:{chips.length}">
    {#each chips as c, i (i)}
      <span class="at" style="--i:{i}"><Chip value={c} size="2.5rem" bare={i < chips.length - 1} /></span>
    {/each}
  </span>
  <span class="amount">{amount}{label ? ` · ${label}` : ""}</span>
</span>

<style>
  .bet {
    display: inline-flex;
    flex-direction: column;
    align-items: center;
    gap: 0.3rem;
  }
  .ghost .pile {
    opacity: 0.65;
  }
  .pile {
    position: relative;
    width: 2.5rem;
    height: calc(2.5rem + (var(--n) - 1) * 0.26rem);
  }
  .at {
    position: absolute;
    left: 0;
    bottom: calc(var(--i) * 0.26rem);
    line-height: 0;
  }
  .amount {
    padding: 0.05rem 0.5rem;
    border-radius: var(--radius-pill);
    background: rgba(0, 0, 0, 0.45);
    color: #fbf4e2;
    font-size: 0.75rem;
    font-weight: 700;
    font-variant-numeric: tabular-nums;
    white-space: nowrap;
  }
  @media (prefers-reduced-motion: no-preference) {
    .at {
      animation: drop 160ms ease-out both;
    }
  }
  @keyframes drop {
    from {
      opacity: 0;
      transform: translateY(-14px);
    }
  }
</style>

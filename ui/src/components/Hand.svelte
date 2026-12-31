<script lang="ts">
  import PlayingCard from "./PlayingCard.svelte";
  import { handTotal, type Card } from "../lib/types";

  let {
    cards = [],
    label,
    /** append one face-down card (the dealer's unrevealed hole) */
    holeDown = false,
    /** several of these share a row: draw them smaller */
    small = false,
    /** for games that do not count as Blackjack does */
    total = undefined,
  }: { cards?: Card[]; label: string; holeDown?: boolean; small?: boolean; total?: number | null } = $props();

  let v = $derived(total === undefined ? handTotal(cards) : { total: total ?? 0, soft: false, bust: false });
  let score = $derived(
    cards.length === 0 || total === null
      ? "—"
      : v.bust
        ? `${v.total} · BUST`
        : v.soft && v.total <= 21
          ? `${v.total - 10} / ${v.total}`
          : `${v.total}`,
  );

  // gentle fan; the count includes the hole-down card
  let n = $derived(cards.length + (holeDown ? 1 : 0));
  const fan = (idx: number) => (n <= 1 ? 0 : (idx - (n - 1) / 2) * 3);
</script>

<div class="hand" class:small>
  <div class="row">
    <span class="tag">{label}</span>
    <span class="score" class:bust={v.bust}>{score}</span>
  </div>
  <div class="cards" class:bust={v.bust}>
    {#each cards as card, i (i)}
      <PlayingCard {card} {i} rot={fan(i)} covered={i < cards.length - 1} />
    {/each}
    {#if holeDown}
      <PlayingCard facedown i={cards.length} rot={fan(cards.length)} />
    {/if}
    {#if cards.length === 0 && !holeDown}
      <span class="empty-cards">no cards yet</span>
    {/if}
  </div>
</div>

<style>
  .hand {
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 0.7rem;
  }
  .small {
    zoom: 0.62;
  }
  .row {
    display: flex;
    gap: 0.5rem;
    align-items: center;
  }
  .tag {
    padding: 0.22rem 0.6rem;
    border-radius: var(--radius-sm);
    background: var(--panel-2);
    border: 1px solid var(--border-strong);
    color: var(--text);
    font-size: 0.72rem;
    font-weight: 600;
    text-transform: uppercase;
    letter-spacing: 0.06em;
  }
  .score {
    min-width: 2.6rem;
    padding: 0.22rem 0.7rem;
    border-radius: var(--radius-sm);
    background: color-mix(in srgb, var(--accent) 22%, var(--panel));
    border: 1px solid color-mix(in srgb, var(--accent) 45%, transparent);
    color: var(--text);
    font-weight: 700;
    font-size: 0.95rem;
    font-variant-numeric: tabular-nums;
    text-align: center;
  }
  .score.bust {
    background: var(--danger-bg);
    border-color: color-mix(in srgb, var(--danger) 60%, transparent);
    color: var(--danger);
    font-size: 1rem;
    letter-spacing: 0.03em;
  }
  .cards {
    display: flex;
    min-height: 9.6rem;
    padding: 0.4rem 1.4rem;
    align-items: center;
    border-radius: var(--radius);
    transition: box-shadow var(--t-fast);
  }
  .cards.bust {
    box-shadow:
      0 0 0 2px color-mix(in srgb, var(--danger) 45%, transparent),
      0 0 30px color-mix(in srgb, var(--danger) 22%, transparent);
  }
  @media (prefers-reduced-motion: no-preference) {
    .cards.bust {
      animation: bust-flash 900ms ease 1;
    }
  }
  @keyframes bust-flash {
    30% {
      box-shadow:
        0 0 0 3px color-mix(in srgb, var(--danger) 70%, transparent),
        0 0 40px color-mix(in srgb, var(--danger) 40%, transparent);
    }
  }
  .empty-cards {
    color: var(--text-faint);
    font-size: 0.85rem;
  }
</style>

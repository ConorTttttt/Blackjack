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
    /** a long pile, squeezed into a fixed width and counted instead of scored */
    pile = false,
    /** no score at all */
    plain = false,
  }: { cards?: Card[]; label: string; holeDown?: boolean; small?: boolean; total?: number | null; pile?: boolean; plain?: boolean } = $props();

  let v = $derived(total === undefined ? handTotal(cards) : { total: total ?? 0, soft: false, bust: false });
  let score = $derived(
    pile
      ? `${cards.length} ${cards.length === 1 ? "card" : "cards"}`
      : cards.length === 0 || total === null
      ? "—"
      : v.bust
        ? `${v.total} · BUST`
        : v.soft && v.total <= 21
          ? `${v.total - 10} / ${v.total}`
          : `${v.total}`,
  );

  // gentle fan; the count includes the hole-down card
  let n = $derived(cards.length + (holeDown ? 1 : 0));
  const fan = (idx: number) => (n <= 1 || pile ? 0 : (idx - (n - 1) / 2) * 3);
</script>

<div class="hand" class:small>
  <div class="row">
    <span class="tag">{label}</span>
    {#if !plain}<span class="score" class:bust={v.bust}>{score}</span>{/if}
  </div>
  <!-- a pile takes up to 14rem, however many 5.6rem cards are in it -->
  <div
    class="cards"
    class:bust={v.bust}
    style:--overlap={pile && n > 1 ? `${Math.max(1.5, 5.6 - 8.4 / (n - 1))}rem` : null}
  >
    {#each cards as card, i (i)}
      <PlayingCard {card} {i} rot={fan(i)} />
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
    gap: 0.3rem;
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
    color: var(--ink);
    font-family: var(--display);
    font-size: 1.25rem;
    font-weight: 700;
  }
  .score {
    min-width: 2.6rem;
    padding: 0.22rem 0.7rem;
    border-radius: var(--radius-sm);
    background: rgba(0, 0, 0, 0.4);
    border: 1px solid var(--border);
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
    min-height: 8.8rem;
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
  /* where the cards will go, printed on the cloth */
  .empty-cards {
    display: grid;
    place-items: center;
    width: 5.6rem;
    height: 7.9rem;
    border: 1.5px dashed var(--border);
    border-radius: 0.5rem;
    color: var(--text-faint);
    font-size: 0.8rem;
  }
</style>

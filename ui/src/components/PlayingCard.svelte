<script lang="ts">
  import { RANKS, SUITS, RED_SUITS, type Card } from "../lib/types";

  let {
    card = null,
    facedown = false,
    covered = false,
    i = 0,
    rot = 0,
  }: {
    card?: Card | null;
    facedown?: boolean;
    /** a later card overlaps this one — show only the top-left index */
    covered?: boolean;
    i?: number;
    rot?: number;
  } = $props();

  let red = $derived(card ? RED_SUITS.has(card.suit) : false);
</script>

<div class="pc" class:facedown class:red style="--i:{i};--rot:{rot}deg">
  {#if facedown || !card}
    <div class="back"></div>
  {:else}
    <span class="corner tl">{RANKS[card.rank]}<b>{SUITS[card.suit]}</b></span>
    {#if !covered}
      <span class="mid">{SUITS[card.suit]}</span>
      <span class="corner br">{RANKS[card.rank]}<b>{SUITS[card.suit]}</b></span>
    {/if}
  {/if}
</div>

<style>
  .pc {
    --rot: 0deg;
    position: relative;
    width: 6.4rem;
    height: 9.2rem;
    border-radius: var(--radius-card);
    background: var(--card-face);
    color: var(--card-ink);
    box-shadow:
      0 10px 26px rgba(0, 0, 0, 0.45),
      inset 0 0 0 1px rgba(0, 0, 0, 0.05),
      inset 0 -3px 8px rgba(0, 0, 0, 0.06);
    margin-left: -1.7rem;
    transform: rotate(var(--rot));
    transform-origin: bottom center;
    flex: 0 0 auto;
    display: flex;
    flex-direction: column;
    justify-content: space-between;
    padding: 0.45rem 0.6rem;
  }
  .pc:first-child {
    margin-left: 0;
  }
  .pc.red {
    color: var(--card-ink-red);
  }
  @media (prefers-reduced-motion: no-preference) {
    .pc {
      animation: deal 180ms ease both;
    }
  }
  @keyframes deal {
    from {
      opacity: 0;
      transform: translateY(-10px) rotate(calc(var(--rot) - 4deg));
    }
  }
  .corner {
    font-size: 1.4rem;
    font-weight: 700;
    line-height: 1;
    display: flex;
    flex-direction: column;
    align-items: center;
  }
  .corner b {
    font-size: 1.2rem;
  }
  /* standard playing-card convention: bottom index rotated 180° */
  .corner.br {
    align-self: flex-end;
    transform: rotate(180deg);
  }
  .mid {
    position: absolute;
    inset: 0;
    display: grid;
    place-items: center;
    font-size: 3.2rem;
    opacity: 0.9;
  }
  .back {
    width: 100%;
    height: 100%;
    border-radius: calc(var(--radius-card) - 3px);
    background: repeating-linear-gradient(
      45deg,
      color-mix(in srgb, var(--accent) 55%, #101018),
      color-mix(in srgb, var(--accent) 55%, #101018) 5px,
      color-mix(in srgb, var(--accent) 32%, #101018) 5px,
      color-mix(in srgb, var(--accent) 32%, #101018) 10px
    );
    border: 2px solid color-mix(in srgb, var(--accent) 45%, #101018);
  }
  .pc.facedown {
    background: transparent;
    box-shadow: none;
    padding: 0;
  }
</style>

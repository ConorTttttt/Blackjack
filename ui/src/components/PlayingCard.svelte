<script lang="ts">
  import { RANKS, SUITS, RED_SUITS, type Card } from "../lib/types";

  let {
    card = null,
    facedown = false,
    i = 0,
    rot = 0,
  }: { card?: Card | null; facedown?: boolean; i?: number; rot?: number } = $props();

  let red = $derived(card ? RED_SUITS.has(card.suit) : false);
  let rank = $derived(card ? RANKS[card.rank] : "");
  let suit = $derived(card ? SUITS[card.suit] : "");

  /** Where the pips go, as [column, height] in percent, on the standard pattern. */
  const L = 27, C = 50, R = 73;
  const corners = [[L, 12], [R, 12], [L, 88], [R, 88]];
  const sides = [[L, 50], [R, 50]];
  const four = [...corners, [L, 37], [R, 37], [L, 63], [R, 63]];
  const PIPS: Record<string, number[][]> = {
    "2": [[C, 12], [C, 88]],
    "3": [[C, 12], [C, 50], [C, 88]],
    "4": corners,
    "5": [...corners, [C, 50]],
    "6": [...corners, ...sides],
    "7": [...corners, ...sides, [C, 31]],
    "8": [...corners, ...sides, [C, 31], [C, 69]],
    "9": [...four, [C, 50]],
    "10": [...four, [C, 24.5], [C, 75.5]],
  };
</script>

<div class="pc" class:facedown class:red style="--i:{i};--rot:{rot}deg">
  {#if facedown || !card}
    <div class="back"></div>
  {:else}
    <span class="corner tl">{rank}<b>{suit}</b></span>
    {#if PIPS[rank]}
      <span class="pips" aria-hidden="true">
        {#each PIPS[rank] as [x, y], k (k)}
          <i class:down={y > 50} style="left:{x}%;top:{y}%">{suit}</i>
        {/each}
      </span>
    {:else if rank === "A"}
      <span class="ace" aria-hidden="true">{suit}</span>
    {:else}
      <span class="court" aria-hidden="true"><em>{rank}</em><b>{suit}</b></span>
    {/if}
    <span class="corner br" aria-hidden="true">{rank}<b>{suit}</b></span>
  {/if}
</div>

<style>
  .pc {
    --rot: 0deg;
    position: relative;
    width: 5.6rem;
    height: 7.9rem;
    border-radius: 0.5rem;
    background: var(--card-face);
    color: var(--card-ink);
    box-shadow:
      0 6px 14px rgba(0, 0, 0, 0.45),
      inset 0 0 0 1px rgba(0, 0, 0, 0.14);
    margin-left: calc(-1 * var(--overlap, 1.5rem));
    transform: rotate(var(--rot));
    transform-origin: bottom center;
    flex: 0 0 auto;
  }
  .pc:first-child {
    margin-left: 0;
  }
  .pc.red {
    color: var(--card-ink-red);
  }
  /* slid out of the shoe, up at the dealer's left hand */
  @media (prefers-reduced-motion: no-preference) {
    .pc {
      animation: deal 320ms cubic-bezier(0.2, 0.8, 0.3, 1) both;
    }
  }
  @keyframes deal {
    from {
      opacity: 0;
      transform: translate(9rem, -7rem) rotate(28deg);
    }
  }
  .corner {
    position: absolute;
    top: 0.3rem;
    left: 0.3rem;
    width: 1.1rem;
    display: flex;
    flex-direction: column;
    align-items: center;
    font-family: var(--display);
    font-size: 1.2rem;
    font-weight: 800;
    line-height: 0.95;
    letter-spacing: -0.06em;
  }
  .corner b {
    font-size: 0.8rem;
    font-family: var(--sans);
  }
  .corner.br {
    inset: auto 0.3rem 0.3rem auto;
    transform: rotate(180deg);
  }
  .pips {
    position: absolute;
    inset: 0.55rem 1.15rem;
  }
  .pips i {
    position: absolute;
    font-style: normal;
    font-size: 1.12rem;
    line-height: 1;
    transform: translate(-50%, -50%);
  }
  .pips i.down {
    transform: translate(-50%, -50%) rotate(180deg);
  }
  .ace {
    position: absolute;
    inset: 0;
    display: grid;
    place-items: center;
    font-size: 3.6rem;
    line-height: 1;
  }
  .court {
    position: absolute;
    inset: 0.8rem 1.6rem;
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    border: 1px solid currentColor;
    outline: 1px solid #c79a3c;
    outline-offset: 2px;
    background: color-mix(in srgb, #e5bd63 30%, var(--card-face));
  }
  .court em {
    font-family: var(--display);
    font-style: normal;
    font-weight: 700;
    font-size: 2.5rem;
    line-height: 1;
  }
  .court b {
    font-size: 1.5rem;
    line-height: 1;
  }
  .back {
    position: absolute;
    inset: 0;
    border-radius: inherit;
    border: 0.3rem solid var(--card-face);
    background:
      repeating-linear-gradient(45deg, #e3bf6a55 0 1px, transparent 1px 8px),
      repeating-linear-gradient(-45deg, #e3bf6a55 0 1px, transparent 1px 8px),
      #7d1626;
  }
</style>

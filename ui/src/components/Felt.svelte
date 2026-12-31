<script lang="ts">
  /* The table itself: a padded rail around the cloth of the game being played. */
  import type { Snippet } from "svelte";
  import type { GameId } from "../lib/types";

  let { game, children }: { game: GameId; children: Snippet } = $props();
</script>

<div class="rail" data-felt={game}>
  <div class="felt">{@render children()}</div>
</div>

<style>
  .rail {
    --curve: 1.6rem 1.6rem 50% 50% / 1.6rem 1.6rem 7.5rem 7.5rem;
    padding: 1.15rem;
    border-radius: var(--curve);
    background: linear-gradient(#5b3322, #2c150d 45%, #47271a);
    box-shadow:
      var(--shadow),
      inset 0 2px 2px rgba(255, 220, 180, 0.35),
      inset 0 -4px 8px rgba(0, 0, 0, 0.55);
  }
  .felt {
    position: relative;
    isolation: isolate;
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 0.6rem;
    padding: 1.2rem 1rem 2rem;
    border-radius: inherit;
    background: radial-gradient(90% 85% at 50% 30%, var(--felt), var(--felt-deep));
    box-shadow:
      0 0 0 2px #1a0c07,
      inset 0 6px 22px rgba(0, 0, 0, 0.6);
  }
  /* the nap of the cloth */
  .felt::before {
    content: "";
    position: absolute;
    inset: 0;
    z-index: -1;
    border-radius: inherit;
    opacity: 0.2;
    mix-blend-mode: overlay;
    background-image: url("data:image/svg+xml,%3Csvg xmlns='http://www.w3.org/2000/svg' width='180' height='180'%3E%3Cfilter id='n'%3E%3CfeTurbulence type='fractalNoise' baseFrequency='.9' numOctaves='2' stitchTiles='stitch'/%3E%3CfeColorMatrix type='saturate' values='0'/%3E%3C/filter%3E%3Crect width='180' height='180' filter='url(%23n)'/%3E%3C/svg%3E");
  }
  /* the line printed just inside the rail */
  .felt::after {
    content: "";
    position: absolute;
    inset: 0.6rem;
    z-index: -1;
    border-radius: inherit;
    border: 1.5px solid color-mix(in srgb, var(--ink) 45%, transparent);
    pointer-events: none;
  }
  @media (max-width: 760px) {
    .rail {
      --curve: 1.1rem 1.1rem 50% 50% / 1.1rem 1.1rem 2.6rem 2.6rem;
      padding: 0.6rem;
    }
    .felt {
      padding: 1.1rem 0.8rem 1.8rem;
    }
  }
</style>

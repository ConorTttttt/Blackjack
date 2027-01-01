<script lang="ts">
  /* Dragon Tiger, Baccarat and Andar Bahar: back a hand, then watch the cards. */
  import BetRail from "./BetRail.svelte";
  import ChipStack from "./ChipStack.svelte";
  import CoupShell from "./CoupShell.svelte";
  import FeltText from "./FeltText.svelte";
  import Hand from "./Hand.svelte";
  import type { Table } from "../lib/client.svelte";
  import { party } from "../lib/party.svelte";
  import { sideText, winnings, type Card, type CoupGameId, type NamedSide } from "../lib/types";

  type HandsGame = Extract<CoupGameId, "dragon_tiger" | "baccarat" | "andar_bahar">;
  let { table, game }: { table: Table; game: HandsGame } = $props();

  const GAME: Record<HandsGame, { sides: NamedSide[]; title: string; rules: string }> = {
    dragon_tiger: {
      sides: ["dragon", "tie", "tiger"],
      title: "DRAGON TIGER",
      rules: "High card wins, ace low. Dragon and Tiger lose half on a tie.",
    },
    baccarat: {
      sides: ["player", "tie", "banker"],
      title: "BACCARAT",
      rules: "Closest to 9 wins. Player and Banker bets are returned on a tie.",
    },
    andar_bahar: {
      sides: ["andar", "bahar"],
      title: "ANDAR BAHAR",
      rules: "Cards go to Andar and Bahar in turn. The first to match the joker's rank wins.",
    },
  };
  let { sides, title, rules } = $derived(GAME[game]);
  const PAYS: Partial<Record<NamedSide, string>> = {
    tie: "pays 8 to 1",
    banker: "pays 1 to 1, less 5%",
    andar: "pays 1 to 1, less 10%",
  };

  let v = $derived(table.coup);
  let me = $derived(v?.my_seat == null ? null : v.seats[v.my_seat]);
  let hands = $derived(v?.coup?.hands ?? null);

  let staged = $state(20);
  let side = $state<NamedSide | null>(null);

  // The whole coup arrives at once; turn the cards over one at a time, faster
  // when there are many.
  let shown = $state(0);
  let dealt = $derived(
    hands ? hands.first.length + hands.second.length + (hands.joker ? 1 : 0) : 0,
  );
  $effect(() => {
    if (dealt === 0) {
      shown = 0;
      return;
    }
    const still = matchMedia("(prefers-reduced-motion: reduce)").matches;
    const t = setInterval(
      () => {
        shown += 1;
        if (shown >= dealt) clearInterval(t);
      },
      still ? 0 : Math.min(700, 7000 / dealt),
    );
    return () => clearInterval(t);
  });
  let betting = $derived(v?.phase === "betting" && me != null && me.bet == null);
  let over = $derived(v?.phase === "settled" && shown >= dealt);
  let won = $derived(over ? hands?.winner : null);

  /** The cards turned over so far: the joker, then each hand in turn. */
  let table_cards = $derived.by(() => {
    const out = { joker: [] as Card[], first: [] as Card[], second: [] as Card[] };
    if (!hands) return out;
    const order: [Card[], Card][] = hands.joker ? [[out.joker, hands.joker]] : [];
    for (let k = 0; k < Math.max(hands.first.length, hands.second.length); k++) {
      if (k < hands.first.length) order.push([out.first, hands.first[k]]);
      if (k < hands.second.length) order.push([out.second, hands.second[k]]);
    }
    for (const [pile, card] of order.slice(0, shown)) pile.push(card);
    return out;
  });
</script>

{#snippet hand(which: "first" | "second", name: NamedSide)}
  <div class="spot" class:won={won === name}>
    <Hand
      label={sideText(name)}
      cards={table_cards[which]}
      total={over ? (hands?.[`${which}_total`] ?? null) : null}
      pile={game === "andar_bahar"}
    />
  </div>
{/snippet}

<CoupShell
  {table}
  {game}
  {over}
  {betting}
  playing="Dealing"
  result={won === "tie" ? "Tie" : won ? `${sideText(won)} wins` : ""}
>
  {#snippet top()}
    <div class="hands">
      {@render hand("first", sides[0])}
      {#if game === "andar_bahar"}
        <div class="joker"><Hand label="Joker" cards={table_cards.joker} total={null} plain /></div>
      {/if}
      {@render hand("second", sides[sides.length - 1])}
    </div>
  {/snippet}

  {#snippet board()}
    <!-- The spots to bet on, with everybody's chips on them. -->
    <div class="spots" class:two={sides.length === 2} role="group" aria-label="What to bet on">
      {#each sides as s (s)}
        <button
          type="button"
          class="zone"
          class:picked={betting && side === s}
          class:won={won === s}
          aria-pressed={betting ? side === s : undefined}
          disabled={!betting}
          onclick={() => (side = s)}
        >
          <strong>{sideText(s)}</strong>
          <span class="pays">{PAYS[s] ?? "pays 1 to 1"}</span>
          <span class="stacks">
            {#if betting && side === s && staged >= 1}
              <ChipStack amount={staged} label="wins {winnings(s, staged)}" ghost />
            {/if}
            {#each v?.seats ?? [] as seat, i (i)}
              {#each seat.stakes.filter((x) => x.on === s) as stake (s)}
                <ChipStack
                  amount={stake.amount}
                  label={i === v?.my_seat ? "You" : party.nameOf(seat.player)}
                />
              {/each}
            {/each}
          </span>
        </button>
      {/each}
    </div>
    <FeltText {title} {rules} />
  {/snippet}

  {#snippet bets({ busy, closes, place })}
    <BetRail
      bind:amount={staged}
      action={side ? `Bet on ${sideText(side)}` : "Pick a spot"}
      ready={!busy && side != null}
      {closes}
      onBet={() => place([{ on: side!, amount: staged }])}
    />
  {/snippet}
</CoupShell>

<style>
  .spots {
    display: grid;
    grid-template-columns: minmax(0, 1fr) minmax(0, 0.8fr) minmax(0, 1fr);
    gap: 0.6rem;
    width: min(100%, 50rem);
  }
  .zone {
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 0.1rem;
    min-height: 9.4rem;
    padding: 0.6rem 0.4rem;
    border: 2px solid color-mix(in srgb, var(--ink) 60%, transparent);
    border-radius: 0.6rem;
    background: rgba(0, 0, 0, 0.12);
    color: var(--ink);
  }
  .zone strong {
    font-family: var(--display);
    font-size: 1.5rem;
    line-height: 1.2;
  }
  .zone:disabled {
    opacity: 1;
    cursor: default;
  }
  .zone:not(:disabled):hover,
  .zone.picked {
    background: rgba(255, 240, 200, 0.16);
  }
  .zone.picked,
  .zone.won {
    border-color: var(--ink);
    box-shadow: 0 0 0 2px var(--ink);
  }
  .zone.won {
    background: color-mix(in srgb, var(--ink) 30%, transparent);
  }
  .pays {
    color: var(--text-dim);
    font-size: 0.78rem;
    font-weight: 500;
  }
  .stacks {
    display: flex;
    flex-wrap: wrap;
    align-items: flex-end;
    justify-content: center;
    gap: 0.3rem 0.6rem;
    margin-top: auto;
  }
  .hands {
    display: flex;
    flex-wrap: wrap;
    justify-content: center;
    gap: 0.5rem 3rem;
  }
  .spot {
    min-width: 15rem;
    padding: 0.4rem 0.8rem;
    border-radius: var(--radius);
    border: 1px solid transparent;
  }
  .spot.won {
    border-color: var(--ink);
    background: rgba(0, 0, 0, 0.18);
  }
  .spots.two {
    grid-template-columns: repeat(2, minmax(0, 1fr));
    width: min(100%, 36rem);
  }
  @media (max-width: 760px) {
    .hands {
      flex-wrap: nowrap;
      gap: 0;
      zoom: 0.66;
    }
    .spot {
      min-width: 0;
      /* two hands of three cards, side by side */
      --overlap: 2.4rem;
      padding: 0.3rem;
    }
    .spots:not(.two) {
      grid-template-columns: repeat(3, minmax(0, 1fr));
      gap: 0.35rem;
    }
    .zone {
      padding: 0.5rem 0.15rem;
    }
    .pays {
      font-size: 0.72rem;
    }
    /* whose bet it is, on a line of its own */
    .zone :global(.amount) {
      max-width: 6.2rem;
      white-space: normal;
      border-radius: 0.6rem;
      font-size: 0.68rem;
    }
    .zone strong {
      font-size: 1.15rem;
    }
  }
  /* the joker goes above the piles where there is no room between them */
  @media (max-width: 900px) {
    .hands:has(.joker) {
      flex-wrap: wrap;
    }
    .joker {
      order: -1;
      flex-basis: 100%;
    }
  }
</style>

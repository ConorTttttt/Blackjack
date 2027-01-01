<script lang="ts">
  /* Three Card Poker: ante up, see your cards, then play or fold. */
  import ChipRail from "./ChipRail.svelte";
  import CoupShell from "./CoupShell.svelte";
  import FeltText from "./FeltText.svelte";
  import PlayingCard from "./PlayingCard.svelte";
  import SpotChips from "./SpotChips.svelte";
  import type { Table } from "../lib/client.svelte";
  import { toB64 } from "../lib/hash";
  import { party } from "../lib/party.svelte";
  import { onSpot, Purse } from "../lib/purse.svelte";
  import { POKER_HAND_TEXT, RANKS, sideText, type Card, type CoupSeatView, type Side } from "../lib/types";

  let { table }: { table: Table } = $props();

  let v = $derived(table.coup);
  let me = $derived(v?.my_seat == null ? null : v.seats[v.my_seat]);
  let dealer = $derived(v?.coup?.showdown ?? null);
  let others = $derived((v?.seats ?? []).filter((_, i) => i !== v?.my_seat));

  // The dealer's cards arrive together; turn them over one at a time.
  // (Each poll brings a new `dealer`, so go by whether there is one.)
  let dealerSpot: HTMLElement;
  let shown = $state(0);
  let revealed = $derived(dealer != null);
  $effect(() => {
    shown = 0;
    if (!revealed) return;
    const still = matchMedia("(prefers-reduced-motion: reduce)").matches;
    // On a phone the dealer may be out of sight by now; go up to watch.
    dealerSpot.scrollIntoView({ behavior: still ? "auto" : "smooth", block: "nearest" });
    const t = setInterval(
      () => {
        shown += 1;
        if (shown >= 3) clearInterval(t);
      },
      still ? 0 : 700,
    );
    return () => clearInterval(t);
  });
  let betting = $derived(v?.phase === "betting" && me != null && me.bet == null);
  let over = $derived(v?.phase === "settled" && (shown >= 3 || !v.coup));

  const purse = new Purse();
  let mine = $derived(me?.stakes.length ? me.stakes : betting ? purse.stakes : []);
  let theirs = $derived(others.flatMap((s) => s.stakes));
  let ante = $derived(onSpot(mine, "ante"));
  const spots: { on: Side; note: string }[] = [
    { on: "ante", note: "Beat the dealer" },
    { on: "pair_plus", note: "Get a pair or better" },
  ];

  function handName(s: CoupSeatView): string {
    const name = s.hand ? POKER_HAND_TEXT[s.hand] : "";
    return s.played === false ? `${name} · folded` : name;
  }
  let result = $derived.by(() => {
    if (!dealer) return "";
    if (!dealer.qualifies) return "Dealer has less than a queen: antes win";
    const { cards, hand } = dealer;
    if (hand !== "high_card") return `Dealer has: ${POKER_HAND_TEXT[hand].toLowerCase()}`;
    const top = cards.some((c) => c.rank === 0) ? 0 : Math.max(...cards.map((c) => c.rank));
    return `Dealer has ${RANKS[top]} high`;
  });
</script>

{#snippet hand(cards: Card[] | null, up = 3)}
  <div class="cards">
    {#each [0, 1, 2] as i (i)}
      {#if cards && i < up}
        <PlayingCard card={cards[i]} {i} rot={(i - 1) * 3} />
      {:else if v?.phase !== "waiting" && v?.phase !== "betting" && v?.phase !== "shuffling"}
        <PlayingCard facedown {i} rot={(i - 1) * 3} />
      {:else}
        <span class="slot"></span>
      {/if}
    {/each}
  </div>
{/snippet}

<CoupShell {table} game="three_card_poker" {over} {betting} playing="The dealer turns over" {result}>
  {#snippet top()}
    <div class="hand dealer" bind:this={dealerSpot}>
      <span class="tag">Dealer</span>
      {@render hand(dealer?.cards ?? null, shown)}
    </div>
  {/snippet}

  {#snippet board()}
    <div class="mine">
      {#if me}
        <div class="hand" class:folded={me.played === false}>
          {@render hand(me.cards)}
          <span class="tag">{handName(me) || "Your cards"}</span>
        </div>
      {/if}
      <div class="spots" role="group" aria-label="What to bet on">
        {#each spots as s (s.on)}
          {@const own = onSpot(mine, s.on)}
          {@const rest = onSpot(theirs, s.on)}
          <button
            type="button"
            class="zone"
            disabled={!betting}
            aria-label="{sideText(s.on)}{own ? `, you have ${own} on it` : ''}{rest ? `, others have ${rest}` : ''}"
            onclick={() => purse.put(s.on)}
          >
            <strong>{sideText(s.on)}</strong>
            <span class="note">{s.note}</span>
            <SpotChips {own} {rest} />
          </button>
        {/each}
        <div class="zone" aria-label="Play{me?.played ? `, you have ${ante} on it` : ''}">
          <strong>Play</strong>
          <span class="note">The ante again, to stay in</span>
          <SpotChips own={me?.played ? ante : 0} rest={0} />
        </div>
      </div>
    </div>
    {#if others.some((s) => s.cards)}
      <div class="others">
        {#each others.filter((s) => s.cards) as s (toB64(s.player))}
          <div class="hand small" class:folded={s.played === false}>
            {@render hand(s.cards)}
            <span class="tag">{party.nameOf(s.player)} · {handName(s)}</span>
          </div>
        {/each}
      </div>
    {/if}
    <FeltText
      title="THREE CARD POKER"
      rules="The dealer needs a queen or better to play. A straight beats a flush. Run out of time and your hand is played with Q-6-4 or better, otherwise folded."
    />
  {/snippet}

  {#snippet bets({ busy, closes, place })}
    <ChipRail
      {purse}
      {busy}
      {closes}
      {place}
      ready={ante > 0}
      prompt={purse.total ? "Put a chip on Ante too" : "Click Ante to bet"}
    />
  {/snippet}

  {#snippet decide({ busy, closes, choose })}
    <div class="row">
      <button class="play" type="button" disabled={busy} onclick={() => choose(true)}>
        Play for {ante} more
      </button>
      <button type="button" disabled={busy} onclick={() => choose(false)}>Fold</button>
      {#if closes}<span class="note">{closes} to decide</span>{/if}
    </div>
  {/snippet}
</CoupShell>

<style>
  .hand {
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 0.4rem;
  }
  .dealer {
    /* clear of the header, which stays put */
    scroll-margin: 8rem 0 7rem;
  }
  .small {
    zoom: 0.62;
  }
  .small .tag {
    font-size: 1.35rem;
  }
  .folded .cards {
    opacity: 0.4;
  }
  .cards {
    /* cards overlap by themselves; leave the first where it is */
    display: flex;
    min-height: 8.2rem;
    align-items: center;
  }
  .slot {
    width: 5.6rem;
    height: 7.9rem;
    margin: 0 0.15rem;
    border: 1.5px dashed var(--border);
    border-radius: 0.5rem;
  }
  .tag {
    color: var(--ink);
    font-family: var(--display);
    font-size: 1.2rem;
    font-weight: 700;
  }
  .mine {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    justify-content: center;
    gap: 1rem 2rem;
    width: 100%;
  }
  .spots {
    display: grid;
    grid-template-columns: repeat(3, minmax(0, 1fr));
    gap: 0.6rem;
    width: min(100%, 32rem);
  }
  .zone {
    --chip-at: end center;
    --chip-pad: 0 0 0.5rem;
    position: relative;
    display: flex;
    flex-direction: column;
    align-items: center;
    min-height: 8.2rem;
    padding: 0.6rem 0.4rem;
    border: 2px solid color-mix(in srgb, var(--ink) 60%, transparent);
    border-radius: 0.6rem;
    background: rgba(0, 0, 0, 0.12);
    color: var(--ink);
    text-align: center;
  }
  .zone:disabled {
    opacity: 1;
    cursor: default;
  }
  button.zone:not(:disabled):hover {
    background: rgba(255, 240, 200, 0.16);
  }
  .zone strong {
    font-family: var(--display);
    font-size: 1.3rem;
    line-height: 1.2;
  }
  .note {
    color: var(--text-dim);
    font-size: 0.78rem;
    font-weight: 500;
  }
  .others {
    display: flex;
    flex-wrap: wrap;
    justify-content: center;
    gap: 0.6rem 1.4rem;
  }
  .row {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    justify-content: center;
    gap: 0.8rem;
  }
  .row button {
    padding: 0.7rem 1.4rem;
    font-size: 1.05rem;
  }
  @media (max-width: 760px) {
    .zone {
      min-height: 9.4rem;
    }
  }
</style>

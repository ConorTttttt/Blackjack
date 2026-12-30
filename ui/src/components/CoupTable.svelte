<script lang="ts">
  /* Dragon Tiger and Baccarat: back a hand (or a tie), then watch the cards. */
  import BetRail from "./BetRail.svelte";
  import ChipStack from "./ChipStack.svelte";
  import DealerAway from "./DealerAway.svelte";
  import Felt from "./Felt.svelte";
  import FeltText from "./FeltText.svelte";
  import Hand from "./Hand.svelte";
  import type { Table } from "../lib/client.svelte";
  import { shortHash } from "../lib/hash";
  import {
    COUP_OUTCOME_TEXT,
    SIDE_TEXT,
    winnings,
    type Card,
    type CoupSeatView,
    type Side,
  } from "../lib/types";

  let { table }: { table: Table } = $props();

  let v = $derived(table.coup);
  let me = $derived(v?.my_seat == null ? null : v.seats[v.my_seat]);
  let sides = $derived<Side[]>(
    table.game === "dragon_tiger" ? ["dragon", "tie", "tiger"] : ["player", "tie", "banker"],
  );
  const rules = {
    dragon_tiger: "High card wins, ace low. Dragon and Tiger lose half on a tie.",
    baccarat: "Closest to 9 wins. Player and Banker bets are returned on a tie.",
  };
  const pays = (s: Side) =>
    s === "tie" ? "pays 8 to 1" : s === "banker" ? "pays 1 to 1, less 5%" : "pays 1 to 1";

  let staged = $state(20);
  let side = $state<Side | null>(null);
  let busy = $state(false);

  let now = $state(Date.now());
  $effect(() => {
    const t = setInterval(() => (now = Date.now()), 1000);
    return () => clearInterval(t);
  });
  /** m:ss until `at`, or null if there is no such deadline */
  function left(at: number | null | undefined): string | null {
    if (at == null) return null;
    const s = Math.max(0, Math.ceil((at - now) / 1000));
    return `${Math.floor(s / 60)}:${String(s % 60).padStart(2, "0")}`;
  }

  // The whole coup arrives at once; turn the cards over one at a time.
  const CARD_MS = matchMedia("(prefers-reduced-motion: reduce)").matches ? 0 : 700;
  let shown = $state(0);
  let dealt = $derived(v?.coup ? v.coup.first.length + v.coup.second.length : 0);
  $effect(() => {
    if (dealt === 0) {
      shown = 0;
      return;
    }
    const t = setInterval(() => {
      shown += 1;
      if (shown >= dealt) clearInterval(t);
    }, CARD_MS);
    return () => clearInterval(t);
  });
  let betting = $derived(v?.phase === "betting" && me != null && me.bet == null);
  let over = $derived(v?.phase === "settled" && shown >= dealt);

  /** The cards of one hand turned over so far: two rounds alternate, then thirds. */
  function visible(which: "first" | "second"): Card[] {
    const coup = v?.coup;
    if (!coup) return [];
    const order: ("first" | "second")[] = [];
    for (let k = 0; k < 3; k++) {
      if (k < coup.first.length) order.push("first");
      if (k < coup.second.length) order.push("second");
    }
    return coup[which].slice(0, order.slice(0, shown).filter((h) => h === which).length);
  }
  let first = $derived(visible("first"));
  let second = $derived(visible("second"));

  let hint = $derived.by(() => {
    switch (v?.phase) {
      case "betting":
        return me?.bet != null ? "Waiting for the other bets" : "Place your bet";
      case "shuffling":
        return "Shuffling together";
      case "settled":
        if (!over) return "Dealing";
        if (!v.coup) return "The dealer quit";
        return v.coup.winner === "tie" ? "Tie" : `${SIDE_TEXT[v.coup.winner]} wins`;
      case "disputed":
        return "The records disagree";
      default:
        return "Waiting for the dealer to seal a deck";
    }
  });

  function seatNote(s: CoupSeatView): string {
    if (s.bet == null || !s.side) return v?.phase === "betting" ? "no bet yet" : "sitting out";
    const wager = `${s.bet} on ${SIDE_TEXT[s.side]}`;
    return over && s.outcome ? `${wager} · ${COUP_OUTCOME_TEXT[s.outcome]}` : wager;
  }

  async function guard(fn: () => Promise<unknown>) {
    if (busy) return;
    busy = true;
    try {
      await fn();
    } catch {
      /* surfaced via table.lastError */
    } finally {
      busy = false;
    }
  }
</script>

{#snippet delta(n: number)}
  <span class="mono delta" class:win={n > 0} class:lose={n < 0}>{n >= 0 ? "+" : ""}{n}</span>
{/snippet}

{#if table.game !== "blackjack"}
<Felt game={table.game}>
  <div class="hands">
    <div class="spot" class:won={over && v?.coup?.winner === sides[0]}>
      <Hand
        label={SIDE_TEXT[sides[0]]}
        cards={first}
        total={over ? (v?.coup?.first_total ?? null) : null}
      />
    </div>
    <div class="spot" class:won={over && v?.coup?.winner === sides[2]}>
      <Hand
        label={SIDE_TEXT[sides[2]]}
        cards={second}
        total={over ? (v?.coup?.second_total ?? null) : null}
      />
    </div>
  </div>

  <div class="mid" aria-live="polite">
    <span
      class="sign"
      class:accent={v?.phase === "betting"}
      class:danger={v?.phase === "disputed"}
      class:ok={over}
    >
      {hint}
    </span>
    {#if over && v?.coup}
      <span class="pill ok" title="Everyone set the shuffle; the full deck was revealed and audited">
        ✓ provably fair
      </span>
    {/if}
  </div>

  <!-- The spots to bet on, with everybody's chips on them. -->
  <div class="spots" role="group" aria-label="What to bet on">
    {#each sides as s (s)}
      <button
        type="button"
        class="zone"
        class:tie={s === "tie"}
        class:picked={betting && side === s}
        class:won={over && v?.coup?.winner === s}
        aria-pressed={betting ? side === s : undefined}
        disabled={!betting}
        onclick={() => (side = s)}
      >
        <strong>{SIDE_TEXT[s]}</strong>
        <span class="pays">{pays(s)}</span>
        <span class="stacks">
          {#if betting && side === s && staged >= 1}
            <ChipStack amount={staged} label="wins {winnings(s, staged)}" ghost />
          {/if}
          {#each v?.seats ?? [] as seat, i (i)}
            {#if seat.bet != null && seat.side === s}
              <ChipStack amount={seat.bet} label={i === v?.my_seat ? "You" : shortHash(seat.player)} />
            {/if}
          {/each}
        </span>
      </button>
    {/each}
  </div>

  <FeltText title={table.game === "baccarat" ? "BACCARAT" : "DRAGON TIGER"} rules={rules[table.game]} />

  <div class="seats">
    {#each v?.seats ?? [] as s, i (i)}
      <div class="seat" class:me={i === v?.my_seat} class:out={s.bet == null}>
        <strong>{i === v?.my_seat ? "You" : shortHash(s.player)}</strong>
        <span class="note">
          {seatNote(s)}
          {#if over && s.delta != null}{@render delta(s.delta)}{/if}
        </span>
      </div>
    {/each}
  </div>
</Felt>
{/if}

<div class="dock panel">
  {#if betting}
    <BetRail
      bind:amount={staged}
      action={side ? `Bet on ${SIDE_TEXT[side]}` : "Pick a spot"}
      ready={!busy && side != null}
      closes={left(v?.betting_closes)}
      onBet={() => guard(() => table.placeBet(staged, side!))}
    />
  {:else if over || v?.phase === "disputed"}
    <div class="row wrap">
      {#if v?.phase === "disputed"}
        <p class="note grow">
          Your records contradict the dealer's: a seed opened in time was left out.
          Nothing has been settled.
        </p>
      {:else if me?.outcome}
        <strong>{COUP_OUTCOME_TEXT[me.outcome]}</strong>
        {@render delta(me.delta ?? 0)}
      {:else}
        <span class="note">You sat this round out.</span>
      {/if}
      <button class="play next" type="button" onclick={() => table.nextRound()}>Next round</button>
    </div>
  {:else if v?.can_claim}
    <div class="row wrap">
      <p class="note grow">The dealer ran out of time. Every bet is paid as if it had won.</p>
      <button
        class="play"
        type="button"
        disabled={busy}
        onclick={() => guard(() => table.claimDefault())}
      >
        Collect
      </button>
    </div>
  {:else}
    <p class="note">
      {hint}…
      {#if left(v?.dealer_deadline)}(the dealer has {left(v?.dealer_deadline)}){/if}
    </p>
  {/if}

  <DealerAway {table} />
  {#if table.pending}
    <p class="note pending">{table.pending}</p>
  {/if}
  {#if table.lastError}
    <p class="note"><span class="pill danger">{table.lastError}</span></p>
  {/if}
</div>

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
  .sign {
    padding: 0.25rem 1rem;
    border: 1px solid var(--ink);
    border-radius: var(--radius-badge);
    background: rgba(0, 0, 0, 0.45);
    font-weight: 600;
  }
  .sign.accent,
  .sign.ok {
    background: var(--ink);
    color: #211503;
  }
  .sign.danger {
    border-color: var(--danger);
    color: var(--danger);
  }
  .mid {
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 0.5rem;
  }
  .seats {
    display: flex;
    flex-wrap: wrap;
    justify-content: center;
    gap: 0.6rem 1rem;
  }
  .seat {
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 0.2rem;
    padding: 0.5rem 0.8rem;
    border-radius: var(--radius);
    border: 1px solid var(--border);
  }
  .seat.me {
    border-color: var(--ink);
  }
  .seat.out {
    opacity: 0.5;
  }
  /* always in reach, however tall the table is */
  .dock {
    position: sticky;
    bottom: 0.6rem;
    z-index: 5;
    box-shadow: var(--shadow);
    margin-top: 1rem;
    display: flex;
    flex-direction: column;
    gap: 0.6rem;
  }
  .row.wrap {
    flex-wrap: wrap;
    gap: 0.5rem;
  }
  .note {
    color: var(--text-dim);
    font-size: 0.9rem;
    margin: 0;
  }
  .note.pending {
    color: var(--accent-2);
  }
  .delta {
    font-weight: 700;
    font-variant-numeric: tabular-nums;
  }
  .delta.win {
    color: var(--ok);
  }
  .delta.lose {
    color: var(--danger);
  }
  .next {
    margin-left: auto;
  }
  @media (max-width: 760px) {
    .hands {
      flex-wrap: nowrap;
      gap: 0;
      zoom: 0.72;
    }
    .spot {
      min-width: 0;
      padding: 0.3rem;
    }
    .spots {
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
</style>

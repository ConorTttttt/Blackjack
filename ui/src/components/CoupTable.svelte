<script lang="ts">
  /* Dragon Tiger and Baccarat: back a hand (or a tie), then watch the cards. */
  import DealerAway from "./DealerAway.svelte";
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
    dragon_tiger: "High card wins, ace low · Tie pays 8 : 1 · Dragon and Tiger lose half on a tie",
    baccarat: "Closest to 9 wins · Tie pays 8 : 1 · Banker pays 1 : 1 less 5% · Ties push",
  };

  let staged = $state(20);
  let side = $state<Side | null>(null);
  let busy = $state(false);
  const chips = [10, 25, 50, 100];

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

<div class="felt panel">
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
      class="pill"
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

  {#if table.game !== "blackjack"}<div class="rules">{rules[table.game]}</div>{/if}
</div>

<div class="dock panel">
  {#if v?.phase === "betting" && me && me.bet == null}
    <div class="sides" role="group" aria-label="What to bet on">
      {#each sides as s (s)}
        <button
          type="button"
          class="side"
          class:primary={side === s}
          aria-pressed={side === s}
          onclick={() => (side = s)}
        >
          <strong>{SIDE_TEXT[s]}</strong>
          <span>wins {staged >= 1 ? winnings(s, staged) : 0}</span>
        </button>
      {/each}
    </div>
    <div class="row wrap">
      <div class="field" style="max-width:8rem">
        <span class="field-label">Bet</span>
        <input type="number" min="1" step="1" bind:value={staged} />
      </div>
      {#each chips as c (c)}
        <button class="tiny" type="button" onclick={() => (staged += c)}>+{c}</button>
      {/each}
      <button class="tiny ghost" type="button" onclick={() => (staged = 0)}>clear</button>
      <button
        class="play"
        type="button"
        disabled={busy || !side || !Number.isInteger(staged) || staged < 1}
        onclick={() => guard(() => table.placeBet(staged, side!))}
      >
        {side ? `Bet on ${SIDE_TEXT[side]}` : "Pick a side"}
      </button>
      {#if left(v.betting_closes)}
        <span class="note">betting closes in {left(v.betting_closes)}</span>
      {/if}
    </div>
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
  .felt {
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 1.4rem;
    padding: 2rem 1rem 1rem;
    border: 1px solid var(--border-strong);
    background:
      radial-gradient(
        720px 320px at 50% 34%,
        color-mix(in srgb, var(--accent) 18%, transparent),
        transparent 72%
      ),
      color-mix(in srgb, var(--bg-elev) 60%, var(--panel));
    box-shadow:
      var(--shadow),
      inset 0 1px 0 color-mix(in srgb, var(--text) 7%, transparent);
  }
  .hands {
    display: flex;
    flex-wrap: wrap;
    justify-content: center;
    gap: 1rem 3rem;
  }
  .spot {
    min-width: 16rem;
    padding: 0.8rem;
    border-radius: var(--radius);
    border: 1px solid transparent;
  }
  .spot.won {
    border-color: var(--ok);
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
    border-color: color-mix(in srgb, var(--accent) 45%, transparent);
  }
  .seat.out {
    opacity: 0.5;
  }
  .rules {
    text-align: center;
    font-size: 0.78rem;
    color: var(--text-dim);
  }
  .dock {
    margin-top: 1rem;
    display: flex;
    flex-direction: column;
    gap: 0.6rem;
  }
  .sides {
    display: grid;
    grid-template-columns: repeat(3, 1fr);
    gap: 0.5rem;
  }
  .side {
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 0.15rem;
    padding: 0.6rem;
  }
  .side span {
    font-size: 0.8rem;
    font-variant-numeric: tabular-nums;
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
</style>

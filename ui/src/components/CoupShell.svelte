<script lang="ts">
  /* What every game in the coup DNA has in common: what is going on, who sits
   * here, and the panel with the buttons. The game draws the rest. */
  import type { Snippet } from "svelte";
  import DealerAway from "./DealerAway.svelte";
  import Felt from "./Felt.svelte";
  import type { Table } from "../lib/client.svelte";
  import { party } from "../lib/party.svelte";
  import {
    COUP_OUTCOME_TEXT,
    sideText,
    type CoupGameId,
    type CoupSeatView,
    type Stake,
  } from "../lib/types";

  /** What the betting controls need from here. */
  type Bets = { busy: boolean; closes: string | null; place: (stakes: Stake[]) => void };

  type Decide = { busy: boolean; closes: string | null; choose: (play: boolean) => void };

  let {
    table,
    game,
    over,
    betting,
    result,
    playing,
    top,
    board,
    bets,
    decide,
  }: {
    table: Table;
    game: CoupGameId;
    /** settled, and everyone has been shown how */
    over: boolean;
    betting: boolean;
    /** what came up */
    result: string;
    /** what to call showing it */
    playing: string;
    /** what decides the round */
    top: Snippet;
    /** where the chips go */
    board: Snippet;
    bets: Snippet<[Bets]>;
    /** poker: play or fold */
    decide?: Snippet<[Decide]>;
  } = $props();

  let v = $derived(table.coup);
  let me = $derived(v?.my_seat == null ? null : v.seats[v.my_seat]);
  let busy = $state(false);

  // The credits must not give the result away before the table does. Leaving the
  // table view counts as having seen it.
  $effect(() => {
    table.shown = over;
    if (over) table.scheduleRefresh();
    return () => (table.shown = true);
  });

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

  let deciding = $derived(
    v?.phase === "deciding" && me?.cards != null && me.played == null && (v.decide_by == null || now < v.decide_by),
  );

  let hint = $derived.by(() => {
    switch (v?.phase) {
      case "deciding":
        return deciding ? "Play or fold?" : "Waiting for the others to decide";
      case "betting":
        return me?.bet != null ? "Waiting for the other bets" : "Place your bet";
      case "shuffling":
        return "Shuffling together";
      case "settled":
        if (!over) return playing;
        return v.coup ? result : "The dealer quit";
      case "disputed":
        return "The records disagree";
      default:
        return "Waiting for the dealer to seal a deck";
    }
  });

  function seatNote(s: CoupSeatView): string {
    if (s.bet == null) return v?.phase === "betting" ? "no bet yet" : "sitting out";
    const where = s.stakes.length > 2 ? `${s.stakes.length} spots` : s.stakes.map((x) => sideText(x.on)).join(" and ");
    const wager = `${s.bet} on ${where}`;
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

<Felt {game}>
  {@render top()}

  <div class="mid" aria-live="polite">
    <span
      class="sign"
      class:accent={v?.phase === "betting" || deciding}
      class:danger={v?.phase === "disputed"}
      class:ok={over}
    >
      {hint}
    </span>
    {#if over && v?.coup && !table.practising}
      <span class="pill ok" title="Everyone set the shuffle; the full deck was revealed and audited">
        ✓ provably fair
      </span>
    {/if}
  </div>

  {@render board()}

  <div class="seats">
    {#each v?.seats ?? [] as s, i (i)}
      <div class="seat" class:me={i === v?.my_seat} class:out={s.bet == null}>
        <strong>{i === v?.my_seat ? "You" : party.nameOf(s.player)}</strong>
        <span class="note">
          {seatNote(s)}
          {#if over && s.delta != null}{@render delta(s.delta)}{/if}
        </span>
      </div>
    {/each}
  </div>
</Felt>

<div class="dock panel">
  {#if betting}
    {@render bets({
      busy,
      closes: left(v?.betting_closes),
      place: (stakes) => void guard(() => table.placeBet(stakes)),
    })}
  {:else if deciding && decide}
    {@render decide({
      busy,
      closes: left(v?.decide_by),
      choose: (play) => void guard(() => table.decide(play)),
    })}
  {:else if over || v?.phase === "disputed"}
    <div class="row wrap">
      {#if v?.phase === "disputed"}
        <p class="note grow">
          Your records contradict the dealer's: a seed opened in time was left out.
          Nothing has been settled, and this table is finished.
        </p>
      {:else if me?.outcome}
        <strong>{COUP_OUTCOME_TEXT[me.outcome]}</strong>
        {@render delta(me.delta ?? 0)}
      {:else}
        <span class="note">You sat this round out.</span>
      {/if}
      <button class="ghost next" type="button" onclick={() => table.leaveTable()}>Leave table</button>
      {#if v?.phase !== "disputed"}
        <button class="play" type="button" onclick={() => table.nextRound()}>Next round</button>
      {/if}
    </div>
  {:else if v?.can_claim}
    <div class="row wrap">
      <p class="note grow">The dealer ran out of time. Everyone is paid the most their bet could have won.</p>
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
</style>

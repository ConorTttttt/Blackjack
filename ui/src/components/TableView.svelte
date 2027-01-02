<script lang="ts">
  import BetRail from "./BetRail.svelte";
  import ChipStack from "./ChipStack.svelte";
  import DealerAway from "./DealerAway.svelte";
  import Felt from "./Felt.svelte";
  import FeltText from "./FeltText.svelte";
  import Hand from "./Hand.svelte";
  import type { Table } from "../lib/client.svelte";
  import { party } from "../lib/party.svelte";
  import { OUTCOME_TEXT, type SeatView } from "../lib/types";

  let { table }: { table: Table } = $props();

  let v = $derived(table.view);
  let me = $derived(v?.my_seat == null ? null : v.seats[v.my_seat]);
  let deciding = $derived(v?.phase === "playing" && me?.status === "deciding");
  let betting = $derived(v?.phase === "betting" && me != null && me.bet == null);
  let othersPlaying = $derived(
    v?.seats.filter((s) => s !== me && s.status === "deciding").length ?? 0,
  );

  let staged = $state(20);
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

  let hint = $derived.by(() => {
    switch (v?.phase) {
      case "betting":
        return me?.bet != null ? "Waiting for the other bets" : "Place your bet";
      case "shuffling":
        return "Shuffling together";
      case "playing":
        if (deciding) return "Your move";
        if (me?.status === "card") return "Dealing your card";
        return othersPlaying > 0 ? "Others are still playing" : "Dealer plays";
      case "settled":
        return "Round settled";
      case "disputed":
        return "The records disagree";
      default:
        return "Waiting for the dealer to seal a deck";
    }
  });

  function seatNote(s: SeatView): string {
    if (s.outcome) return OUTCOME_TEXT[s.outcome];
    if (s.bet == null) return v?.phase === "betting" ? "no bet yet" : "sitting out";
    const wager = `bet ${s.doubled ? s.bet * 2 : s.bet}`;
    if (s.timed_out) return `${wager} · timed out`;
    const time = left(s.deadline);
    return time ? `${wager} · ${time}` : wager;
  }

  /** Seats follow the curve of the table: the middle ones sit lowest. */
  function sag(i: number): number {
    const mid = ((v?.seats.length ?? 1) - 1) / 2;
    return mid === 0 ? 0 : 1 - Math.abs(i - mid) / mid;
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

<Felt game="blackjack">
  <Hand label="Dealer" cards={v?.dealer_cards ?? []} holeDown={v?.phase === "playing" && v.hole_down} />

  <div class="mid">
    <span
      class="sign"
      class:accent={deciding || v?.phase === "betting"}
      class:danger={v?.phase === "disputed"}
      class:ok={v?.phase === "settled"}
    >
      {hint}
    </span>
    {#if v?.shoe_revealed}
      <span class="pill ok" title="Everyone set the shuffle; the full deck was revealed and audited">
        ✓ provably fair
      </span>
    {/if}
  </div>

  <FeltText title="BLACKJACK PAYS 3 TO 2" rules="Dealer stands on all 17s. No insurance." />

  <div class="seats">
    {#each v?.seats ?? [] as s, i (i)}
      <div class="seat" class:me={i === v?.my_seat} class:out={s.bet == null && !(betting && i === v?.my_seat)} style="--sag:{sag(i)}">
        <Hand
          label={i === v?.my_seat ? "You" : party.nameOf(s.player)}
          cards={s.cards}
          small={(v?.seats.length ?? 0) > 2 && i !== v?.my_seat}
        />
        <span class="circle">
          {#if s.bet != null}
            <ChipStack amount={s.doubled ? s.bet * 2 : s.bet} />
          {:else if betting && i === v?.my_seat && staged >= 1}
            <ChipStack amount={staged} ghost />
          {/if}
        </span>
        <span class="note">
          {seatNote(s)}
          {#if s.delta != null}
            <span class="mono delta" class:win={s.delta > 0} class:lose={s.delta < 0}>
              {s.delta >= 0 ? "+" : ""}{s.delta}
            </span>
          {/if}
        </span>
      </div>
    {/each}
  </div>

</Felt>

<div class="dock panel">
  {#if betting}
    <BetRail
      bind:amount={staged}
      action="Place bet"
      ready={!busy}
      closes={left(v?.betting_closes)}
      onBet={() => guard(() => table.placeBet(staged))}
    />
  {:else if deciding}
    <div class="row wrap moves">
      <button
        class="play"
        type="button"
        disabled={busy}
        onclick={() => guard(() => table.move("hit"))}>Hit</button
      >
      <button type="button" disabled={busy} onclick={() => guard(() => table.move("stand"))}
        >Stand</button
      >
      <button
        type="button"
        disabled={busy || me?.cards.length !== 2}
        title="Double is only available on your first two cards"
        onclick={() => guard(() => table.move("double"))}>Double</button
      >
      {#if left(me?.deadline)}
        <span class="note">you stand automatically in {left(me?.deadline)}</span>
      {/if}
    </div>
  {:else if v?.phase === "settled" || v?.phase === "disputed"}
    <div class="row wrap settled">
      {#if v.phase === "disputed"}
        <p class="note grow">
          Your records contradict the dealer's: something done in time was left out.
          Nothing has been settled, and this table is finished.
        </p>
      {:else if me?.outcome}
        <strong>{OUTCOME_TEXT[me.outcome]}</strong>
        <span class="mono delta" class:win={(me.delta ?? 0) > 0} class:lose={(me.delta ?? 0) < 0}>
          {(me.delta ?? 0) >= 0 ? "+" : ""}{me.delta}
        </span>
      {:else}
        <span class="note">You sat this round out.</span>
      {/if}
      <button class="ghost grow-0" type="button" onclick={() => table.leaveTable()}>Leave table</button>
      {#if v.phase !== "disputed"}
        <button class="play" type="button" onclick={() => table.nextRound()}>Next round</button>
      {/if}
    </div>
  {:else if v?.can_claim}
    <div class="row wrap">
      <p class="note grow">The dealer ran out of time. Every bet on the table gets paid.</p>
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
  .settled strong {
    font-size: 1.05rem;
  }
  .settled .win,
  .delta.win {
    color: var(--ok);
  }
  .settled .lose,
  .delta.lose {
    color: var(--danger);
  }
  .delta {
    font-weight: 700;
    font-variant-numeric: tabular-nums;
  }
  .grow-0 {
    margin-left: auto;
  }
  .moves {
    justify-content: center;
  }
  .moves button {
    min-width: 7rem;
    padding: 0.7rem 1.2rem;
    font-size: 1.05rem;
  }
  .seats {
    display: flex;
    align-items: flex-end;
    flex-wrap: wrap;
    justify-content: center;
    gap: 0.6rem 1.4rem;
  }
  .seat {
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 0.4rem;
    padding: 0.5rem 0.7rem;
    border-radius: var(--radius);
    border: 1px solid transparent;
  }
  .seat.me {
    border-color: var(--border);
    background: rgba(0, 0, 0, 0.14);
  }
  /* the betting spot in front of each seat */
  .circle {
    display: grid;
    place-items: center;
    width: 4.7rem;
    height: 4.7rem;
    border: 2px solid color-mix(in srgb, var(--ink) 65%, transparent);
    border-radius: 50%;
  }
  .seat.out {
    opacity: 0.5;
  }
  @media (min-width: 761px) {
    .seat {
      transform: translateY(calc(var(--sag) * 1.4rem));
    }
  }
  @media (max-width: 760px) {
    .moves button {
      min-width: 0;
      flex: 1;
    }
  }
</style>

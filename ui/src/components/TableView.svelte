<script lang="ts">
  import DealerAway from "./DealerAway.svelte";
  import Hand from "./Hand.svelte";
  import type { Table } from "../lib/client.svelte";
  import { shortHash } from "../lib/hash";
  import { OUTCOME_TEXT, type SeatView } from "../lib/types";

  let { table }: { table: Table } = $props();

  let v = $derived(table.view);
  let me = $derived(v?.my_seat == null ? null : v.seats[v.my_seat]);
  let deciding = $derived(v?.phase === "playing" && me?.status === "deciding");
  let othersPlaying = $derived(
    v?.seats.filter((s) => s !== me && s.status === "deciding").length ?? 0,
  );

  let staged = $state(20);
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

<div class="felt panel">
  <Hand label="Dealer" cards={v?.dealer_cards ?? []} holeDown={v?.phase === "playing" && v.hole_down} />

  <div class="mid">
    <span
      class="pill"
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

  <div class="seats">
    {#each v?.seats ?? [] as s, i (i)}
      <div class="seat" class:me={i === v?.my_seat} class:out={s.bet == null}>
        <Hand
          label={i === v?.my_seat ? "You" : shortHash(s.player)}
          cards={s.cards}
          small={(v?.seats.length ?? 0) > 2 && i !== v?.my_seat}
        />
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

  <div class="rules">Blackjack pays 3 : 2 · Dealer stands on all 17 · Insurance N/A</div>
</div>

<div class="dock panel">
  {#if v?.phase === "betting" && me && me.bet == null}
    <div class="row wrap">
      <div class="field" style="max-width:8rem">
        <span class="field-label">Bet</span>
        <input type="number" min="1" bind:value={staged} />
      </div>
      {#each chips as c (c)}
        <button class="tiny" type="button" onclick={() => (staged += c)}>+{c}</button>
      {/each}
      <button class="tiny ghost" type="button" onclick={() => (staged = 0)}>clear</button>
      <button
        class="play"
        type="button"
        disabled={busy || staged < 1}
        onclick={() => guard(() => table.placeBet(staged))}
      >
        Place bet
      </button>
      {#if left(v.betting_closes)}
        <span class="note">betting closes in {left(v.betting_closes)}</span>
      {/if}
    </div>
  {:else if deciding}
    <div class="row wrap">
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
      <span class="note">you stand automatically in {left(me?.deadline)}</span>
    </div>
  {:else if v?.phase === "settled" || v?.phase === "disputed"}
    <div class="row wrap settled">
      {#if v.phase === "disputed"}
        <p class="note grow">
          Your records contradict the dealer's: something done in time was left out.
          Nothing has been settled.
        </p>
      {:else if me?.outcome}
        <strong>{OUTCOME_TEXT[me.outcome]}</strong>
        <span class="mono delta" class:win={(me.delta ?? 0) > 0} class:lose={(me.delta ?? 0) < 0}>
          {(me.delta ?? 0) >= 0 ? "+" : ""}{me.delta}
        </span>
      {:else}
        <span class="note">You sat this round out.</span>
      {/if}
      <button class="play grow-0" type="button" onclick={() => table.nextRound()}>
        Next round
      </button>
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
  .felt {
    position: relative;
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 1.6rem;
    padding: 2.4rem 1rem 3rem;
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
  .mid {
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 0.5rem;
  }
  /* fixed, out of the active card area */
  .rules {
    position: absolute;
    left: 0;
    right: 0;
    bottom: 0.9rem;
    text-align: center;
    font-size: 0.72rem;
    text-transform: uppercase;
    letter-spacing: 0.14em;
    color: color-mix(in srgb, var(--text) 42%, transparent);
    pointer-events: none;
  }
  .dock {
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
  .seats {
    display: flex;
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
    border-color: color-mix(in srgb, var(--accent) 45%, transparent);
  }
  .seat.out {
    opacity: 0.5;
  }
</style>

<script lang="ts">
  import Hand from "./Hand.svelte";
  import type { Table } from "../lib/client.svelte";
  import { derivePhase, OUTCOME_TEXT, PHASE_HINT, type TablePhase } from "../lib/types";

  let {
    table,
    onBecomeHouse,
    dev = false,
  }: { table: Table; onBecomeHouse?: () => void; dev?: boolean } = $props();

  let v = $derived(table.view);
  let phase = $derived<TablePhase>(derivePhase(v));

  let canDouble = $derived(phase === "player_turn" && (v?.player_cards.length ?? 0) === 2);
  let holeDown = $derived(
    !!v && v.bet_amount != null && !v.hole_revealed && (v.dealer_cards.length ?? 0) >= 1,
  );

  let staged = $state(20);
  let claimSent = $state(false);
  let busy = $state(false);

  const chips = [10, 25, 50, 100];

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

  $effect(() => {
    // reset the per-hand confirm latch when a new round/hand starts
    if (phase === "betting" || phase === "waiting_for_shoe") claimSent = false;
  });
</script>

<div class="felt panel">
  <Hand label="Dealer" cards={v?.dealer_cards ?? []} {holeDown} />

  <div class="mid">
    <span
      class="pill"
      class:accent={phase === "player_turn" || phase === "betting"}
      class:danger={phase === "dispute"}
      class:ok={phase === "settled"}
    >
      {PHASE_HINT[phase]}
    </span>
    {#if v?.shoe_revealed}
      <span class="pill ok" title="Both seats set the shuffle; the full shoe was revealed and audited">✓ provably fair</span>
    {/if}
  </div>

  <Hand label="You" cards={v?.player_cards ?? []} />

  <div class="rules">Blackjack pays 3 : 2 · Dealer stands on all 17 · Insurance N/A</div>
</div>

<div class="dock panel">
  {#if v?.commit_is_mine}
    <div class="row wrap">
      <span class="pill accent">you're the dealer</span>
      <p class="note grow">
        You sealed the shoe for round {table.round}. One agent can't also bet or
        act — play from the <em>other</em> window, or run the house loop from here
        (below), then start the next hand.
      </p>
      <button type="button" onclick={() => table.nextRound()}>Next hand</button>
    </div>
  {:else if phase === "waiting_for_shoe"}
    <div class="row wrap">
      <p class="note grow">
        No dealer at this table yet. Someone has to deal — in the packaged app the
        house does it automatically; in the dev loop, run the house from the other
        window.
      </p>
      {#if onBecomeHouse}
        <button type="button" onclick={onBecomeHouse}>Deal from this window</button>
      {/if}
    </div>
  {:else if phase === "betting"}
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
    </div>
  {:else if phase === "player_turn"}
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
        disabled={busy || !canDouble}
        title={canDouble ? "" : "Double is only available on your first two cards"}
        onclick={() => guard(() => table.move("double"))}>Double</button
      >
    </div>
  {:else if phase === "awaiting_card" || phase === "dealing" || phase === "dealer_turn"}
    <p class="note">{PHASE_HINT[phase]}…</p>
  {:else if phase === "settling"}
    <div class="row wrap">
      <p class="note grow">
        The house published its result — confirm yours to settle. You verified every
        card and authored every move, so this only settles if the two match.
      </p>
      <button
        class="play"
        type="button"
        disabled={busy || claimSent}
        onclick={() =>
          guard(async () => {
            await table.settleClaim();
            claimSent = true;
          })}
      >
        {claimSent ? "Waiting…" : "Confirm result"}
      </button>
    </div>
  {:else if phase === "dispute"}
    <div class="row wrap">
      <span class="pill danger">Dispute</span>
      <p class="note grow">
        Your result and the house's do not agree — the transcript one side used is
        not the one the other used. Nothing has been settled.
      </p>
    </div>
  {:else if phase === "settled" && v?.settled}
    {@const s = v.settled}
    <div class="row wrap settled">
      <strong
        class:win={s.delta > 0}
        class:lose={s.delta < 0}
        class:push={s.delta === 0}
      >
        {OUTCOME_TEXT[s.outcome]}
      </strong>
      <span class="mono delta" class:win={s.delta > 0} class:lose={s.delta < 0}>
        {s.delta >= 0 ? "+" : ""}{s.delta}
      </span>
      <span class="note">you {s.player_total} · dealer {s.dealer_total}</span>
      <button class="play grow-0" type="button" onclick={() => table.nextRound()}>
        Next hand
      </button>
    </div>
  {/if}

  {#if table.pending}
    <p class="note pending">{table.pending}</p>
  {/if}
  {#if table.lastError}
    <p class="note"><span class="pill danger">{table.lastError}</span></p>
  {/if}
</div>

{#if dev}
  <details class="dev-drawer">
    <summary>dev · dealer controls</summary>
    <div class="body">
      <div class="row wrap">
        <button class="tiny" type="button" onclick={() => guard(() => table.commitShoe())}>
          Commit shoe
        </button>
        <button
          class="tiny"
          type="button"
          onclick={() =>
            guard(async () => {
              for (let i = 0; i < 40; i++) {
                const step = await table.dealerAdvance();
                await table.refresh();
                if (step.step === "idle" || step.step === "waiting_on_player") break;
              }
            })}
        >
          Advance dealer
        </button>
      </div>
      <p class="note">
        Round {table.round}. Manually runs <code>dealer_advance</code> as
        <em>this</em> agent — makes this window the dealer. Only use it if this
        window is meant to be the house. Enabled by <code>?dev</code> in the URL.
      </p>
    </div>
  </details>
{/if}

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
  /* dev controls live in a fixed drawer, out of the table's vertical budget */
  .dev-drawer {
    position: fixed;
    left: 1rem;
    bottom: 1rem;
    z-index: 30;
    max-width: 320px;
    background: color-mix(in srgb, var(--panel) 92%, transparent);
    border: 1px dashed var(--border-strong);
    border-radius: var(--radius-sm);
    backdrop-filter: blur(6px);
  }
  .dev-drawer summary {
    cursor: pointer;
    color: var(--text-faint);
    font-size: 0.75rem;
    padding: 0.4rem 0.6rem;
    list-style: none;
  }
  .dev-drawer summary::-webkit-details-marker {
    display: none;
  }
  .dev-drawer .body {
    padding: 0 0.6rem 0.6rem;
    display: flex;
    flex-direction: column;
    gap: 0.5rem;
  }
</style>

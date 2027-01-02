<script lang="ts">
  /* Texas Hold'em: everybody plays, and nobody deals. */
  import ChipStack from "./ChipStack.svelte";
  import Felt from "./Felt.svelte";
  import FeltText from "./FeltText.svelte";
  import PlayingCard from "./PlayingCard.svelte";
  import type { Table } from "../lib/client.svelte";
  import { party } from "../lib/party.svelte";
  import { HOLDEM_HAND_TEXT, type HoldemAction, type HoldemSeatView } from "../lib/types";

  let { table }: { table: Table } = $props();

  let v = $derived(table.holdem);
  let me = $derived(v?.my_seat == null ? null : v.seats[v.my_seat]);
  /** Everybody else, from my left round, as they would sit. */
  let others = $derived.by(() => {
    if (!v) return [];
    const from = v.my_seat ?? 0;
    const n = v.seats.length;
    return Array.from({ length: n - 1 }, (_, i) => (from + 1 + i) % n);
  });
  let over = $derived(v?.phase === "settled");
  let myTurn = $derived(v?.options != null);
  let busted = $derived(me?.stack === 0 && !me.in_hand);
  /** a practice table: the others are computer players */
  let practising = $derived(table.practising);
  /** nobody left to play against */
  let won = $derived(over && v != null && v.seats.filter((s) => s.stack > 0).length === 1);

  let now = $state(Date.now());
  $effect(() => {
    const t = setInterval(() => (now = Date.now()), 500);
    return () => clearInterval(t);
  });
  let left = $derived(v?.deadline == null ? null : Math.max(0, Math.ceil((v.deadline - now) / 1000)));

  /** No more hands here. Others may play on without me, but computer players do not. */
  let ended = $derived(won || (practising && over && me?.stack === 0));

  // The next hand starts by itself, once this one has been looked at.
  const PAUSE_SECS = 8;
  let overAt = $state<number | null>(null);
  $effect(() => {
    if (over) overAt ??= Date.now();
    else overAt = null;
  });
  let nextIn = $derived(
    overAt == null ? PAUSE_SECS : Math.max(0, PAUSE_SECS - Math.floor((now - overAt) / 1000)),
  );
  $effect(() => {
    if (over && nextIn === 0 && !ended) table.nextRound();
  });

  function newGame() {
    const bots = (v?.seats.length ?? 2) - 1;
    void table.practise("holdem", bots).catch((e) => (table.lastError = String(e?.message ?? e)));
  }

  let busy = $state(false);
  async function act(action: HoldemAction) {
    if (busy) return;
    busy = true;
    try {
      await table.bet(action);
    } catch {
      /* surfaced via table.lastError */
    } finally {
      busy = false;
    }
  }

  // The amount to raise to. Each turn starts from the least allowed.
  let range = $derived(v?.options?.raise_to ?? null);
  let low = $derived(range?.[0] ?? 0);
  let high = $derived(range?.[1] ?? 0);
  let raise = $state(0);
  $effect(() => {
    raise = low;
  });
  let amount = $derived(Math.min(high, Math.max(low, Math.round(raise || 0))));
  let bets = $derived(v ? Math.max(...v.seats.map((s) => s.bet)) : 0);
  /** Raise by a share of what the pot would be after calling. */
  const potRaise = (share: number) => bets + Math.round(((v?.pot ?? 0) + (v?.options?.call ?? 0)) * share);
  let quick = $derived(
    [
      { name: "Half pot", to: potRaise(0.5) },
      { name: "Pot", to: potRaise(1) },
      { name: "All in", to: high },
    ].filter((q) => q.to >= low && q.to <= high),
  );

  /** Without a name, the end of the key is enough to tell six players apart. */
  const short = (s: HoldemSeatView) => s.name ?? party.nameOf(s.player, (key) => key.slice(-4));
  const nameOf = (i: number) => (i === v?.my_seat ? "You" : short(v!.seats[i]));

  let hint = $derived.by(() => {
    if (!v) return "Sitting down";
    const waitingFor = v.seats.filter((s) => s.owing && s !== me).map(short);
    const who = waitingFor.length ? `Waiting for ${waitingFor.join(" and ")}` : null;
    switch (v.phase) {
      case "waiting":
        return me?.in_hand ? "Waiting for the others" : "Between hands";
      case "shuffling":
        return who ? `Everyone shuffles. ${who}` : "Shuffling together";
      case "dealing":
        return who ?? "Turning cards over";
      case "showdown":
        return "Showdown";
      case "betting":
        return myTurn ? "Your turn" : v.to_act === v.my_seat ? "Betting" : `${nameOf(v.to_act ?? 0)} to act`;
      case "settled": {
        const gone = v.seats.flatMap((s, i) => (s.quit ? [nameOf(i)] : []));
        if (gone.length) return `${gone.join(" and ")} left the hand and paid for it`;
        const winners = v.seats.flatMap((s, i) => ((s.delta ?? 0) > 0 ? [i] : []));
        if (winners.length === 0) return "The pot is split";
        const hand = v.seats[winners[0]].hand;
        const names = winners.map(nameOf).join(" and ");
        const verb = winners.length > 1 || winners[0] === v.my_seat ? "win" : "wins";
        return `${names} ${verb}${hand ? ` with a ${HOLDEM_HAND_TEXT[hand].toLowerCase()}` : ""}`.replace(
          / with a (three|four|two)/,
          " with $1",
        );
      }
    }
  });

  function note(s: HoldemSeatView, i: number): string {
    if (s.quit) return "left";
    if (!s.in_hand) return s.stack === 0 && v?.phase !== "waiting" ? "out of chips" : "sitting out";
    if (s.folded) return "folded";
    if (s.hand) return HOLDEM_HAND_TEXT[s.hand];
    if (v?.to_act === i) return "deciding";
    if (s.stack === 0 && !over && v?.phase !== "waiting") return "all in";
    return "";
  }
  let dealt = $derived(v != null && v.phase !== "waiting" && v.phase !== "shuffling");
</script>

{#snippet delta(n: number | null)}
  {#if over && n != null}
    <span class="mono delta" class:win={n > 0} class:lose={n < 0}>{n > 0 ? "+" : ""}{n}</span>
  {/if}
{/snippet}

{#snippet cards(s: HoldemSeatView)}
  <div class="cards">
    {#each [0, 1] as i (i)}
      {#if s.cards}
        <PlayingCard card={s.cards[i]} {i} rot={(i - 0.5) * 6} />
      {:else if dealt && s.in_hand && !s.folded}
        <PlayingCard facedown {i} rot={(i - 0.5) * 6} />
      {:else}
        <span class="slot"></span>
      {/if}
    {/each}
  </div>
{/snippet}

{#snippet seat(i: number)}
  {@const s = v!.seats[i]}
  <div class="who">
    <strong>{nameOf(i)}</strong>
    {#if v!.button === i}<span class="button" title="Has the button: acts last" aria-label="has the button">D</span>{/if}
    <span class="stack">{s.stack.toLocaleString()}</span>
    {@render delta(s.delta)}
  </div>
  <span class="note">{note(s, i) || "\u00a0"}</span>
{/snippet}

<Felt game="holdem">
  {#if v}
    <div class="others">
      {#each others as i (i)}
        {@const s = v.seats[i]}
        <div class="seat" class:turn={v.to_act === i} class:out={!s.in_hand || s.folded}>
          <div class="small">{@render cards(s)}</div>
          {@render seat(i)}
          <div class="bet">{#if s.bet > 0 && !over}<ChipStack amount={s.bet} />{/if}</div>
        </div>
      {/each}
    </div>
  {/if}

  <div class="mid" aria-live="polite">
    <span class="sign" class:accent={myTurn || over}>{hint}</span>
    {#if v && v.pot > 0}<span class="pot">Pot {v.pot.toLocaleString()}</span>{/if}
  </div>

  <div class="board" role="group" aria-label="Shared cards">
    {#each [0, 1, 2, 3, 4] as i (i)}
      {#if v?.board[i]}
        <PlayingCard card={v.board[i]} i={i % 3} />
      {:else}
        <span class="slot"></span>
      {/if}
    {/each}
  </div>

  {#if v && me && v.my_seat != null}
    <div class="mine" class:out={me.folded}>
      <div class="bet">{#if me.bet > 0 && !over}<ChipStack amount={me.bet} />{/if}</div>
      <div class="hand">
        {@render cards(me)}
        {@render seat(v.my_seat)}
      </div>
      <div class="bet"></div>
    </div>
  {/if}

  <FeltText
    title="TEXAS HOLD'EM"
    rules={practising
      ? "Blinds 5 and 10. The others are computer players, who do not see your cards."
      : "Blinds 5 and 10. Go missing in the middle of a hand and you lose your bets, plus up to the size of the pot again."}
  />
</Felt>

<div class="dock panel">
  {#if myTurn && v?.options}
    <div class="row">
      <button type="button" disabled={busy} onclick={() => act("fold")}>Fold</button>
      {#if v.options.call > 0}
        <button class="play" type="button" disabled={busy} onclick={() => act("call")}>
          {v.options.call >= (me?.stack ?? 0) ? "All in for" : "Call"} {v.options.call}
        </button>
      {:else}
        <button class="play" type="button" disabled={busy} onclick={() => act("check")}>Check</button>
      {/if}
      {#if range}
        <button type="button" disabled={busy} onclick={() => act({ raise_to: amount })}>
          {amount === high ? "All in:" : bets > 0 ? "Raise to" : "Bet"} {amount}
        </button>
      {/if}
      <button class="ghost" type="button" disabled={busy} onclick={() => table.leaveTable()}>
        {practising ? "Leave table" : "Fold and leave"}
      </button>
      {#if left != null}
        <span class="note" class:hurry={left <= 10}>
          {left}s, then you {v.options.call > 0 ? "fold" : "check"}
        </span>
      {/if}
    </div>
    {#if range && high > low}
      <div class="row">
        <input
          type="range"
          aria-label="Amount to raise to"
          min={low}
          max={high}
          step="5"
          bind:value={raise}
        />
        <input class="amount" type="number" aria-label="Raise to" min={low} max={high} bind:value={raise} />
        {#each quick as q (q.name)}
          <button class="tiny" type="button" onclick={() => (raise = q.to)}>{q.name}</button>
        {/each}
      </div>
    {/if}
  {:else}
    <div class="row">
      <p class="note grow">
        {#if won}
          {me?.stack ? "You have all the chips." : "The game is over."}
        {:else if ended}
          You are out of chips.
        {:else if over}
          Next hand in {nextIn}.
        {:else if busted}
          You are out of chips. You can watch, or leave.
        {:else if table.sittingOut && !me?.in_hand}
          You are sitting out.
        {:else if me?.folded && practising}
          You folded. {hint}…
        {:else if me?.folded}
          You folded. You can leave now without losing anything more.
        {:else}
          {hint}…
          {#if left != null && v?.phase !== "betting"}({left}s left){/if}
        {/if}
      </p>
      {#if practising && ended}
        <button class="play" type="button" onclick={newGame}>New game</button>
      {:else if practising && over}
        <button class="play" type="button" onclick={() => table.nextRound()}>Next hand</button>
      {:else if !practising && !won && !busted && me}
        {#if table.sittingOut}
          <button class="play" type="button" onclick={() => ((table.sittingOut = false), table.scheduleRefresh())}>
            Deal me in
          </button>
        {:else}
          <button type="button" onclick={() => (table.sittingOut = true)}>Sit out next hand</button>
        {/if}
      {/if}
      <button type="button" onclick={() => table.leaveTable()}>
        {!practising && me?.in_hand && !me.folded && dealt && !over ? "Fold and leave" : "Leave table"}
      </button>
    </div>
  {/if}

  {#if table.dealerAway && !v?.i_am_dealer}
    <p class="note" role="status">
      <span class="pill danger">host not answering</span>
      Whoever opened the table has to start the next hand. This one can finish without them.
    </p>
  {/if}
  {#if table.pending}<p class="note">{table.pending}</p>{/if}
  {#if table.lastError}
    <p class="note"><span class="pill danger">{table.lastError}</span></p>
  {/if}
</div>

<style>
  .others {
    display: flex;
    flex-wrap: wrap;
    justify-content: center;
    gap: 0.6rem 1.2rem;
  }
  .seat,
  .hand {
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 0.15rem;
  }
  .seat {
    min-width: 9rem;
    padding: 0.5rem 0.7rem;
    border: 1px solid var(--border);
    border-radius: var(--radius);
  }
  .seat.turn {
    border-color: var(--ink);
    box-shadow: 0 0 0 2px var(--ink);
  }
  .out .cards {
    opacity: 0.45;
  }
  .small {
    zoom: 0.5;
  }
  .cards {
    display: flex;
    align-items: center;
    min-height: 8.2rem;
  }
  .slot {
    flex: none;
    width: 5.6rem;
    height: 7.9rem;
    margin: 0 0.15rem;
    border: 1.5px dashed var(--border);
    border-radius: 0.5rem;
  }
  .who {
    display: flex;
    align-items: center;
    gap: 0.4rem;
  }
  .stack {
    color: var(--ink);
    font-weight: 700;
    font-variant-numeric: tabular-nums;
  }
  .button {
    display: grid;
    place-items: center;
    width: 1.3rem;
    height: 1.3rem;
    border-radius: 50%;
    background: #fbf4e2;
    color: #211503;
    font-size: 0.75rem;
    font-weight: 800;
  }
  .bet {
    display: flex;
    align-items: flex-end;
    justify-content: center;
    min-width: 4rem;
    min-height: 4rem;
  }
  .mine {
    display: flex;
    align-items: center;
    justify-content: center;
    gap: 1rem;
  }
  .board {
    display: flex;
    justify-content: center;
    gap: 0.4rem;
  }
  /* PlayingCard overlaps its neighbours, as in a hand; these lie side by side */
  .board :global(.pc) {
    margin-left: 0;
    margin-right: 0;
  }
  .mid {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    justify-content: center;
    gap: 0.6rem;
  }
  .sign {
    padding: 0.25rem 1rem;
    border: 1px solid var(--ink);
    border-radius: var(--radius-badge);
    background: rgba(0, 0, 0, 0.45);
    font-weight: 600;
    text-align: center;
  }
  .sign.accent {
    background: var(--ink);
    color: #211503;
  }
  .pot {
    color: var(--ink);
    font-family: var(--display);
    font-size: 1.3rem;
    font-weight: 700;
  }
  .note {
    margin: 0;
    color: var(--text-dim);
    font-size: 0.88rem;
  }
  .hurry {
    color: var(--danger);
    font-weight: 700;
  }
  .grow {
    flex: 1 1 12rem;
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
  /* always in reach, however tall the table is */
  .dock {
    position: sticky;
    bottom: 0.6rem;
    z-index: 5;
    display: flex;
    flex-direction: column;
    gap: 0.6rem;
    margin-top: 1rem;
    box-shadow: var(--shadow);
  }
  .row {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 0.6rem;
  }
  input[type="range"] {
    flex: 1 1 10rem;
    padding: 0;
    accent-color: var(--action);
  }
  .amount {
    width: 6rem;
  }
  @media (max-width: 760px) {
    .board {
      zoom: 0.63;
    }
    .small {
      zoom: 0.4;
    }
    .seat {
      min-width: 6.6rem;
      padding: 0.35rem 0.4rem;
    }
    .seat .who {
      gap: 0.25rem;
      font-size: 0.85rem;
    }
    /* the amount says enough */
    .seat .bet {
      min-height: 1.6rem;
    }
    .seat .bet :global(.pile) {
      display: none;
    }
    .others {
      gap: 0.4rem;
    }
    .amount {
      display: none;
    }
    .dock .row {
      gap: 0.4rem;
    }
    .mine {
      gap: 0.2rem;
    }
    .mine .cards {
      zoom: 0.8;
    }
  }
</style>

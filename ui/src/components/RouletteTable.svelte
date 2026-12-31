<script lang="ts">
  /* Roulette: pick a chip, put it on as many spots as you like, then spin. */
  import Chip from "./Chip.svelte";
  import CoupShell from "./CoupShell.svelte";
  import FeltText from "./FeltText.svelte";
  import Wheel from "./Wheel.svelte";
  import type { Table } from "../lib/client.svelte";
  import {
    covers,
    pocketColor,
    sameSide,
    sideText,
    winnerText,
    winnings,
    type Side,
    type Stake,
  } from "../lib/types";

  let { table }: { table: Table } = $props();

  let v = $derived(table.coup);
  let me = $derived(v?.my_seat == null ? null : v.seats[v.my_seat]);
  let pocket = $derived(v?.coup?.pocket ?? null);

  const SPIN_MS = matchMedia("(prefers-reduced-motion: reduce)").matches ? 0 : 4500;
  let landed = $state(false);
  let wheel: HTMLElement;
  $effect(() => {
    landed = false;
    if (pocket == null) return;
    // On a phone the layout fills the screen; go up to watch.
    wheel.scrollIntoView({ behavior: SPIN_MS ? "smooth" : "auto", block: "nearest" });
    const t = setTimeout(() => (landed = true), SPIN_MS);
    return () => clearTimeout(t);
  });
  let betting = $derived(v?.phase === "betting" && me != null && me.bet == null);
  let over = $derived(v?.phase === "settled" && (landed || !v.coup));

  // ---- the layout. Each spot has a place on the wide cloth and, for phones,
  // one on a tall cloth with the numbers running down it: [column, row, spans].

  type Area = [col: number, row: number, cols: number, rows: number];
  type Spot = { on: Side; label: string; tone?: "red" | "black" | "green"; wide: Area; tall: Area };
  const spots: Spot[] = [
    { on: { straight: 0 }, label: "0", tone: "green", wide: [1, 1, 1, 3], tall: [3, 1, 3, 1] },
  ];
  for (let n = 1; n <= 36; n++) {
    const [street, place] = [Math.floor((n - 1) / 3), (n - 1) % 3];
    spots.push({
      on: { straight: n },
      label: String(n),
      tone: pocketColor(n),
      wide: [street + 2, 3 - place, 1, 1],
      tall: [place + 3, street + 2, 1, 1],
    });
  }
  for (let k = 1; k <= 3; k++) {
    spots.push({ on: { column: k }, label: "2 to 1", wide: [14, 4 - k, 1, 1], tall: [k + 2, 14, 1, 1] });
  }
  for (let k = 1; k <= 3; k++) {
    spots.push({
      on: { dozen: k },
      label: sideText({ dozen: k }),
      wide: [4 * k - 2, 4, 4, 1],
      tall: [2, 4 * k - 2, 1, 4],
    });
  }
  (["low", "even", "red", "black", "odd", "high"] as const).forEach((on, i) =>
    spots.push({
      on,
      label: sideText(on),
      tone: on === "red" || on === "black" ? on : undefined,
      wide: [2 * i + 2, 5, 2, 1],
      tall: [1, 2 * i + 2, 1, 2],
    }),
  );
  const area = ([c, r, cs, rs]: Area) => `${r} / ${c} / span ${rs} / span ${cs}`;

  // ---- the bet

  const chips = [1, 5, 10, 25, 100];
  let chip = $state(10);
  /** every chip put down, in order, so that the last can be taken back */
  let placed = $state<Stake[]>([]);
  const sum = (stakes: Stake[]) => stakes.reduce((n, s) => n + s.amount, 0);
  const onSpot = (stakes: Stake[], on: Side) => sum(stakes.filter((s) => sameSide(s.on, on)));

  /** One stake per spot. */
  let stakes = $derived(
    spots
      .map(({ on }) => ({ on, amount: onSpot(placed, on) }))
      .filter((s) => s.amount > 0),
  );
  let mine = $derived(me?.stakes.length ? me.stakes : betting ? stakes : []);
  let others = $derived((v?.seats ?? []).filter((_, i) => i !== v?.my_seat).flatMap((s) => s.stakes));

  /** The colour of the biggest chip that fits in an amount. */
  const colour = (amount: number) => [100, 50, 25, 10, 5, 1].find((c) => c <= amount) ?? 1;
  const short = (n: number) => (n < 1000 ? String(n) : `${Math.floor(n / 100) / 10}k`);
</script>

<CoupShell
  {table}
  game="roulette"
  {over}
  {betting}
  playing="The ball is running"
  result={pocket == null ? "" : winnerText({ straight: pocket })}
>
  {#snippet top()}
    <div class="wheel" bind:this={wheel}><Wheel {pocket} ms={SPIN_MS} /></div>
  {/snippet}

  {#snippet board()}
    <div class="layout" role="group" aria-label="What to bet on">
      {#each spots as s (s.label + area(s.wide))}
        {@const own = onSpot(mine, s.on)}
        {@const rest = onSpot(others, s.on)}
        <button
          type="button"
          class="cell {s.tone ?? ''}"
          class:number={typeof s.on === "object" && "straight" in s.on}
          class:won={over && pocket != null && covers(s.on, pocket)}
          style="--wide:{area(s.wide)};--tall:{area(s.tall)}"
          disabled={!betting}
          title="{sideText(s.on)}, pays {winnings(s.on, 1)} to 1"
          aria-label="{sideText(s.on)}, pays {winnings(s.on, 1)} to 1{own ? `, you have ${own} on it` : ''}{rest ? `, others have ${rest}` : ''}"
          onclick={() => placed.push({ on: s.on, amount: chip })}
        >
          <span class="label">{s.label}</span>
          {#if rest}<span class="rest">{short(rest)}</span>{/if}
          {#if own}
            <span class="own"><Chip value={colour(own)} text={short(own)} size="1.9rem" /></span>
          {/if}
        </button>
      {/each}
    </div>
    <FeltText
      title="ROULETTE"
      rules="A number pays 35 to 1, a dozen or a column 2 to 1, the rest 1 to 1. Zero loses all but itself."
    />
  {/snippet}

  {#snippet bets({ busy, closes, place })}
    <div class="rail">
      <div class="tray" role="group" aria-label="Chip to place">
        {#each chips as c (c)}
          <button
            class="pick"
            type="button"
            aria-label="Chip of {c}"
            aria-pressed={chip === c}
            onclick={() => (chip = c)}
          >
            <Chip value={c} size="3rem" />
          </button>
        {/each}
      </div>
      <button class="ghost" type="button" disabled={!placed.length} onclick={() => placed.pop()}>
        Undo
      </button>
      <button class="ghost" type="button" disabled={!placed.length} onclick={() => (placed = [])}>
        Clear
      </button>
      <button
        class="play go"
        type="button"
        disabled={busy || !stakes.length}
        onclick={() => place(stakes)}
      >
        {stakes.length ? `Bet ${sum(stakes)}` : "Click the table to bet"}
      </button>
      {#if closes}<span class="note">betting closes in {closes}</span>{/if}
    </div>
  {/snippet}
</CoupShell>

<style>
  .wheel {
    /* clear of the header, which stays put */
    scroll-margin: 8rem 0 7rem;
  }
  .layout {
    display: grid;
    grid-template-columns: repeat(14, minmax(0, 1fr));
    grid-auto-rows: 2.7rem;
    width: min(100%, 52rem);
  }
  .cell {
    position: relative;
    grid-area: var(--wide);
    display: grid;
    place-items: center;
    padding: 0;
    border: 1px solid var(--ink);
    border-radius: 0;
    margin: 0 -1px -1px 0;
    background: transparent;
    color: var(--text);
    font-weight: 700;
  }
  .cell:disabled {
    opacity: 1;
    cursor: default;
  }
  .label {
    font-size: 0.85rem;
    line-height: 1.1;
  }
  .number .label {
    font-family: var(--display);
    font-size: 1.15rem;
  }
  .cell.red {
    background: #b3202e;
  }
  .cell.black {
    background: #191517;
  }
  .cell.green {
    background: #1b8a4f;
  }
  .cell:not(:disabled):hover {
    background-image: linear-gradient(rgba(255, 240, 200, 0.22), rgba(255, 240, 200, 0.22));
  }
  .cell:focus-visible {
    z-index: 2;
  }
  .cell.won {
    z-index: 1;
    box-shadow:
      0 0 0 3px var(--ink),
      0 0 16px var(--ink);
  }
  .own {
    position: absolute;
    inset: 0;
    display: grid;
    place-items: center;
    pointer-events: none;
  }
  /* beside the words, where there are any */
  .cell:not(.number) .own {
    justify-items: end;
    padding-right: 0.35rem;
  }
  /* what the others have here, tucked in the corner */
  .rest {
    position: absolute;
    top: 1px;
    right: 1px;
    z-index: 1;
    padding: 0 0.25rem;
    border-radius: var(--radius-pill);
    background: #fbf4e2;
    color: #211503;
    font-size: 0.62rem;
    line-height: 1.4;
  }
  .rail {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    justify-content: center;
    gap: 0.6rem 1rem;
  }
  .tray {
    display: flex;
    gap: 0.5rem;
    padding: 0.45rem 0.7rem;
    border-radius: var(--radius-pill);
    background: linear-gradient(#2c150d, #47271a);
    box-shadow: inset 0 2px 6px rgba(0, 0, 0, 0.5);
  }
  .pick {
    padding: 0;
    border: 0;
    border-radius: 50%;
    background: none;
    line-height: 0;
    transition: transform var(--t-fast);
  }
  .pick[aria-pressed="true"] {
    transform: translateY(-4px);
    box-shadow: 0 0 0 3px #ecd08a;
  }
  .go {
    padding: 0.7rem 1.4rem;
    font-size: 1.05rem;
  }
  .note {
    color: var(--text-dim);
    font-size: 0.9rem;
  }
  @media (max-width: 760px) {
    .layout {
      grid-template-columns: 1.1fr 0.9fr repeat(3, minmax(0, 1fr));
      grid-auto-rows: 2.4rem;
      width: min(100%, 22rem);
    }
    .cell {
      grid-area: var(--tall);
    }
    .cell:not(.number) .own {
      place-items: end center;
      padding: 0 0 0.2rem;
    }
    .rail {
      gap: 0.5rem;
    }
    .go {
      padding: 0.7rem 0.9rem;
      font-size: 1rem;
    }
  }
</style>

<script lang="ts">
  /* Sic Bo: chips on what three dice will show. */
  import ChipRail from "./ChipRail.svelte";
  import CoupShell from "./CoupShell.svelte";
  import Die from "./Die.svelte";
  import FeltText from "./FeltText.svelte";
  import SpotChips from "./SpotChips.svelte";
  import type { Table } from "../lib/client.svelte";
  import { onSpot, Purse } from "../lib/purse.svelte";
  import { diceCover, sideText, winnings, type Dice, type Side } from "../lib/types";

  let { table }: { table: Table } = $props();

  let v = $derived(table.coup);
  let me = $derived(v?.my_seat == null ? null : v.seats[v.my_seat]);
  let dice = $derived(v?.coup?.dice ?? null);

  const still = matchMedia("(prefers-reduced-motion: reduce)").matches;
  const ROLL_MS = still ? 0 : 2600;
  /** what the dice show at the moment */
  let faces = $state<Dice>([1, 2, 3]);
  let rolling = $state(false);
  let landed = $state(false);
  let tray: HTMLElement;
  /** the same throw arrives anew with each poll; as text it stays equal to itself */
  let thrown = $derived(dice?.join(",") ?? "");
  $effect(() => {
    landed = false;
    if (!thrown) return;
    const result = thrown.split(",").map(Number) as Dice;
    // On a phone the layout fills the screen; go up to watch.
    tray.scrollIntoView({ behavior: still ? "auto" : "smooth", block: "nearest" });
    rolling = !still;
    const any = () => 1 + Math.floor(Math.random() * 6);
    const tumble = setInterval(() => (faces = [any(), any(), any()]), 110);
    const land = setTimeout(() => {
      clearInterval(tumble);
      rolling = false;
      faces = result;
      landed = true;
    }, ROLL_MS);
    return () => {
      clearInterval(tumble);
      clearTimeout(land);
    };
  });
  let betting = $derived(v?.phase === "betting" && me != null && me.bet == null);
  let over = $derived(v?.phase === "settled" && (landed || !v.coup));

  type Spot = { on: Side; dice?: number[]; label?: string; note?: string };
  const upTo = (n: number) => Array.from({ length: n }, (_, i) => i + 1);
  const combos = upTo(6).flatMap((a) => upTo(6).filter((b) => b > a).map((b) => [a, b] as [number, number]));
  const rows: { kind: string; title?: string; spots: Spot[] }[] = [
    {
      kind: "outer",
      spots: [
        { on: "small", label: "Small", note: "4 to 10, no triples · 1 to 1" },
        { on: "any_triple", label: "Any triple", note: "30 to 1" },
        { on: "big", label: "Big", note: "11 to 17, no triples · 1 to 1" },
      ],
    },
    {
      kind: "six half",
      title: "Double · 10 to 1",
      spots: upTo(6).map((n) => ({ on: { double: n }, dice: [n, n] })),
    },
    {
      kind: "six half",
      title: "Triple · 180 to 1",
      spots: upTo(6).map((n) => ({ on: { triple: n }, dice: [n, n, n] })),
    },
    {
      kind: "totals",
      title: "Total of the three dice",
      spots: upTo(14).map((i) => {
        const on = { total: i + 3 };
        return { on, label: String(i + 3), note: `${winnings(on, 1)} to 1` };
      }),
    },
    {
      kind: "combos",
      title: "Both of these · 5 to 1",
      spots: combos.map((combo) => ({ on: { combo }, dice: combo })),
    },
    {
      kind: "six",
      title: "Any one number · 1 to 1 for each die that shows it",
      spots: upTo(6).map((n) => ({ on: { single: n }, dice: [n] })),
    },
  ];

  const purse = new Purse();
  let mine = $derived(me?.stakes.length ? me.stakes : betting ? purse.stakes : []);
  let others = $derived((v?.seats ?? []).filter((_, i) => i !== v?.my_seat).flatMap((s) => s.stakes));
  let sum = $derived(dice ? dice[0] + dice[1] + dice[2] : 0);
</script>

<CoupShell
  {table}
  game="sic_bo"
  {over}
  {betting}
  playing="The dice are rolling"
  result={dice ? `${sideText({ roll: dice })}: total ${sum}` : ""}
>
  {#snippet top()}
    <div class="tray" class:rolling class:idle={!dice} bind:this={tray}>
      {#each faces as face, i (i)}
        <span class="die"><Die value={face} size="4.2rem" /></span>
      {/each}
    </div>
  {/snippet}

  {#snippet board()}
    <div class="layout" role="group" aria-label="What to bet on">
      {#each rows as row (row.title)}
        <div class="block {row.kind}">
          {#if row.title}<span class="title">{row.title}</span>{/if}
          <div class="cells">
            {#each row.spots as s (sideText(s.on))}
              {@const own = onSpot(mine, s.on)}
              {@const rest = onSpot(others, s.on)}
              <button
                type="button"
                class="cell"
                class:won={over && dice && diceCover(s.on, dice)}
                disabled={!betting}
                aria-label="{sideText(s.on)}, pays {winnings(s.on, 1)} to 1{own ? `, you have ${own} on it` : ''}{rest ? `, others have ${rest}` : ''}"
                onclick={() => purse.put(s.on)}
              >
                {#if s.dice}
                  <span class="dice">{#each s.dice as d, i (i)}<Die value={d} size="var(--die)" />{/each}</span>
                {/if}
                {#if s.label}<strong>{s.label}</strong>{/if}
                {#if s.note}<span class="note">{s.note}</span>{/if}
                <SpotChips {own} {rest} />
              </button>
            {/each}
          </div>
        </div>
      {/each}
    </div>
    <FeltText title="SIC BO" rules="Three dice, thrown by the whole table. Put chips on as many spots as you like." />
  {/snippet}

  {#snippet bets({ busy, closes, place })}
    <ChipRail {purse} {busy} {closes} {place} />
  {/snippet}
</CoupShell>

<style>
  .tray {
    display: flex;
    gap: 1.1rem;
    padding: 1.1rem 1.8rem;
    border-radius: var(--radius-pill);
    background: rgba(0, 0, 0, 0.3);
    box-shadow: inset 0 3px 12px rgba(0, 0, 0, 0.55);
    /* clear of the header, which stays put */
    scroll-margin: 8rem 0 7rem;
  }
  .die {
    display: flex;
    transition: transform 250ms;
  }
  .idle .die {
    opacity: 0.55;
  }
  .rolling .die {
    animation: tumble 420ms linear infinite;
  }
  .rolling .die:nth-child(2) {
    animation-duration: 360ms;
    animation-direction: reverse;
  }
  .rolling .die:nth-child(3) {
    animation-duration: 480ms;
  }
  @keyframes tumble {
    50% {
      transform: translateY(-0.7rem) rotate(180deg);
    }
    100% {
      transform: rotate(360deg);
    }
  }
  .layout {
    --die: 1.25rem;
    display: grid;
    grid-template-columns: repeat(2, minmax(0, 1fr));
    gap: 0.6rem 0.9rem;
    width: min(100%, 56rem);
  }
  .block {
    grid-column: 1 / -1;
    min-width: 0;
  }
  .half {
    grid-column: auto;
  }
  .title {
    display: block;
    margin-bottom: 0.2rem;
    color: var(--ink);
    font-size: 0.8rem;
    font-weight: 600;
    text-align: center;
  }
  .cells {
    display: grid;
    grid-template-columns: repeat(var(--across), minmax(0, 1fr));
    padding: 0 1px 1px 0;
  }
  .outer {
    --across: 3;
  }
  .six {
    --across: 6;
  }
  .totals {
    --across: 14;
  }
  .combos {
    --across: 15;
  }
  .cell {
    /* in the corner, so as not to hide what it is on */
    --chip-at: end;
    position: relative;
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: 0.1rem;
    min-height: 3.4rem;
    padding: 0.3rem 0.1rem;
    border: 1px solid var(--ink);
    border-radius: 0;
    margin: 0 -1px -1px 0;
    background: rgba(0, 0, 0, 0.14);
    color: var(--text);
  }
  .cell:disabled {
    opacity: 1;
    cursor: default;
  }
  .cell:not(:disabled):hover {
    background: rgba(255, 240, 200, 0.2);
  }
  .cell:focus-visible {
    z-index: 2;
  }
  .cell.won {
    z-index: 1;
    background: color-mix(in srgb, var(--ink) 34%, transparent);
    box-shadow:
      0 0 0 3px var(--ink),
      0 0 16px var(--ink);
  }
  .cell strong {
    color: var(--ink);
    font-family: var(--display);
    font-size: 1.2rem;
    line-height: 1.1;
  }
  .outer .cell {
    --chip-at: center end;
    --chip-pad: 0 0.5rem 0 0;
    min-height: 4rem;
  }
  .outer strong {
    font-size: 1.5rem;
  }
  .note {
    color: var(--text-dim);
    font-size: 0.72rem;
    font-weight: 500;
  }
  .dice {
    display: flex;
    flex-wrap: wrap;
    justify-content: center;
    gap: 0.15rem;
  }
  .combos .dice {
    flex-direction: column;
    align-items: center;
  }
  @media (max-width: 760px) {
    .half {
      grid-column: 1 / -1;
    }
    .totals {
      --across: 7;
    }
    .combos {
      --across: 5;
    }
    .combos .dice {
      flex-direction: row;
    }
    .layout {
      --die: 1.1rem;
    }
    .outer .cell {
      --chip-at: end center;
      --chip-pad: 0 0 0.2rem;
      justify-content: start;
      min-height: 6.4rem;
    }
    .outer strong {
      font-size: 1.15rem;
    }
    .tray {
      padding: 0.8rem 1.4rem;
    }
  }
</style>

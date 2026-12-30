import { sameSide, type Side, type Stake } from "./types";

const sum = (stakes: Stake[]) => stakes.reduce((n, s) => n + s.amount, 0);

/** What of these stakes is on one spot. */
export const onSpot = (stakes: Stake[], on: Side) => sum(stakes.filter((s) => sameSide(s.on, on)));

/** Chips being laid out on a table before the bet is made. */
export class Purse {
  /** the chip in hand */
  chip = $state(10);
  /** every chip put down, in order, so that the last can be taken back */
  placed = $state<Stake[]>([]);

  /** One stake per spot. */
  stakes = $derived.by(() => {
    const out: Stake[] = [];
    for (const { on, amount } of this.placed) {
      const same = out.find((s) => sameSide(s.on, on));
      if (same) same.amount += amount;
      else out.push({ on, amount });
    }
    return out;
  });
  total = $derived(sum(this.placed));

  put(on: Side) {
    this.placed.push({ on, amount: this.chip });
  }
}

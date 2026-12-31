//! One hand of no-limit Hold'em: blinds, betting, side pots, and the result.
//!
//! This knows nothing of cards until the showdown. It is a pure function of the
//! actions taken, so everybody who replays them agrees where the hand stands.

use serde::{Deserialize, Serialize};

use crate::value::Value;

pub const MIN_PLAYERS: usize = 2;
pub const MAX_PLAYERS: usize = 6;
/// Keeps every sum of chips well inside a `u32`.
pub const MAX_STACK: u32 = 100_000_000;

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Street {
    Preflop,
    Flop,
    Turn,
    River,
}

impl Street {
    /// How many shared cards are face up on this street.
    pub fn board(self) -> usize {
        match self {
            Street::Preflop => 0,
            Street::Flop => 3,
            Street::Turn => 4,
            Street::River => 5,
        }
    }
    fn next(self) -> Option<Street> {
        match self {
            Street::Preflop => Some(Street::Flop),
            Street::Flop => Some(Street::Turn),
            Street::Turn => Some(Street::River),
            Street::River => None,
        }
    }
}

/// Where in the shuffled deck the cards of `seat` are.
pub fn hole_positions(seat: usize) -> [usize; 2] {
    [2 * seat, 2 * seat + 1]
}
/// Where the `i`-th shared card is, at a table of `players`.
pub fn board_position(players: usize, i: usize) -> usize {
    2 * players + i
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Action {
    Fold,
    Check,
    /// Match the bet, or go all in trying.
    Call,
    /// Bet or raise until this street's bet stands at this much.
    RaiseTo(u32),
}

/// What the hand is waiting for.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Next {
    /// This seat has to act.
    Act(usize),
    /// Betting is over on this street: turn up the cards of the next one.
    Deal(Street),
    /// Betting is over for good: show hands.
    Showdown,
    /// Everybody else folded.
    Won(usize),
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub enum IllegalMove {
    BadTable,
    NotYourTurn,
    CannotCheck,
    NothingToCall,
    /// The bet was not raised by enough since this seat last acted.
    MayNotRaise,
    TooSmall,
    NotEnoughChips,
    NotNow,
}

/// What a seat may do on its turn.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub struct Options {
    /// Chips it takes to call; zero means checking is free.
    pub call: u32,
    /// The least and most it may raise to. They are equal when only all in will do.
    pub raise_to: Option<(u32, u32)>,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Seat {
    /// Chips not yet bet.
    pub stack: u32,
    /// Everything put in over the hand.
    pub paid: u32,
    /// What of that was put in on this street.
    pub bet: u32,
    pub folded: bool,
    /// The bet this seat was facing when it last acted on this street.
    faced: Option<u32>,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Hand {
    pub seats: Vec<Seat>,
    pub button: usize,
    pub street: Street,
    pub next: Next,
    /// What a seat has to match to stay in.
    pub bet: u32,
    /// The size of the last full bet or raise, which the next must equal.
    raise: u32,
    big: u32,
}

impl Hand {
    /// Post the blinds. Heads up, the button is the small blind.
    pub fn new(stacks: &[u32], button: usize, small: u32, big: u32) -> Result<Self, IllegalMove> {
        let n = stacks.len();
        let good = (MIN_PLAYERS..=MAX_PLAYERS).contains(&n)
            && button < n
            && (1..=big).contains(&small)
            && big <= MAX_STACK
            && stacks.iter().all(|s| (1..=MAX_STACK).contains(s));
        if !good {
            return Err(IllegalMove::BadTable);
        }
        let seat = |stack: &u32| Seat { stack: *stack, paid: 0, bet: 0, folded: false, faced: None };
        let mut hand = Hand {
            seats: stacks.iter().map(seat).collect(),
            button,
            street: Street::Preflop,
            next: Next::Showdown,
            bet: big,
            raise: big,
            big,
        };
        let first = if n == 2 { button } else { (button + 1) % n };
        let second = (first + 1) % n;
        hand.pay_up_to(first, small);
        hand.pay_up_to(second, big);
        hand.pass_on(second);
        Ok(hand)
    }

    pub fn pot(&self) -> u32 {
        self.seats.iter().map(|s| s.paid).sum()
    }

    /// Seats still in the hand.
    pub fn live(&self) -> impl Iterator<Item = usize> + '_ {
        (0..self.seats.len()).filter(|i| !self.seats[*i].folded)
    }

    /// Seats after `from`, going round to `from` itself.
    fn round_from(&self, from: usize) -> impl Iterator<Item = usize> {
        let n = self.seats.len();
        (1..=n).map(move |i| (from + i) % n)
    }

    fn pay_up_to(&mut self, seat: usize, bet: u32) {
        let s = &mut self.seats[seat];
        let more = bet.saturating_sub(s.bet).min(s.stack);
        s.stack -= more;
        s.bet += more;
        s.paid += more;
    }

    /// What `seat` must match. Once nobody else can bet, no more than the most
    /// that any of them has in.
    fn target(&self, seat: usize) -> (u32, bool) {
        let others = || self.live().filter(|i| *i != seat).map(|i| &self.seats[i]);
        let alone = others().all(|s| s.stack == 0);
        let most = others().map(|s| s.bet).max().unwrap_or(0);
        (if alone { most.min(self.bet) } else { self.bet }, alone)
    }

    fn must_act(&self, seat: usize) -> bool {
        let s = &self.seats[seat];
        let (target, alone) = self.target(seat);
        !s.folded && s.stack > 0 && (s.bet < target || (!alone && s.faced.is_none()))
    }

    fn pass_on(&mut self, from: usize) {
        let mut live = self.live();
        let (first, second) = (live.next(), live.next());
        drop(live);
        self.next = match (first, second) {
            (Some(only), None) => Next::Won(only),
            _ => match self.round_from(from).find(|i| self.must_act(*i)) {
                Some(seat) => Next::Act(seat),
                None => self.street.next().map_or(Next::Showdown, Next::Deal),
            },
        };
    }

    /// What the seat whose turn it is may do.
    pub fn options(&self) -> Option<Options> {
        let Next::Act(seat) = self.next else {
            return None;
        };
        let s = &self.seats[seat];
        let (target, alone) = self.target(seat);
        let most = s.bet + s.stack;
        // A raise too small to count does not let those who acted raise again,
        // though several of them may add up to one that does.
        let reopened = s.faced.map_or(true, |faced| self.bet - faced >= self.raise);
        let may_raise = !alone && reopened && most > self.bet;
        Some(Options {
            call: target.saturating_sub(s.bet).min(s.stack),
            raise_to: may_raise.then(|| ((self.bet + self.raise).min(most), most)),
        })
    }

    /// What a seat that runs out of time does.
    pub fn silent(&self) -> Option<Action> {
        self.options().map(|o| if o.call == 0 { Action::Check } else { Action::Fold })
    }

    pub fn act(&mut self, seat: usize, action: Action) -> Result<(), IllegalMove> {
        let options = self.options().ok_or(IllegalMove::NotNow)?;
        if self.next != Next::Act(seat) {
            return Err(IllegalMove::NotYourTurn);
        }
        match action {
            Action::Fold => self.seats[seat].folded = true,
            Action::Check if options.call > 0 => return Err(IllegalMove::CannotCheck),
            Action::Check => {}
            Action::Call if options.call == 0 => return Err(IllegalMove::NothingToCall),
            Action::Call => self.pay_up_to(seat, self.seats[seat].bet + options.call),
            Action::RaiseTo(to) => {
                let (least, most) = options.raise_to.ok_or(IllegalMove::MayNotRaise)?;
                if to > most {
                    return Err(IllegalMove::NotEnoughChips);
                }
                if to < least {
                    return Err(IllegalMove::TooSmall);
                }
                self.pay_up_to(seat, to);
                self.raise = self.raise.max(to - self.bet);
                self.bet = to;
            }
        }
        self.seats[seat].faced = Some(self.bet);
        self.pass_on(seat);
        Ok(())
    }

    /// The cards of the next street are up: start betting on it.
    pub fn dealt(&mut self) -> Result<(), IllegalMove> {
        let Next::Deal(street) = self.next else {
            return Err(IllegalMove::NotNow);
        };
        self.street = street;
        self.bet = 0;
        self.raise = self.big;
        for s in &mut self.seats {
            s.bet = 0;
            s.faced = None;
        }
        self.pass_on(self.button);
        Ok(())
    }

    /// What each seat takes out of the pot when the rest have folded.
    pub fn uncontested(&self) -> Option<Vec<u32>> {
        let Next::Won(seat) = self.next else {
            return None;
        };
        let mut out = vec![0; self.seats.len()];
        out[seat] = self.pot();
        Some(out)
    }

    /// What each seat takes out at the showdown. A live seat without a value did
    /// not show its hand, and cannot win against one that did.
    pub fn showdown(&self, values: &[Option<Value>]) -> Option<Vec<u32>> {
        if self.next != Next::Showdown || values.len() != self.seats.len() {
            return None;
        }
        let mut levels: Vec<u32> = self.live().map(|i| self.seats[i].paid).collect();
        levels.sort_unstable();
        levels.dedup();
        let mut out = vec![0; self.seats.len()];
        let mut below = 0;
        for (i, level) in levels.iter().enumerate() {
            // Anything folded above the last level goes with it.
            let top = if i + 1 == levels.len() { u32::MAX } else { *level };
            let pot: u32 = self.seats.iter().map(|s| s.paid.min(top) - s.paid.min(below)).sum();
            let entitled: Vec<usize> = self
                .round_from(self.button)
                .filter(|i| !self.seats[*i].folded && self.seats[*i].paid >= *level)
                .collect();
            let best = entitled.iter().filter_map(|i| values[*i]).max();
            let winners: Vec<usize> =
                entitled.into_iter().filter(|i| values[*i] == best).collect();
            split(pot, &winners, &mut out);
            below = *level;
        }
        Some(out)
    }

    /// What each seat gains or loses if `quitters` leave the cards unreadable.
    ///
    /// They lose what they paid, and up to the whole pot again out of what they
    /// had left, so that nobody walks out to spoil a hand they are losing. The
    /// others still in take back what they paid and share the rest. If nobody
    /// is, every bet is returned.
    pub fn abandoned(&self, quitters: &[usize]) -> Vec<i64> {
        let mut out = vec![0; self.seats.len()];
        let stayed: Vec<usize> = self
            .round_from(self.button)
            .filter(|i| !quitters.contains(i) && !self.seats[*i].folded)
            .collect();
        if stayed.is_empty() {
            return out;
        }
        let mut lost = 0;
        for (i, s) in self.seats.iter().enumerate().filter(|(i, _)| !stayed.contains(i)) {
            let fine = if quitters.contains(&i) { s.stack.min(self.pot()) } else { 0 };
            out[i] = -i64::from(s.paid + fine);
            lost += s.paid + fine;
        }
        let mut won = vec![0; self.seats.len()];
        split(lost, &stayed, &mut won);
        for i in stayed {
            out[i] = i64::from(won[i]);
        }
        out
    }

    /// Turn what each seat takes out into what it gained or lost.
    pub fn net(&self, taken: &[u32]) -> Vec<i64> {
        self.seats.iter().zip(taken).map(|(s, t)| i64::from(*t) - i64::from(s.paid)).collect()
    }
}

/// Share out `pot`, with the odd chips going to the first named.
fn split(pot: u32, winners: &[usize], out: &mut [u32]) {
    let n = winners.len() as u32;
    for (i, w) in winners.iter().enumerate() {
        out[*w] += pot / n + u32::from((i as u32) < pot % n);
    }
}

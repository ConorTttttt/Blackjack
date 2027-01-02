//! Hold'em against computer players. The player is always seat 0.

use blackjack_core::deck::shuffle_with_seed;
use blackjack_core::Card;
use holdem_core::hand::{board_position, hole_positions, Action, Hand, Next, MAX_PLAYERS};
use holdem_core::value::{value, Value as Worth};
use serde_json::{json, Value};

use crate::bot::{choose, Chance, Temper};
use crate::{Advance, STARTING_CHIPS};

/// As in the zome.
const SMALL_BLIND: u32 = 5;
pub const BIG_BLIND: u32 = 10;

const ME: usize = 0;

/// How long the others take over things, in ms, so that one can follow the
/// hand. Less once the player is out of it.
const PACE_MS: u64 = 1200;
const QUICK_MS: u64 = 500;

const BOTS: [(&str, Temper); MAX_PLAYERS - 1] = [
    ("Ada", Temper { daring: 0.0, bluffs: 0.08 }),
    ("Bruno", Temper { daring: 0.08, bluffs: 0.2 }),
    ("Cleo", Temper { daring: -0.06, bluffs: 0.03 }),
    ("Dex", Temper { daring: 0.04, bluffs: 0.12 }),
    ("Edie", Temper { daring: -0.02, bluffs: 0.15 }),
];

struct Deal {
    hand: Hand,
    /// Where each of the players in `hand` sits at the table.
    seats: Vec<usize>,
    deck: Vec<Card>,
    at: i64,
    /// What each of them gained or lost, once it is over.
    net: Option<Vec<i64>>,
    /// The chips at each seat of the table, outside the pot.
    stacks: Vec<u32>,
}

impl Deal {
    fn holes(&self, i: usize) -> [Card; 2] {
        hole_positions(i).map(|p| self.deck[p])
    }

    fn board(&self) -> Vec<Card> {
        let shown = self.hand.street.board();
        (0..shown).map(|i| self.deck[board_position(self.seats.len(), i)]).collect()
    }

    fn worth(&self, i: usize) -> Option<Worth> {
        let cards: Vec<Card> = self.board().into_iter().chain(self.holes(i)).collect();
        (cards.len() == 7).then(|| value(&cards))
    }

    /// Hands are laid down if more than one is left at the end.
    fn shown(&self, i: usize) -> bool {
        self.net.is_some() && self.hand.next == Next::Showdown && !self.hand.seats[i].folded
    }

    fn take_stacks(&mut self) {
        for (i, seat) in self.seats.iter().enumerate() {
            self.stacks[*seat] = self.hand.seats[i].stack;
        }
    }

    fn settle(&mut self) -> Result<(), String> {
        let all: Vec<_> = (0..self.seats.len()).map(|i| self.worth(i)).collect();
        let taken = self.hand.uncontested().or_else(|| self.hand.showdown(&all));
        let taken = taken.ok_or("the hand is not over")?;
        for (i, seat) in self.seats.iter().enumerate() {
            self.stacks[*seat] += taken[i];
        }
        self.net = Some(self.hand.net(&taken));
        Ok(())
    }
}

pub struct HoldemTable {
    players: usize,
    /// Rounds are numbered by their place here.
    deals: Vec<Deal>,
    /// When something last happened.
    last: i64,
}

impl HoldemTable {
    pub fn new(bots: usize) -> Result<Self, String> {
        if !(1..=BOTS.len()).contains(&bots) {
            return Err(format!("choose from 1 to {} computer players", BOTS.len()));
        }
        Ok(HoldemTable { players: bots + 1, deals: Vec::new(), last: 0 })
    }

    fn stacks(&self) -> Vec<u32> {
        let fresh = || vec![STARTING_CHIPS as u32; self.players];
        self.deals.last().map_or_else(fresh, |d| d.stacks.clone())
    }

    fn start(&mut self, seed: &[u8; 32], at: i64) -> Result<bool, String> {
        let stacks = self.stacks();
        let seats: Vec<usize> = (0..self.players).filter(|i| stacks[*i] > 0).collect();
        if stacks[ME] == 0 || seats.len() < 2 {
            return Ok(false);
        }
        let had = self.deals.last().map_or(ME, |d| d.seats[d.hand.button]);
        let button = seats.iter().position(|s| *s > had).unwrap_or(0);
        let chips: Vec<u32> = seats.iter().map(|s| stacks[*s]).collect();
        let hand = Hand::new(&chips, button, SMALL_BLIND, BIG_BLIND)
            .map_err(|e| format!("{e:?}"))?;
        let deck = shuffle_with_seed(seed);
        let mut deal = Deal { hand, seats, deck, at, net: None, stacks };
        deal.take_stacks();
        self.deals.push(deal);
        self.last = at;
        Ok(true)
    }

    /// Take the next step that is not the player's, and say whether there was one.
    pub fn advance(&mut self, next: Advance) -> Result<bool, String> {
        let round = next.round as usize;
        if round == self.deals.len() {
            let between = self.deals.last().map_or(true, |d| d.net.is_some());
            return if between && next.deal_me_in { self.start(&next.seed, next.at) } else { Ok(false) };
        }
        let Some(deal) = self.deals.get_mut(round).filter(|d| d.net.is_none()) else {
            return Ok(false);
        };
        let mine = |i: &usize| deal.seats[*i] == ME;
        if matches!(deal.hand.next, Next::Act(i) if mine(&i)) {
            return Ok(false);
        }
        let playing = deal.hand.live().any(|i| mine(&i));
        let pace = if playing { PACE_MS } else { QUICK_MS };
        // Whichever way the clock was moved.
        if next.at.abs_diff(self.last) < pace {
            return Ok(false);
        }
        self.last = next.at;
        match deal.hand.next {
            Next::Act(i) => {
                let options = deal.hand.options().ok_or("nobody is to act")?;
                let temper = BOTS[deal.seats[i] - 1].1;
                let chance = &mut Chance::new(&next.seed);
                let (own, board) = (deal.holes(i), deal.board());
                let action = choose(&deal.hand, options, i, own, &board, temper, chance);
                deal.hand.act(i, action).map_err(|e| format!("{e:?}"))?;
                deal.take_stacks();
            }
            Next::Deal(_) => deal.hand.dealt().map_err(|e| format!("{e:?}"))?,
            Next::Showdown | Next::Won(_) => deal.settle()?,
        }
        Ok(true)
    }

    /// The player's own move.
    pub fn act(&mut self, round: u32, action: Action, at: i64) -> Result<Value, String> {
        let deal = self.deals.get_mut(round as usize).ok_or("this hand has not started")?;
        // Only while in the hand is seat 0 its first player.
        if deal.hand.next != Next::Act(ME) {
            return Err("it is not your turn".into());
        }
        deal.hand.act(ME, action).map_err(|e| format!("you cannot do that: {e:?}"))?;
        deal.take_stacks();
        self.last = at;
        Ok(Value::Null)
    }

    pub fn view(&self, round: u32) -> Value {
        let deal = self.deals.get(round as usize);
        let stacks = deal.map_or_else(|| self.stacks(), |d| d.stacks.clone());
        let next = deal.map(|d| d.hand.next);
        let to_act = deal.and_then(|d| match d.hand.next {
            Next::Act(i) => Some(d.seats[i]),
            _ => None,
        });
        let seat = |at: usize| {
            let name = at.checked_sub(1).map(|bot| BOTS[bot].0);
            let dealt = deal.and_then(|d| Some((d, d.seats.iter().position(|s| *s == at)?)));
            let chips = dealt.map(|(d, i)| &d.hand.seats[i]);
            let seen = dealt.filter(|(d, i)| at == ME || d.shown(*i));
            json!({
                "name": name,
                "stack": stacks[at],
                "bet": chips.map_or(0, |s| s.bet),
                "paid": chips.map_or(0, |s| s.paid),
                "in_hand": dealt.is_some(),
                "folded": chips.is_some_and(|s| s.folded),
                "cards": seen.map(|(d, i)| d.holes(i)),
                "hand": seen.and_then(|(d, i)| d.worth(i)).map(|w| w.0),
                "owing": to_act == Some(at),
                "quit": false,
                "delta": dealt.and_then(|(d, i)| d.net.as_ref().map(|net| net[i])),
            })
        };
        json!({
            "game": "holdem",
            "phase": match next {
                None => "waiting",
                Some(_) if deal.is_some_and(|d| d.net.is_some()) => "settled",
                Some(Next::Act(_)) => "betting",
                Some(Next::Deal(_)) => "dealing",
                Some(Next::Showdown | Next::Won(_)) => "showdown",
            },
            "i_am_dealer": true,
            "my_seat": ME,
            "seats": (0..self.players).map(seat).collect::<Vec<_>>(),
            "button": deal.map(|d| d.seats[d.hand.button]),
            "street": deal.map(|d| d.hand.street),
            "board": deal.map_or_else(Vec::new, Deal::board),
            "pot": deal.map_or(0, |d| d.hand.pot()),
            "to_act": to_act,
            "options": deal.filter(|_| to_act == Some(ME)).and_then(|d| d.hand.options()),
            "deadline": null,
        })
    }

    pub fn summaries(&self) -> Vec<Value> {
        let over = self.deals.iter().enumerate().filter_map(|(n, d)| Some((n, d, d.net.as_ref()?)));
        // No hand starts without the player, who is first in all of them.
        over.map(|(n, d, net)| json!({ "round": n, "delta": net[ME], "settled": true, "at": d.at }))
            .collect()
    }
}

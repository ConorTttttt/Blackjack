use std::collections::BTreeMap;

use blackjack_core::deck::{hand_value, shuffle_with_seed};
use blackjack_core::round::{play, settle_hand, HandResult, Next, PlayerAction, Round};
use blackjack_core::Card;
use serde_json::{json, Value};

use crate::{afford, PlaceBet, STARTING_CHIPS};

const MAX_BET: u32 = 1_000_000;

struct Hand {
    bet: u32,
    at: i64,
    deck: Vec<Card>,
    actions: Vec<PlayerAction>,
}

impl Hand {
    /// Deal what is owed until the round waits for the player, or is over.
    fn round(&self) -> Round {
        let mut dealt: BTreeMap<u16, Card> = BTreeMap::new();
        let mut hole_dealt = false;
        loop {
            let round = play(&dealt, hole_dealt, std::slice::from_ref(&self.actions));
            if round.owed.is_empty() {
                return round;
            }
            for card in &round.owed {
                if card.face_up {
                    dealt.insert(card.seq, self.deck[usize::from(card.seq)]);
                } else {
                    hole_dealt = true;
                }
            }
        }
    }

    fn result(&self) -> Option<HandResult> {
        let round = self.round();
        round.played_out().then(|| settle_hand(&round, 0, self.bet))
    }
}

/// Rounds are numbered by their place here.
#[derive(Default)]
pub struct Blackjack {
    hands: Vec<Hand>,
}

impl Blackjack {
    fn balance(&self) -> i64 {
        let won: i64 = self.hands.iter().filter_map(Hand::result).map(|r| r.delta).sum();
        STARTING_CHIPS + won
    }

    pub fn place_bet(&mut self, bet: PlaceBet) -> Result<Value, String> {
        let amount = bet.amount.ok_or("a bet needs an amount")?;
        if bet.round as usize != self.hands.len() {
            return Err("you cannot bet on this round".into());
        }
        if self.hands.last().is_some_and(|h| h.result().is_none()) {
            return Err("finish the last round first".into());
        }
        if !(1..=MAX_BET).contains(&amount) {
            return Err("bet is out of range".into());
        }
        afford(self.balance(), amount.into())?;
        self.hands.push(Hand {
            bet: amount,
            at: bet.at,
            deck: shuffle_with_seed(&bet.seed),
            actions: Vec::new(),
        });
        Ok(Value::Null)
    }

    pub fn act(&mut self, round: u32, action: PlayerAction) -> Result<Value, String> {
        let balance = self.balance();
        let hand = self.hands.get_mut(round as usize).ok_or("you have no hand in this round")?;
        if hand.round().hands[0].next != Next::Decide {
            return Err("there is nothing to decide".into());
        }
        if action == PlayerAction::Double {
            afford(balance, i64::from(hand.bet) * 2)?;
        }
        hand.actions.push(action);
        Ok(Value::Null)
    }

    pub fn view(&self, round: u32) -> Value {
        let Some(hand) = self.hands.get(round as usize) else {
            return view("betting", seat(None, None, None), &[], false);
        };
        let r = hand.round();
        let result = hand.result();
        let phase = if result.is_some() { "settled" } else { "playing" };
        let hole_down = r.dealer.len() < 2;
        view(phase, seat(Some(hand.bet), Some(&r), result), &r.dealer, hole_down)
    }

    pub fn summaries(&self) -> Vec<Value> {
        let summary = |(round, hand): (usize, &Hand)| {
            let result = hand.result();
            json!({
                "round": round,
                "bet": hand.bet,
                "outcome": result.map(|r| r.outcome),
                "delta": result.map(|r| r.delta),
                "settled": result.is_some(),
                "disputed": false,
                "at": hand.at,
            })
        };
        self.hands.iter().enumerate().map(summary).collect()
    }
}

fn seat(bet: Option<u32>, round: Option<&Round>, result: Option<HandResult>) -> Value {
    let hand = round.map(|r| &r.hands[0]);
    json!({
        "bet": bet,
        "cards": hand.map_or(&[][..], |h| &h.cards),
        "doubled": hand.is_some_and(|h| h.doubled),
        "status": match hand.map(|h| h.next) {
            None => "out",
            Some(Next::Card) => "card",
            Some(Next::Decide) => "deciding",
            Some(Next::Done) => "done",
        },
        "step": hand.map_or(0, |h| h.used),
        "timed_out": false,
        "deadline": null,
        "outcome": result.map(|r| r.outcome),
        "delta": result.map(|r| r.delta),
    })
}

fn view(phase: &str, seat: Value, dealer: &[Card], hole_down: bool) -> Value {
    json!({
        "phase": phase,
        "i_am_dealer": false,
        "my_seat": 0,
        "seats": [seat],
        "dealer_cards": dealer,
        "hole_down": hole_down,
        "dealer_total": hand_value(dealer).total,
        "shoe_revealed": false,
        "betting_closes": null,
        "dealer_deadline": null,
        "can_claim": false,
    })
}

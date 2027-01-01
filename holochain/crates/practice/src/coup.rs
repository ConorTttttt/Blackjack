use blackjack_core::deck::shuffle_with_seed;
use blackjack_core::Card;
use coup_core::{check_stakes, deal, needed, poker, settle, total, BetResult, Coup, Game, Stake};
use serde_json::{json, Value};

use crate::{afford, PlaceBet, STARTING_CHIPS};

struct Bet {
    stakes: Vec<Stake>,
    at: i64,
    deck: Vec<Card>,
    /// Poker: what the player chose.
    played: Option<bool>,
}

pub struct CoupTable {
    game: Game,
    /// Rounds are numbered by their place here.
    bets: Vec<Bet>,
}

impl CoupTable {
    pub fn new(game: Game) -> Self {
        CoupTable { game, bets: Vec::new() }
    }

    fn balance(&self) -> i64 {
        let won: i64 = self.bets.iter().filter_map(|b| self.judge(b)).map(|(_, r)| r.delta).sum();
        STARTING_CHIPS + won
    }

    /// The player's own cards, dealt before any others.
    fn own(&self, bet: &Bet) -> Option<[Card; 3]> {
        bet.deck[..self.game.own_cards()].try_into().ok()
    }

    /// What the round came to, unless the player still has to choose.
    fn judge(&self, bet: &Bet) -> Option<(Coup, BetResult)> {
        let coup = deal(self.game, &bet.deck[self.game.own_cards()..]);
        let result = match (&coup, self.own(bet)) {
            (Coup::Showdown(dealer), Some(own)) => match bet.played? {
                true => {
                    poker::showdown(&bet.stakes, poker::value(&own), poker::value(&dealer.cards))
                }
                false => poker::fold(&bet.stakes),
            },
            _ => settle(self.game, coup.winner()?, &bet.stakes),
        };
        Some((coup, result))
    }

    pub fn place_bet(&mut self, bet: PlaceBet) -> Result<Value, String> {
        let stakes = bet.stakes.ok_or("a bet needs at least one stake")?;
        if bet.round as usize != self.bets.len() {
            return Err("you cannot bet on this round".into());
        }
        if self.bets.last().is_some_and(|b| self.judge(b).is_none()) {
            return Err("finish the last round first".into());
        }
        check_stakes(self.game, &stakes)?;
        afford(self.balance(), needed(self.game, &stakes))?;
        let deck = shuffle_with_seed(&bet.seed);
        self.bets.push(Bet { stakes, at: bet.at, deck, played: None });
        Ok(Value::Null)
    }

    pub fn decide(&mut self, round: u32, play: bool) -> Result<Value, String> {
        let waiting = |b: &Bet| self.judge(b).is_none();
        if !self.bets.get(round as usize).is_some_and(waiting) {
            return Err("there is nothing to decide".into());
        }
        self.bets[round as usize].played = Some(play);
        Ok(Value::Null)
    }

    pub fn view(&self, round: u32) -> Value {
        let bet = self.bets.get(round as usize);
        let judged = bet.and_then(|b| self.judge(b));
        let own = bet.and_then(|b| self.own(b));
        let result = judged.as_ref().map(|(_, r)| r);
        json!({
            "game": self.game,
            "phase": match (bet, &judged) {
                (None, _) => "betting",
                (_, None) => "deciding",
                _ => "settled",
            },
            "i_am_dealer": false,
            "my_seat": 0,
            "seats": [{
                "bet": bet.map(|b| total(&b.stakes)),
                "stakes": bet.map_or(&[][..], |b| &b.stakes),
                "cards": own,
                "hand": own.map(|cards| poker::value(&cards).0),
                "played": bet.and_then(|b| b.played),
                "outcome": result.map(|r| r.outcome),
                "delta": result.map(|r| r.delta),
            }],
            "coup": judged.as_ref().map(|(coup, _)| coup),
            "betting_closes": null,
            "decide_by": null,
            "dealer_deadline": null,
            "can_claim": false,
        })
    }

    pub fn summaries(&self) -> Vec<Value> {
        let summary = |(round, bet): (usize, &Bet)| {
            let judged = self.judge(bet);
            let result = judged.as_ref().map(|(_, r)| r);
            json!({
                "round": round,
                "bet": total(&bet.stakes),
                "stakes": bet.stakes,
                "outcome": result.map(|r| r.outcome),
                "winner": judged.as_ref().and_then(|(coup, _)| coup.winner()),
                "delta": result.map(|r| r.delta),
                "settled": result.is_some(),
                "disputed": false,
                "at": bet.at,
            })
        };
        self.bets.iter().enumerate().map(summary).collect()
    }
}

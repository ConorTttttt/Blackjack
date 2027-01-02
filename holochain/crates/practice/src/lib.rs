//! A table for one player against a computer dealer, or at Hold'em against
//! computer players.
//!
//! It answers the same calls as the `table`, `coup` and `holdem` zomes, with views of the
//! same shape, so the UI draws it like any other table. There is nobody to keep
//! honest here: the deck is shuffled from a seed the caller provides and nothing
//! is sealed, so there are no deadlines either.

mod blackjack;
mod bot;
mod coup;
mod ffi;
mod holdem;

use blackjack::Blackjack;
use blackjack_core::round::PlayerAction;
use coup::CoupTable;
use coup_core::{Game, Stake};
use holdem::HoldemTable;
use holdem_core::hand::Action;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

/// What every table starts a player with, as in the zomes.
pub const STARTING_CHIPS: i64 = 1000;

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug)]
#[serde(rename_all = "snake_case")]
pub enum PracticeGame {
    Blackjack,
    Holdem,
    #[serde(untagged)]
    Coup(Game),
}

#[derive(Deserialize, Debug)]
#[serde(tag = "fn", content = "payload", rename_all = "snake_case")]
pub enum Call {
    Open {
        game: PracticeGame,
        /// Hold'em: how many computer players to sit down with.
        #[serde(default = "one")]
        bots: usize,
    },
    GetRound(u32),
    PlaceBet(PlaceBet),
    PlayerMove { round: u32, action: PlayerAction },
    Decide { round: u32, play: bool },
    Advance(Advance),
    Act { round: u32, action: Action, at: i64 },
    GetHistory(()),
}

#[derive(Deserialize, Debug)]
pub struct PlaceBet {
    pub round: u32,
    /// Blackjack.
    pub amount: Option<u32>,
    /// The other games.
    pub stakes: Option<Vec<Stake>>,
    /// Shuffles the deck for this round.
    pub seed: [u8; 32],
    /// Milliseconds since epoch.
    pub at: i64,
}

/// Hold'em: let whatever is next happen, if it is time.
#[derive(Deserialize, Debug)]
pub struct Advance {
    pub round: u32,
    /// Start the round, if the last one is over.
    pub deal_me_in: bool,
    /// Shuffles the deck, or decides what the computer players leave to chance.
    pub seed: [u8; 32],
    /// Milliseconds since epoch.
    pub at: i64,
}

fn one() -> usize {
    1
}

enum Table {
    Blackjack(Blackjack),
    Coup(CoupTable),
    Holdem(HoldemTable),
}

/// The one table being played at, if any.
#[derive(Default)]
pub struct Practice {
    table: Option<Table>,
}

impl Practice {
    pub fn call(&mut self, call: Call) -> Result<Value, String> {
        if let Call::Open { game, bots } = call {
            self.table = Some(match game {
                PracticeGame::Blackjack => Table::Blackjack(Blackjack::default()),
                PracticeGame::Holdem => Table::Holdem(HoldemTable::new(bots)?),
                PracticeGame::Coup(game) => Table::Coup(CoupTable::new(game)),
            });
            return Ok(Value::Null);
        }
        let table = self.table.as_mut().ok_or("no practice table is open")?;
        match (table, call) {
            (Table::Blackjack(t), Call::GetRound(round)) => Ok(t.view(round)),
            (Table::Blackjack(t), Call::GetHistory(())) => Ok(history(t.summaries())),
            (Table::Blackjack(t), Call::PlayerMove { round, action }) => t.act(round, action),
            (Table::Blackjack(t), Call::PlaceBet(bet)) => t.place_bet(bet),
            (Table::Coup(t), Call::GetRound(round)) => Ok(t.view(round)),
            (Table::Coup(t), Call::GetHistory(())) => Ok(history(t.summaries())),
            (Table::Coup(t), Call::Decide { round, play }) => t.decide(round, play),
            (Table::Coup(t), Call::PlaceBet(bet)) => t.place_bet(bet),
            (Table::Holdem(t), Call::GetRound(round)) => Ok(t.view(round)),
            (Table::Holdem(t), Call::GetHistory(())) => Ok(history(t.summaries())),
            (Table::Holdem(t), Call::Advance(next)) => t.advance(next).map(Value::Bool),
            (Table::Holdem(t), Call::Act { round, action, at }) => t.act(round, action, at),
            _ => Err("this game has no such move".into()),
        }
    }
}

fn history(rounds: Vec<Value>) -> Value {
    json!({
        "starting_chips": STARTING_CHIPS,
        "balance": STARTING_CHIPS + rounds.iter().filter_map(|r| r["delta"].as_i64()).sum::<i64>(),
        "rounds": rounds,
    })
}

/// Refuse what the player cannot pay for.
fn afford(balance: i64, needed: i64) -> Result<(), String> {
    if needed > balance {
        return Err(format!("that takes {needed}, and you have {balance} credits"));
    }
    Ok(())
}

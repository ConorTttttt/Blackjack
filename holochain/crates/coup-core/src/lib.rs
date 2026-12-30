//! Dragon Tiger and Baccarat (punto banco).
//!
//! Both are the same game underneath: bet on one of two hands, or on a tie,
//! then the cards decide. Nobody chooses anything after the bet, so a whole
//! round (a *coup*) is a pure function of the order the cards come out in.
//!
//! The deck, its commitment and the joint shuffle are `blackjack-core`'s.

use blackjack_core::Card;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Game {
    DragonTiger,
    Baccarat,
}

/// What a bet is on, and what a coup comes to.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Side {
    Dragon,
    Tiger,
    /// Baccarat's "Player" hand. Not a person: anyone may back it.
    Player,
    Banker,
    Tie,
}

impl Game {
    /// The two hands, in the order they are dealt.
    pub fn hands(self) -> (Side, Side) {
        match self {
            Game::DragonTiger => (Side::Dragon, Side::Tiger),
            Game::Baccarat => (Side::Player, Side::Banker),
        }
    }

    pub fn offers(self, side: Side) -> bool {
        let (first, second) = self.hands();
        side == Side::Tie || side == first || side == second
    }
}

/// Most cards one coup can use.
pub const MAX_CARDS: usize = 6;

#[derive(Clone, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub struct Coup {
    /// Dragon, or Player.
    pub first: Vec<Card>,
    /// Tiger, or Banker.
    pub second: Vec<Card>,
    pub first_total: u8,
    pub second_total: u8,
    pub winner: Side,
}

/// Play out a coup. `draw` is the deck in the order it is dealt, and must hold
/// at least [`MAX_CARDS`].
pub fn deal(game: Game, draw: &[Card]) -> Coup {
    let (first, second, total): (Vec<Card>, Vec<Card>, fn(&[Card]) -> u8) = match game {
        // Ace low, king high; suits do not count.
        Game::DragonTiger => (vec![draw[0]], vec![draw[1]], |h| h[0].rank + 1),
        Game::Baccarat => {
            let (player, banker) = baccarat_hands(draw);
            (player, banker, baccarat_total)
        }
    };
    let (first_total, second_total) = (total(&first), total(&second));
    let (a, b) = game.hands();
    Coup {
        winner: match first_total.cmp(&second_total) {
            std::cmp::Ordering::Greater => a,
            std::cmp::Ordering::Less => b,
            std::cmp::Ordering::Equal => Side::Tie,
        },
        first,
        second,
        first_total,
        second_total,
    }
}

/// Aces count 1, tens and faces 0.
fn points(card: Card) -> u8 {
    if card.rank < 9 {
        card.rank + 1
    } else {
        0
    }
}

/// The last digit of the sum.
pub fn baccarat_total(hand: &[Card]) -> u8 {
    hand.iter().map(|c| points(*c)).sum::<u8>() % 10
}

fn baccarat_hands(draw: &[Card]) -> (Vec<Card>, Vec<Card>) {
    let mut draw = draw.iter().copied();
    let mut next = || draw.next().expect("a coup needs six cards at most");
    let mut player = vec![next()];
    let mut banker = vec![next()];
    player.push(next());
    banker.push(next());

    let (p, b) = (baccarat_total(&player), baccarat_total(&banker));
    if p >= 8 || b >= 8 {
        return (player, banker); // a natural ends it
    }
    let banker_draws = if p <= 5 {
        let third = next();
        player.push(third);
        // The banker's rule depends on what the player's third card was worth.
        match (b, points(third)) {
            (0..=2, _) => true,
            (3, t) => t != 8,
            (4, t) => (2..=7).contains(&t),
            (5, t) => (4..=7).contains(&t),
            (6, t) => (6..=7).contains(&t),
            _ => false,
        }
    } else {
        b <= 5
    };
    if banker_draws {
        banker.push(next());
    }
    (player, banker)
}

// ------------------------------------------------------------------- money

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    Win,
    Lose,
    /// Baccarat: a tie returns bets on either hand.
    Push,
    /// Dragon Tiger: a tie takes half of a bet on either hand.
    HalfLost,
    /// The dealer stopped playing; the bet is paid as if it had won.
    DealerForfeit,
    /// The player never opened their seed; the stake is lost.
    PlayerForfeit,
}

/// What one bet came to. `delta` is signed for the player.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub struct BetResult {
    pub outcome: Outcome,
    pub delta: i64,
}

/// What a winning bet pays, on top of the stake. Chips are whole, and fractions
/// go to the house.
pub fn winnings(side: Side, bet: u32) -> i64 {
    let bet = i64::from(bet);
    match side {
        Side::Tie => bet * 8,
        // The usual 5% commission: the banker hand wins more often than not.
        Side::Banker => bet * 95 / 100,
        _ => bet,
    }
}

pub fn settle(game: Game, coup: &Coup, side: Side, bet: u32) -> BetResult {
    let stake = i64::from(bet);
    let (outcome, delta) = if side == coup.winner {
        (Outcome::Win, winnings(side, bet))
    } else if coup.winner == Side::Tie {
        match game {
            Game::DragonTiger => (Outcome::HalfLost, -(stake + 1) / 2),
            Game::Baccarat => (Outcome::Push, 0),
        }
    } else {
        (Outcome::Lose, -stake)
    };
    BetResult { outcome, delta }
}

/// What the dealer owes for abandoning a round. It alone can work out the result
/// early, so this is the most the bet could have won: quitting never pays.
pub fn dealer_defaults(side: Side, bet: u32) -> BetResult {
    BetResult {
        outcome: Outcome::DealerForfeit,
        delta: winnings(side, bet),
    }
}

/// The stake of a player who locked in a seed and never revealed it.
pub fn seed_withheld(bet: u32) -> BetResult {
    BetResult {
        outcome: Outcome::PlayerForfeit,
        delta: -i64::from(bet),
    }
}

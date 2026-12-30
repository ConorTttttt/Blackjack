//! Dragon Tiger, Baccarat (punto banco), Andar Bahar and Roulette.
//!
//! All are the same game underneath: put chips on what you think will happen,
//! then the cards decide. Nobody chooses anything after the bet, so a whole
//! round (a *coup*) is a pure function of the order the cards come out in.
//!
//! The deck, its commitment and the joint shuffle are `blackjack-core`'s.

use blackjack_core::{deck::RANK_COUNT, Card};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Game {
    DragonTiger,
    Baccarat,
    AndarBahar,
    Roulette,
}

/// What a stake is on. The ones without numbers, and `Straight`, are also what a
/// coup can come to.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Side {
    Dragon,
    Tiger,
    /// Baccarat's "Player" hand. Not a person: anyone may back it.
    Player,
    Banker,
    Tie,
    Andar,
    Bahar,
    /// One pocket of the wheel, 0 to 36.
    Straight(u8),
    Red,
    Black,
    Even,
    Odd,
    /// 1 to 18.
    Low,
    /// 19 to 36.
    High,
    /// 1: 1 to 12, 2: 13 to 24, 3: 25 to 36.
    Dozen(u8),
    /// By the number at its foot: 1, 2 or 3.
    Column(u8),
}

/// Pockets on a single-zero wheel.
pub const POCKETS: u8 = 37;

impl Game {
    /// Everything one coup can come to.
    pub fn winners(self) -> Vec<Side> {
        match self {
            Game::DragonTiger => vec![Side::Dragon, Side::Tiger, Side::Tie],
            Game::Baccarat => vec![Side::Player, Side::Banker, Side::Tie],
            Game::AndarBahar => vec![Side::Andar, Side::Bahar],
            Game::Roulette => (0..POCKETS).map(Side::Straight).collect(),
        }
    }

    pub fn offers(self, side: Side) -> bool {
        match (self, side) {
            (Game::Roulette, Side::Dozen(n) | Side::Column(n)) => (1..=3).contains(&n),
            (
                Game::Roulette,
                Side::Red | Side::Black | Side::Even | Side::Odd | Side::Low | Side::High,
            ) => true,
            _ => self.winners().contains(&side),
        }
    }
}

/// Two hands dealt against each other.
#[derive(Clone, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub struct Hands {
    /// Andar Bahar: the card both piles are trying to match.
    pub joker: Option<Card>,
    /// Dragon, Player or Andar.
    pub first: Vec<Card>,
    /// Tiger, Banker or Bahar.
    pub second: Vec<Card>,
    /// What each hand is worth; in Andar Bahar, how many cards it took.
    pub first_total: u8,
    pub second_total: u8,
    pub winner: Side,
}

/// What happened in one round.
#[derive(Clone, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Coup {
    Hands(Hands),
    /// Where the ball came to rest.
    Pocket(u8),
}

impl Coup {
    pub fn winner(&self) -> Side {
        match self {
            Coup::Hands(h) => h.winner,
            Coup::Pocket(n) => Side::Straight(*n),
        }
    }
}

/// Play out a coup. `draw` is the whole deck in the order it is dealt.
pub fn deal(game: Game, draw: &[Card]) -> Coup {
    let (joker, first, second) = match game {
        Game::Roulette => return Coup::Pocket(pocket(draw)),
        Game::DragonTiger => (None, vec![draw[0]], vec![draw[1]]),
        Game::Baccarat => {
            let (player, banker) = baccarat_hands(draw);
            (None, player, banker)
        }
        Game::AndarBahar => {
            let (andar, bahar) = andar_bahar_piles(draw);
            (Some(draw[0]), andar, bahar)
        }
    };
    let total = |hand: &[Card]| match game {
        // Ace low, king high; suits do not count.
        Game::DragonTiger => hand[0].rank + 1,
        Game::Baccarat => baccarat_total(hand),
        Game::AndarBahar | Game::Roulette => hand.len() as u8,
    };
    let (first_total, second_total) = (total(&first), total(&second));
    let outcomes = game.winners();
    let winner = match first_total.cmp(&second_total) {
        // Andar is dealt first, so it is a card ahead exactly when it matched.
        std::cmp::Ordering::Greater => outcomes[0],
        std::cmp::Ordering::Less => outcomes[1],
        std::cmp::Ordering::Equal => *outcomes.last().expect("every game has outcomes"),
    };
    Coup::Hands(Hands {
        joker,
        first,
        second,
        first_total,
        second_total,
        winner,
    })
}

/// The first card is the joker. Cards then go to Andar and Bahar in turn until
/// one matches its rank.
fn andar_bahar_piles(draw: &[Card]) -> (Vec<Card>, Vec<Card>) {
    let mut piles = (Vec::new(), Vec::new());
    for (i, card) in draw[1..].iter().enumerate() {
        let pile = if i % 2 == 0 { &mut piles.0 } else { &mut piles.1 };
        pile.push(*card);
        if card.rank == draw[0].rank {
            break;
        }
    }
    piles
}

/// Spin the wheel with a deck. 37 of the cards, in the canonical order, stand
/// for the 37 pockets; the first of those to come out is where the ball lands.
/// Every order of the deck is as likely as any other, so every pocket is too.
fn pocket(draw: &[Card]) -> u8 {
    draw.iter()
        .map(|c| c.suit * RANK_COUNT + c.rank)
        .find(|n| *n < POCKETS)
        .expect("a whole deck holds every pocket")
}

const REDS: [u8; 18] = [
    1, 3, 5, 7, 9, 12, 14, 16, 18, 19, 21, 23, 25, 27, 30, 32, 34, 36,
];

/// Whether a stake on `side` wins when the coup comes to `winner`.
pub fn covers(side: Side, winner: Side) -> bool {
    let Side::Straight(n) = winner else {
        return side == winner;
    };
    // Zero belongs to nobody but those who named it.
    side == winner
        || n != 0
            && match side {
                Side::Red => REDS.contains(&n),
                Side::Black => !REDS.contains(&n),
                Side::Even => n % 2 == 0,
                Side::Odd => n % 2 == 1,
                Side::Low => n <= 18,
                Side::High => n > 18,
                Side::Dozen(d) => (n - 1) / 12 + 1 == d,
                Side::Column(c) => (n - 1) % 3 + 1 == c,
                _ => false,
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

/// Chips on one spot.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub struct Stake {
    pub on: Side,
    pub amount: u32,
}

/// Largest wager by one player in a round, so payouts can never overflow.
pub const MAX_BET: u32 = 1_000_000;

/// Whether one player may put these down together. Spots cannot repeat, which
/// also bounds how many there are.
pub fn check_stakes(game: Game, stakes: &[Stake]) -> Result<(), &'static str> {
    if stakes.is_empty() {
        return Err("a bet needs at least one stake");
    }
    for (i, s) in stakes.iter().enumerate() {
        if !game.offers(s.on) {
            return Err("this game has no such bet");
        }
        if stakes[..i].iter().any(|earlier| earlier.on == s.on) {
            return Err("each spot may be backed only once");
        }
    }
    let total: u64 = stakes.iter().map(|s| u64::from(s.amount)).sum();
    if stakes.iter().any(|s| s.amount == 0) || total > u64::from(MAX_BET) {
        return Err("bet is out of range");
    }
    Ok(())
}

/// Everything a player has at risk.
pub fn total(stakes: &[Stake]) -> u32 {
    stakes.iter().fold(0, |sum, s| sum.saturating_add(s.amount))
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    Win,
    Lose,
    /// The player comes out level. Baccarat: a tie returns bets on either hand.
    Push,
    /// Dragon Tiger: a tie takes half of a bet on either hand.
    HalfLost,
    /// The dealer stopped playing; the player gets the most they could have won.
    DealerForfeit,
    /// The player never opened their seed; everything they staked is lost.
    PlayerForfeit,
}

/// What a player's bet came to. `delta` is signed for the player.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub struct BetResult {
    pub outcome: Outcome,
    pub delta: i64,
}

/// What a winning stake pays, on top of itself. Chips are whole, and fractions
/// go to the house.
pub fn winnings(side: Side, bet: u32) -> i64 {
    let bet = i64::from(bet);
    match side {
        Side::Tie => bet * 8,
        // The usual 5% commission: the banker hand wins more often than not.
        Side::Banker => bet * 95 / 100,
        // Likewise for Andar, which gets the first card.
        Side::Andar => bet * 90 / 100,
        Side::Straight(_) => bet * 35,
        Side::Dozen(_) | Side::Column(_) => bet * 2,
        _ => bet,
    }
}

fn settle_stake(game: Game, winner: Side, stake: Stake) -> BetResult {
    let at_risk = i64::from(stake.amount);
    let (outcome, delta) = if covers(stake.on, winner) {
        (Outcome::Win, winnings(stake.on, stake.amount))
    } else {
        match (game, winner) {
            (Game::DragonTiger, Side::Tie) => (Outcome::HalfLost, -(at_risk + 1) / 2),
            (Game::Baccarat, Side::Tie) => (Outcome::Push, 0),
            _ => (Outcome::Lose, -at_risk),
        }
    };
    BetResult { outcome, delta }
}

/// What a player's stakes come to together, given what the coup came to.
pub fn settle(game: Game, winner: Side, stakes: &[Stake]) -> BetResult {
    let results: Vec<_> = stakes.iter().map(|s| settle_stake(game, winner, *s)).collect();
    let delta = results.iter().map(|r| r.delta).sum::<i64>();
    let outcome = match results.first() {
        Some(first) if results.iter().all(|r| r.outcome == first.outcome) => first.outcome,
        _ => match delta.signum() {
            1 => Outcome::Win,
            0 => Outcome::Push,
            _ => Outcome::Lose,
        },
    };
    BetResult { outcome, delta }
}

/// What the dealer owes for abandoning a round. It alone can work out the result
/// early, so this is the most the stakes could have won: quitting never pays.
pub fn dealer_defaults(game: Game, stakes: &[Stake]) -> BetResult {
    let best = game
        .winners()
        .into_iter()
        .map(|w| settle(game, w, stakes).delta)
        .max();
    BetResult {
        outcome: Outcome::DealerForfeit,
        // Stakes spread so wide that they always lose are at least returned.
        delta: best.unwrap_or(0).max(0),
    }
}

/// For a player who locked in a seed and never revealed it.
pub fn seed_withheld(stakes: &[Stake]) -> BetResult {
    BetResult {
        outcome: Outcome::PlayerForfeit,
        delta: -i64::from(total(stakes)),
    }
}

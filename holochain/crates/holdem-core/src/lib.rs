//! Texas Hold'em between players, with nobody trusted to deal.
//!
//! - [`deck`]: a deck the players encrypt and shuffle together, where a card can
//!   only be read once every player has given their share of it.
//! - [`value`]: which hand beats which.
//! - [`hand`]: blinds, betting, side pots and who gets what.

pub mod deck;
pub mod hand;
pub mod shuffle;
mod transcript;
pub mod value;

pub use blackjack_core::Card;

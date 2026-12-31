//! A deck nobody can read alone ("mental poker", after Barnett and Smart).
//!
//! Every card is an ElGamal ciphertext under the sum of all the players' keys.
//! Each player in turn re-encrypts and permutes the deck, proving they did only
//! that ([`crate::shuffle`]). To read a card takes a share from every player:
//! if all but one publish theirs, that one alone can see it.
//!
//! The deck stays secret and fair as long as one player is honest.

use curve25519_dalek::{
    constants::RISTRETTO_BASEPOINT_POINT as G,
    ristretto::CompressedRistretto,
    traits::{Identity, IsIdentity, VartimeMultiscalarMul},
    RistrettoPoint, Scalar,
};
use serde::{Deserialize, Serialize};

use crate::transcript::{Reader, Stream, Transcript};
use crate::Card;

pub const DECK_SIZE: usize = blackjack_core::deck::DECK_SIZE;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum DeckError {
    /// Not the bytes of what it claims to be.
    Malformed,
    /// Well formed, but the proof does not hold.
    BadProof,
    /// The shares do not open this to any card.
    NotACard,
}

/// `m` hidden as `(m + r·K, r·G)` under key `K`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) struct Cipher {
    pub a: RistrettoPoint,
    pub b: RistrettoPoint,
}

/// The point that stands for card `i` of the unshuffled deck.
fn card_point(i: usize) -> RistrettoPoint {
    Transcript::new("card").number(i as u64).into_point()
}

/// One player's part of the key to one hand. Never reuse it for another: a
/// share given in one hand must say nothing about the next.
#[derive(Clone)]
pub struct SecretKey {
    seed: [u8; 32],
    secret: Scalar,
    pub public: PublicKey,
}

/// A public key as published, with proof its owner knows the secret behind it.
/// Without that, the last to choose could cancel out everybody else's key.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub struct PublicKey {
    point: [u8; 32],
    challenge: [u8; 32],
    response: [u8; 32],
}

fn read_point(b: &[u8; 32]) -> Result<RistrettoPoint, DeckError> {
    CompressedRistretto(*b).decompress().ok_or(DeckError::Malformed)
}
fn read_scalar(b: &[u8; 32]) -> Result<Scalar, DeckError> {
    Option::from(Scalar::from_canonical_bytes(*b)).ok_or(DeckError::Malformed)
}

fn key_challenge(context: &[u8], key: &RistrettoPoint, commit: &RistrettoPoint) -> Scalar {
    Transcript::new("key").bytes(context).point(key).point(commit).scalar()
}

impl SecretKey {
    /// `context` names the hand and the player, so that a key cannot be
    /// replayed by anybody else or in any other hand.
    pub fn new(seed: &[u8; 32], context: &[u8]) -> Self {
        let mut rng = Stream::new(seed, Transcript::new("new key").bytes(context));
        let secret = rng.scalar();
        let nonce = rng.scalar();
        let point = G * secret;
        let challenge = key_challenge(context, &point, &(G * nonce));
        SecretKey {
            seed: *seed,
            secret,
            public: PublicKey {
                point: point.compress().to_bytes(),
                challenge: challenge.to_bytes(),
                response: (nonce + challenge * secret).to_bytes(),
            },
        }
    }
}

impl PublicKey {
    pub fn verify(&self, context: &[u8]) -> Result<(), DeckError> {
        let point = read_point(&self.point)?;
        let (c, s) = (read_scalar(&self.challenge)?, read_scalar(&self.response)?);
        let commit = RistrettoPoint::vartime_double_scalar_mul_basepoint(&-c, &point, &s);
        if point.is_identity() || key_challenge(context, &point, &commit) != c {
            return Err(DeckError::BadProof);
        }
        Ok(())
    }
}

/// The key a deck is encrypted under: everybody's together. Each part must have
/// been verified first.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct JointKey(pub(crate) RistrettoPoint);

impl JointKey {
    pub fn new(keys: &[PublicKey]) -> Result<Self, DeckError> {
        let points: Result<Vec<_>, _> = keys.iter().map(|k| read_point(&k.point)).collect();
        Ok(JointKey(points?.iter().sum()))
    }
}

/// An encrypted deck.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Deck(pub(crate) Vec<Cipher>);

const DECK_BYTES: usize = DECK_SIZE * 64;

impl Deck {
    /// The unshuffled deck, which everybody can read until it is first shuffled.
    pub fn fresh() -> Self {
        let b = RistrettoPoint::identity();
        Deck((0..DECK_SIZE).map(|i| Cipher { a: card_point(i), b }).collect())
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        let points = self.0.iter().flat_map(|c| [c.a, c.b]);
        points.flat_map(|p| p.compress().to_bytes()).collect()
    }

    pub fn from_bytes(bytes: &[u8]) -> Result<Self, DeckError> {
        if bytes.len() != DECK_BYTES {
            return Err(DeckError::Malformed);
        }
        let points = Reader(bytes).points(2 * DECK_SIZE).ok_or(DeckError::Malformed)?;
        let cards = points.chunks(2).map(|p| Cipher { a: p[0], b: p[1] });
        Ok(Deck(cards.collect()))
    }

    /// Read the card at `at` with a share from every player. The shares must
    /// have been verified. Yours need not be published to be used here.
    pub fn open(&self, at: usize, shares: &[Share]) -> Result<Card, DeckError> {
        let mut m = self.0.get(at).ok_or(DeckError::Malformed)?.a;
        for s in shares {
            m -= read_point(&s.point)?;
        }
        (0..DECK_SIZE)
            .find(|i| card_point(*i) == m)
            .map(Card::at)
            .ok_or(DeckError::NotACard)
    }
}

/// One player's share of one card, with proof it was made with their key.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub struct Share {
    point: [u8; 32],
    challenge: [u8; 32],
    response: [u8; 32],
}

struct ShareStatement<'a> {
    context: &'a [u8],
    at: usize,
    cipher: Cipher,
    key: RistrettoPoint,
}

impl ShareStatement<'_> {
    fn transcript(&self) -> Transcript {
        Transcript::new("share")
            .bytes(self.context)
            .number(self.at as u64)
            .points([&self.cipher.a, &self.cipher.b, &self.key])
    }
    fn challenge(&self, share: &RistrettoPoint, commits: [RistrettoPoint; 2]) -> Scalar {
        self.transcript().point(share).points(&commits).scalar()
    }
}

impl Share {
    /// Give up `key`'s share of the card at `at`.
    pub fn new(key: &SecretKey, deck: &Deck, at: usize, context: &[u8]) -> Result<Self, DeckError> {
        let cipher = *deck.0.get(at).ok_or(DeckError::Malformed)?;
        let statement = ShareStatement { context, at, cipher, key: G * key.secret };
        let nonce = Stream::new(&key.seed, statement.transcript()).scalar();
        let point = cipher.b * key.secret;
        let challenge = statement.challenge(&point, [G * nonce, cipher.b * nonce]);
        Ok(Share {
            point: point.compress().to_bytes(),
            challenge: challenge.to_bytes(),
            response: (nonce + challenge * key.secret).to_bytes(),
        })
    }

    pub fn verify(
        &self,
        key: &PublicKey,
        deck: &Deck,
        at: usize,
        context: &[u8],
    ) -> Result<(), DeckError> {
        let cipher = *deck.0.get(at).ok_or(DeckError::Malformed)?;
        let statement = ShareStatement { context, at, cipher, key: read_point(&key.point)? };
        let point = read_point(&self.point)?;
        let (c, s) = (read_scalar(&self.challenge)?, read_scalar(&self.response)?);
        let commits = [
            RistrettoPoint::vartime_double_scalar_mul_basepoint(&-c, &statement.key, &s),
            RistrettoPoint::vartime_multiscalar_mul([-c, s], [point, cipher.b]),
        ];
        if statement.challenge(&point, commits) != c {
            return Err(DeckError::BadProof);
        }
        Ok(())
    }
}

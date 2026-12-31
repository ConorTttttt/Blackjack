//! Proof that a deck was shuffled and re-encrypted, and nothing else.
//!
//! This is the Terelius-Wikström proof in the form set out by Haenni, Locher,
//! Koenig and Dubuis, "Pseudo-Code Algorithms for Verifiable Re-Encryption
//! Mix-Nets" (2017), whose names are kept below. It commits to the permutation,
//! then shows that the commitment is to a permutation and that the new deck is
//! the old one under it. The order itself is never given away.

use curve25519_dalek::{
    constants::RISTRETTO_BASEPOINT_POINT as G,
    traits::{MultiscalarMul, VartimeMultiscalarMul},
    RistrettoPoint, Scalar,
};
use serde::{Deserialize, Serialize};

use crate::deck::{Cipher, Deck, DeckError, JointKey, DECK_SIZE as N};
use crate::transcript::{Reader, Stream, Transcript};

const PROOF_BYTES: usize = (4 * N + 5) * 32;

/// A shuffled deck with its proof, as published.
#[derive(Clone, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub struct Shuffle {
    #[serde(with = "serde_bytes")]
    deck: Vec<u8>,
    #[serde(with = "serde_bytes")]
    proof: Vec<u8>,
}

struct Proof {
    /// Commitment to the permutation, and the chain that shows it is one.
    c: Vec<RistrettoPoint>,
    c_hat: Vec<RistrettoPoint>,
    challenge: Scalar,
    s: [Scalar; 4],
    s_hat: Vec<Scalar>,
    s_prime: Vec<Scalar>,
}

impl Proof {
    fn to_bytes(&self) -> Vec<u8> {
        let points = self.c.iter().chain(&self.c_hat).map(|p| p.compress().to_bytes());
        let scalars = [self.challenge].into_iter().chain(self.s);
        let rest = self.s_hat.iter().chain(&self.s_prime).copied();
        points.chain(scalars.chain(rest).map(|s| s.to_bytes())).flatten().collect()
    }
    fn from_bytes(bytes: &[u8]) -> Option<Self> {
        if bytes.len() != PROOF_BYTES {
            return None;
        }
        let mut r = Reader(bytes);
        let proof = Proof {
            c: r.points(N)?,
            c_hat: r.points(N)?,
            challenge: r.scalar()?,
            s: [r.scalar()?, r.scalar()?, r.scalar()?, r.scalar()?],
            s_hat: r.scalars(N)?,
            s_prime: r.scalars(N)?,
        };
        r.end()?;
        Some(proof)
    }
}

/// Independent generators, with nobody knowing how any relate.
fn generators() -> (RistrettoPoint, Vec<RistrettoPoint>) {
    let nth = |i| Transcript::new("shuffle generator").number(i as u64).into_point();
    (nth(0), (1..=N).map(nth).collect())
}

fn sum(points: &[RistrettoPoint]) -> RistrettoPoint {
    points.iter().sum()
}

fn halves(deck: &Deck) -> (Vec<RistrettoPoint>, Vec<RistrettoPoint>) {
    deck.0.iter().map(|c| (c.a, c.b)).unzip()
}

/// What is being proved, up to the commitment to the permutation.
fn statement(
    context: &[u8],
    key: &JointKey,
    old: &Deck,
    new: &Deck,
    c: &[RistrettoPoint],
) -> Transcript {
    Transcript::new("shuffle")
        .bytes(context)
        .point(&key.0)
        .bytes(&old.to_bytes())
        .bytes(&new.to_bytes())
        .points(c)
}

fn weights(statement: &Transcript) -> Vec<Scalar> {
    let weight = |i| statement.clone().bytes(b"weight").number(i as u64).scalar();
    (0..N).map(weight).collect()
}

struct Commits {
    t: [RistrettoPoint; 5],
    t_hat: Vec<RistrettoPoint>,
}

fn challenge(statement: &Transcript, c_hat: &[RistrettoPoint], t: &Commits) -> Scalar {
    let t = statement.clone().bytes(b"challenge").points(c_hat).points(&t.t).points(&t.t_hat);
    t.scalar()
}

impl Shuffle {
    /// Shuffle `old`. `seed` must be secret and random. `context` names the
    /// hand and the player.
    pub fn new(key: &JointKey, old: &Deck, seed: &[u8; 32], context: &[u8]) -> Self {
        let from = Transcript::new("new shuffle").bytes(context).point(&key.0);
        let mut rng = Stream::new(seed, from.bytes(&old.to_bytes()));
        let psi = rng.permutation(N);
        let r_prime = rng.scalars(N);
        let new = psi.iter().zip(&r_prime).map(|(j, r)| Cipher {
            a: old.0[*j].a + key.0 * r,
            b: old.0[*j].b + G * r,
        });
        let new = Deck(new.collect());
        Self::prove(key, old, new, &psi, &r_prime, rng, context)
    }

    fn prove(
        key: &JointKey,
        old: &Deck,
        new: Deck,
        psi: &[usize],
        r_prime: &[Scalar],
        mut rng: Stream,
        context: &[u8],
    ) -> Self {
        let (h, hs) = generators();
        let r = rng.scalars(N);
        let mut c = hs.clone();
        for (i, j) in psi.iter().enumerate() {
            c[*j] = G * r[*j] + hs[i];
        }
        let statement = statement(context, key, old, &new, &c);
        let u = weights(&statement);
        let u_prime: Vec<Scalar> = psi.iter().map(|j| u[*j]).collect();

        let r_hat = rng.scalars(N);
        let mut c_hat = Vec::with_capacity(N);
        let mut last = h;
        for (r, u) in r_hat.iter().zip(&u_prime) {
            last = G * r + last * u;
            c_hat.push(last);
        }

        // The secrets behind each of the four relations.
        let mut v = Scalar::ONE;
        let mut r_hat_sum = Scalar::ZERO;
        for i in (0..N).rev() {
            r_hat_sum += r_hat[i] * v;
            v *= u_prime[i];
        }
        let dot = |a: &[Scalar], b: &[Scalar]| a.iter().zip(b).map(|(a, b)| a * b).sum::<Scalar>();
        let secrets = [r.iter().sum(), r_hat_sum, dot(&r, &u), dot(r_prime, &u_prime)];

        let w: [Scalar; 4] = std::array::from_fn(|_| rng.scalar());
        let w_hat = rng.scalars(N);
        let w_prime = rng.scalars(N);
        let (a_new, b_new) = halves(&new);
        let before = std::iter::once(&h).chain(&c_hat);
        let commits = Commits {
            t: [
                G * w[0],
                G * w[1],
                G * w[2] + RistrettoPoint::multiscalar_mul(&w_prime, &hs),
                RistrettoPoint::multiscalar_mul(&w_prime, &a_new) - key.0 * w[3],
                RistrettoPoint::multiscalar_mul(&w_prime, &b_new) - G * w[3],
            ],
            t_hat: before
                .zip(w_hat.iter().zip(&w_prime))
                .map(|(before, (w_hat, w_prime))| G * w_hat + before * w_prime)
                .collect(),
        };
        let e = challenge(&statement, &c_hat, &commits);
        let respond = |w: &[Scalar], x: &[Scalar]| -> Vec<Scalar> {
            w.iter().zip(x).map(|(w, x)| w + e * x).collect()
        };
        let proof = Proof {
            challenge: e,
            s: std::array::from_fn(|i| w[i] + e * secrets[i]),
            s_hat: respond(&w_hat, &r_hat),
            s_prime: respond(&w_prime, &u_prime),
            c,
            c_hat,
        };
        Shuffle {
            deck: new.to_bytes(),
            proof: proof.to_bytes(),
        }
    }

    /// The shuffled deck, once the proof is known to hold.
    pub fn deck(&self) -> Result<Deck, DeckError> {
        Deck::from_bytes(&self.deck)
    }

    /// The shuffled deck, if it really is `old` in another order.
    pub fn verify(&self, key: &JointKey, old: &Deck, context: &[u8]) -> Result<Deck, DeckError> {
        let new = self.deck()?;
        let p = Proof::from_bytes(&self.proof).ok_or(DeckError::Malformed)?;
        let (h, hs) = generators();
        let statement = statement(context, key, old, &new, &p.c);
        let u = weights(&statement);
        let (e, [s1, s2, s3, s4]) = (-p.challenge, p.s);
        let mul = |scalars: &[Scalar], points: &[RistrettoPoint]| {
            RistrettoPoint::vartime_multiscalar_mul(scalars, points)
        };
        let with_base = |x: &Scalar, p: &RistrettoPoint, base: &Scalar| {
            RistrettoPoint::vartime_double_scalar_mul_basepoint(x, p, base)
        };

        let (a_old, b_old) = halves(old);
        let (a_new, b_new) = halves(&new);
        let product: Scalar = u.iter().product();
        let commits = Commits {
            t: [
                with_base(&e, &(sum(&p.c) - sum(&hs)), &s1),
                with_base(&e, &(p.c_hat[N - 1] - h * product), &s2),
                with_base(&e, &mul(&u, &p.c), &s3) + mul(&p.s_prime, &hs),
                mul(&[e, -s4], &[mul(&u, &a_old), key.0]) + mul(&p.s_prime, &a_new),
                with_base(&e, &mul(&u, &b_old), &-s4) + mul(&p.s_prime, &b_new),
            ],
            t_hat: std::iter::once(&h)
                .chain(&p.c_hat)
                .zip(&p.c_hat)
                .zip(p.s_hat.iter().zip(&p.s_prime))
                .map(|((before, c), (s_hat, s_prime))| mul(&[e, *s_hat, *s_prime], &[*c, G, *before]))
                .collect(),
        };
        if challenge(&statement, &p.c_hat, &commits) != p.challenge {
            return Err(DeckError::BadProof);
        }
        Ok(new)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::deck::SecretKey;

    /// A cheat with the real prover: it knows every secret, but shuffled wrongly.
    fn forged(psi: impl Fn(&mut Vec<usize>), spoil: impl Fn(&mut Deck)) -> Result<Deck, DeckError> {
        let key = JointKey::new(&[SecretKey::new(&[1; 32], b"a").public]).unwrap();
        let old = Shuffle::new(&key, &Deck::fresh(), &[2; 32], b"").verify(&key, &Deck::fresh(), b"");
        let old = old.unwrap();
        let mut rng = Stream::new(&[3; 32], Transcript::new("test"));
        let mut order = rng.permutation(N);
        psi(&mut order);
        let r = rng.scalars(N);
        let cards = order.iter().zip(&r).map(|(j, r)| Cipher {
            a: old.0[*j].a + key.0 * r,
            b: old.0[*j].b + G * r,
        });
        let mut new = Deck(cards.collect());
        spoil(&mut new);
        Shuffle::prove(&key, &old, new, &order, &r, rng, b"").verify(&key, &old, b"")
    }

    #[test]
    fn only_a_real_shuffle_can_be_proved() {
        let ok = |_: &mut Deck| {};
        assert!(forged(|_| {}, ok).is_ok());
        let refused = Err(DeckError::BadProof);
        assert_eq!(forged(|p| p[0] = p[1], ok), refused, "one card twice");
        assert_eq!(forged(|p| p.fill(7), ok), refused, "all one card");
        assert_eq!(forged(|_| {}, |d| d.0[5].a += G), refused, "a card replaced");
        assert_eq!(forged(|_| {}, |d| d.0[5].b += G), refused, "a card spoiled");
        assert_eq!(forged(|_| {}, |d| d.0.swap(0, 1)), refused, "swapped afterwards");
        // Two changes that cancel out if the cards are only ever summed.
        let cancel = |d: &mut Deck| {
            d.0[1].a += G;
            d.0[2].a -= G;
        };
        assert_eq!(forged(|_| {}, cancel), refused);
    }
}

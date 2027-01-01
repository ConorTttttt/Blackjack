//! Hashing to challenges, group elements and secret randomness.

use curve25519_dalek::{ristretto::CompressedRistretto, RistrettoPoint, Scalar};
use sha2::{Digest, Sha512};

/// Hashes labelled, length-prefixed parts, so no two inputs can collide.
#[derive(Clone)]
pub(crate) struct Transcript(Sha512);

impl Transcript {
    pub fn new(label: &str) -> Self {
        let t = Transcript(Sha512::new());
        t.bytes(b"holdem-core v1").bytes(label.as_bytes())
    }
    pub fn bytes(mut self, b: &[u8]) -> Self {
        self.0.update((b.len() as u64).to_le_bytes());
        self.0.update(b);
        self
    }
    pub fn number(self, n: u64) -> Self {
        self.bytes(&n.to_le_bytes())
    }
    pub fn point(self, p: &RistrettoPoint) -> Self {
        self.compressed(&p.compress())
    }
    pub fn compressed(self, p: &CompressedRistretto) -> Self {
        self.bytes(p.as_bytes())
    }
    pub fn points<'a>(self, ps: impl IntoIterator<Item = &'a RistrettoPoint>) -> Self {
        ps.into_iter().fold(self, |t, p| t.point(p))
    }
    fn wide(self) -> [u8; 64] {
        self.0.finalize().into()
    }
    pub fn scalar(self) -> Scalar {
        Scalar::from_bytes_mod_order_wide(&self.wide())
    }
    /// A point nobody knows the discrete logarithm of.
    pub fn into_point(self) -> RistrettoPoint {
        RistrettoPoint::from_uniform_bytes(&self.wide())
    }
}

/// Secret randomness stretched from a seed. The transcript it starts from must
/// cover the whole statement being proved: nonces used for two different
/// statements would give the secret away.
pub(crate) struct Stream {
    from: Transcript,
    used: u64,
}

impl Stream {
    pub fn new(seed: &[u8; 32], statement: Transcript) -> Self {
        Stream {
            from: statement.bytes(b"secret").bytes(seed),
            used: 0,
        }
    }
    fn next(&mut self) -> Transcript {
        self.used += 1;
        self.from.clone().number(self.used)
    }
    pub fn scalar(&mut self) -> Scalar {
        self.next().scalar()
    }
    pub fn scalars(&mut self, n: usize) -> Vec<Scalar> {
        (0..n).map(|_| self.scalar()).collect()
    }
    /// A uniform permutation of `0..n`.
    pub fn permutation(&mut self, n: usize) -> Vec<usize> {
        let mut out: Vec<usize> = (0..n).collect();
        for i in (1..n).rev() {
            let bound = i as u64 + 1;
            // Rejecting the uneven top end keeps every order equally likely.
            let fair = u64::MAX - u64::MAX % bound;
            let j = loop {
                let wide = self.next().wide();
                let x = u64::from_le_bytes(wide[..8].try_into().expect("8 bytes"));
                if x < fair {
                    break x % bound;
                }
            };
            out.swap(i, j as usize);
        }
        out
    }
}

/// Reads fixed-size values off the wire, refusing anything not canonical.
pub(crate) struct Reader<'a>(pub &'a [u8]);

impl Reader<'_> {
    fn take(&mut self) -> Option<[u8; 32]> {
        let (head, rest) = self.0.split_first_chunk::<32>()?;
        self.0 = rest;
        Some(*head)
    }
    pub fn point(&mut self) -> Option<RistrettoPoint> {
        CompressedRistretto(self.take()?).decompress()
    }
    pub fn points(&mut self, n: usize) -> Option<Vec<RistrettoPoint>> {
        (0..n).map(|_| self.point()).collect()
    }
    pub fn scalar(&mut self) -> Option<Scalar> {
        Scalar::from_canonical_bytes(self.take()?).into()
    }
    pub fn scalars(&mut self, n: usize) -> Option<Vec<Scalar>> {
        (0..n).map(|_| self.scalar()).collect()
    }
    pub fn end(self) -> Option<()> {
        self.0.is_empty().then_some(())
    }
}

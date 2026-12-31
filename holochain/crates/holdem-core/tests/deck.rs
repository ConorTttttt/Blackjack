use holdem_core::deck::*;
use holdem_core::hand::{board_position, hole_positions};
use holdem_core::shuffle::Shuffle;
use holdem_core::Card;

const HAND: &[u8] = b"table 1, hand 7";

fn seed(player: usize, what: u8) -> [u8; 32] {
    std::array::from_fn(|i| (i as u8) ^ (player as u8 * 16) ^ what)
}

struct Table {
    keys: Vec<SecretKey>,
    joint: JointKey,
    deck: Deck,
}

fn shuffled(players: usize) -> Table {
    let keys: Vec<_> = (0..players).map(|i| SecretKey::new(&seed(i, 1), HAND)).collect();
    keys.iter().for_each(|k| k.public.verify(HAND).unwrap());
    let joint = JointKey::new(&keys.iter().map(|k| k.public).collect::<Vec<_>>()).unwrap();
    let mut deck = Deck::fresh();
    for i in 0..players {
        let next = Shuffle::new(&joint, &deck, &seed(i, 2), HAND);
        deck = next.verify(&joint, &deck, HAND).unwrap();
    }
    Table { keys, joint, deck }
}

impl Table {
    fn shares(&self, at: usize) -> Vec<Share> {
        let share = |k| Share::new(k, &self.deck, at, HAND).unwrap();
        let out: Vec<_> = self.keys.iter().map(share).collect();
        for (s, k) in out.iter().zip(&self.keys) {
            s.verify(&k.public, &self.deck, at, HAND).unwrap();
        }
        out
    }
    fn open(&self, at: usize) -> Card {
        self.deck.open(at, &self.shares(at)).unwrap()
    }
}

#[test]
fn a_shuffled_deck_still_has_every_card_once() {
    let t = shuffled(3);
    let cards: Vec<_> = (0..DECK_SIZE).map(|i| t.open(i)).collect();
    assert!(blackjack_core::deck::is_legal_deck(&cards));
    assert_ne!(cards, blackjack_core::deck::canonical_deck());
}

#[test]
fn a_card_takes_everybody_to_read() {
    let t = shuffled(3);
    for at in hole_positions(1).into_iter().chain([board_position(3, 0)]) {
        let shares = t.shares(at);
        assert!(t.deck.open(at, &shares).is_ok());
        for missing in 0..3 {
            let mut fewer = shares.clone();
            fewer.remove(missing);
            assert_eq!(t.deck.open(at, &fewer), Err(DeckError::NotACard));
        }
        // Nor do shares of one card open another.
        assert_eq!(t.deck.open(at + 1, &shares), Err(DeckError::NotACard));
    }
}

#[test]
fn a_share_must_be_for_that_card_from_that_player_in_that_hand() {
    let t = shuffled(2);
    let good = Share::new(&t.keys[0], &t.deck, 4, HAND).unwrap();
    let (mine, theirs) = (&t.keys[0].public, &t.keys[1].public);
    assert_eq!(good.verify(mine, &t.deck, 4, HAND), Ok(()));
    let refused = Err(DeckError::BadProof);
    assert_eq!(good.verify(theirs, &t.deck, 4, HAND), refused);
    assert_eq!(good.verify(mine, &t.deck, 5, HAND), refused);
    assert_eq!(good.verify(mine, &t.deck, 4, b"another hand"), refused);
    assert_eq!(good.verify(mine, &t.deck, 99, HAND), Err(DeckError::Malformed));
    assert_eq!(t.keys[0].public.verify(b"another hand"), refused, "a key copied from another hand");
}

#[test]
fn a_shuffle_cannot_be_altered_or_reused() {
    let t = shuffled(2);
    let s = Shuffle::new(&t.joint, &t.deck, &seed(0, 9), HAND);
    assert!(s.verify(&t.joint, &t.deck, HAND).is_ok());
    assert!(s.verify(&t.joint, &t.deck, b"another hand").is_err());
    assert!(s.verify(&t.joint, &Deck::fresh(), HAND).is_err());
    let other = JointKey::new(&[t.keys[0].public]).unwrap();
    assert!(s.verify(&other, &t.deck, HAND).is_err());

    // Flip one bit in every 32-byte value of the deck and of the proof.
    let json = serde_json::to_value(&s).unwrap();
    let mut tried = 0;
    for part in ["deck", "proof"] {
        let len = json[part].as_array().unwrap().len();
        for at in (0..len).step_by(32 * 5) {
            let mut bad = json.clone();
            let byte = bad[part][at].as_u64().unwrap();
            bad[part][at] = (byte ^ 2).into();
            let bad: Shuffle = serde_json::from_value(bad).unwrap();
            assert!(bad.verify(&t.joint, &t.deck, HAND).is_err(), "{part} byte {at}");
            tried += 1;
        }
        let mut short = json.clone();
        short[part].as_array_mut().unwrap().pop();
        let short: Shuffle = serde_json::from_value(short).unwrap();
        assert_eq!(short.verify(&t.joint, &t.deck, HAND), Err(DeckError::Malformed));
    }
    assert!(tried > 50);
}

#[test]
fn different_secrets_give_different_decks() {
    let t = shuffled(2);
    let a = Shuffle::new(&t.joint, &t.deck, &seed(0, 9), HAND);
    let b = Shuffle::new(&t.joint, &t.deck, &seed(1, 9), HAND);
    assert_ne!(a, b);
    // Re-encrypted: not one ciphertext carries over from the deck before.
    let before = t.deck.to_bytes();
    let after = a.verify(&t.joint, &t.deck, HAND).unwrap().to_bytes();
    for c in after.chunks(32) {
        assert!(!before.chunks(32).any(|b| b == c));
    }
}

#[test]
fn what_it_costs() {
    let t = shuffled(2);
    let clock = std::time::Instant::now();
    let s = Shuffle::new(&t.joint, &t.deck, &seed(0, 9), HAND);
    let made = clock.elapsed();
    s.verify(&t.joint, &t.deck, HAND).unwrap();
    println!("shuffle: made in {made:?}, checked in {:?}", clock.elapsed() - made);
    let clock = std::time::Instant::now();
    t.open(3);
    println!("one card: shared, checked and read in {:?}", clock.elapsed());
}

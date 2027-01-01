//! Integrity zome for the `holdem` DNA: Texas Hold'em between the players, with
//! nobody trusted to deal.
//!
//! One hand is a chain of entries, each resting on those before it:
//!
//! ```text
//! HandKey (everybody) <- HandOpen <- DeckShuffle <- DeckShuffle ... (each seat in turn)
//!   <- HoleShares (everybody) <- Move <- Move ... <- BoardShares (everybody still in)
//!   <- Move ... <- Show (everybody still in) <- HandEnd
//! ```
//!
//! `holdem-core` has the cryptography and the rules. What is here ties them to
//! who wrote what and when: [`Play`] replays a hand, and both `validate` and the
//! coordinator use it, so they cannot come to different answers.
//!
//! `validate` sees only what an entry cites, never what it leaves out. Readers
//! compare that with what they hold.
//!
//! The lobby, seating and entry plumbing repeat `coup_integrity`'s on purpose:
//! sharing code would change the other DNAs' hashes, which cuts their existing
//! players off from each other.

use hdi::prelude::*;

use holdem_core::deck::{Deck, JointKey, PublicKey, Share};
use holdem_core::hand::{
    board_position, hole_positions, Action, Hand, Next, MAX_PLAYERS, MIN_PLAYERS,
};
use holdem_core::shuffle::Shuffle;
use holdem_core::value::{value, Value};
use holdem_core::Card;

pub const STARTING_CHIPS: u32 = 1000;
pub const SMALL_BLIND: u32 = 5;
pub const BIG_BLIND: u32 = 10;

// ---------------------------------------------------------------- the seats

/// Bounds on how long a seat may take over one step.
pub const MIN_MOVE_TIMEOUT_SECS: u32 = 5;
pub const MAX_MOVE_TIMEOUT_SECS: u32 = 3600;

/// The properties of a table clone: who sits where, and how long each may take.
/// Keys are in their usual `uhCAk…` text form, as properties travel as YAML.
#[derive(Serialize, Deserialize, SerializedBytes, Debug, Clone, PartialEq, Eq)]
pub struct TableProps {
    /// Who opened the table. They start each hand, and otherwise play like
    /// everybody else, from the first seat. Named as in the other DNAs.
    pub dealer: String,
    /// Everybody else, in seat order.
    pub players: Vec<String>,
    pub move_timeout_secs: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Seats {
    /// The host is the first.
    pub players: Vec<AgentPubKey>,
    pub move_timeout_secs: u32,
}

impl Seats {
    pub fn host(&self) -> &AgentPubKey {
        &self.players[0]
    }
    pub fn seat(&self, who: &AgentPubKey) -> Option<usize> {
        self.players.iter().position(|p| p == who)
    }
    pub fn seated(&self, who: &AgentPubKey) -> bool {
        self.seat(who).is_some()
    }
    /// When something owed since `since` is overdue.
    pub fn deadline(&self, since: Timestamp) -> Timestamp {
        let wait = i64::from(self.move_timeout_secs) * 1_000_000;
        Timestamp::from_micros(since.as_micros().saturating_add(wait))
    }
}

/// This cell's seats, or `None` if it is a lobby.
pub fn seats() -> ExternResult<Option<Seats>> {
    #[derive(Serialize, Deserialize, SerializedBytes, Debug)]
    struct Props(Option<TableProps>);

    let bad = |why: &str| guest_err(format!("bad table properties: {why}"));
    let Props(props) = Props::try_from(dna_info()?.modifiers.properties)
        .map_err(|e| bad(&format!("{e:?}")))?;
    let Some(p) = props else {
        return Ok(None);
    };
    let key = |s: &String| {
        AgentPubKey::try_from(s.as_str()).map_err(|_| bad("not an agent key"))
    };
    let players = [&p.dealer].into_iter().chain(&p.players);
    let players: Vec<_> = players.map(key).collect::<ExternResult<_>>()?;
    if !(MIN_PLAYERS..=MAX_PLAYERS).contains(&players.len()) {
        return Err(bad("a table seats two to six"));
    }
    if has_duplicates(&players) {
        return Err(bad("one agent cannot hold two seats"));
    }
    if !valid_timeout(p.move_timeout_secs) {
        return Err(bad("move timeout is out of range"));
    }
    Ok(Some(Seats {
        players,
        move_timeout_secs: p.move_timeout_secs,
    }))
}

fn has_duplicates<T: PartialEq>(items: &[T]) -> bool {
    items.iter().enumerate().any(|(i, a)| items[..i].contains(a))
}

fn valid_timeout(secs: u32) -> bool {
    (MIN_MOVE_TIMEOUT_SECS..=MAX_MOVE_TIMEOUT_SECS).contains(&secs)
}

fn guest_err(why: impl Into<String>) -> WasmError {
    wasm_error!(WasmErrorInner::Guest(why.into()))
}

/// Stops a wrongly invited agent before it ever reaches the network. Peers
/// enforce the same rule on every op in `validate`.
#[hdk_extern]
pub fn genesis_self_check(data: GenesisSelfCheckData) -> ExternResult<ValidateCallbackResult> {
    match seats() {
        Ok(Some(s)) if !s.seated(&data.agent_key) => invalid(NOT_SEATED),
        Ok(_) => valid(),
        Err(e) => invalid(format!("{e:?}")),
    }
}

const NOT_SEATED: &str = "only the agents seated at this table may join it";

// ------------------------------------------------------------- lobby entries

/// "Who wants to play?"
#[hdk_entry_helper]
#[derive(Clone)]
pub struct Offer {
    /// Besides the one offering.
    pub max_players: u8,
    pub move_timeout_secs: u32,
}

/// "Deal me in."
#[hdk_entry_helper]
#[derive(Clone)]
pub struct Accept {
    pub offer: ActionHash,
}

/// The host closes the table to newcomers. Its action hash seeds the table's
/// private network; `accepts` fixes the seat order.
#[hdk_entry_helper]
#[derive(Clone)]
pub struct Match {
    pub offer: ActionHash,
    pub accepts: Vec<ActionHash>,
}

// ------------------------------------------------------------- table entries

/// "Deal me in": a key made for this hand alone.
#[hdk_entry_helper]
#[derive(Clone)]
pub struct HandKey {
    pub round: u32,
    pub key: PublicKey,
}

/// The host starts a hand with everybody whose key is listed.
#[hdk_entry_helper]
#[derive(Clone)]
pub struct HandOpen {
    pub round: u32,
    /// How the last hand ended. `None` only for the first.
    pub prev: Option<ActionHash>,
    /// Seat at the table that has the button.
    pub button: u8,
    /// In seat order.
    pub keys: Vec<ActionHash>,
}

/// One seat's turn at shuffling. The first starts from the plain deck.
#[hdk_entry_helper]
#[derive(Clone)]
pub struct DeckShuffle {
    pub round: u32,
    pub open: ActionHash,
    pub prev: Option<ActionHash>,
    pub shuffle: Shuffle,
}

/// The author's share of every hole card but their own, in deck order.
#[hdk_entry_helper]
#[derive(Clone)]
pub struct HoleShares {
    pub round: u32,
    /// The last shuffle.
    pub deck: ActionHash,
    pub shares: Vec<Share>,
}

/// A moment in a hand: everything done so far, by reference.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct Point {
    pub deck: ActionHash,
    /// The last move, if there has been one.
    pub after: Option<ActionHash>,
    /// The shares given since: every `HoleShares` if there has been no move,
    /// then every `BoardShares`.
    pub shares: Vec<ActionHash>,
}

/// The author's share of the shared cards due now. With no betting left, that
/// is all the rest of them.
#[hdk_entry_helper]
#[derive(Clone)]
pub struct BoardShares {
    pub round: u32,
    pub at: Point,
    pub shares: Vec<Share>,
}

/// A player acts.
#[hdk_entry_helper]
#[derive(Clone)]
pub struct Move {
    pub round: u32,
    pub at: Point,
    pub action: Action,
    /// With a fold: the author's share of every shared card still to come, so
    /// that the hand can go on without them. Empty otherwise.
    pub shares: Vec<Share>,
}

/// At the showdown: the last share of the author's own cards, or none to keep
/// them hidden and give up the pot.
#[hdk_entry_helper]
#[derive(Clone)]
pub struct Show {
    pub round: u32,
    pub at: Point,
    pub shares: Vec<Share>,
}

/// How far a hand had got.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Reached {
    /// Still being shuffled: the last shuffle, if any.
    Shuffling(Option<ActionHash>),
    /// Dealt, with any `Show`s.
    Dealt(Point, Vec<ActionHash>),
}

/// How a hand ended, and what everybody at the table has now. If it was waiting
/// on somebody whose time had run out, they pay for walking out.
#[hdk_entry_helper]
#[derive(Clone)]
pub struct HandEnd {
    pub round: u32,
    pub open: ActionHash,
    pub reached: Reached,
    /// By seat at the table.
    pub stacks: Vec<u32>,
}

/// The seed behind a `HandKey`. Private.
#[hdk_entry_helper]
#[derive(Clone)]
pub struct SecretSeed {
    pub round: u32,
    pub seed: [u8; 32],
}

#[hdk_entry_types]
#[unit_enum(UnitEntryTypes)]
pub enum EntryTypes {
    Offer(Offer),
    Accept(Accept),
    Match(Match),
    HandKey(HandKey),
    HandOpen(HandOpen),
    DeckShuffle(DeckShuffle),
    HoleShares(HoleShares),
    BoardShares(BoardShares),
    Move(Move),
    Show(Show),
    HandEnd(HandEnd),
    #[entry_type(visibility = "private")]
    SecretSeed(SecretSeed),
}

#[hdk_link_types]
pub enum LinkTypes {
    /// From a per-hand path anchor to each of that hand's entries.
    RoundToEntry,
    /// Lobby: from the lobby anchor to each offer.
    LobbyToOffer,
    /// Lobby: from an offer to its accepts and its match.
    OfferToReply,
}

/// The link base for a lobby's offers.
pub fn lobby_anchor() -> ExternResult<AnyLinkableHash> {
    Ok(Path::from("lobby").path_entry_hash()?.into())
}

/// The link base for one round.
pub fn round_anchor(round: u32) -> ExternResult<AnyLinkableHash> {
    Ok(Path::from(format!("round.{round}")).path_entry_hash()?.into())
}

/// Decode a record's entry by its *declared* entry type. Never decode by shape:
/// serde ignores unknown fields, so an entry padded with extra ones could
/// otherwise pass validation as one type and be read back as another.
pub fn game_entry(record: &Record) -> Option<EntryTypes> {
    let EntryType::App(def) = record.action().entry_type()? else {
        return None;
    };
    let entry = record.entry().as_option()?;
    EntryTypes::deserialize_from_type(def.zome_index, def.entry_index, entry).ok()?
}

/// The hand a public game entry belongs to.
pub fn entry_round(entry: &EntryTypes) -> Option<u32> {
    match entry {
        EntryTypes::HandKey(e) => Some(e.round),
        EntryTypes::HandOpen(e) => Some(e.round),
        EntryTypes::DeckShuffle(e) => Some(e.round),
        EntryTypes::HoleShares(e) => Some(e.round),
        EntryTypes::BoardShares(e) => Some(e.round),
        EntryTypes::Move(e) => Some(e.round),
        EntryTypes::Show(e) => Some(e.round),
        EntryTypes::HandEnd(e) => Some(e.round),
        EntryTypes::Offer(_)
        | EntryTypes::Accept(_)
        | EntryTypes::Match(_)
        | EntryTypes::SecretSeed(_) => None,
    }
}

/// A concrete game entry, extractable from the typed enum.
pub trait GameEntry: Clone {
    fn pick(entry: EntryTypes) -> Option<Self>;
    fn peek(entry: &EntryTypes) -> Option<&Self>;
}

macro_rules! game_entries {
    ($($ty:ident),* $(,)?) => {$(
        impl GameEntry for $ty {
            fn pick(entry: EntryTypes) -> Option<Self> {
                match entry {
                    EntryTypes::$ty(e) => Some(e),
                    _ => None,
                }
            }
            fn peek(entry: &EntryTypes) -> Option<&Self> {
                match entry {
                    EntryTypes::$ty(e) => Some(e),
                    _ => None,
                }
            }
        }
    )*};
}

game_entries!(
    Offer, Accept, Match, HandKey, HandOpen, DeckShuffle, HoleShares, BoardShares, Move, Show,
    HandEnd, SecretSeed
);

/// A valid, correctly typed entry with who wrote it and when.
pub struct Fact<T> {
    pub entry: T,
    pub author: AgentPubKey,
    pub at: Timestamp,
}

pub fn fact<T: GameEntry>(hash: &ActionHash) -> ExternResult<Fact<T>> {
    let record = must_get_valid_record(hash.clone())?;
    let entry = game_entry(&record)
        .and_then(T::pick)
        .ok_or_else(|| guest_err("referenced record is not the expected entry type"))?;
    let action = record.action();
    Ok(Fact {
        entry,
        author: action.author().clone(),
        at: action.timestamp(),
    })
}

// --------------------------------------------------------- replaying a hand

/// What a key, a shuffle or a share is good for: one player in one hand at this
/// table, and nothing else.
pub fn context(round: u32, who: &AgentPubKey) -> ExternResult<Vec<u8>> {
    let mut out = dna_info()?.hash.get_raw_39().to_vec();
    out.extend(round.to_le_bytes());
    out.extend(who.get_raw_39());
    Ok(out)
}

/// Somebody dealt into a hand.
#[derive(Clone, Debug)]
pub struct Player {
    pub agent: AgentPubKey,
    /// Where they sit at the table. Their place among the players in the hand
    /// can be lower, as others may sit out.
    pub seat: usize,
    pub key: PublicKey,
}

/// A hand as it was started.
#[derive(Clone, Debug)]
pub struct Opened {
    pub hash: ActionHash,
    pub round: u32,
    pub players: Vec<Player>,
    /// By seat at the table.
    pub stacks: Vec<u32>,
    /// Among `players`.
    pub button: usize,
    pub at: Timestamp,
}

impl Opened {
    pub fn load(hash: &ActionHash, seats: &Seats) -> ExternResult<Self> {
        let open = fact::<HandOpen>(hash)?;
        let mut players = Vec::new();
        for kh in &open.entry.keys {
            let k = fact::<HandKey>(kh)?;
            players.push(Player {
                seat: seats.seat(&k.author).ok_or_else(|| guest_err(NOT_SEATED))?,
                agent: k.author,
                key: k.entry.key,
            });
        }
        let button = usize::from(open.entry.button);
        Ok(Opened {
            hash: hash.clone(),
            round: open.entry.round,
            button: players
                .iter()
                .position(|p| p.seat == button)
                .ok_or_else(|| guest_err("the button must be in the hand"))?,
            players,
            stacks: stacks_before(&open.entry.prev, seats)?,
            at: open.at,
        })
    }

    pub fn place(&self, who: &AgentPubKey) -> Option<usize> {
        self.players.iter().position(|p| p.agent == *who)
    }
    pub fn joint_key(&self) -> ExternResult<JointKey> {
        let keys: Vec<_> = self.players.iter().map(|p| p.key).collect();
        JointKey::new(&keys).map_err(|e| guest_err(format!("{e:?}")))
    }
    /// The hand with only the blinds in.
    pub fn hand(&self) -> ExternResult<Hand> {
        let stacks: Vec<_> = self.players.iter().map(|p| self.stacks[p.seat]).collect();
        Hand::new(&stacks, self.button, SMALL_BLIND, BIG_BLIND)
            .map_err(|e| guest_err(format!("{e:?}")))
    }
    /// What everybody has after gaining or losing `net`, by place in the hand.
    pub fn stacks_after(&self, net: &[i64]) -> Vec<u32> {
        let mut out = self.stacks.clone();
        for (p, d) in self.players.iter().zip(net) {
            out[p.seat] = (i64::from(out[p.seat]) + d) as u32;
        }
        out
    }
}

fn stacks_before(prev: &Option<ActionHash>, seats: &Seats) -> ExternResult<Vec<u32>> {
    match prev {
        Some(end) => Ok(fact::<HandEnd>(end)?.entry.stacks),
        None => Ok(vec![STARTING_CHIPS; seats.players.len()]),
    }
}

/// Whose turn it is to be the button, given who has a key in.
pub fn next_button(prev: Option<u8>, dealt_in: &[usize]) -> Option<u8> {
    let after = |b: u8| dealt_in.iter().find(|s| **s > usize::from(b));
    prev.and_then(after).or(dealt_in.first()).map(|s| *s as u8)
}

/// What a dealt hand is waiting for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Waiting {
    /// Shares of the hole cards, from these players.
    Holes(Vec<usize>),
    /// Shares of the shared cards up to the `up_to`-th, from these players.
    Board { from: Vec<usize>, up_to: usize },
    Act(usize),
    Showdown,
    Won,
}

/// A hand from the last shuffle on. Players go by their place in the hand.
#[derive(Clone, Debug)]
pub struct Play {
    pub open: Opened,
    pub deck: Deck,
    pub hand: Hand,
    pub waiting: Waiting,
    /// Since when.
    pub since: Timestamp,
    /// The latest of the entries that will end this wait.
    latest: Timestamp,
    /// By position in the deck, then by player.
    shares: Vec<Vec<Option<Share>>>,
}

const NOT_NOW: &str = "the hand is not waiting for that";

impl Play {
    pub fn new(open: Opened, deck: Deck, at: Timestamp) -> ExternResult<Self> {
        let n = open.players.len();
        Ok(Play {
            hand: open.hand()?,
            open,
            deck,
            waiting: Waiting::Holes((0..n).collect()),
            since: at,
            latest: at,
            shares: vec![vec![None; n]; board_position(n, 5)],
        })
    }

    /// The hole cards `who` owes everybody else a share of.
    pub fn others_holes(&self, who: usize) -> Vec<usize> {
        let others = (0..self.open.players.len()).filter(|i| *i != who);
        others.flat_map(hole_positions).collect()
    }

    /// The shared cards from the ones now up to the `up_to`-th.
    pub fn board_to(&self, up_to: usize) -> Vec<usize> {
        let n = self.open.players.len();
        (self.hand.street.board()..up_to).map(|i| board_position(n, i)).collect()
    }

    fn take(&mut self, who: usize, positions: &[usize], shares: &[Share]) -> ExternResult<()> {
        if positions.len() != shares.len() {
            return Err(guest_err("wrong number of shares"));
        }
        for (at, share) in positions.iter().zip(shares) {
            self.shares[*at][who] = Some(*share);
        }
        Ok(())
    }

    /// Everything waited for is in: see what comes next.
    fn move_on(&mut self) {
        self.since = self.latest;
        self.waiting = match self.hand.next {
            Next::Act(who) => Waiting::Act(who),
            Next::Won(_) => Waiting::Won,
            Next::Showdown => Waiting::Showdown,
            Next::Deal(_) => {
                let mut ahead = self.hand.clone();
                while ahead.dealt().is_ok() {}
                Waiting::Board {
                    from: self.hand.live().collect(),
                    up_to: ahead.street.board(),
                }
            }
        };
    }

    pub fn give_holes(&mut self, who: usize, shares: &[Share], at: Timestamp) -> ExternResult<()> {
        let Waiting::Holes(from) = &mut self.waiting else {
            return Err(guest_err(NOT_NOW));
        };
        let i = from.iter().position(|w| *w == who).ok_or_else(|| guest_err(NOT_NOW))?;
        from.remove(i);
        let done = from.is_empty();
        self.latest = self.latest.max(at);
        self.take(who, &self.others_holes(who), shares)?;
        if done {
            self.move_on();
        }
        Ok(())
    }

    pub fn give_board(&mut self, who: usize, shares: &[Share], at: Timestamp) -> ExternResult<()> {
        let Waiting::Board { from, up_to } = &mut self.waiting else {
            return Err(guest_err(NOT_NOW));
        };
        let i = from.iter().position(|w| *w == who).ok_or_else(|| guest_err(NOT_NOW))?;
        from.remove(i);
        let (done, up_to) = (from.is_empty(), *up_to);
        self.latest = self.latest.max(at);
        self.take(who, &self.board_to(up_to), shares)?;
        if done {
            while self.hand.dealt().is_ok() {}
            self.move_on();
        }
        Ok(())
    }

    /// The shares that have to come with `action`.
    pub fn owed_with(&self, action: Action) -> Vec<usize> {
        match action {
            Action::Fold => self.board_to(5),
            _ => Vec::new(),
        }
    }

    pub fn act(&mut self, who: usize, m: &Move, at: Timestamp) -> ExternResult<()> {
        if self.waiting != Waiting::Act(who) {
            return Err(guest_err(NOT_NOW));
        }
        self.take(who, &self.owed_with(m.action), &m.shares)?;
        self.hand.act(who, m.action).map_err(|e| guest_err(format!("illegal move: {e:?}")))?;
        self.latest = self.latest.max(at);
        self.move_on();
        Ok(())
    }

    /// Who the hand is waiting for, if their silence would stop it for good.
    pub fn owing(&self) -> Vec<usize> {
        match &self.waiting {
            Waiting::Holes(from) | Waiting::Board { from, .. } => from.clone(),
            Waiting::Act(who) => vec![*who],
            Waiting::Showdown | Waiting::Won => Vec::new(),
        }
    }

    fn read(&self, at: usize, extra: Option<Share>) -> Option<Card> {
        let mut shares: Vec<Share> = self.shares[at].iter().flatten().copied().collect();
        shares.extend(extra);
        if shares.len() != self.open.players.len() {
            return None;
        }
        self.deck.open(at, &shares).ok()
    }

    /// The shared cards that are face up.
    pub fn board(&self) -> Vec<Card> {
        let n = self.open.players.len();
        let up = self.hand.street.board();
        (0..up).filter_map(|i| self.read(board_position(n, i), None)).collect()
    }

    /// The hole cards of `who`, given the share only they have.
    pub fn holes(&self, who: usize, own: &[Share]) -> Option<[Card; 2]> {
        let [a, b] = hole_positions(who);
        let [x, y] = own else {
            return None;
        };
        Some([self.read(a, Some(*x))?, self.read(b, Some(*y))?])
    }

    /// What `who`'s cards make with the board, once it is all there.
    pub fn value(&self, holes: [Card; 2]) -> Option<Value> {
        let cards: Vec<_> = self.board().into_iter().chain(holes).collect();
        (cards.len() == 7).then(|| value(&cards))
    }

    /// Gains and losses, with what each player showed.
    pub fn result(&self, shown: &[Option<[Card; 2]>]) -> Option<Vec<i64>> {
        let taken = match self.waiting {
            Waiting::Won => self.hand.uncontested()?,
            Waiting::Showdown => {
                let values: Vec<_> = shown.iter().map(|c| c.and_then(|c| self.value(c))).collect();
                self.hand.showdown(&values)?
            }
            _ => return None,
        };
        Some(self.hand.net(&taken))
    }

    /// Check that `shares` are `who`'s, of the cards at `positions`.
    pub fn check_shares(
        &self,
        who: usize,
        positions: &[usize],
        shares: &[Share],
    ) -> ExternResult<bool> {
        let p = &self.open.players[who];
        let context = context(self.open.round, &p.agent)?;
        Ok(positions.len() == shares.len()
            && positions
                .iter()
                .zip(shares)
                .all(|(at, s)| s.verify(&p.key, &self.deck, *at, &context).is_ok()))
    }
}

/// The shuffles up to and including `last`, first to last, checked to follow on
/// from each other.
fn shuffles(last: &Option<ActionHash>, open: &ActionHash) -> ExternResult<Vec<Fact<DeckShuffle>>> {
    let mut out: Vec<Fact<DeckShuffle>> = Vec::new();
    let mut next = last.clone();
    while let Some(hash) = next {
        let s = fact::<DeckShuffle>(&hash)?;
        if s.entry.open != *open || out.len() == MAX_PLAYERS {
            return Err(guest_err("that shuffle belongs to a different hand"));
        }
        next = s.entry.prev.clone();
        out.push(s);
    }
    out.reverse();
    Ok(out)
}

/// The hand as it stood at `point`, from nothing but what that cites.
pub fn replay(point: &Point, seats: &Seats) -> ExternResult<Play> {
    let last = fact::<DeckShuffle>(&point.deck)?;
    let open = Opened::load(&last.entry.open, seats)?;
    if shuffles(&Some(point.deck.clone()), &open.hash)?.len() != open.players.len() {
        return Err(guest_err("the deck is not fully shuffled"));
    }
    let deck = last.entry.shuffle.deck().map_err(|e| guest_err(format!("{e:?}")))?;
    let mut play = Play::new(open, deck, last.at)?;

    // Back to the first move, then forwards again.
    let mut moves = Vec::new();
    let mut at = point.clone();
    while let Some(hash) = &at.after {
        let m = fact::<Move>(hash)?;
        let before = m.entry.at.clone();
        if before.deck != point.deck {
            return Err(guest_err("that move is from a different hand"));
        }
        moves.push((std::mem::replace(&mut at, before), m));
    }
    let who = |play: &Play, agent: &AgentPubKey| {
        play.open.place(agent).ok_or_else(|| guest_err("not in this hand"))
    };
    let give = |play: &mut Play, point: &Point| -> ExternResult<()> {
        for hash in &point.shares {
            if let Waiting::Holes(_) = play.waiting {
                let h = fact::<HoleShares>(hash)?;
                if h.entry.deck != point.deck {
                    return Err(guest_err("those shares are of a different deck"));
                }
                play.give_holes(who(play, &h.author)?, &h.entry.shares, h.at)?;
            } else {
                let b = fact::<BoardShares>(hash)?;
                if (&b.entry.at.deck, &b.entry.at.after) != (&point.deck, &point.after) {
                    return Err(guest_err("those shares are from a different moment"));
                }
                play.give_board(who(play, &b.author)?, &b.entry.shares, b.at)?;
            }
        }
        Ok(())
    };
    give(&mut play, &at)?;
    for (then, m) in moves.into_iter().rev() {
        play.act(who(&play, &m.author)?, &m.entry, m.at)?;
        give(&mut play, &then)?;
    }
    Ok(play)
}

/// What a `HandEnd` comes to.
pub struct Ending {
    pub open: Opened,
    /// By place in the hand.
    pub net: Vec<i64>,
    /// Whoever walked out.
    pub quitters: Vec<usize>,
    /// The end can be declared from here on. `None` if at any time.
    pub not_before: Option<Timestamp>,
}

pub fn ending(open: &ActionHash, reached: &Reached, seats: &Seats) -> ExternResult<Ending> {
    let (point, shows) = match reached {
        Reached::Dealt(point, shows) => (point, shows),
        Reached::Shuffling(last) => {
            let open = Opened::load(open, seats)?;
            let done = shuffles(last, &open.hash)?;
            if done.len() == open.players.len() {
                return Err(guest_err("the deck is fully shuffled"));
            }
            let since = done.last().map_or(open.at, |s| s.at);
            return Ok(Ending {
                net: open.hand()?.abandoned(&[done.len()]),
                quitters: vec![done.len()],
                not_before: Some(seats.deadline(since)),
                open,
            });
        }
    };
    let play = replay(point, seats)?;
    if play.open.hash != *open {
        return Err(guest_err("that is a different hand"));
    }
    let quitters = play.owing();
    let mut shown = vec![None; play.open.players.len()];
    let mut silent: Vec<_> = play.hand.live().collect();
    for hash in shows {
        let s = fact::<Show>(hash)?;
        if (&s.entry.at.deck, &s.entry.at.after) != (&point.deck, &point.after) {
            return Err(guest_err("that was shown in a different hand"));
        }
        let place = play.open.place(&s.author);
        let i = silent.iter().position(|w| Some(*w) == place);
        let who = silent.remove(i.ok_or_else(|| guest_err("shown twice, or by nobody in it"))?);
        shown[who] = play.holes(who, &s.entry.shares);
    }
    let (net, not_before) = match play.waiting {
        Waiting::Won if shows.is_empty() => (play.result(&shown), None),
        Waiting::Showdown => {
            let due = (!silent.is_empty()).then(|| seats.deadline(play.since));
            (play.result(&shown), due)
        }
        _ if shows.is_empty() => {
            let due = seats.deadline(play.since);
            (Some(play.hand.abandoned(&quitters)), Some(due))
        }
        _ => (None, None),
    };
    Ok(Ending {
        net: net.ok_or_else(|| guest_err("nothing is shown before the showdown"))?,
        quitters,
        not_before,
        open: play.open,
    })
}

// ---------------------------------------------------------------- validate

#[hdk_extern]
pub fn validate(op: Op) -> ExternResult<ValidateCallbackResult> {
    match validate_op(op) {
        // A malformed entry or a wrong-typed reference is a verdict, not a
        // fault: an error would leave peers retrying it forever. (A dependency
        // that has merely not arrived yet is a different, host-side error.)
        Err(WasmError {
            error: WasmErrorInner::Guest(why),
            ..
        }) => invalid(why),
        other => other,
    }
}

fn validate_op(op: Op) -> ExternResult<ValidateCallbackResult> {
    const APPEND_ONLY: &str = "entries are append-only";
    let seats = seats()?;
    if let Some(s) = &seats {
        if !s.seated(op.author()) {
            return invalid(NOT_SEATED);
        }
    }
    match op.flattened::<EntryTypes, LinkTypes>()? {
        // Every entry reaches the DHT as two ops held by different authorities.
        // `must_get_valid_record` asks the *record* authority, so checking only
        // `CreateEntry` would let a forged entry count as valid evidence.
        FlatOp::CreateEntry(OpEntry::CreateEntry { app_entry, action })
        | FlatOp::CreateRecord(OpRecord::CreateEntry { app_entry, action }) => {
            validate_entry(app_entry, action, seats)
        }
        FlatOp::Link(OpLink::CreateLink { link_type, action })
        | FlatOp::CreateRecord(OpRecord::CreateLink { link_type, action }) => {
            validate_link(link_type, action)
        }
        FlatOp::CreateEntry(OpEntry::UpdateEntry { .. })
        | FlatOp::CreateRecord(
            OpRecord::UpdateEntry { .. }
            | OpRecord::UpdatePrivateEntry { .. }
            | OpRecord::DeleteEntry { .. },
        )
        | FlatOp::Delete(_) => invalid(APPEND_ONLY),
        FlatOp::Link(OpLink::DeleteLink { action, .. })
        | FlatOp::CreateRecord(OpRecord::DeleteLink { action, .. }) => validate_unlink(action),
        _ => valid(),
    }
}

/// A table forgets nothing. In the lobby, whoever posted an offer may take it off the list.
fn validate_unlink(action: TypedAction<DeleteLinkData>) -> ExternResult<ValidateCallbackResult> {
    let link = must_get_action(action.link_add_address.clone())?;
    let ActionData::CreateLink(data) = &link.action().data else {
        return invalid("that is not a link");
    };
    match LinkTypes::from_type(data.zome_index, data.link_type)? {
        Some(LinkTypes::LobbyToOffer) if link.action().author() == action.author() => valid(),
        _ => invalid("links are append-only, but for your own offers"),
    }
}

/// An agent may only index its own entries, and only where they belong.
fn validate_link(
    link_type: LinkTypes,
    action: TypedAction<CreateLinkData>,
) -> ExternResult<ValidateCallbackResult> {
    let Some(target) = action.target_address.clone().into_action_hash() else {
        return invalid("links must point at an action");
    };
    let record = must_get_valid_record(target)?;
    if *record.action().author() != *action.author() {
        return invalid("only an entry's author may link it");
    }
    let home = match (link_type, game_entry(&record)) {
        (LinkTypes::RoundToEntry, _) => match game_entry(&record).as_ref().and_then(entry_round) {
            Some(round) => round_anchor(round)?,
            None => return invalid("round links must point at a public game entry"),
        },
        (LinkTypes::LobbyToOffer, Some(EntryTypes::Offer(_))) => lobby_anchor()?,
        (LinkTypes::OfferToReply, Some(EntryTypes::Accept(e))) => e.offer.into(),
        (LinkTypes::OfferToReply, Some(EntryTypes::Match(e))) => e.offer.into(),
        _ => return invalid("this kind of link cannot point at that entry"),
    };
    if home != action.base_address {
        return invalid("entry is linked in the wrong place");
    }
    valid()
}

fn valid() -> ExternResult<ValidateCallbackResult> {
    Ok(ValidateCallbackResult::Valid)
}
fn invalid(why: impl Into<String>) -> ExternResult<ValidateCallbackResult> {
    Ok(ValidateCallbackResult::Invalid(why.into()))
}

/// Turn a rule into an early `Invalid`.
macro_rules! require {
    ($ok:expr, $why:expr) => {
        if !$ok {
            return invalid($why);
        }
    };
}

fn validate_entry(
    entry: EntryTypes,
    action: TypedAction<CreateData>,
    seats: Option<Seats>,
) -> ExternResult<ValidateCallbackResult> {
    let in_lobby = matches!(
        entry,
        EntryTypes::Offer(_) | EntryTypes::Accept(_) | EntryTypes::Match(_)
    );
    match (seats, in_lobby) {
        (None, true) => validate_lobby_entry(entry, action),
        (Some(s), false) => validate_table_entry(entry, action, s),
        (None, false) => invalid("no cards are dealt in the lobby"),
        (Some(_), true) => invalid("offers belong in the lobby, not at a table"),
    }
}

fn validate_lobby_entry(
    entry: EntryTypes,
    action: TypedAction<CreateData>,
) -> ExternResult<ValidateCallbackResult> {
    match entry {
        EntryTypes::Offer(o) => {
            require!(valid_timeout(o.move_timeout_secs), "move timeout is out of range");
            require!(
                (1..MAX_PLAYERS).contains(&(o.max_players as usize)),
                "a table seats two to six"
            );
        }
        EntryTypes::Accept(a) => {
            let offer = fact::<Offer>(&a.offer)?;
            require!(offer.author != *action.author(), "you cannot accept your own offer");
        }
        EntryTypes::Match(m) => {
            let offer = fact::<Offer>(&m.offer)?;
            require!(offer.author == *action.author(), "only the offer's author seats players");
            require!(
                (1..=offer.entry.max_players as usize).contains(&m.accepts.len()),
                "wrong number of players for this offer"
            );
            let mut players = Vec::new();
            for a in &m.accepts {
                let accept = fact::<Accept>(a)?;
                require!(accept.entry.offer == m.offer, "that accept answers a different offer");
                players.push(accept.author);
            }
            require!(!has_duplicates(&players), "one agent cannot hold two seats");
        }
        _ => {}
    }
    valid()
}

fn validate_table_entry(
    entry: EntryTypes,
    action: TypedAction<CreateData>,
    seats: Seats,
) -> ExternResult<ValidateCallbackResult> {
    let me = action.author();
    /// The hand at `point`, with my place in it.
    fn mine(point: &Point, round: u32, me: &AgentPubKey, seats: &Seats) -> ExternResult<(Play, usize)> {
        let play = replay(point, seats)?;
        if play.open.round != round {
            return Err(guest_err("that is a different hand"));
        }
        let who = play.open.place(me).ok_or_else(|| guest_err("you are not in this hand"))?;
        Ok((play, who))
    }
    const BAD_SHARE: &str = "that is not your share of those cards";
    match entry {
        EntryTypes::Offer(_) | EntryTypes::Accept(_) | EntryTypes::Match(_) => {
            return invalid("offers belong in the lobby, not at a table")
        }

        // Private and local.
        EntryTypes::SecretSeed(_) => {}

        EntryTypes::HandKey(k) => {
            require!(k.key.verify(&context(k.round, me)?).is_ok(), "that key is not yours");
        }

        EntryTypes::HandOpen(o) => {
            require!(me == seats.host(), "only the host starts a hand");
            let mut dealt_in = Vec::new();
            for kh in &o.keys {
                let k = fact::<HandKey>(kh)?;
                require!(k.entry.round == o.round, "that key is for a different hand");
                dealt_in.push(seats.seat(&k.author));
            }
            require!(
                dealt_in.windows(2).all(|w| w[0] < w[1]),
                "keys must be listed once each, in seat order"
            );
            let dealt_in: Vec<_> = dealt_in.into_iter().flatten().collect();
            require!(dealt_in.len() >= MIN_PLAYERS, "it takes two to play");
            let stacks = stacks_before(&o.prev, &seats)?;
            require!(dealt_in.iter().all(|s| stacks[*s] > 0), "that player is out of chips");
            let last = match &o.prev {
                Some(prev) => {
                    let end = fact::<HandEnd>(prev)?.entry;
                    require!(end.round.checked_add(1) == Some(o.round), "hands follow in order");
                    Some(fact::<HandOpen>(&end.open)?.entry.button)
                }
                None => {
                    require!(o.round == 0, "only the first hand follows no other");
                    None
                }
            };
            require!(next_button(last, &dealt_in) == Some(o.button), "the button moves on by one");
        }

        EntryTypes::DeckShuffle(s) => {
            let open = Opened::load(&s.open, &seats)?;
            require!(open.round == s.round, "that is a different hand");
            let before = shuffles(&s.prev, &s.open)?;
            require!(
                open.players.get(before.len()).is_some_and(|p| p.agent == *me),
                "it is not your turn to shuffle"
            );
            let deck = match before.last() {
                Some(last) => last.entry.shuffle.deck().map_err(|e| guest_err(format!("{e:?}")))?,
                None => Deck::fresh(),
            };
            let checked = s.shuffle.verify(&open.joint_key()?, &deck, &context(s.round, me)?);
            require!(checked.is_ok(), "that is not a fair shuffle");
        }

        EntryTypes::HoleShares(h) => {
            let nothing_yet = Point { deck: h.deck, after: None, shares: Vec::new() };
            let (play, who) = mine(&nothing_yet, h.round, me, &seats)?;
            require!(play.check_shares(who, &play.others_holes(who), &h.shares)?, BAD_SHARE);
        }

        EntryTypes::BoardShares(b) => {
            let (play, who) = mine(&b.at, b.round, me, &seats)?;
            let Waiting::Board { from, up_to } = &play.waiting else {
                return invalid(NOT_NOW);
            };
            require!(
                from.contains(&who) && from.len() == play.hand.live().count(),
                "shares are given independently of each other"
            );
            require!(play.check_shares(who, &play.board_to(*up_to), &b.shares)?, BAD_SHARE);
        }

        EntryTypes::Move(m) => {
            let (mut play, who) = mine(&m.at, m.round, me, &seats)?;
            require!(play.check_shares(who, &play.owed_with(m.action), &m.shares)?, BAD_SHARE);
            play.act(who, &m, action.timestamp())?;
        }

        EntryTypes::Show(s) => {
            let (play, who) = mine(&s.at, s.round, me, &seats)?;
            require!(play.waiting == Waiting::Showdown, NOT_NOW);
            require!(!play.hand.seats[who].folded, "you folded");
            require!(
                s.shares.is_empty() || play.check_shares(who, &hole_positions(who), &s.shares)?,
                BAD_SHARE
            );
        }

        EntryTypes::HandEnd(e) => {
            let end = ending(&e.open, &e.reached, &seats)?;
            require!(end.open.round == e.round, "that is a different hand");
            require!(end.open.stacks_after(&end.net) == e.stacks, "the chips do not add up");
            require!(
                end.not_before.map_or(true, |due| action.timestamp() >= due),
                "they still have time"
            );
        }
    }
    valid()
}

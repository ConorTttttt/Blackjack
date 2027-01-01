//! Integrity zome for the Blackjack DNA.
//!
//! The same DNA plays two parts, told apart by its properties:
//! - **lobby** (no properties): dealers post offers, players accept them. No
//!   cards are ever dealt here.
//! - **table** ([`TableProps`]): one clone per match, one dealer and up to five
//!   players. The seats are part of the DNA hash, and nothing authored by anyone
//!   else is valid.
//!
//! A round at a table is a chain of entries, each naming what it builds on:
//!
//! ```text
//! ShoeCommit <- Bet (hidden seed) <- RoundOpen <- SeedReveal <- RoundStart
//!   <- Deal / PlayerMove / Timeout ... <- ShoeReveal <- Settlement
//! ```
//!
//! `validate` enforces the rules on every link, so a `Deal` whose Merkle proof
//! does not open the committed root is *invalid*, not merely ignored. What it
//! cannot see is what an entry leaves out; readers check that against the
//! records they hold (see `judge` in the coordinator).

use std::collections::BTreeMap;

use hdi::prelude::*;

use blackjack_core::{
    deal_order, dealer_defaults, hole_seq, is_legal_deck, joint_seed, play, seed_hash,
    seed_withheld, settle_hand, verify_card_proof, Card, CardProof, HandResult, Next, PlayerAction,
    Round, DECK_SIZE, LANE, MAX_PLAYERS,
};

// ---------------------------------------------------------------- the seats

/// Bounds on how long a seat may take over one move.
pub const MIN_MOVE_TIMEOUT_SECS: u32 = 5;
pub const MAX_MOVE_TIMEOUT_SECS: u32 = 3600;

/// The properties of a table clone: who sits where, and how long each may take.
/// Keys are in their usual `uhCAk…` text form, as properties travel as YAML.
#[derive(Serialize, Deserialize, SerializedBytes, Debug, Clone, PartialEq, Eq)]
pub struct TableProps {
    pub dealer: String,
    /// In seat order.
    pub players: Vec<String>,
    pub move_timeout_secs: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Seats {
    pub dealer: AgentPubKey,
    pub players: Vec<AgentPubKey>,
    pub move_timeout_secs: u32,
}

impl Seats {
    pub fn player_seat(&self, who: &AgentPubKey) -> Option<usize> {
        self.players.iter().position(|p| p == who)
    }
    pub fn seated(&self, who: &AgentPubKey) -> bool {
        self.dealer == *who || self.player_seat(who).is_some()
    }
    /// The moment `rounds` move limits after `t`.
    fn after(&self, t: Timestamp, rounds: i64) -> Timestamp {
        let wait = i64::from(self.move_timeout_secs) * 1_000_000 * rounds;
        Timestamp::from_micros(t.as_micros().saturating_add(wait))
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
    let seats = Seats {
        dealer: key(&p.dealer)?,
        players: p.players.iter().map(key).collect::<ExternResult<_>>()?,
        move_timeout_secs: p.move_timeout_secs,
    };
    if !(1..=MAX_PLAYERS).contains(&seats.players.len()) {
        return Err(bad("a table seats one to five players"));
    }
    if has_duplicates(&seats.players) || seats.players.contains(&seats.dealer) {
        return Err(bad("one agent cannot hold two seats"));
    }
    if !valid_timeout(p.move_timeout_secs) {
        return Err(bad("move timeout is out of range"));
    }
    Ok(Some(seats))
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

/// "I will deal; who wants to play?"
#[hdk_entry_helper]
#[derive(Clone)]
pub struct Offer {
    pub max_players: u8,
    pub move_timeout_secs: u32,
}

/// "Deal me in."
#[hdk_entry_helper]
#[derive(Clone)]
pub struct Accept {
    pub offer: ActionHash,
}

/// The dealer closes the table to newcomers. Its action hash seeds the table's
/// private network; `accepts` fixes the seat order.
#[hdk_entry_helper]
#[derive(Clone)]
pub struct Match {
    pub offer: ActionHash,
    pub accepts: Vec<ActionHash>,
}

// ------------------------------------------------------------- table entries

/// The dealer seals a shoe for one round. Published before any bet.
#[hdk_entry_helper]
#[derive(Clone)]
pub struct ShoeCommit {
    pub round: u32,
    pub merkle_root: [u8; 32],
    pub deck_count: u16,
}

/// Largest wager, so doubling and payouts can never overflow.
pub const MAX_BET: u32 = 1_000_000;

/// A player's wager, with a commitment to their part of the shuffle.
#[hdk_entry_helper]
#[derive(Clone)]
pub struct Bet {
    pub round: u32,
    pub amount: u32,
    /// `seed_hash(seed)`. The seed stays hidden until the dealer has fixed which
    /// bets are in; otherwise the dealer, who knows the deck, could pick the set
    /// of bets that suits it.
    pub seed_hash: [u8; 32],
    pub commit: ActionHash,
}

/// The dealer closes betting. Every bet listed, in seat order, is now live.
#[hdk_entry_helper]
#[derive(Clone)]
pub struct RoundOpen {
    pub round: u32,
    pub commit: ActionHash,
    pub bets: Vec<ActionHash>,
}

/// A player opens their seed.
#[hdk_entry_helper]
#[derive(Clone)]
pub struct SeedReveal {
    pub round: u32,
    pub open: ActionHash,
    pub bet: ActionHash,
    pub seed: [u8; 32],
}

/// The dealer fixes the deal order from the revealed seeds, in seat order. A bet
/// may only be missing once its time to reveal has run out, and is then lost.
#[hdk_entry_helper]
#[derive(Clone)]
pub struct RoundStart {
    pub round: u32,
    pub open: ActionHash,
    pub reveals: Vec<ActionHash>,
}

/// The dealer places one card. Face-up cards carry `card` + `proof`; the hole
/// card is first published face-down (both `None`), then again face-up.
#[hdk_entry_helper]
#[derive(Clone)]
pub struct Deal {
    pub round: u32,
    pub start: ActionHash,
    pub seq: u16,
    pub deal_index: u16,
    pub card: Option<Card>,
    pub proof: Option<CardProof>,
}

/// One player decision; `step` counts that player's own decisions.
#[hdk_entry_helper]
#[derive(Clone)]
pub struct PlayerMove {
    pub round: u32,
    pub start: ActionHash,
    pub step: u16,
    pub action: PlayerAction,
}

/// What has happened in a started round, as its author sees it.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct Evidence {
    pub start: ActionHash,
    pub deals: Vec<ActionHash>,
    pub moves: Vec<ActionHash>,
    pub timeouts: Vec<ActionHash>,
}

/// The dealer moves play on past a silent player, who stands on what they have.
#[hdk_entry_helper]
#[derive(Clone)]
pub struct Timeout {
    pub round: u32,
    /// Index into the round's live hands.
    pub hand: u8,
    pub step: u16,
    /// When the player's time ran out. A move dated before this still counts.
    pub deadline: Timestamp,
    pub evidence: Evidence,
}

/// The dealer opens the round's shoe for audit.
#[hdk_entry_helper]
#[derive(Clone)]
pub struct ShoeReveal {
    pub round: u32,
    pub commit: ActionHash,
    pub cards: Vec<Card>,
    pub salt: [u8; 32],
}

/// "This round is over." It carries no result of its own: everyone recomputes
/// that from the evidence with [`verdict`]. Valid when the round was played out
/// and audited, or when the dealer has run out of time.
#[hdk_entry_helper]
#[derive(Clone)]
pub struct Settlement {
    pub round: u32,
    pub open: ActionHash,
    /// Seeds revealed, if the dealer never started the round.
    pub reveals: Vec<ActionHash>,
    pub evidence: Option<Evidence>,
    pub shoe_reveal: Option<ActionHash>,
}

/// The dealer's one secret per round: the shoe order and master salt behind the
/// commitment. Private, so a restarted dealer can still deal and, later, reveal.
#[hdk_entry_helper]
#[derive(Clone)]
pub struct SealedShoe {
    pub round: u32,
    pub cards: Vec<Card>,
    pub salt: [u8; 32],
}

/// The seed behind a `Bet`, kept privately until it is time to reveal it.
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
    ShoeCommit(ShoeCommit),
    Bet(Bet),
    RoundOpen(RoundOpen),
    SeedReveal(SeedReveal),
    RoundStart(RoundStart),
    Deal(Deal),
    PlayerMove(PlayerMove),
    Timeout(Timeout),
    ShoeReveal(ShoeReveal),
    Settlement(Settlement),
    #[entry_type(visibility = "private")]
    SealedShoe(SealedShoe),
    #[entry_type(visibility = "private")]
    SecretSeed(SecretSeed),
}

#[hdk_link_types]
pub enum LinkTypes {
    /// From a per-round path anchor to each of that round's entries.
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

/// The round a public game entry belongs to.
pub fn record_round(record: &Record) -> Option<u32> {
    match game_entry(record)? {
        EntryTypes::ShoeCommit(e) => Some(e.round),
        EntryTypes::Bet(e) => Some(e.round),
        EntryTypes::RoundOpen(e) => Some(e.round),
        EntryTypes::SeedReveal(e) => Some(e.round),
        EntryTypes::RoundStart(e) => Some(e.round),
        EntryTypes::Deal(e) => Some(e.round),
        EntryTypes::PlayerMove(e) => Some(e.round),
        EntryTypes::Timeout(e) => Some(e.round),
        EntryTypes::ShoeReveal(e) => Some(e.round),
        EntryTypes::Settlement(e) => Some(e.round),
        EntryTypes::Offer(_)
        | EntryTypes::Accept(_)
        | EntryTypes::Match(_)
        | EntryTypes::SealedShoe(_)
        | EntryTypes::SecretSeed(_) => None,
    }
}

/// A concrete game entry, extractable from the typed enum.
pub trait GameEntry: Sized {
    fn pick(entry: EntryTypes) -> Option<Self>;
}
macro_rules! game_entries {
    ($($t:ident),*) => {$(
        impl GameEntry for $t {
            fn pick(entry: EntryTypes) -> Option<Self> {
                match entry {
                    EntryTypes::$t(e) => Some(e),
                    _ => None,
                }
            }
        }
    )*};
}
game_entries!(
    Offer, Accept, Match, ShoeCommit, Bet, RoundOpen, SeedReveal, RoundStart, Deal, PlayerMove,
    Timeout, ShoeReveal, Settlement, SealedShoe, SecretSeed
);

// ------------------------------------------------- reading a round's evidence

/// A valid, correctly typed entry with who wrote it and when.
pub struct Fact<T> {
    pub entry: T,
    pub author: AgentPubKey,
    pub at: Timestamp,
    /// Position on the author's chain; the earlier of two duplicates stands.
    pub chain_seq: u32,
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
        chain_seq: action.action_seq(),
    })
}

/// One live bet.
#[derive(Clone)]
pub struct LiveBet {
    pub hash: ActionHash,
    pub player: AgentPubKey,
    pub amount: u32,
}

/// The bets a `RoundOpen` made live, in seat order.
pub struct OpenRound {
    pub round: u32,
    pub commit: ActionHash,
    pub bets: Vec<LiveBet>,
    pub at: Timestamp,
}

pub fn open_round(open: &ActionHash) -> ExternResult<OpenRound> {
    let o = fact::<RoundOpen>(open)?;
    let bets = o
        .entry
        .bets
        .iter()
        .map(|hash| {
            let b = fact::<Bet>(hash)?;
            Ok(LiveBet {
                hash: hash.clone(),
                player: b.author,
                amount: b.entry.amount,
            })
        })
        .collect::<ExternResult<_>>()?;
    Ok(OpenRound {
        round: o.entry.round,
        commit: o.entry.commit,
        bets,
        at: o.at,
    })
}

/// A started round: who is playing it and the order the shoe is dealt in.
pub struct StartedRound {
    pub open: OpenRound,
    pub open_hash: ActionHash,
    pub reveals: Vec<ActionHash>,
    /// The bets being played: those whose seed was revealed.
    pub hands: Vec<LiveBet>,
    pub root: [u8; 32],
    pub order: Vec<u16>,
    pub at: Timestamp,
}

pub fn started_round(start: &ActionHash) -> ExternResult<StartedRound> {
    let s = fact::<RoundStart>(start)?;
    let open = open_round(&s.entry.open)?;
    let root = fact::<ShoeCommit>(&open.commit)?.entry.merkle_root;
    let mut seeds = Vec::new();
    let mut hands = Vec::new();
    for rh in &s.entry.reveals {
        let r = fact::<SeedReveal>(rh)?.entry;
        seeds.push(r.seed);
        hands.extend(open.bets.iter().find(|b| b.hash == r.bet).cloned());
    }
    Ok(StartedRound {
        open,
        open_hash: s.entry.open,
        reveals: s.entry.reveals,
        hands,
        order: deal_order(&root, &joint_seed(&seeds)),
        root,
        at: s.at,
    })
}

/// The state some evidence amounts to, and how long things have been still.
/// Hands are played side by side, so each has its own clock.
pub struct Weighed {
    pub round: Round,
    /// The last thing that moved each hand forward.
    pub hand_last: Vec<Timestamp>,
    /// The last thing that moved the round forward at all.
    pub last: Timestamp,
}

impl Weighed {
    /// The moment from which the dealer has kept someone waiting, or `None` if
    /// it is only players the round is waiting on.
    fn dealer_owes_since(&self, audited: bool) -> Option<Timestamp> {
        if self.round.fault || (self.round.played_out() && !audited) {
            return Some(self.last);
        }
        self.round
            .owed
            .iter()
            .map(|o| o.hand.map_or(self.last, |h| self.hand_last[h]))
            .min()
    }
}

pub fn weigh(started: &StartedRound, ev: &Evidence) -> ExternResult<Weighed> {
    let n = started.hands.len();
    // Dealt times by lane; the dealer's lane is `n`.
    let mut dealt = vec![started.at; n + 1];
    let mut opened_at = started.at;
    let mut face_up = BTreeMap::new();
    let mut hole_dealt = false;
    for dh in &ev.deals {
        let d = fact::<Deal>(dh)?;
        if d.entry.start != ev.start {
            return Err(guest_err("a referenced deal belongs to a different round"));
        }
        let (lane, k) = (d.entry.seq as usize / LANE, d.entry.seq as usize % LANE);
        let opening = k < 2 && (d.entry.seq != hole_seq(n) || d.entry.card.is_none());
        if opening {
            opened_at = opened_at.max(d.at);
        } else if let Some(at) = dealt.get_mut(lane) {
            *at = (*at).max(d.at);
        }
        hole_dealt |= d.entry.seq == hole_seq(n);
        if let Some(card) = d.entry.card {
            face_up.insert(d.entry.seq, card);
        }
    }

    // Each hand's decision per step: the first on the player's own chain, so
    // nobody can see a card and then rewrite the choice that drew it...
    let mut steps: Vec<BTreeMap<u16, (u32, PlayerAction, Timestamp)>> = vec![BTreeMap::new(); n];
    for mh in &ev.moves {
        let m = fact::<PlayerMove>(mh)?;
        if m.entry.start != ev.start {
            return Err(guest_err("a referenced move belongs to a different round"));
        }
        let Some(hand) = started.hands.iter().position(|h| h.player == m.author) else {
            return Err(guest_err("a referenced move is by someone with no live hand"));
        };
        let new = (m.chain_seq, m.entry.action, m.at);
        steps[hand]
            .entry(m.entry.step)
            .and_modify(|old| {
                if new.0 < old.0 {
                    *old = new;
                }
            })
            .or_insert(new);
    }
    // ...unless their time had run out by then, when they stood.
    for th in &ev.timeouts {
        let t = fact::<Timeout>(th)?;
        if t.entry.evidence.start != ev.start {
            return Err(guest_err("a referenced timeout belongs to a different round"));
        }
        let slot = &mut steps[t.entry.hand as usize];
        if slot.get(&t.entry.step).is_some_and(|(_, _, at)| *at <= t.entry.deadline) {
            return Err(guest_err("a timeout overrides a move made in time"));
        }
        slot.insert(t.entry.step, (0, PlayerAction::Stand, t.at));
    }

    let ordered: Vec<Vec<(PlayerAction, Timestamp)>> = steps
        .into_iter()
        .map(|slot| {
            slot.into_iter()
                .enumerate()
                .take_while(|(i, (step, _))| *i == *step as usize)
                .map(|(_, (_, (_, action, at)))| (action, at))
                .collect()
        })
        .collect();
    let actions: Vec<Vec<PlayerAction>> = ordered
        .iter()
        .map(|a| a.iter().map(|(act, _)| *act).collect())
        .collect();
    let round = play(&face_up, hole_dealt, &actions);
    // Only decisions that took effect move the clock; noise cannot stretch it.
    let hand_last: Vec<Timestamp> = round
        .hands
        .iter()
        .zip(&ordered)
        .zip(&dealt)
        .map(|((hand, acts), dealt)| {
            let decided = acts[..hand.used].iter().map(|(_, at)| *at);
            decided.fold(opened_at.max(*dealt), |a, b| a.max(b))
        })
        .collect();
    let last = hand_last.iter().fold(dealt[n], |a, b| a.max(*b));
    Ok(Weighed {
        round,
        hand_last,
        last,
    })
}

/// The result of one live bet.
#[derive(Clone)]
pub struct BetResult {
    pub bet: LiveBet,
    pub result: HandResult,
}

pub struct Verdict {
    pub results: Vec<BetResult>,
    /// The dealer had this long to act and did not. `None` if played out.
    pub dealer_overdue: Option<Timestamp>,
}

/// What a settlement comes to, or why it is not one yet.
pub fn verdict(s: &Settlement, seats: &Seats) -> ExternResult<Verdict> {
    let withheld = |bet: &LiveBet| BetResult {
        bet: bet.clone(),
        result: seed_withheld(bet.amount),
    };

    let Some(ev) = &s.evidence else {
        let open = open_round(&s.open)?;
        if open.round != s.round {
            return Err(guest_err("settlement mixes rounds"));
        }
        let mut last = open.at;
        let mut revealed = Vec::new();
        for rh in &s.reveals {
            let r = fact::<SeedReveal>(rh)?;
            if r.entry.open != s.open {
                return Err(guest_err("a referenced seed belongs to a different round"));
            }
            last = last.max(r.at);
            revealed.push(r.entry.bet);
        }
        // Everyone still silent gets their time first, then the dealer does.
        let overdue = if open.bets.iter().all(|b| revealed.contains(&b.hash)) {
            seats.after(last, 1)
        } else {
            seats.after(open.at, 2)
        };
        let results = open
            .bets
            .iter()
            .map(|b| {
                if !revealed.contains(&b.hash) {
                    return withheld(b);
                }
                let unplayed = play(&BTreeMap::new(), false, &[vec![]]);
                BetResult {
                    bet: b.clone(),
                    result: dealer_defaults(&unplayed, 0, b.amount),
                }
            })
            .collect();
        return Ok(Verdict {
            results,
            dealer_overdue: Some(overdue),
        });
    };

    let started = started_round(&ev.start)?;
    if started.open_hash != s.open || started.open.round != s.round {
        return Err(guest_err("settlement mixes rounds"));
    }
    let audited = match &s.shoe_reveal {
        Some(rh) if fact::<ShoeReveal>(rh)?.entry.commit != started.open.commit => {
            return Err(guest_err("settlement cites the reveal of a different shoe"))
        }
        found => found.is_some(),
    };
    let w = weigh(&started, ev)?;
    let owes_since = w.dealer_owes_since(audited);
    let played_out = w.round.played_out() && audited;
    if !played_out && owes_since.is_none() {
        return Err(guest_err("the round is waiting on a player"));
    }
    let results = started
        .open
        .bets
        .iter()
        .map(|b| {
            let Some(i) = started.hands.iter().position(|h| h.hash == b.hash) else {
                return withheld(b);
            };
            let settle = if played_out { settle_hand } else { dealer_defaults };
            BetResult {
                bet: b.clone(),
                result: settle(&w.round, i, b.amount),
            }
        })
        .collect();
    Ok(Verdict {
        results,
        dealer_overdue: owes_since.map(|t| seats.after(t, 1)),
    })
}

/// When a silent player may be moved past, given when their hand last moved.
pub fn player_deadline(seats: &Seats, last: Timestamp) -> Timestamp {
    seats.after(last, 1)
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
        (LinkTypes::RoundToEntry, _) => match record_round(&record) {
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
                (1..=MAX_PLAYERS).contains(&(o.max_players as usize)),
                "a table seats one to five players"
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
    let is_dealer = *me == seats.dealer;
    match entry {
        EntryTypes::Offer(_) | EntryTypes::Accept(_) | EntryTypes::Match(_) => {
            return invalid("offers belong in the lobby, not at a table")
        }

        // Private and local; their honesty is proved by what is published later.
        EntryTypes::SealedShoe(_) | EntryTypes::SecretSeed(_) => {}

        EntryTypes::ShoeCommit(c) => {
            require!(is_dealer, "only the dealer may seal a shoe");
            require!(c.deck_count as usize == DECK_SIZE, "a shoe holds 52 cards");
        }

        EntryTypes::Bet(b) => {
            require!(!is_dealer, "the dealer cannot bet");
            require!((1..=MAX_BET).contains(&b.amount), "bet is out of range");
            let commit = fact::<ShoeCommit>(&b.commit)?;
            require!(commit.entry.round == b.round, "bet is for a different round's shoe");
        }

        EntryTypes::RoundOpen(o) => {
            require!(is_dealer, "only the dealer closes betting");
            require!(!o.bets.is_empty(), "a round needs at least one bet");
            require!(
                fact::<ShoeCommit>(&o.commit)?.entry.round == o.round,
                "opening mixes rounds"
            );
            let mut order = Vec::new();
            for bh in &o.bets {
                let bet = fact::<Bet>(bh)?;
                require!(bet.entry.commit == o.commit, "that bet was placed on a different shoe");
                order.push(seats.player_seat(&bet.author));
            }
            require!(
                order.windows(2).all(|w| w[0] < w[1]),
                "bets must be listed once each, in seat order"
            );
        }

        EntryTypes::SeedReveal(r) => {
            let open = fact::<RoundOpen>(&r.open)?.entry;
            let bet = fact::<Bet>(&r.bet)?;
            require!(open.round == r.round, "seed is for a different round");
            require!(open.bets.contains(&r.bet), "that bet is not in this round");
            require!(bet.author == *me, "only the bettor reveals their seed");
            require!(
                seed_hash(&r.seed) == bet.entry.seed_hash,
                "seed does not match the one locked in with the bet"
            );
        }

        EntryTypes::RoundStart(s) => {
            require!(is_dealer, "only the dealer starts the round");
            let open = open_round(&s.open)?;
            require!(open.round == s.round, "start mixes rounds");
            require!(!s.reveals.is_empty(), "nobody revealed a seed");
            let mut order = Vec::new();
            for rh in &s.reveals {
                let r = fact::<SeedReveal>(rh)?.entry;
                require!(r.open == s.open, "that seed belongs to a different round");
                order.push(open.bets.iter().position(|b| b.hash == r.bet));
            }
            require!(
                order.windows(2).all(|w| w[0] < w[1]),
                "seeds must be listed once each, in seat order"
            );
            require!(
                order.len() == open.bets.len() || action.timestamp() >= seats.after(open.at, 1),
                "a player still has time to reveal their seed"
            );
        }

        EntryTypes::Deal(d) => {
            require!(is_dealer, "only the dealer deals");
            let started = started_round(&d.start)?;
            require!(started.open.round == d.round, "deal is for a different round");
            require!((d.seq as usize) < DECK_SIZE, "deal sequence is out of range");
            require!(
                d.deal_index == started.order[d.seq as usize],
                "deal came from the wrong sealed index"
            );
            match (&d.card, &d.proof) {
                (None, None) => require!(
                    d.seq == hole_seq(started.hands.len()),
                    "only the hole card may be dealt face-down"
                ),
                (Some(card), Some(proof)) => require!(
                    verify_card_proof(&started.root, d.deal_index, card, proof),
                    "deal is not backed by the shoe commitment"
                ),
                _ => return invalid("a face-up deal needs both a card and a proof"),
            }
        }

        EntryTypes::PlayerMove(m) => {
            let started = started_round(&m.start)?;
            require!(started.open.round == m.round, "move is for a different round");
            require!(
                started.hands.iter().any(|h| h.player == *me),
                "you have no live hand in this round"
            );
        }

        EntryTypes::Timeout(t) => {
            require!(is_dealer, "only the dealer moves play on");
            let started = started_round(&t.evidence.start)?;
            require!(started.open.round == t.round, "timeout is for a different round");
            let w = weigh(&started, &t.evidence)?;
            let hand = t.hand as usize;
            require!(
                w.round.hands.get(hand).is_some_and(|h| {
                    h.next == Next::Decide && h.used == t.step as usize
                }),
                "the round is not waiting on that decision"
            );
            require!(
                t.deadline == player_deadline(&seats, w.hand_last[hand]),
                "timeout states the wrong deadline"
            );
            require!(action.timestamp() >= t.deadline, "the time limit has not passed yet");
        }

        EntryTypes::ShoeReveal(r) => {
            require!(is_dealer, "only the dealer reveals the shoe");
            let commit = fact::<ShoeCommit>(&r.commit)?.entry;
            require!(commit.round == r.round, "reveal is for a different round");
            require!(is_legal_deck(&r.cards), "revealed shoe is not a legal 52-card deck");
            require!(
                blackjack_core::reveal_matches_root(&r.cards, &r.salt, &commit.merkle_root),
                "revealed shoe does not rebuild the committed root"
            );
        }

        EntryTypes::Settlement(s) => {
            if let Some(overdue) = verdict(&s, &seats)?.dealer_overdue {
                // A dealer may close out a round nobody revealed a seed for, but
                // never declare its own default on better terms.
                require!(
                    !is_dealer || (s.evidence.is_none() && s.reveals.is_empty()),
                    "the round is waiting on the dealer"
                );
                require!(action.timestamp() >= overdue, "the time limit has not passed yet");
            }
        }
    }
    valid()
}

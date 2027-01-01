//! Integrity zome for the coup DNA: Dragon Tiger, Baccarat, Andar Bahar,
//! Roulette, Sic Bo and Three Card Poker.
//!
//! The same DNA plays two parts, told apart by its properties:
//! - **lobby** (no properties): dealers post offers for any of the games, players
//!   accept them. No cards are ever dealt here.
//! - **table** ([`TableProps`]): one clone per match, for one game, one dealer
//!   and up to five players. The seats are part of the DNA hash, and nothing
//!   authored by anyone else is valid.
//!
//! A round is a short chain of entries, each naming what it builds on:
//!
//! ```text
//! ShoeCommit <- Bet (hidden seed) <- RoundOpen <- SeedReveal <- Deal
//! ```
//!
//! Nobody decides anything after the bet, so once the seeds are open the result
//! is already fixed. The `Deal` just opens the whole sealed deck, and everyone
//! computes the same coup from it. If the dealer never publishes one, any player
//! may publish a `Claim` instead.
//!
//! Poker has one choice to make, so two more steps come before the `Deal`:
//!
//! ```text
//! ... SeedReveal <- Show (the players' cards) <- Decision (play or fold) <- Deal
//! ```
//!
//! `validate` cannot see what an entry leaves out; readers check that against
//! the records they hold (see `judge` in the coordinator).
//!
//! The lobby, seating and entry plumbing repeat `table_integrity` on purpose:
//! sharing code with that zome would change its wasm, and so the Blackjack DNA
//! hash, which cuts existing players off from each other.

use hdi::prelude::*;

use blackjack_core::{
    deal_order, is_legal_deck, joint_seed, reveal_matches_root, seed_hash, verify_card_proof,
    Card, CardProof, DECK_SIZE, MAX_PLAYERS,
};
use coup_core::{
    check_stakes, dealer_defaults, poker, seed_withheld, settle, BetResult, Coup, Game, Stake,
};

// ---------------------------------------------------------------- the seats

/// Bounds on how long a seat may take over one step.
pub const MIN_MOVE_TIMEOUT_SECS: u32 = 5;
pub const MAX_MOVE_TIMEOUT_SECS: u32 = 3600;

/// The properties of a table clone: the game, who sits where, and how long
/// each may take.
/// Keys are in their usual `uhCAk…` text form, as properties travel as YAML.
#[derive(Serialize, Deserialize, SerializedBytes, Debug, Clone, PartialEq, Eq)]
pub struct TableProps {
    pub game: Game,
    pub dealer: String,
    /// In seat order.
    pub players: Vec<String>,
    pub move_timeout_secs: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Seats {
    pub game: Game,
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
        game: p.game,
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
    pub game: Game,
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

/// The dealer seals a deck for one round. Published before any bet.
#[hdk_entry_helper]
#[derive(Clone)]
pub struct ShoeCommit {
    pub round: u32,
    pub merkle_root: [u8; 32],
    pub deck_count: u16,
}

/// A player's wager, with a commitment to their part of the shuffle.
#[hdk_entry_helper]
#[derive(Clone)]
pub struct Bet {
    pub round: u32,
    pub stakes: Vec<Stake>,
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

/// A card opened ahead of the rest of the deck.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct Shown {
    pub card: Card,
    pub proof: CardProof,
}

/// Poker: the dealer shows the players their cards, one hand for each of
/// `reveals`, which follow the same rules as a [`Deal`]'s. Everyone at the table
/// sees them; they play against the dealer, not each other.
#[hdk_entry_helper]
#[derive(Clone)]
pub struct Show {
    pub round: u32,
    pub open: ActionHash,
    pub reveals: Vec<ActionHash>,
    pub hands: Vec<Vec<Shown>>,
}

/// Poker: a player plays the hand they were shown, or folds it.
#[hdk_entry_helper]
#[derive(Clone)]
pub struct Decision {
    pub round: u32,
    pub show: ActionHash,
    pub play: bool,
}

/// The dealer opens the sealed deck, which settles the round. `reveals` are the
/// seeds, in seat order, that say which cards come out first. A bet may only be
/// missing once its time to reveal has run out, and is then lost.
#[hdk_entry_helper]
#[derive(Clone)]
pub struct Deal {
    pub round: u32,
    pub open: ActionHash,
    pub reveals: Vec<ActionHash>,
    /// Poker only: the hands these cards follow, and what the players made of
    /// them, in seat order. One may only be missing once its time has run out; the
    /// hand is then played by the book.
    pub show: Option<ActionHash>,
    pub decisions: Vec<ActionHash>,
    pub cards: Vec<Card>,
    pub salt: [u8; 32],
}

/// "The dealer ran out of time." Everyone who opened their seed is paid the most
/// their bet could have won.
#[hdk_entry_helper]
#[derive(Clone)]
pub struct Claim {
    pub round: u32,
    pub open: ActionHash,
    pub reveals: Vec<ActionHash>,
    /// As in a `Deal`, if it got as far as showing the hands.
    pub show: Option<ActionHash>,
    pub decisions: Vec<ActionHash>,
}

/// The dealer's one secret per round: the deck and salt behind the commitment.
/// Private, so a restarted dealer can still deal.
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
    Show(Show),
    Decision(Decision),
    Deal(Deal),
    Claim(Claim),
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
        EntryTypes::Show(e) => Some(e.round),
        EntryTypes::Decision(e) => Some(e.round),
        EntryTypes::Deal(e) => Some(e.round),
        EntryTypes::Claim(e) => Some(e.round),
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
    Offer, Accept, Match, ShoeCommit, Bet, RoundOpen, SeedReveal, Show, Decision, Deal,
    Claim, SealedShoe, SecretSeed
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
    pub stakes: Vec<Stake>,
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
                stakes: b.entry.stakes,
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

/// The seeds a `Deal` or `Claim` cites, checked against the round they open.
struct Seeds {
    values: Vec<[u8; 32]>,
    bets: Vec<ActionHash>,
    /// When the last of them was opened.
    last: Option<Timestamp>,
}

fn seeds(open_hash: &ActionHash, open: &OpenRound, reveals: &[ActionHash]) -> ExternResult<Seeds> {
    let mut out = Seeds {
        values: Vec::new(),
        bets: Vec::new(),
        last: None,
    };
    let mut order = Vec::new();
    for rh in reveals {
        let r = fact::<SeedReveal>(rh)?;
        if r.entry.open != *open_hash {
            return Err(guest_err("that seed belongs to a different round"));
        }
        order.push(open.bets.iter().position(|b| b.hash == r.entry.bet));
        out.values.push(r.entry.seed);
        out.bets.push(r.entry.bet);
        out.last = out.last.max(Some(r.at));
    }
    if !order.windows(2).all(|w| w[0] < w[1]) {
        return Err(guest_err("seeds must be listed once each, in seat order"));
    }
    Ok(out)
}

/// The last moment a player may open their seed.
pub fn seed_deadline(seats: &Seats, opened: Timestamp) -> Timestamp {
    seats.after(opened, 1)
}

/// A hand at poker, and what became of it.
#[derive(Clone)]
pub struct PlayedHand {
    pub bet: ActionHash,
    pub player: AgentPubKey,
    pub cards: [Card; 3],
    /// `None` if the player has not said.
    pub decision: Option<bool>,
}

impl PlayedHand {
    pub fn value(&self) -> poker::Value {
        poker::value(&self.cards)
    }
    pub fn played(&self) -> bool {
        self.decision.unwrap_or_else(|| poker::by_the_book(self.value()))
    }
}

/// The hands of a `Show`, with the decisions made on them.
pub struct Hands {
    pub list: Vec<PlayedHand>,
    pub at: Timestamp,
    /// When the last decision was made.
    last: Timestamp,
}

impl Hands {
    fn all_decided(&self) -> bool {
        self.list.iter().all(|h| h.decision.is_some())
    }
    fn of(&self, bet: &ActionHash) -> Option<&PlayedHand> {
        self.list.iter().find(|h| h.bet == *bet)
    }
}

/// The last moment a player may play or fold.
pub fn decision_deadline(seats: &Seats, shown: Timestamp) -> Timestamp {
    seats.after(shown, 1)
}

/// Read the hands a `Deal` or `Claim` builds on.
pub fn hands(
    open_hash: &ActionHash,
    open: &OpenRound,
    reveals: &[ActionHash],
    show_hash: &ActionHash,
    decisions: &[ActionHash],
) -> ExternResult<Hands> {
    let show = fact::<Show>(show_hash)?;
    if show.entry.open != *open_hash || show.entry.reveals != reveals {
        return Err(guest_err("those hands were dealt from different seeds"));
    }
    let seeds = seeds(open_hash, open, reveals)?;
    let mut list = Vec::new();
    for (bet, hand) in seeds.bets.iter().zip(&show.entry.hands) {
        let player = open.bets.iter().find(|b| b.hash == *bet).map(|b| b.player.clone());
        let cards: Vec<Card> = hand.iter().map(|s| s.card).collect();
        list.push(PlayedHand {
            bet: bet.clone(),
            player: player.ok_or_else(|| guest_err("a hand without a bet"))?,
            cards: cards.try_into().map_err(|_| guest_err("a hand is three cards"))?,
            decision: None,
        });
    }
    let mut last = show.at;
    let mut order = Vec::new();
    for dh in decisions {
        let d = fact::<Decision>(dh)?;
        if d.entry.show != *show_hash {
            return Err(guest_err("that decision is about different hands"));
        }
        let seat = list.iter().position(|h| h.player == d.author);
        if let Some(i) = seat {
            list[i].decision = Some(d.entry.play);
        }
        order.push(seat);
        last = last.max(d.at);
    }
    if order.contains(&None) || !order.windows(2).all(|w| w[0] < w[1]) {
        return Err(guest_err("decisions must be listed once each, in seat order"));
    }
    Ok(Hands {
        list,
        at: show.at,
        last,
    })
}

/// The hands a `Deal` or `Claim` cites, if it cites any.
fn cited_hands(
    open_hash: &ActionHash,
    open: &OpenRound,
    reveals: &[ActionHash],
    show: &Option<ActionHash>,
    decisions: &[ActionHash],
) -> ExternResult<Option<Hands>> {
    match show {
        Some(show) => hands(open_hash, open, reveals, show, decisions).map(Some),
        None if decisions.is_empty() => Ok(None),
        None => Err(guest_err("nobody decides anything before the hands are shown")),
    }
}

/// Which sealed cards make up the hand of the `seat`-th live bet.
pub fn hand_positions(game: Game, order: &[u16], seat: usize) -> Vec<u16> {
    let n = game.own_cards();
    order[seat * n..(seat + 1) * n].to_vec()
}

/// The result of one live bet.
#[derive(Clone)]
pub struct SettledBet {
    pub bet: LiveBet,
    pub result: BetResult,
}

fn results(
    open: OpenRound,
    revealed: &[ActionHash],
    result: impl Fn(&LiveBet) -> BetResult,
) -> Vec<SettledBet> {
    open.bets
        .into_iter()
        .map(|bet| SettledBet {
            result: if revealed.contains(&bet.hash) {
                result(&bet)
            } else {
                seed_withheld(&bet.stakes)
            },
            bet,
        })
        .collect()
}

/// What a deal comes to.
pub fn deal_result(game: Game, d: &Deal) -> ExternResult<(Coup, Vec<SettledBet>)> {
    let open = open_round(&d.open)?;
    let root = fact::<ShoeCommit>(&open.commit)?.entry.merkle_root;
    let seeds = seeds(&d.open, &open, &d.reveals)?;
    if d.cards.len() != DECK_SIZE {
        return Err(guest_err("a deck holds 52 cards"));
    }
    let draw: Vec<Card> = deal_order(&root, &joint_seed(&seeds.values))
        .into_iter()
        .map(|i| d.cards[i as usize])
        .collect();
    let coup = coup_core::deal(game, &draw[game.own_cards() * open.bets.len()..]);
    let hands = cited_hands(&d.open, &open, &d.reveals, &d.show, &d.decisions)?;
    if (game.own_cards() > 0) != hands.is_some() {
        return Err(guest_err("the players' hands come first, if the game has any"));
    }
    let result = |b: &LiveBet| match (&coup, hands.as_ref().and_then(|h| h.of(&b.hash))) {
        (Coup::Showdown(dealer), Some(hand)) if hand.played() => {
            poker::showdown(&b.stakes, hand.value(), poker::value(&dealer.cards))
        }
        (Coup::Showdown(_), _) => poker::fold(&b.stakes),
        (_, _) => match coup.winner() {
            Some(winner) => settle(game, winner, &b.stakes),
            None => seed_withheld(&b.stakes),
        },
    };
    let results = results(open, &seeds.bets, result);
    Ok((coup, results))
}

/// What a claim comes to, and the moment from which it may be made.
pub fn claim_result(seats: &Seats, c: &Claim) -> ExternResult<(Timestamp, Vec<SettledBet>)> {
    let open = open_round(&c.open)?;
    let seeds = seeds(&c.open, &open, &c.reveals)?;
    // Everyone still silent gets their time first, then the dealer does.
    let hands = cited_hands(&c.open, &open, &c.reveals, &c.show, &c.decisions)?;
    let overdue = match (&hands, seeds.last) {
        (Some(h), _) if h.all_decided() => seats.after(h.last, 1),
        (Some(h), _) => seats.after(h.at, 2),
        (None, Some(last)) if seeds.bets.len() == open.bets.len() => seats.after(last, 1),
        _ => seats.after(open.at, 2),
    };
    let result = |b: &LiveBet| match hands.as_ref().and_then(|h| h.of(&b.hash)) {
        Some(hand) if !hand.played() => poker::fold(&b.stakes),
        Some(hand) => poker::dealer_defaults(&b.stakes, Some(hand.value())),
        None => dealer_defaults(seats.game, &b.stakes),
    };
    let results = results(open, &seeds.bets, result);
    Ok((overdue, results))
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
            if let Err(why) = check_stakes(seats.game, &b.stakes) {
                return invalid(why);
            }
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

        EntryTypes::Show(s) => {
            require!(is_dealer, "only the dealer shows cards");
            let size = seats.game.own_cards();
            require!(size > 0, "nobody has cards of their own in this game");
            let open = open_round(&s.open)?;
            require!(open.round == s.round, "those hands are for a different round");
            let seeds = seeds(&s.open, &open, &s.reveals)?;
            require!(
                s.reveals.len() == open.bets.len()
                    || action.timestamp() >= seed_deadline(&seats, open.at),
                "a player still has time to reveal their seed"
            );
            require!(
                s.hands.len() == s.reveals.len() && s.hands.iter().all(|h| h.len() == size),
                "every player still in gets three cards"
            );
            let root = fact::<ShoeCommit>(&open.commit)?.entry.merkle_root;
            let order = deal_order(&root, &joint_seed(&seeds.values));
            for (bet, hand) in seeds.bets.iter().zip(&s.hands) {
                let seat = open.bets.iter().position(|b| b.hash == *bet).unwrap_or(0);
                let positions = hand_positions(seats.game, &order, seat);
                require!(
                    positions
                        .iter()
                        .zip(hand)
                        .all(|(at, s)| verify_card_proof(&root, *at, &s.card, &s.proof)),
                    "those are not the cards this player was dealt"
                );
            }
        }

        EntryTypes::Decision(d) => {
            let show = fact::<Show>(&d.show)?;
            require!(show.entry.round == d.round, "decision is for a different round");
            let open = open_round(&show.entry.open)?;
            let dealt = hands(&show.entry.open, &open, &show.entry.reveals, &d.show, &[])?;
            require!(
                dealt.list.iter().any(|h| h.player == *me),
                "you have no hand in this round"
            );
            require!(
                action.timestamp() <= decision_deadline(&seats, show.at),
                "the time to decide has run out"
            );
        }

        EntryTypes::Deal(d) => {
            require!(is_dealer, "only the dealer deals");
            let open = open_round(&d.open)?;
            require!(open.round == d.round, "deal is for a different round");
            seeds(&d.open, &open, &d.reveals)?;
            require!(
                d.reveals.len() == open.bets.len()
                    || action.timestamp() >= seed_deadline(&seats, open.at),
                "a player still has time to reveal their seed"
            );
            let hands = cited_hands(&d.open, &open, &d.reveals, &d.show, &d.decisions)?;
            require!(
                (seats.game.own_cards() > 0) == hands.is_some(),
                "the players' hands come first, if the game has any"
            );
            if let Some(h) = &hands {
                require!(
                    h.all_decided() || action.timestamp() >= decision_deadline(&seats, h.at),
                    "a player still has time to decide"
                );
            }
            require!(is_legal_deck(&d.cards), "that is not a legal 52-card deck");
            let root = fact::<ShoeCommit>(&open.commit)?.entry.merkle_root;
            require!(
                reveal_matches_root(&d.cards, &d.salt, &root),
                "that is not the deck sealed before the bets"
            );
        }

        EntryTypes::Claim(c) => {
            require!(!is_dealer, "a dealer cannot declare its own default");
            require!(
                open_round(&c.open)?.round == c.round,
                "claim is for a different round"
            );
            let (overdue, _) = claim_result(&seats, &c)?;
            require!(action.timestamp() >= overdue, "the dealer still has time to act");
        }
    }
    valid()
}

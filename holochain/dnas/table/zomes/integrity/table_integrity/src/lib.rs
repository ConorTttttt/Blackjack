//! Integrity zome for the per-table Blackjack DNA.
//!
//! One clone of this DNA is one table (network seed = table id, two members).
//! Every move is an entry here, and `validate` enforces the Blackjack rules on
//! it as it lands — a `Deal` whose Merkle proof does not open the committed
//! root is *invalid*, not merely ignored, so a cheating dealer forks their own
//! source chain.
//!
//! Identity, phase 1: the dealer is whoever authored the round's `ShoeCommit`;
//! the player is whoever authored its `Bet`. Enforcing the two seats against
//! DNA properties, and threading chips through the casino ledger, is phase 2.

use hdi::prelude::*;

use blackjack_core::{
    deck::{deal_order, is_legal_deck, Card, Outcome, DECK_SIZE},
    merkle::{verify_card_proof, CardProof},
    rules::{replay, PlayerAction as ActKind, Replay, SEQ_DEALER_HOLE},
};

// ------------------------------------------------------------------- entries

/// The dealer seals a shoe for one round. Published before the bet.
#[hdk_entry_helper]
#[derive(Clone)]
pub struct ShoeCommit {
    pub round: u32,
    pub merkle_root: [u8; 32],
    pub deck_count: u16,
}

/// Largest wager, so doubling and payouts can never overflow.
pub const MAX_BET: u32 = 1_000_000;

/// The player's wager, with the randomness that fixes the deal order.
#[hdk_entry_helper]
#[derive(Clone)]
pub struct Bet {
    pub round: u32,
    pub amount: u32,
    /// The player's random contribution to the shuffle, published only after the
    /// shoe is sealed: the k-th card dealt is sealed index
    /// `deal_order(merkle_root, cut_seed)[k]`.
    pub cut_seed: [u8; 32],
    /// The `ShoeCommit` action this bet is placed against.
    pub commit: ActionHash,
}

/// The dealer places one card. Face-up cards carry `card` + `proof`; the hole
/// card is first published face-down (both `None`), then again face-up.
#[hdk_entry_helper]
#[derive(Clone)]
pub struct Deal {
    pub round: u32,
    pub seq: u16,
    pub deal_index: u16,
    /// The `Bet` action, whose `commit` fixes the root and whose `cut_seed`
    /// fixes the sealed position.
    pub bet: ActionHash,
    pub card: Option<Card>,
    pub proof: Option<CardProof>,
}

/// One player decision. `step` orders them into a gap-free prefix.
#[hdk_entry_helper]
#[derive(Clone)]
pub struct PlayerMove {
    pub round: u32,
    pub step: u16,
    pub action: ActKind,
    pub bet: ActionHash,
}

/// One seat's independently-assembled settlement of a finished hand.
///
/// Either the dealer or the player authors this, each from the transcript *it*
/// knows. `validate` re-runs the replay over the claim's own lists, so a claim
/// is self-consistent — but it cannot see the other seat's claim, so validation
/// cannot prove the transcript is *complete*. A hand is only settled for
/// balance purposes when a claim from *each* seat exists and the two agree
/// (see `get_round`); the player, who authored every one of its own moves,
/// will not produce a claim that matches a dealer claim with a move omitted.
///
/// TODO: once `unstable-countersigning` is stable, collapse these two claims
/// into one countersigned `HandResult` for atomicity and a single canonical
/// entry.
#[hdk_entry_helper]
#[derive(Clone)]
pub struct SettleClaim {
    pub round: u32,
    pub commit: ActionHash,
    pub bet: ActionHash,
    /// The dealer's `ShoeReveal`. A reveal is only valid for a legal 52-card
    /// deck that rebuilds the root, so no hand can settle on an unaudited shoe.
    pub reveal: ActionHash,
    /// The claimant's view of every `Deal` of this round, in any order.
    pub deals: Vec<ActionHash>,
    /// The claimant's view of every `PlayerMove` of this round, in any order.
    pub actions: Vec<ActionHash>,
    pub outcome: Outcome,
    pub player_total: u32,
    pub dealer_total: u32,
    pub delta: i64,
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

/// The dealer's one secret per round: the shoe order and master salt behind the
/// commitment. A private entry — it stays on the dealer's source chain and is
/// never published — so a restarted dealer can still deal and, later, reveal.
#[hdk_entry_helper]
#[derive(Clone)]
pub struct SealedShoe {
    pub round: u32,
    pub cards: Vec<Card>,
    pub salt: [u8; 32],
}

#[hdk_entry_types]
#[unit_enum(UnitEntryTypes)]
pub enum EntryTypes {
    ShoeCommit(ShoeCommit),
    Bet(Bet),
    Deal(Deal),
    PlayerMove(PlayerMove),
    SettleClaim(SettleClaim),
    ShoeReveal(ShoeReveal),
    #[entry_type(visibility = "private")]
    SealedShoe(SealedShoe),
}

#[hdk_link_types]
pub enum LinkTypes {
    /// From a per-round path anchor to each of that round's entries.
    RoundToEntry,
}

/// The link base for one round.
pub fn round_anchor(round: u32) -> ExternResult<AnyLinkableHash> {
    Ok(Path::from(format!("round.{round}")).path_entry_hash()?.into())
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
    const APPEND_ONLY: &str = "entries and links are append-only";
    match op.flattened::<EntryTypes, LinkTypes>()? {
        // Every entry reaches the DHT as two ops held by different authorities.
        // `must_get_valid_record` asks the *record* authority, so checking only
        // `StoreEntry` would let a forged entry count as valid evidence.
        FlatOp::StoreEntry(OpEntry::CreateEntry { app_entry, action })
        | FlatOp::StoreRecord(OpRecord::CreateEntry { app_entry, action }) => {
            validate_entry(app_entry, action)
        }
        FlatOp::RegisterCreateLink {
            base_address,
            target_address,
            action,
            ..
        }
        | FlatOp::StoreRecord(OpRecord::CreateLink {
            base_address,
            target_address,
            action,
            ..
        }) => validate_round_link(base_address, target_address, action),
        FlatOp::StoreEntry(OpEntry::UpdateEntry { .. })
        | FlatOp::StoreRecord(
            OpRecord::UpdateEntry { .. }
            | OpRecord::UpdatePrivateEntry { .. }
            | OpRecord::DeleteEntry { .. }
            | OpRecord::DeleteLink { .. },
        )
        | FlatOp::RegisterDeleteLink { .. }
        | FlatOp::RegisterDelete(_) => invalid(APPEND_ONLY),
        _ => valid(),
    }
}

/// A seat may only index its own entries, and only under the right round.
fn validate_round_link(
    base: AnyLinkableHash,
    target: AnyLinkableHash,
    action: CreateLink,
) -> ExternResult<ValidateCallbackResult> {
    let Some(target) = target.into_action_hash() else {
        return invalid("round links must point at an action");
    };
    let record = must_get_valid_record(target)?;
    if *record.action().author() != action.author {
        return invalid("only an entry's author may link it to a round");
    }
    let Some(round) = record_round(&record) else {
        return invalid("round links must point at a public game entry");
    };
    if round_anchor(round)? != base {
        return invalid("entry is linked under the wrong round");
    }
    valid()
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
        EntryTypes::Deal(e) => Some(e.round),
        EntryTypes::PlayerMove(e) => Some(e.round),
        EntryTypes::SettleClaim(e) => Some(e.round),
        EntryTypes::ShoeReveal(e) => Some(e.round),
        EntryTypes::SealedShoe(_) => None,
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
game_entries!(ShoeCommit, Bet, Deal, PlayerMove, SettleClaim, ShoeReveal, SealedShoe);

fn valid() -> ExternResult<ValidateCallbackResult> {
    Ok(ValidateCallbackResult::Valid)
}
fn invalid(why: impl Into<String>) -> ExternResult<ValidateCallbackResult> {
    Ok(ValidateCallbackResult::Invalid(why.into()))
}

fn validate_entry(entry: EntryTypes, action: Create) -> ExternResult<ValidateCallbackResult> {
    match entry {
        EntryTypes::ShoeCommit(c) => {
            if c.deck_count != 52 {
                return invalid("shoe commitment must declare 52 cards");
            }
            valid()
        }

        EntryTypes::Bet(bet) => {
            if bet.amount == 0 || bet.amount > MAX_BET {
                return invalid("bet is out of range");
            }
            let (commit, dealer) = get_commit(&bet.commit)?;
            if commit.round != bet.round {
                return invalid("bet references a commitment for a different round");
            }
            if dealer == action.author {
                return invalid("the dealer cannot place the bet");
            }
            valid()
        }

        EntryTypes::Deal(deal) => {
            let (bet, player) = get_bet(&deal.bet)?;
            let (commit, dealer) = get_commit(&bet.commit)?;
            if action.author != dealer {
                return invalid("only the dealer deals");
            }
            if action.author == player {
                return invalid("dealer and player must differ");
            }
            if deal.round != bet.round {
                return invalid("deal is for a different round than its bet");
            }
            if deal.seq as usize >= DECK_SIZE {
                return invalid("deal sequence is out of range");
            }
            let expect = deal_order(&commit.merkle_root, &bet.cut_seed)[deal.seq as usize];
            if deal.deal_index != expect {
                return invalid("deal came from the wrong sealed index");
            }
            match (deal.card, deal.proof) {
                (None, None) => {
                    if deal.seq != SEQ_DEALER_HOLE {
                        return invalid("only the hole card may be dealt face-down");
                    }
                    valid()
                }
                (Some(card), Some(proof)) => {
                    if !verify_card_proof(&commit.merkle_root, deal.deal_index, &card, &proof) {
                        return invalid("deal is not backed by the shoe commitment");
                    }
                    valid()
                }
                _ => invalid("a face-up deal needs both a card and a proof"),
            }
        }

        EntryTypes::PlayerMove(mv) => {
            let (bet, player) = get_bet(&mv.bet)?;
            if action.author != player {
                return invalid("only the player acts");
            }
            if mv.round != bet.round {
                return invalid("action is for a different round than its bet");
            }
            valid()
        }

        EntryTypes::SettleClaim(claim) => validate_settle_claim(claim, action),

        // Private, local-only: the dealer's sealed shoe. Its honesty is proved
        // later by the public `ShoeReveal`, not here.
        EntryTypes::SealedShoe(_) => valid(),

        EntryTypes::ShoeReveal(rev) => {
            let (commit, dealer) = get_commit(&rev.commit)?;
            if action.author != dealer {
                return invalid("only the dealer reveals the shoe");
            }
            if rev.round != commit.round {
                return invalid("reveal is for a different round");
            }
            if !is_legal_deck(&rev.cards) {
                return invalid("revealed shoe is not a legal 52-card deck");
            }
            if !blackjack_core::merkle::reveal_matches_root(
                &rev.cards,
                &rev.salt,
                &commit.merkle_root,
            ) {
                return invalid("revealed shoe does not rebuild the committed root");
            }
            valid()
        }
    }
}

fn validate_settle_claim(
    claim: SettleClaim,
    action: Create,
) -> ExternResult<ValidateCallbackResult> {
    let (commit, dealer) = get_commit(&claim.commit)?;
    let (bet, player) = get_bet(&claim.bet)?;
    // Either seat may claim the settlement; each does so from its own transcript.
    if action.author != dealer && action.author != player {
        return invalid("only a seat at this table can settle the hand");
    }
    if bet.round != claim.round || commit.round != claim.round {
        return invalid("settle claim mixes rounds");
    }
    if bet.commit != claim.commit {
        return invalid("settle claim cites a shoe its bet was not placed against");
    }
    let (reveal, _) = record_app_entry::<ShoeReveal>(&claim.reveal)?;
    if reveal.commit != claim.commit {
        return invalid("settle claim cites the reveal of a different shoe");
    }

    // Rebuild the face-up cards keyed by deal sequence. Every referenced deal
    // must belong to *this* bet — otherwise a seat could assemble a hand from
    // cards dealt under a different cut.
    let mut face_up: std::collections::BTreeMap<u16, Card> = std::collections::BTreeMap::new();
    for dh in &claim.deals {
        let deal = get_deal(dh)?;
        if deal.bet != claim.bet {
            return invalid("a referenced deal belongs to a different bet");
        }
        if deal.round != claim.round {
            return invalid("a referenced deal is for a different round");
        }
        if let Some(card) = deal.card {
            face_up.entry(deal.seq).or_insert(card);
        }
    }

    // Rebuild the gap-free ordered action prefix, likewise bound to this bet.
    // If the player published two moves for one step, the one earlier on their
    // own chain stands: they cannot see a card and then rewrite the decision.
    let mut moves: Vec<(u16, u32, ActKind)> = Vec::new();
    for ah in &claim.actions {
        let (mv, chain_seq) = get_move(ah)?;
        if mv.bet != claim.bet {
            return invalid("a referenced action belongs to a different bet");
        }
        if mv.round != claim.round {
            return invalid("a referenced action is for a different round");
        }
        moves.push((mv.step, chain_seq, mv.action));
    }
    moves.sort_by_key(|(step, chain_seq, _)| (*step, *chain_seq));
    moves.dedup_by_key(|(step, _, _)| *step);
    let mut ordered = Vec::new();
    for (i, (step, _, act)) in moves.into_iter().enumerate() {
        if step as usize != i {
            return invalid("player actions have a gap");
        }
        ordered.push(act);
    }

    match replay(bet.amount, &face_up, &ordered) {
        Replay::Settled { settlement, .. } => {
            if settlement.outcome != claim.outcome
                || settlement.delta != claim.delta
                || settlement.player_total != claim.player_total
                || settlement.dealer_total != claim.dealer_total
            {
                return invalid("claimed settlement disagrees with the replay of its own transcript");
            }
            valid()
        }
        Replay::InProgress { .. } => invalid("settle claim published before the hand was complete"),
        Replay::Illegal(v) => invalid(format!("transcript breaks a rule: {v:?}")),
    }
}

// ------------------------------------------------------- must_get helpers

fn record_app_entry<T: GameEntry>(hash: &ActionHash) -> ExternResult<(T, AgentPubKey)> {
    let record = must_get_valid_record(hash.clone())?;
    let entry = game_entry(&record).and_then(T::pick).ok_or_else(|| {
        wasm_error!(WasmErrorInner::Guest(
            "referenced record is not the expected entry type".into()
        ))
    })?;
    Ok((entry, record.action().author().clone()))
}

fn get_commit(hash: &ActionHash) -> ExternResult<(ShoeCommit, AgentPubKey)> {
    record_app_entry::<ShoeCommit>(hash)
}
fn get_bet(hash: &ActionHash) -> ExternResult<(Bet, AgentPubKey)> {
    record_app_entry::<Bet>(hash)
}
fn get_deal(hash: &ActionHash) -> ExternResult<Deal> {
    Ok(record_app_entry::<Deal>(hash)?.0)
}
/// The move, plus its position on the player's source chain.
fn get_move(hash: &ActionHash) -> ExternResult<(PlayerMove, u32)> {
    let chain_seq = must_get_valid_record(hash.clone())?.action().action_seq();
    Ok((record_app_entry::<PlayerMove>(hash)?.0, chain_seq))
}

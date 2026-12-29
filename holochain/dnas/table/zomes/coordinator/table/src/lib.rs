//! Coordinator zome for the per-table Blackjack DNA — the mechanical duties of
//! each seat, mirroring `src/table-engine.ts`. No strategy: the dealer bot and
//! the player UI call these in the order the protocol demands.

use hdk::prelude::*;

use blackjack_core::{
    deck::{deal_order, shuffle_with_seed},
    merkle::{build_layers, card_proof, shoe_root},
    rules::{replay, HandPhase, PlayerAction as ActKind, Replay, OPENING_DEALS, SEQ_DEALER_HOLE},
};
use table_integrity::*;

fn link_to_round(round: u32, target: &ActionHash) -> ExternResult<()> {
    create_link(
        round_anchor(round)?,
        target.clone(),
        LinkTypes::RoundToEntry,
        (),
    )?;
    Ok(())
}

fn round_records(round: u32) -> ExternResult<Vec<Record>> {
    let links = get_links(
        LinkQuery::try_new(round_anchor(round)?, LinkTypes::RoundToEntry)?,
        GetStrategy::Network,
    )?;
    let mut out: Vec<Record> = Vec::new();
    for l in links {
        let Some(ah) = l.target.into_action_hash() else {
            continue;
        };
        if out.iter().any(|r| *r.action_address() == ah) {
            continue;
        }
        if let Some(r) = get(ah, GetOptions::network())? {
            if record_round(&r) == Some(round) {
                out.push(r);
            }
        }
    }
    Ok(out)
}

fn app_entry<T: GameEntry>(record: &Record) -> Option<T> {
    game_entry(record).and_then(T::pick)
}

/// My own entries of type `T`, oldest first.
fn my_entries<T: GameEntry>(unit: UnitEntryTypes) -> ExternResult<Vec<(Record, T)>> {
    let records = query(
        ChainQueryFilter::new()
            .entry_type(unit.try_into()?)
            .include_entries(true),
    )?;
    Ok(records
        .into_iter()
        .filter_map(|r| app_entry::<T>(&r).map(|e| (r, e)))
        .collect())
}

fn guest_err(msg: impl Into<String>) -> WasmError {
    wasm_error!(WasmErrorInner::Guest(msg.into()))
}

/// One seat's opening entry: what it is, where it is, and who wrote it.
struct Seat<T> {
    hash: ActionHash,
    author: AgentPubKey,
    entry: T,
}

/// The one hand a round's records amount to.
struct Hand {
    commit: Seat<ShoeCommit>,
    bet: Option<Seat<Bet>>,
}

impl Hand {
    fn is_dealer(&self, who: &AgentPubKey) -> bool {
        self.commit.author == *who
    }
    fn is_player(&self, who: &AgentPubKey) -> bool {
        self.bet.as_ref().is_some_and(|b| b.author == *who)
    }
}

/// Pick the canonical shoe and bet when a round holds duplicates.
///
/// Gossip order must not matter, so every choice is a function of the records:
/// - a bet counts only against the commit it names, and once the dealer has
///   dealt to a bet, the *first* one dealt to (by the dealer's own chain) is
///   locked in. Before that, the earliest bet wins.
/// - between commits, a hand `me` has a seat in comes first, so a stranger on
///   an open table cannot displace it; then one with a bet; then the earliest.
fn resolve_hand(records: &[Record], me: &AgentPubKey) -> Option<Hand> {
    let order = |r: &Record| (r.action().timestamp(), r.action_address().clone());

    let mut best: Option<(_, Hand)> = None;
    for c in records {
        let Some(commit) = app_entry::<ShoeCommit>(c) else {
            continue;
        };
        let commit_hash = c.action_address().clone();
        let dealer = c.action().author().clone();

        let bets: Vec<(&Record, Bet)> = records
            .iter()
            .filter_map(|r| app_entry::<Bet>(r).map(|b| (r, b)))
            .filter(|(_, b)| b.commit == commit_hash)
            .collect();
        let locked = records
            .iter()
            .filter(|r| *r.action().author() == dealer)
            .filter_map(|r| app_entry::<Deal>(r).map(|d| (r.action().action_seq(), d.bet)))
            .filter(|(_, bet)| bets.iter().any(|(r, _)| r.action_address() == bet))
            .min_by_key(|(seq, _)| *seq)
            .map(|(_, bet)| bet);
        let i_bet = bets.iter().any(|(r, _)| r.action().author() == me);
        let bet = bets
            .into_iter()
            .filter(|(r, _)| locked.as_ref().map_or(true, |l| r.action_address() == l))
            .min_by_key(|(r, _)| order(r))
            .map(|(r, entry)| Seat {
                hash: r.action_address().clone(),
                author: r.action().author().clone(),
                entry,
            });

        let rank = (!(dealer == *me || i_bet), bet.is_none(), order(c));
        if best.as_ref().map_or(true, |(b, _)| rank < *b) {
            let commit = Seat {
                hash: commit_hash,
                author: dealer,
                entry: commit,
            };
            best = Some((rank, Hand { commit, bet }));
        }
    }
    best.map(|(_, h)| h)
}

/// Everything played against one bet, with duplicates already resolved.
#[derive(Default)]
struct Transcript {
    deals: Vec<ActionHash>,
    moves: Vec<ActionHash>,
    face_up: std::collections::BTreeMap<u16, blackjack_core::deck::Card>,
    hole_dealt: bool,
    /// The gap-free prefix of the player's decisions.
    actions: Vec<ActKind>,
}

fn transcript(records: &[Record], bet: &ActionHash) -> Transcript {
    let mut t = Transcript::default();
    let mut moves: Vec<(u16, u32, ActKind, ActionHash)> = Vec::new();
    for r in records {
        let ah = r.action_address().clone();
        if let Some(d) = app_entry::<Deal>(r).filter(|d| d.bet == *bet) {
            t.deals.push(ah);
            t.hole_dealt |= d.seq == SEQ_DEALER_HOLE;
            if let Some(card) = d.card {
                t.face_up.insert(d.seq, card);
            }
        } else if let Some(m) = app_entry::<PlayerMove>(r).filter(|m| m.bet == *bet) {
            moves.push((m.step, r.action().action_seq(), m.action, ah));
        }
    }
    // Same rule as `validate_settle_claim`: the first move on the player's
    // chain for a step is the one that counts.
    moves.sort_by_key(|(step, chain_seq, ..)| (*step, *chain_seq));
    moves.dedup_by_key(|(step, ..)| *step);
    for (i, (step, _, action, ah)) in moves.into_iter().enumerate() {
        if step as usize != i {
            break;
        }
        t.actions.push(action);
        t.moves.push(ah);
    }
    t
}

/// The dealer's audited reveal of this hand's shoe.
fn find_reveal(records: &[Record], commit: &ActionHash) -> Option<ActionHash> {
    // `validate` only lets the commit's own dealer author a matching reveal.
    records
        .iter()
        .find(|r| app_entry::<ShoeReveal>(r).is_some_and(|v| v.commit == *commit))
        .map(|r| r.action_address().clone())
}

/// (dealer's claim, player's claim) for this hand's bet.
fn find_claims(records: &[Record], hand: &Hand) -> (Option<SettleClaim>, Option<SettleClaim>) {
    let (mut dealer, mut player) = (None, None);
    let Some(bet) = &hand.bet else {
        return (dealer, player);
    };
    for r in records {
        let Some(claim) = app_entry::<SettleClaim>(r).filter(|c| c.bet == bet.hash) else {
            continue;
        };
        if hand.is_dealer(r.action().author()) {
            dealer = Some(claim);
        } else if hand.is_player(r.action().author()) {
            player = Some(claim);
        }
    }
    (dealer, player)
}

// ---------------------------------------------------------------- dealer

#[derive(Serialize, Deserialize, Debug)]
pub struct CommitShoeInput {
    pub round: u32,
    /// 32-byte dealer seed; also used as the master salt for this round.
    pub seed: [u8; 32],
}

/// Shuffle a shoe from the seed, keep it as a private entry, publish only the
/// Merkle root. Returns the `ShoeCommit` action hash.
#[hdk_extern]
pub fn commit_shoe(input: CommitShoeInput) -> ExternResult<ActionHash> {
    do_commit_shoe(input.round, input.seed)
}

fn do_commit_shoe(round: u32, seed: [u8; 32]) -> ExternResult<ActionHash> {
    if my_entries::<ShoeCommit>(UnitEntryTypes::ShoeCommit)?
        .iter()
        .any(|(_, c)| c.round == round)
    {
        return Err(guest_err(format!("you already sealed a shoe for round {round}")));
    }
    let cards = shuffle_with_seed(&seed);
    let salt = seed;
    let root = shoe_root(&cards, &salt);

    create_entry(EntryTypes::SealedShoe(SealedShoe { round, cards, salt }))?;

    let commit = create_entry(EntryTypes::ShoeCommit(ShoeCommit {
        round,
        merkle_root: root,
        deck_count: 52,
    }))?;
    link_to_round(round, &commit)?;
    Ok(commit)
}

/// The private shoe behind `commit`, matched by root so that a stray extra
/// shoe can never be dealt from by mistake.
fn my_sealed_shoe(commit: &ShoeCommit) -> ExternResult<SealedShoe> {
    my_entries::<SealedShoe>(UnitEntryTypes::SealedShoe)?
        .into_iter()
        .map(|(_, shoe)| shoe)
        .find(|s| s.round == commit.round && shoe_root(&s.cards, &s.salt) == commit.merkle_root)
        .ok_or_else(|| guest_err(format!("no sealed shoe for round {}", commit.round)))
}

#[derive(Serialize, Deserialize, Debug)]
pub struct DealCardInput {
    pub round: u32,
    pub seq: u16,
    /// The `Bet` action for this round.
    pub bet: ActionHash,
    /// `false` publishes the hole card as a face-down marker.
    pub face_up: bool,
}

#[hdk_extern]
pub fn deal_card(input: DealCardInput) -> ExternResult<ActionHash> {
    do_deal(input.round, input.seq, &input.bet, input.face_up)
}

fn do_deal(round: u32, seq: u16, bet_hash: &ActionHash, face_up: bool) -> ExternResult<ActionHash> {
    let bet: Bet = fetch_app_entry(bet_hash)?;
    let commit: ShoeCommit = fetch_app_entry(&bet.commit)?;
    let deal_index = *deal_order(&commit.merkle_root, &bet.cut_seed)
        .get(seq as usize)
        .ok_or_else(|| guest_err("deal sequence is out of range"))?;

    let deal = if face_up {
        let shoe = my_sealed_shoe(&commit)?;
        let layers = build_layers(&shoe.cards, &shoe.salt);
        let card = shoe.cards[deal_index as usize];
        let proof = card_proof(&layers, &shoe.salt, deal_index);
        Deal {
            round,
            seq,
            deal_index,
            bet: bet_hash.clone(),
            card: Some(card),
            proof: Some(proof),
        }
    } else {
        Deal {
            round,
            seq,
            deal_index,
            bet: bet_hash.clone(),
            card: None,
            proof: None,
        }
    };

    let ah = create_entry(EntryTypes::Deal(deal))?;
    link_to_round(round, &ah)?;
    Ok(ah)
}

#[derive(Serialize, Deserialize, Debug)]
pub struct SettleClaimInput {
    pub round: u32,
    pub commit: ActionHash,
    pub bet: ActionHash,
}

/// Publish *this* seat's settlement of a finished hand, assembled from the
/// transcript this conductor can see. Callable by either the dealer or the
/// player; the hand is only settled for balance once both seats have claimed
/// and the two claims agree (see `get_round`).
#[hdk_extern]
pub fn settle_claim(input: SettleClaimInput) -> ExternResult<ActionHash> {
    do_settle_claim(input.round, input.commit, input.bet)
}

fn do_settle_claim(
    round: u32,
    commit_hash: ActionHash,
    bet_hash: ActionHash,
) -> ExternResult<ActionHash> {
    let bet: Bet = fetch_app_entry(&bet_hash)?;
    let records = round_records(round)?;
    let reveal = find_reveal(&records, &commit_hash)
        .ok_or_else(|| guest_err("the house has not revealed its shoe for audit yet"))?;

    // Only entries placed against this bet — matches what `validate_settle_claim`
    // will re-check.
    let t = transcript(&records, &bet_hash);
    let Replay::Settled { settlement, .. } = replay(bet.amount, &t.face_up, &t.actions) else {
        return Err(guest_err(
            "the hand is not settleable from this seat's view yet",
        ));
    };

    let claim = SettleClaim {
        round,
        commit: commit_hash,
        bet: bet_hash,
        reveal,
        deals: t.deals,
        actions: t.moves,
        outcome: settlement.outcome,
        player_total: settlement.player_total,
        dealer_total: settlement.dealer_total,
        delta: settlement.delta,
    };
    let ah = create_entry(EntryTypes::SettleClaim(claim))?;
    link_to_round(round, &ah)?;
    Ok(ah)
}

#[derive(Serialize, Deserialize, Debug)]
pub struct RevealShoeInput {
    pub round: u32,
    pub commit: ActionHash,
}

#[hdk_extern]
pub fn reveal_shoe(input: RevealShoeInput) -> ExternResult<ActionHash> {
    do_reveal_shoe(input.round, input.commit)
}

fn do_reveal_shoe(round: u32, commit_hash: ActionHash) -> ExternResult<ActionHash> {
    let shoe = my_sealed_shoe(&fetch_app_entry(&commit_hash)?)?;
    let ah = create_entry(EntryTypes::ShoeReveal(ShoeReveal {
        round,
        commit: commit_hash,
        cards: shoe.cards,
        salt: shoe.salt,
    }))?;
    link_to_round(round, &ah)?;
    Ok(ah)
}

// -------------------------------------------------- autonomous dealer

/// What `dealer_advance` did on one call.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
#[serde(rename_all = "snake_case", tag = "step")]
pub enum DealerStep {
    /// Sealed and committed a fresh shoe for the round.
    Committed,
    /// Dealt the card at this sequence position.
    Dealt { seq: u16 },
    /// Published this seat's settlement claim.
    Claimed,
    /// Revealed the full shoe for audit.
    Revealed,
    /// Nothing to do until the player acts.
    WaitingOnPlayer,
    /// The dealer has no outstanding obligation for this round.
    Idle,
}

impl DealerStep {
    /// The dealer did something — a driver should call `dealer_advance` again
    /// straight away.
    pub fn acted(&self) -> bool {
        matches!(
            self,
            DealerStep::Committed
                | DealerStep::Dealt { .. }
                | DealerStep::Claimed
                | DealerStep::Revealed
        )
    }
}

fn seed32() -> ExternResult<[u8; 32]> {
    let bytes = random_bytes(32)?;
    let mut out = [0u8; 32];
    out.copy_from_slice(bytes.as_ref());
    Ok(out)
}

/// Perform the single next thing the protocol obliges the dealer to do for
/// `round`, and report what that was. Idempotent — every branch checks the
/// target entry does not already exist — so a bot can call this on a timer or a
/// signal with no bookkeeping: loop while the result `.acted()`, otherwise wait.
#[hdk_extern]
pub fn dealer_advance(round: u32) -> ExternResult<DealerStep> {
    let records = round_records(round)?;
    let me = agent_info()?.agent_initial_pubkey;

    // No shoe yet → seal one. No bet yet → wait for the player.
    let Some(hand) = resolve_hand(&records, &me) else {
        do_commit_shoe(round, seed32()?)?;
        return Ok(DealerStep::Committed);
    };
    if !hand.is_dealer(&me) {
        return Ok(DealerStep::Idle); // someone else deals this round
    }
    let Some(bet) = &hand.bet else {
        return Ok(DealerStep::WaitingOnPlayer);
    };
    let commit_ah = hand.commit.hash.clone();
    let bet_ah = bet.hash.clone();
    let bet_amount = bet.entry.amount;

    let Transcript {
        face_up,
        hole_dealt,
        actions: ordered,
        ..
    } = transcript(&records, &bet_ah);
    let i_claimed = find_claims(&records, &hand).0.is_some();
    let revealed = find_reveal(&records, &commit_ah).is_some();

    // Opening: seq 0/1/2 face-up, seq 3 as a face-down marker.
    for seq in [0u16, 1, 2] {
        if !face_up.contains_key(&seq) {
            do_deal(round, seq, &bet_ah, true)?;
            return Ok(DealerStep::Dealt { seq });
        }
    }
    if !hole_dealt {
        do_deal(round, SEQ_DEALER_HOLE, &bet_ah, false)?;
        return Ok(DealerStep::Dealt { seq: SEQ_DEALER_HOLE });
    }

    match replay(bet_amount, &face_up, &ordered) {
        Replay::InProgress {
            phase: HandPhase::Dealing,
            ..
        } => Ok(DealerStep::WaitingOnPlayer),

        Replay::InProgress {
            phase: HandPhase::PlayerTurn,
            player_cards,
            ..
        } => {
            let drawn = player_cards.len().saturating_sub(2);
            let hits = ordered
                .iter()
                .filter(|a| matches!(a, ActKind::Hit | ActKind::Double))
                .count();
            if hits > drawn {
                let seq = OPENING_DEALS + drawn as u16;
                do_deal(round, seq, &bet_ah, true)?;
                Ok(DealerStep::Dealt { seq })
            } else {
                Ok(DealerStep::WaitingOnPlayer)
            }
        }

        Replay::InProgress {
            phase: HandPhase::DealerTurn,
            player_cards,
            dealer_cards,
        } => {
            if !face_up.contains_key(&SEQ_DEALER_HOLE) {
                do_deal(round, SEQ_DEALER_HOLE, &bet_ah, true)?;
                return Ok(DealerStep::Dealt {
                    seq: SEQ_DEALER_HOLE,
                });
            }
            // `InProgress { DealerTurn }` with the hole already up means the
            // dealer must draw again; the next card continues the shared counter.
            let player_extra = player_cards.len().saturating_sub(2) as u16;
            let dealer_extra = dealer_cards.len().saturating_sub(2) as u16;
            let seq = OPENING_DEALS + player_extra + dealer_extra;
            do_deal(round, seq, &bet_ah, true)?;
            Ok(DealerStep::Dealt { seq })
        }

        Replay::Settled { .. } => {
            // Open the shoe first: a claim must cite a valid reveal.
            if !revealed {
                do_reveal_shoe(round, commit_ah)?;
                Ok(DealerStep::Revealed)
            } else if !i_claimed {
                do_settle_claim(round, commit_ah, bet_ah)?;
                Ok(DealerStep::Claimed)
            } else {
                Ok(DealerStep::Idle)
            }
        }

        Replay::Illegal(_) => Ok(DealerStep::Idle),
    }
}

// ---------------------------------------------------------------- player

#[derive(Serialize, Deserialize, Debug)]
pub struct PlaceBetInput {
    pub round: u32,
    pub amount: u32,
    pub commit: ActionHash,
    /// This player's randomness for the deal order. Leave out to have the
    /// conductor draw it; only tests should need to fix it.
    #[serde(default)]
    pub cut_seed: Option<[u8; 32]>,
}

#[hdk_extern]
pub fn place_bet(input: PlaceBetInput) -> ExternResult<ActionHash> {
    // Advisory (not integrity-enforced): don't let the player bet more derived
    // credits than they hold.
    let balance = get_history(())?.balance;
    if (input.amount as i64) > balance {
        return Err(wasm_error!(WasmErrorInner::Guest(format!(
            "bet {} exceeds your {} credits",
            input.amount, balance
        ))));
    }
    // A second bet would let the dealer, who knows the shoe, choose between them.
    if my_entries::<Bet>(UnitEntryTypes::Bet)?
        .iter()
        .any(|(_, b)| b.round == input.round)
    {
        return Err(guest_err("you already bet on this round"));
    }
    let cut_seed = match input.cut_seed {
        Some(seed) => seed,
        None => seed32()?,
    };
    let ah = create_entry(EntryTypes::Bet(Bet {
        round: input.round,
        amount: input.amount,
        cut_seed,
        commit: input.commit,
    }))?;
    link_to_round(input.round, &ah)?;
    Ok(ah)
}

#[derive(Serialize, Deserialize, Debug)]
pub struct PlayerMoveInput {
    pub round: u32,
    pub step: u16,
    pub action: ActKind,
    pub bet: ActionHash,
}

#[hdk_extern]
pub fn player_move(input: PlayerMoveInput) -> ExternResult<ActionHash> {
    if my_entries::<PlayerMove>(UnitEntryTypes::PlayerMove)?
        .iter()
        .any(|(_, m)| m.bet == input.bet && m.step == input.step)
    {
        return Err(guest_err("you already made that move"));
    }
    let ah = create_entry(EntryTypes::PlayerMove(PlayerMove {
        round: input.round,
        step: input.step,
        action: input.action,
        bet: input.bet,
    }))?;
    link_to_round(input.round, &ah)?;
    Ok(ah)
}

// ---------------------------------------------------------------- reads

/// A flattened view of one round's public entries, for the client to project
/// table state from.
#[derive(Serialize, Deserialize, Debug, Default)]
pub struct RoundView {
    pub commit_root: Option<[u8; 32]>,
    /// The `ShoeCommit` action — a client places its `Bet` against this.
    pub commit_hash: Option<ActionHash>,
    /// The `Bet` action — a client references this in `PlayerMove` / `SettleClaim`.
    pub bet_hash: Option<ActionHash>,
    pub bet_amount: Option<u32>,
    /// The player's contribution to the shuffle.
    pub cut_seed: Option<[u8; 32]>,
    pub player_cards: Vec<blackjack_core::deck::Card>,
    pub dealer_up: Option<blackjack_core::deck::Card>,
    pub dealer_cards: Vec<blackjack_core::deck::Card>,
    pub hole_revealed: bool,
    pub actions: Vec<ActKind>,
    /// Set only when a claim from *each* seat exists and the two agree — that is
    /// the settlement a balance can be moved on.
    pub settled: Option<HandResultView>,
    /// How many `SettleClaim`s exist for this round: 0, 1 (waiting on the other
    /// seat), or 2.
    pub settle_claims: u8,
    /// Two claims that disagree — the transcript one seat used is not the
    /// transcript the other used. Needs the dispute path.
    pub settle_dispute: bool,
    pub shoe_revealed: bool,
    /// The calling agent authored this round's `ShoeCommit` — it is the dealer
    /// here and must not also bet/act.
    pub commit_is_mine: bool,
    /// The calling agent authored this round's `Bet` — it is the player.
    pub bet_is_mine: bool,
}

#[derive(Serialize, Deserialize, Debug)]
pub struct HandResultView {
    pub outcome: blackjack_core::deck::Outcome,
    pub delta: i64,
    pub player_total: u32,
    pub dealer_total: u32,
}

fn claims_agree(a: &SettleClaim, b: &SettleClaim) -> bool {
    a.outcome == b.outcome
        && a.delta == b.delta
        && a.player_total == b.player_total
        && a.dealer_total == b.dealer_total
}

/// The settlement both seats agree on, and whether they disagree. A balance can
/// only move on a claim from *each* seat: the player authored every one of its
/// own moves, so it will not sign off on a dealer claim that dropped one.
fn settlement(records: &[Record], hand: &Hand) -> (u8, bool, Option<HandResultView>) {
    let (dealer, player) = find_claims(records, hand);
    let claims = dealer.is_some() as u8 + player.is_some() as u8;
    match (dealer, player) {
        (Some(d), Some(p)) if claims_agree(&d, &p) => (
            claims,
            false,
            Some(HandResultView {
                outcome: d.outcome,
                delta: d.delta,
                player_total: d.player_total,
                dealer_total: d.dealer_total,
            }),
        ),
        (Some(_), Some(_)) => (claims, true, None),
        _ => (claims, false, None),
    }
}

#[hdk_extern]
pub fn get_round(round: u32) -> ExternResult<RoundView> {
    let records = round_records(round)?;
    let me = agent_info()?.agent_initial_pubkey;
    let mut view = RoundView::default();
    let Some(hand) = resolve_hand(&records, &me) else {
        return Ok(view);
    };

    view.commit_is_mine = hand.is_dealer(&me);
    view.bet_is_mine = hand.is_player(&me);
    view.commit_root = Some(hand.commit.entry.merkle_root);
    view.commit_hash = Some(hand.commit.hash.clone());
    view.shoe_revealed = find_reveal(&records, &hand.commit.hash).is_some();
    (view.settle_claims, view.settle_dispute, view.settled) = settlement(&records, &hand);

    let mut face_up = std::collections::BTreeMap::new();
    if let Some(bet) = &hand.bet {
        view.bet_hash = Some(bet.hash.clone());
        view.bet_amount = Some(bet.entry.amount);
        view.cut_seed = Some(bet.entry.cut_seed);
        let t = transcript(&records, &bet.hash);
        view.hole_revealed = t.face_up.contains_key(&SEQ_DEALER_HOLE);
        view.actions = t.actions;
        face_up = t.face_up;
    }

    // Let the replay split the sealed deal sequence into the two hands — the
    // player's hits and the dealer's draws share one seq counter, so the view
    // cannot tell them apart on its own.
    if let Some(amount) = view.bet_amount {
        let (player_cards, dealer_cards) = match replay(amount, &face_up, &view.actions) {
            Replay::Settled { player_cards, dealer_cards, .. }
            | Replay::InProgress { player_cards, dealer_cards, .. } => (player_cards, dealer_cards),
            Replay::Illegal(_) => (Vec::new(), Vec::new()),
        };
        view.player_cards = player_cards;
        view.dealer_cards = dealer_cards;
        view.dealer_up = view.dealer_cards.first().copied();
    }

    Ok(view)
}

// ----------------------------------------------------------- history / credits

/// Everyone starts with this many points. There is no ledger yet — the balance
/// below is *derived* from the caller's own settled hands, so it survives an
/// app restart (the source chain persists) but resets if the conductor data is
/// wiped. An enforced, transferable balance is the casino DNA (deferred).
const STARTING_CHIPS: i64 = 1000;

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct HandSummary {
    pub round: u32,
    /// `"player"` (you bet) or `"dealer"` (you sealed the shoe).
    pub seat: String,
    pub bet: Option<u32>,
    pub outcome: Option<blackjack_core::deck::Outcome>,
    /// Signed for *you* — a dealer's delta is the negative of the player's.
    pub delta: Option<i64>,
    pub settled: bool,
    pub disputed: bool,
    /// Milliseconds since epoch (bet time, or commit time for a dealer).
    pub at: i64,
}

#[derive(Serialize, Deserialize, Debug, Default)]
pub struct History {
    pub starting_chips: i64,
    pub balance: i64,
    /// Ascending by round.
    pub hands: Vec<HandSummary>,
}

#[hdk_extern]
pub fn get_history(_: ()) -> ExternResult<History> {
    let me = agent_info()?.agent_initial_pubkey;

    // round -> (my bet, earliest ms, i bet)
    let mut rounds: std::collections::BTreeMap<u32, (Option<u32>, i64, bool)> =
        std::collections::BTreeMap::new();
    for (r, b) in my_entries::<Bet>(UnitEntryTypes::Bet)? {
        let at = r.action().timestamp().as_millis() as i64;
        rounds.entry(b.round).or_insert((Some(b.amount), at, true));
    }
    for (r, c) in my_entries::<ShoeCommit>(UnitEntryTypes::ShoeCommit)? {
        let at = r.action().timestamp().as_millis() as i64;
        rounds.entry(c.round).or_insert((None, at, false));
    }

    let mut hands = Vec::new();
    let mut balance = STARTING_CHIPS;
    for (round, (bet, at, i_played)) in rounds {
        let records = round_records(round)?;
        // Only a hand I hold a seat in moves my balance.
        let (disputed, agreed, played) = match resolve_hand(&records, &me) {
            Some(h) if h.is_dealer(&me) || h.is_player(&me) => {
                let (_, disputed, agreed) = settlement(&records, &h);
                (disputed, agreed, h.is_player(&me))
            }
            _ => (false, None, i_played),
        };
        let (outcome, my_delta) = match &agreed {
            Some(a) => {
                let d = if played { a.delta } else { -a.delta };
                (Some(a.outcome), Some(d))
            }
            None => (None, None),
        };
        if let Some(d) = my_delta {
            balance += d;
        }
        hands.push(HandSummary {
            round,
            seat: if played { "player".into() } else { "dealer".into() },
            bet,
            outcome,
            delta: my_delta,
            settled: agreed.is_some(),
            disputed,
            at,
        });
    }

    Ok(History {
        starting_chips: STARTING_CHIPS,
        balance,
        hands,
    })
}

// ---------------------------------------------------------------- helpers

fn fetch_app_entry<T: GameEntry>(hash: &ActionHash) -> ExternResult<T> {
    let record = get(hash.clone(), GetOptions::network())?
        .ok_or_else(|| guest_err("referenced record not found"))?;
    app_entry(&record).ok_or_else(|| guest_err("referenced record is not the expected entry type"))
}

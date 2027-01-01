//! TEST ONLY — a modified client. It writes whatever it is told straight to the
//! source chain, so the only thing between it and the table is `validate`.
//! Never bundled in the shipped happ.

use hdk::prelude::*;
use holdem_core::deck::{SecretKey, Share};
use holdem_integrity::*;

fn publish(round: u32, entry: EntryTypes) -> ExternResult<ActionHash> {
    let ah = create_entry(entry)?;
    link(round, &ah)?;
    Ok(ah)
}

fn link(round: u32, ah: &ActionHash) -> ExternResult<ActionHash> {
    create_link(round_anchor(round)?, ah.clone(), LinkTypes::RoundToEntry, ())
}

macro_rules! raw {
    ($($name:ident: $t:ident),* $(,)?) => {$(
        #[hdk_extern]
        pub fn $name(e: $t) -> ExternResult<ActionHash> {
            publish(e.round, EntryTypes::$t(e))
        }
    )*};
}
raw!(
    raw_key: HandKey,
    raw_open: HandOpen,
    raw_shuffle: DeckShuffle,
    raw_holes: HoleShares,
    raw_board: BoardShares,
    raw_move: Move,
    raw_show: Show,
    raw_end: HandEnd,
);

/// Everything held for a hand, by kind, to build crafted entries from.
#[derive(Serialize, Deserialize, Debug, Default)]
pub struct Held {
    pub keys: Vec<ActionHash>,
    pub opens: Vec<(ActionHash, HandOpen)>,
    pub shuffles: Vec<(ActionHash, DeckShuffle)>,
    pub holes: Vec<(ActionHash, HoleShares)>,
    pub boards: Vec<(ActionHash, BoardShares)>,
    pub moves: Vec<(ActionHash, Move)>,
    pub shows: Vec<(ActionHash, Show)>,
    pub ends: Vec<(ActionHash, HandEnd)>,
}

#[hdk_extern]
pub fn held(round: u32) -> ExternResult<Held> {
    let query = LinkQuery::try_new(round_anchor(round)?, LinkTypes::RoundToEntry)?;
    let mut links = get_links(query, GetStrategy::Network)?;
    links.sort_by_key(|l| l.timestamp);
    let mut out = Held::default();
    for ah in links.into_iter().filter_map(|l| l.target.into_action_hash()) {
        let Some(r) = get(ah.clone(), GetOptions::network())? else {
            continue;
        };
        match game_entry(&r) {
            Some(EntryTypes::HandKey(_)) => out.keys.push(ah),
            Some(EntryTypes::HandOpen(e)) => out.opens.push((ah, e)),
            Some(EntryTypes::DeckShuffle(e)) => out.shuffles.push((ah, e)),
            Some(EntryTypes::HoleShares(e)) => out.holes.push((ah, e)),
            Some(EntryTypes::BoardShares(e)) => out.boards.push((ah, e)),
            Some(EntryTypes::Move(e)) => out.moves.push((ah, e)),
            Some(EntryTypes::Show(e)) => out.shows.push((ah, e)),
            Some(EntryTypes::HandEnd(e)) => out.ends.push((ah, e)),
            _ => {}
        }
    }
    Ok(out)
}

/// My real shares of any cards I like, whether or not they are due.
#[hdk_extern]
pub fn my_shares((deck, positions): (ActionHash, Vec<usize>)) -> ExternResult<Vec<Share>> {
    let s = fact::<DeckShuffle>(&deck)?.entry;
    let me = agent_info()?.agent_initial_pubkey;
    let context = context(s.round, &me)?;
    let records = query(
        ChainQueryFilter::new()
            .entry_type(UnitEntryTypes::SecretSeed.try_into()?)
            .include_entries(true),
    )?;
    let seed = records
        .iter()
        .filter_map(|r| game_entry(r).and_then(SecretSeed::pick))
        .find(|x| x.round == s.round)
        .ok_or_else(|| wasm_error!(WasmErrorInner::Guest("no seed".into())))?
        .seed;
    let bad = |e| wasm_error!(WasmErrorInner::Guest(format!("{e:?}")));
    let (key, deck) = (SecretKey::new(&seed, &context), s.shuffle.deck().map_err(bad)?);
    let share = |at: usize| Share::new(&key, &deck, at, &context).map_err(bad);
    positions.into_iter().map(share).collect()
}

/// What peers say to an otherwise good entry signed by someone with no seat.
#[hdk_extern]
pub fn stranger_verdict(good: ActionHash) -> ExternResult<ValidateCallbackResult> {
    let mut record = get(good, GetOptions::network())?
        .ok_or_else(|| wasm_error!(WasmErrorInner::Guest("no template".into())))?;
    let Action::Create(mut create) = record.action().clone() else {
        return Err(wasm_error!(WasmErrorInner::Guest("not a create".into())));
    };
    create.author = AgentPubKey::from_raw_32(vec![0xdb; 32]);
    record.signed_action.hashed.content = Action::Create(create);
    holdem_integrity::validate(Op::StoreRecord(StoreRecord { record }))
}

/// A proper key for a hand, whether or not it is time for one.
#[hdk_extern]
pub fn fresh_key(round: u32) -> ExternResult<ActionHash> {
    let me = agent_info()?.agent_initial_pubkey;
    let mut seed = [0u8; 32];
    seed.copy_from_slice(random_bytes(32)?.as_ref());
    create_entry(EntryTypes::SecretSeed(SecretSeed { round, seed }))?;
    let key = SecretKey::new(&seed, &context(round, &me)?).public;
    raw_key(HandKey { round, key })
}

#[hdk_extern]
pub fn read_key(hash: ActionHash) -> ExternResult<HandKey> {
    Ok(fact::<HandKey>(&hash)?.entry)
}

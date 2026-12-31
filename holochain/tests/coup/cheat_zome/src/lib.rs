//! TEST ONLY — a modified client. It writes whatever it is told straight to the
//! source chain, so the only thing between it and the table is `validate`.
//! Never bundled in the shipped happ.

use hdk::prelude::*;
use coup_integrity::*;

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
    raw_commit: ShoeCommit,
    raw_bet: Bet,
    raw_open: RoundOpen,
    raw_seed: SeedReveal,
    raw_show: Show,
    raw_decision: Decision,
    raw_deal: Deal,
    raw_claim: Claim,
);

macro_rules! held_back {
    ($($name:ident: $t:ident),* $(,)?) => {$(
        /// Written to the chain but not published; `raw_link` does that later.
        #[hdk_extern]
        pub fn $name(e: $t) -> ExternResult<ActionHash> {
            create_entry(EntryTypes::$t(e))
        }
    )*};
}
held_back!(
    held_open: RoundOpen,
    held_seed: SeedReveal,
    held_decision: Decision,
);

/// Hashes of everything held for a round, by kind, to build crafted entries from.
#[derive(Serialize, Deserialize, Debug, Default)]
pub struct Held {
    pub commits: Vec<ActionHash>,
    pub bets: Vec<ActionHash>,
    pub opens: Vec<ActionHash>,
    pub seeds: Vec<ActionHash>,
    pub shows: Vec<ActionHash>,
    pub decisions: Vec<ActionHash>,
    pub deals: Vec<ActionHash>,
}

#[hdk_extern]
pub fn held(round: u32) -> ExternResult<Held> {
    let query = LinkQuery::try_new(round_anchor(round)?, LinkTypes::RoundToEntry)?;
    let mut out = Held::default();
    for l in get_links(query, GetStrategy::Network)? {
        let Some(ah) = l.target.into_action_hash() else {
            continue;
        };
        let Some(r) = get(ah.clone(), GetOptions::network())? else {
            continue;
        };
        match game_entry(&r) {
            Some(EntryTypes::ShoeCommit(_)) => out.commits.push(ah),
            Some(EntryTypes::Bet(_)) => out.bets.push(ah),
            Some(EntryTypes::RoundOpen(_)) => out.opens.push(ah),
            Some(EntryTypes::SeedReveal(_)) => out.seeds.push(ah),
            Some(EntryTypes::Show(_)) => out.shows.push(ah),
            Some(EntryTypes::Decision(_)) => out.decisions.push(ah),
            Some(EntryTypes::Deal(_)) => out.deals.push(ah),
            _ => {}
        }
    }
    Ok(out)
}

/// What the caller privately knows: a modified dealer's shoe.
#[hdk_extern]
pub fn my_shoes(_: ()) -> ExternResult<Vec<SealedShoe>> {
    let records = query(
        ChainQueryFilter::new()
            .entry_type(UnitEntryTypes::SealedShoe.try_into()?)
            .include_entries(true),
    )?;
    Ok(records
        .iter()
        .filter_map(|r| game_entry(r).and_then(SealedShoe::pick))
        .collect())
}

/// The seed behind the caller's bet, which is theirs to reveal.
#[hdk_extern]
pub fn my_secret(_: ()) -> ExternResult<[u8; 32]> {
    let records = query(
        ChainQueryFilter::new()
            .entry_type(UnitEntryTypes::SecretSeed.try_into()?)
            .include_entries(true),
    )?;
    records
        .iter()
        .find_map(|r| game_entry(r).and_then(SecretSeed::pick))
        .map(|s| s.seed)
        .ok_or_else(|| wasm_error!(WasmErrorInner::Guest("no seed".into())))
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
    coup_integrity::validate(Op::StoreRecord(StoreRecord { record }))
}

#[hdk_extern]
pub fn raw_link((round, target): (u32, ActionHash)) -> ExternResult<ActionHash> {
    link(round, &target)
}
#[hdk_extern]
pub fn raw_unlink(link: ActionHash) -> ExternResult<ActionHash> {
    delete_link(link, GetOptions::network())
}

/// What `validate` says about a forged commit when it arrives as each of the
/// two ops an entry is published as: (`StoreEntry`, `StoreRecord`). The author
/// of a forgery skips its own checks, so both authorities must refuse it.
#[hdk_extern]
pub fn forged_commit_verdicts(good: ActionHash) -> ExternResult<(bool, bool)> {
    let mut record = get(good, GetOptions::network())?
        .ok_or_else(|| wasm_error!(WasmErrorInner::Guest("no template".into())))?;
    let forged = ShoeCommit {
        round: 0,
        merkle_root: [0; 32],
        deck_count: 51,
    };
    let entry = Entry::try_from(forged)?;
    let Action::Create(mut create) = record.action().clone() else {
        return Err(wasm_error!(WasmErrorInner::Guest("not a create".into())));
    };
    create.entry_hash = hash_entry(entry.clone())?;
    record.signed_action.hashed.content = Action::Create(create.clone());
    record.entry = RecordEntry::Present(entry.clone());

    let signature = record.signed_action.signature.clone();
    let store_entry = Op::StoreEntry(StoreEntry {
        action: SignedHashed {
            hashed: HoloHashed {
                hash: hash_action(record.action().clone())?,
                content: EntryCreationAction::Create(create),
            },
            signature,
        },
        entry,
    });
    let refused = |op| -> ExternResult<bool> {
        Ok(matches!(
            coup_integrity::validate(op)?,
            ValidateCallbackResult::Invalid(_)
        ))
    };
    Ok((
        refused(store_entry)?,
        refused(Op::StoreRecord(StoreRecord { record }))?,
    ))
}

/// How many links the caller has published in a round, repeats included.
#[hdk_extern]
pub fn links_by_me(round: u32) -> ExternResult<usize> {
    let me = agent_info()?.agent_initial_pubkey;
    let query = LinkQuery::try_new(round_anchor(round)?, LinkTypes::RoundToEntry)?;
    Ok(get_links(query, GetStrategy::Local)?.iter().filter(|l| l.author == me).count())
}

/// The seeds the caller has opened.
#[hdk_extern]
pub fn my_seeds(_: ()) -> ExternResult<Vec<ActionHash>> {
    let filter = ChainQueryFilter::new().entry_type(UnitEntryTypes::SeedReveal.try_into()?);
    Ok(query(filter)?.iter().map(|r| r.action_address().clone()).collect())
}

#[hdk_extern]
pub fn read_show(show: ActionHash) -> ExternResult<Show> {
    Ok(fact::<Show>(&show)?.entry)
}

//! TEST ONLY — a modified client. It writes whatever it is told straight to the
//! source chain, so the only thing between it and the table is `validate`.
//! Never bundled in the shipped happ.

use hdk::prelude::*;
use table_integrity::*;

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
    raw_start: RoundStart,
    raw_deal: Deal,
    raw_move: PlayerMove,
    raw_timeout: Timeout,
    raw_reveal: ShoeReveal,
    raw_settlement: Settlement,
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
    held_move: PlayerMove,
);

/// Hashes of everything held for a round, by kind, to build crafted entries from.
#[derive(Serialize, Deserialize, Debug, Default)]
pub struct Held {
    pub commits: Vec<ActionHash>,
    pub bets: Vec<ActionHash>,
    pub opens: Vec<ActionHash>,
    pub seeds: Vec<ActionHash>,
    pub starts: Vec<ActionHash>,
    pub deals: Vec<ActionHash>,
    pub moves: Vec<ActionHash>,
    pub timeouts: Vec<ActionHash>,
    pub reveals: Vec<ActionHash>,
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
            Some(EntryTypes::RoundStart(_)) => out.starts.push(ah),
            Some(EntryTypes::Deal(_)) => out.deals.push(ah),
            Some(EntryTypes::PlayerMove(_)) => out.moves.push(ah),
            Some(EntryTypes::Timeout(_)) => out.timeouts.push(ah),
            Some(EntryTypes::ShoeReveal(_)) => out.reveals.push(ah),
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
    record.signed_action.hashed.content.header.author = AgentPubKey::from_raw_32(vec![0xdb; 32]);
    table_integrity::validate(Op::CreateRecord(CreateRecord { record }))
}

#[hdk_extern]
pub fn raw_link((round, target): (u32, ActionHash)) -> ExternResult<ActionHash> {
    link(round, &target)
}
#[hdk_extern]
pub fn raw_unlink(link: ActionHash) -> ExternResult<ActionHash> {
    delete_link(link, GetOptions::network())
}

/// A `ShoeCommit` by declared type, padded with the fields of a `ShoeReveal`.
#[derive(Serialize, Deserialize, Debug, SerializedBytes)]
struct Padded {
    round: u32,
    merkle_root: [u8; 32],
    deck_count: u16,
    commit: ActionHash,
    cards: Vec<blackjack_core::deck::Card>,
    salt: [u8; 32],
}

#[hdk_extern]
pub fn raw_reveal_disguised_as_commit(r: ShoeReveal) -> ExternResult<ActionHash> {
    let padded = Padded {
        round: r.round,
        merkle_root: [0; 32],
        deck_count: 52,
        commit: r.commit,
        cards: r.cards,
        salt: r.salt,
    };
    let bytes = SerializedBytes::try_from(padded).map_err(|e| wasm_error!(e))?;
    let entry = Entry::app(bytes).map_err(|e| wasm_error!(WasmErrorInner::Guest(e.to_string())))?;
    let def: ScopedEntryDefIndex = UnitEntryTypes::ShoeCommit.try_into()?;
    HDK.with(|h| {
        h.borrow().create(CreateInput::new(
            EntryDefLocation::app(def.zome_index, def.zome_type),
            EntryVisibility::Public,
            entry,
            ChainTopOrdering::default(),
        ))
    })
}

/// What `validate` says about a forged commit when it arrives as each of the
/// two ops an entry is published as: (`CreateEntry`, `CreateRecord`). The author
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
    let mut action = record.action().clone();
    let ActionData::Create(create) = &mut action.data else {
        return Err(wasm_error!(WasmErrorInner::Guest("not a create".into())));
    };
    create.entry_hash = hash_entry(entry.clone())?;
    record.signed_action.hashed.content = action.clone();
    record.entry = RecordEntry::Present(entry.clone());

    let signature = record.signed_action.signature.clone();
    let store_entry = Op::CreateEntry(CreateEntry {
        action: SignedHashed {
            hashed: HoloHashed {
                hash: hash_action(action.clone())?,
                content: action,
            },
            signature,
        },
        entry,
    });
    let refused = |op| -> ExternResult<bool> {
        Ok(matches!(
            table_integrity::validate(op)?,
            ValidateCallbackResult::Invalid(_)
        ))
    };
    Ok((
        refused(store_entry)?,
        refused(Op::CreateRecord(CreateRecord { record }))?,
    ))
}

/// The honest deadline for hand 0's next decision, on the given evidence.
#[hdk_extern]
pub fn hand_deadline(ev: Evidence) -> ExternResult<Timestamp> {
    let seats = seats()?.ok_or_else(|| wasm_error!(WasmErrorInner::Guest("lobby".into())))?;
    let w = weigh(&started_round(&ev.start)?, &ev)?;
    Ok(player_deadline(&seats, w.hand_last[0]))
}

/// The links that put offers on the lobby's list.
#[hdk_extern]
pub fn offer_links(_: ()) -> ExternResult<Vec<ActionHash>> {
    let query = LinkQuery::try_new(lobby_anchor()?, LinkTypes::LobbyToOffer)?;
    let links = get_links(query, GetStrategy::Local)?;
    Ok(links.into_iter().map(|l| l.create_link_hash).collect())
}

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

#[hdk_extern]
pub fn raw_bet(e: Bet) -> ExternResult<ActionHash> {
    publish(e.round, EntryTypes::Bet(e))
}
#[hdk_extern]
pub fn raw_deal(e: Deal) -> ExternResult<ActionHash> {
    publish(e.round, EntryTypes::Deal(e))
}
#[hdk_extern]
pub fn raw_move(e: PlayerMove) -> ExternResult<ActionHash> {
    publish(e.round, EntryTypes::PlayerMove(e))
}
#[hdk_extern]
pub fn raw_claim(e: SettleClaim) -> ExternResult<ActionHash> {
    publish(e.round, EntryTypes::SettleClaim(e))
}
#[hdk_extern]
pub fn raw_reveal(e: ShoeReveal) -> ExternResult<ActionHash> {
    publish(e.round, EntryTypes::ShoeReveal(e))
}
#[hdk_extern]
pub fn raw_commit(e: ShoeCommit) -> ExternResult<ActionHash> {
    publish(e.round, EntryTypes::ShoeCommit(e))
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
            table_integrity::validate(op)?,
            ValidateCallbackResult::Invalid(_)
        ))
    };
    Ok((
        refused(store_entry)?,
        refused(Op::StoreRecord(StoreRecord { record }))?,
    ))
}

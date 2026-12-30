//! Filling a table. A lobby cell carries offers, never cards: a dealer posts one,
//! players accept, and when the dealer opens the table everybody clones the DNA
//! with the same [`TableSpec`] and plays there, on a network only they can join.

use hdk::prelude::*;
use coup_core::Game;
use coup_integrity::*;

use crate::{app_entry, fetch_app_entry, guest_err};

const MAX_LISTED: usize = 50;

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct OfferView {
    pub hash: ActionHash,
    pub game: Game,
    pub max_players: u8,
    /// Players waiting so far.
    pub waiting: u8,
    pub move_timeout_secs: u32,
    pub mine: bool,
    pub at: i64,
}

/// Everything both sides need to clone the same table.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct TableSpec {
    pub network_seed: String,
    pub properties: TableProps,
}

fn linked(base: AnyLinkableHash, kind: LinkTypes) -> ExternResult<Vec<Record>> {
    let mut links = get_links(LinkQuery::try_new(base, kind)?, GetStrategy::Network)?;
    links.sort_by_key(|l| std::cmp::Reverse(l.timestamp));
    let mut out = Vec::new();
    for l in links.into_iter().take(MAX_LISTED) {
        if let Some(ah) = l.target.into_action_hash() {
            out.extend(get(ah, GetOptions::network())?);
        }
    }
    Ok(out)
}

fn author_of(hash: &ActionHash) -> ExternResult<AgentPubKey> {
    Ok(get(hash.clone(), GetOptions::network())?
        .ok_or_else(|| guest_err("referenced record not found"))?
        .action()
        .author()
        .clone())
}

#[hdk_extern]
pub fn post_offer(offer: Offer) -> ExternResult<ActionHash> {
    let ah = create_entry(EntryTypes::Offer(offer))?;
    create_link(lobby_anchor()?, ah.clone(), LinkTypes::LobbyToOffer, ())?;
    Ok(ah)
}

/// Offers posted in the last `max_age_secs` whose table has not opened yet,
/// newest first.
#[hdk_extern]
pub fn open_offers(max_age_secs: u32) -> ExternResult<Vec<OfferView>> {
    let me = agent_info()?.agent_initial_pubkey;
    let oldest = sys_time()?.as_seconds_and_nanos().0 - i64::from(max_age_secs);
    let mut out = Vec::new();
    for r in linked(lobby_anchor()?, LinkTypes::LobbyToOffer)? {
        let Some(offer) = app_entry::<Offer>(&r) else {
            continue;
        };
        let at = r.action().timestamp();
        if at.as_seconds_and_nanos().0 < oldest || table_for(r.action_address())?.is_some() {
            continue;
        }
        out.push(OfferView {
            hash: r.action_address().clone(),
            game: offer.game,
            max_players: offer.max_players,
            waiting: accepts(r.action_address())?.len() as u8,
            move_timeout_secs: offer.move_timeout_secs,
            mine: *r.action().author() == me,
            at: at.as_millis(),
        });
    }
    Ok(out)
}

#[hdk_extern]
pub fn accept_offer(offer: ActionHash) -> ExternResult<ActionHash> {
    let ah = create_entry(EntryTypes::Accept(Accept {
        offer: offer.clone(),
    }))?;
    create_link(offer, ah.clone(), LinkTypes::OfferToReply, ())?;
    Ok(ah)
}

/// The table an offer led to, once its dealer has opened it. Everyone
/// derives the same answer; check that your own key is in it before joining,
/// as the table may have filled up without you.
#[hdk_extern]
pub fn table_for_offer(offer: ActionHash) -> ExternResult<Option<TableSpec>> {
    table_for(&offer)
}

fn table_for(offer: &ActionHash) -> ExternResult<Option<TableSpec>> {
    // If the offerer somehow published two matches, the first on their chain wins.
    let first = linked(offer.clone().into(), LinkTypes::OfferToReply)?
        .into_iter()
        .filter_map(|r| app_entry::<Match>(&r).map(|m| (r, m)))
        .min_by_key(|(r, _)| r.action().action_seq());
    let Some((record, m)) = first else {
        return Ok(None);
    };
    let terms: Offer = fetch_app_entry(offer)?;
    let players = m
        .accepts
        .iter()
        .map(|a| Ok(author_of(a)?.to_string()))
        .collect::<ExternResult<_>>()?;
    Ok(Some(TableSpec {
        network_seed: record.action_address().to_string(),
        properties: TableProps {
            game: terms.game,
            dealer: record.action().author().to_string(),
            players,
            move_timeout_secs: terms.move_timeout_secs,
        },
    }))
}

/// Everyone's first accept of an offer, earliest first.
fn accepts(offer: &ActionHash) -> ExternResult<Vec<ActionHash>> {
    let mut found: Vec<Record> = linked(offer.clone().into(), LinkTypes::OfferToReply)?
        .into_iter()
        .filter(|r| app_entry::<Accept>(r).is_some())
        .collect();
    found.sort_by_key(|r| (r.action().timestamp(), r.action_address().clone()));
    let mut authors: Vec<AgentPubKey> = Vec::new();
    found.retain(|r| {
        let who = r.action().author();
        let new = !authors.contains(who);
        if new {
            authors.push(who.clone());
        }
        new
    });
    Ok(found.iter().map(|r| r.action_address().clone()).collect())
}

/// How many players are waiting on an offer.
#[hdk_extern]
pub fn players_waiting(offer: ActionHash) -> ExternResult<u8> {
    Ok(accepts(&offer)?.len() as u8)
}

/// For the dealer: seat whoever is waiting, up to the offer's limit, and open
/// the table. `None` while nobody is. Safe to repeat.
#[hdk_extern]
pub fn open_table(offer: ActionHash) -> ExternResult<Option<TableSpec>> {
    if let Some(spec) = table_for(&offer)? {
        return Ok(Some(spec));
    }
    let terms: Offer = fetch_app_entry(&offer)?;
    let mut accepts = accepts(&offer)?;
    accepts.truncate(terms.max_players as usize);
    if accepts.is_empty() {
        return Ok(None);
    }
    let ah = create_entry(EntryTypes::Match(Match {
        offer: offer.clone(),
        accepts,
    }))?;
    create_link(offer.clone(), ah, LinkTypes::OfferToReply, ())?;
    table_for(&offer)
}

//! Filling a table. A lobby cell carries offers, never cards: a dealer posts one,
//! players accept, and when the dealer opens the table everybody clones the DNA
//! with the same [`TableSpec`] and plays there, on a network only they can join.

use hdk::prelude::*;
use coup_core::Game;
use coup_integrity::*;

use crate::{app_entry, fetch_app_entry, guest_err};

const MAX_LISTED: usize = 50;
const MAX_OFFERS_EACH: usize = 3;

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct OfferView {
    pub hash: ActionHash,
    /// Who posted it.
    pub by: AgentPubKey,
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

/// The records behind each author's `per_author` links, in the order given. One
/// agent repeating itself must not crowd out the rest.
fn records(links: Vec<Link>, per_author: usize) -> ExternResult<Vec<Record>> {
    let mut authors: Vec<AgentPubKey> = Vec::new();
    let mut out = Vec::new();
    for l in links {
        if authors.iter().filter(|a| **a == l.author).count() >= per_author {
            continue;
        }
        authors.push(l.author);
        if let Some(ah) = l.target.into_action_hash() {
            out.extend(get(ah, GetOptions::network())?);
        }
        if authors.len() == MAX_LISTED {
            break;
        }
    }
    Ok(out)
}

/// The latest offers.
fn offers() -> ExternResult<Vec<Record>> {
    let query = LinkQuery::try_new(lobby_anchor()?, LinkTypes::LobbyToOffer)?;
    let mut links = get_links(query, GetStrategy::Network)?;
    links.sort_by_key(|l| std::cmp::Reverse(l.timestamp));
    records(links, MAX_OFFERS_EACH)
}

/// What each agent first answered to an offer: its author by opening the table,
/// anyone else by accepting.
fn replies(offer: &ActionHash) -> ExternResult<Vec<Record>> {
    let query = LinkQuery::try_new(offer.clone(), LinkTypes::OfferToReply)?;
    let mut links = get_links(query, GetStrategy::Network)?;
    let host = author_of(offer)?;
    links.sort_by_key(|l| (l.author != host, l.timestamp));
    records(links, 1)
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
    for r in offers()? {
        let Some(offer) = app_entry::<Offer>(&r) else {
            continue;
        };
        let at = r.action().timestamp();
        if at.as_seconds_and_nanos().0 < oldest || table_for(r.action_address())?.is_some() {
            continue;
        }
        out.push(OfferView {
            hash: r.action_address().clone(),
            by: r.action().author().clone(),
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

/// Take an offer of ours off the list, so that nobody waits on it. Safe to repeat.
#[hdk_extern]
pub fn withdraw_offer(offer: ActionHash) -> ExternResult<()> {
    let me = agent_info()?.agent_initial_pubkey;
    let query = LinkQuery::try_new(lobby_anchor()?, LinkTypes::LobbyToOffer)?.author(me);
    for l in get_links(query, GetStrategy::Local)? {
        if l.target.into_action_hash().as_ref() == Some(&offer) {
            delete_link(l.create_link_hash, GetOptions::local())?;
        }
    }
    Ok(())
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
    // If the offerer somehow published two matches, the first one stands.
    let first = replies(offer)?
        .into_iter()
        .find_map(|r| app_entry::<Match>(&r).map(|m| (r, m)));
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
    Ok(replies(offer)?
        .into_iter()
        .filter(|r| app_entry::<Accept>(r).is_some())
        .map(|r| r.action_address().clone())
        .collect())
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

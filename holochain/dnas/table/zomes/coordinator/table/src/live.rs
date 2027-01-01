//! Being live to each other: a nudge when there is something new to fetch, and
//! a way to ask whether the dealer is still there.
//!
//! Neither carries game state nor is trusted for any: a round is only ever what
//! its entries say, and clients keep polling in case a nudge is lost.

use hdk::prelude::*;
use table_integrity::seats;

use crate::{me, table_seats};

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum TableSignal {
    /// Somebody published an entry at this table.
    Changed,
}

/// Let the others at the table reach us.
#[hdk_extern]
pub fn init(_: ()) -> ExternResult<InitCallbackResult> {
    let zome = zome_info()?.name;
    let functions = ["recv_remote_signal", "ping"]
        .into_iter()
        .map(|f| (zome.clone(), FunctionName::from(f)))
        .collect();
    create_cap_grant(CapGrantEntry::new_zome_call_grant(
        "live".into(),
        GrantConstraint::Unrestricted,
        GrantedFunctions::Listed(functions),
    ))?;
    Ok(InitCallbackResult::Pass)
}

/// Everything at a table is published with a link, so that is what to look for.
#[hdk_extern(infallible)]
pub fn post_commit(actions: Vec<SignedActionHashed>) {
    if !actions.iter().any(|a| matches!(a.action().data, ActionData::CreateLink(_))) {
        return;
    }
    if let Err(e) = nudge_table() {
        debug!("could not nudge the table: {e:?}");
    }
}

fn nudge_table() -> ExternResult<()> {
    let Some(seats) = seats()? else {
        return Ok(()); // the lobby
    };
    let me = me()?;
    let others = seats
        .players
        .into_iter()
        .chain([seats.dealer])
        .filter(|a| *a != me)
        .collect();
    send_remote_signal(TableSignal::Changed, others)
}

/// The payload is the sender's `TableSignal` itself, so take it typed: asking for
/// an `ExternIO` fails to deserialize, and nobody would ever hear about it.
#[hdk_extern]
pub fn recv_remote_signal(signal: TableSignal) -> ExternResult<()> {
    let seats = table_seats()?;
    let from = call_info()?.provenance;
    if from == seats.dealer || seats.players.contains(&from) {
        emit_signal(signal)?;
    }
    Ok(())
}

/// Answers anyone: this agent is running this table.
#[hdk_extern]
pub fn ping(_: ()) -> ExternResult<()> {
    Ok(())
}

/// Whether the dealer answers. Slow to say no: the call has to time out first.
#[hdk_extern]
pub fn dealer_online(_: ()) -> ExternResult<bool> {
    let dealer = table_seats()?.dealer;
    if dealer == me()? {
        return Ok(true);
    }
    let reply = call_remote(dealer, zome_info()?.name, "ping".into(), None, ())?;
    // Any answer will do. A dealer on an older version refuses the call.
    Ok(!matches!(reply, ZomeCallResponse::NetworkError(_)))
}

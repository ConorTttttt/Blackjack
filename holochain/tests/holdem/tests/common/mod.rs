//! Players on their own conductors, shared by the scenarios.
#![allow(dead_code)]

use std::path::PathBuf;
use std::time::Duration;

use holdem_core::hand::{Action, Options, Street};
use holdem_core::value::Category;
use holdem_core::Card;
use holdem_integrity::*;
use holochain::prelude::*;
use holochain::sweettest::*;

// --- zome I/O mirrors (field names must match the coordinator) -------------

#[derive(serde::Serialize, Debug, Clone)]
pub struct AdvanceInput {
    pub round: u32,
    pub deal_me_in: bool,
}
#[derive(serde::Serialize, Debug)]
pub struct ActInput {
    pub round: u32,
    pub action: Action,
}
#[derive(serde::Deserialize, Debug, PartialEq, Clone)]
pub struct SeatView {
    pub stack: u32,
    pub bet: u32,
    pub paid: u32,
    pub in_hand: bool,
    pub folded: bool,
    pub cards: Option<[Card; 2]>,
    pub hand: Option<Category>,
    pub owing: bool,
    pub quit: bool,
    pub delta: Option<i64>,
}
#[derive(serde::Deserialize, Debug, Clone)]
pub struct RoundView {
    pub phase: String,
    pub seats: Vec<SeatView>,
    pub button: Option<u8>,
    pub street: Option<Street>,
    pub board: Vec<Card>,
    pub pot: u32,
    pub to_act: Option<u8>,
    pub options: Option<Options>,
}
impl RoundView {
    pub fn stacks(&self) -> Vec<u32> {
        self.seats.iter().map(|s| s.stack).collect()
    }
    pub fn deltas(&self) -> Vec<i64> {
        self.seats.iter().map(|s| s.delta.unwrap_or(0)).collect()
    }
}
#[derive(serde::Deserialize, Debug)]
pub struct Summary {
    pub round: u32,
    pub delta: Option<i64>,
}
#[derive(serde::Deserialize, Debug)]
pub struct History {
    pub balance: i64,
    pub rounds: Vec<Summary>,
}

/// See `held` in the cheat zome.
#[derive(serde::Deserialize, Debug)]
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

pub const HONEST_DNA: &str = "../../dnas/holdem/workdir/holdem.dna";
/// Same integrity zome, plus the `cheat` coordinator.
pub const CHEAT_DNA: &str = "cheat_dna/holdem_cheat.dna";

/// Conductors with one cell each: in the lobby at first, then at a table.
pub struct Table {
    pub conductors: SweetConductorBatch,
    pub cells: Vec<SweetCell>,
}

impl Table {
    /// Everyone in the public lobby (the provisioned, unmodified cell).
    pub async fn lobby(dna: &str, agents: usize) -> Self {
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(dna);
        let dna = SweetDnaFile::from_bundle(&path).await.unwrap();
        // A relay and bootstrap of our own, so the tests need no internet.
        let mut conductors = SweetConductorBatch::standard(agents).await;
        // Install under an explicit role name so `create_clone_cell` can target
        // it (a bare DnaFile's role name is its DNA hash, not "holdem").
        let role = ("holdem".to_string(), dna);
        let apps = conductors.setup_app("blackjack", [&role]).await.unwrap();
        conductors.exchange_peer_info().await;
        let cells = apps.cells_flattened();
        Table { conductors, cells }
    }

    pub fn key(&self, i: usize) -> String {
        self.cells[i].agent_pubkey().to_string()
    }

    /// Clone the table for `props` on conductor `i`, as that conductor's agent.
    pub async fn clone_table(
        &mut self,
        i: usize,
        seed: &str,
        props: &TableProps,
    ) -> Result<SweetCell, String> {
        let yaml = yaml_serde::to_value(props).unwrap();
        let clone = self.conductors[i]
            .create_clone_cell(
                &"blackjack".to_string(),
                CreateCloneCellPayload {
                    role_name: "holdem".into(),
                    modifiers: DnaModifiersOpt::none()
                        .with_network_seed(seed.to_string())
                        .with_properties(YamlProperties::new(yaml)),
                    membrane_proof: None,
                    init_properties: Default::default(),
                    name: Some(seed.to_string()),
                },
            )
            .await
            .map_err(|e| format!("{e:?}"))?;
        Ok(self.conductors[i].get_sweet_cell(clone.cell_id.clone()).unwrap())
    }

    /// Everyone sits down.
    pub async fn sit(mut self, seed: &str, props: &TableProps) -> Self {
        let mut cells = Vec::new();
        for i in 0..self.cells.len() {
            cells.push(self.clone_table(i, seed, props).await.unwrap());
        }
        self.cells = cells;
        self.conductors.exchange_peer_info().await;
        self
    }

    /// `players` in all, already seated.
    pub async fn seated(dna: &str, players: usize, move_timeout_secs: u32) -> Self {
        let lobby = Self::lobby(dna, players).await;
        let props = TableProps {
            dealer: lobby.key(0),
            players: (1..players).map(|i| lobby.key(i)).collect(),
            move_timeout_secs,
        };
        lobby.sit("test-table", &props).await
    }

    pub async fn sync(&self) {
        await_consistency_s(60, &self.cells).await.unwrap();
    }

    async fn try_zome<I, O>(&self, zome: &str, i: usize, f: &str, input: I) -> Result<O, String>
    where
        I: serde::Serialize + std::fmt::Debug,
        O: serde::de::DeserializeOwned + std::fmt::Debug,
    {
        let z = self.cells[i].zome(zome);
        let r: Result<O, _> = self.conductors[i].call_fallible(&z, f, input).await;
        r.map_err(|e| format!("{e:?}"))
    }
    /// Call the honest coordinator as agent `i`.
    pub async fn call<I, O>(&self, i: usize, f: &str, input: I) -> Result<O, String>
    where
        I: serde::Serialize + std::fmt::Debug,
        O: serde::de::DeserializeOwned + std::fmt::Debug,
    {
        self.try_zome("holdem", i, f, input).await
    }
    /// Call what the app calls on a timer. Like the app, try again when a record could not
    /// be fetched from the others just then.
    async fn poll<I, O>(&self, i: usize, f: &str, input: I) -> O
    where
        I: serde::Serialize + std::fmt::Debug + Clone,
        O: serde::de::DeserializeOwned + std::fmt::Debug,
    {
        for _ in 0..5 {
            match self.call(i, f, input.clone()).await {
                Err(e) if e.contains("Failed to get Record") => wait_secs(1).await,
                result => return result.unwrap(),
            }
        }
        self.call(i, f, input).await.unwrap()
    }
    /// Publish a hand-made entry as agent `i`.
    pub async fn cheat<I>(&self, i: usize, f: &str, input: I) -> Result<ActionHash, String>
    where
        I: serde::Serialize + std::fmt::Debug,
    {
        self.try_zome("cheat", i, f, input).await
    }
    /// Read something through the cheat zome.
    pub async fn peek<I, O>(&self, i: usize, f: &str, input: I) -> O
    where
        I: serde::Serialize + std::fmt::Debug,
        O: serde::de::DeserializeOwned + std::fmt::Debug,
    {
        self.try_zome("cheat", i, f, input).await.unwrap()
    }
    pub async fn held(&self) -> Held {
        self.peek(0, "held", 0u32).await
    }
    /// A key for `round`, made and published the way the app does.
    pub async fn fresh_key(&self, i: usize, round: u32) -> ActionHash {
        self.peek(i, "fresh_key", round).await
    }
    pub async fn view(&self, i: usize, round: u32) -> RoundView {
        self.poll(i, "get_round", round).await
    }
    pub async fn advance(&self, i: usize, round: u32) -> bool {
        self.poll(i, "advance", AdvanceInput { round, deal_me_in: true }).await
    }

    /// Run the apps of these players until none has anything to do.
    pub async fn drive(&self, who: &[usize], round: u32) {
        for _ in 0..60 {
            let mut busy = false;
            for i in who {
                busy |= self.advance(*i, round).await;
            }
            if !busy {
                return;
            }
            self.sync().await;
        }
        panic!("the table never settled down: {:?}", self.view(0, round).await);
    }
    pub async fn drive_all(&self, round: u32) {
        let all: Vec<_> = (0..self.cells.len()).collect();
        self.drive(&all, round).await;
    }

    /// The player whose turn it is acts, and everybody's app does the rest.
    pub async fn act(&self, i: usize, round: u32, action: Action) {
        let _: ActionHash = self.call(i, "act", ActInput { round, action }).await.unwrap();
        self.sync().await;
        self.drive_all(round).await;
    }
    /// Check or call until the hand is over or reaches `street`.
    pub async fn play_along(&self, round: u32, street: Option<Street>) -> RoundView {
        loop {
            let v = self.view(0, round).await;
            let Some(i) = v.to_act.filter(|_| v.street < street || street.is_none()) else {
                return v;
            };
            let options = self.view(usize::from(i), round).await.options.unwrap();
            let action = if options.call > 0 { Action::Call } else { Action::Check };
            self.act(usize::from(i), round, action).await;
        }
    }
}

pub fn refused<T: std::fmt::Debug>(result: Result<T, String>, why: &str) {
    let err = result.expect_err(&format!("should be refused: {why}"));
    assert!(err.contains(why), "expected {why:?}, got {err}");
}

pub async fn wait_secs(secs: u32) {
    tokio::time::sleep(Duration::from_secs(u64::from(secs))).await;
}

//! A dealer and some players on their own conductors, shared by the scenarios.
#![allow(dead_code)]

use std::path::PathBuf;
use std::time::Duration;

use blackjack_core::deck::{Card, Outcome};
use blackjack_core::PlayerAction;
use holochain::prelude::*;
use holochain::sweettest::*;
use table_integrity::*;

pub const ROUND: u32 = 0;
pub const BET: u32 = 20;

// --- zome I/O mirrors (field names must match the coordinator) -------------

#[derive(serde::Serialize, Debug)]
pub struct PlaceBetInput {
    pub round: u32,
    pub amount: u32,
}
#[derive(serde::Serialize, Debug)]
pub struct PlayerMoveInput {
    pub round: u32,
    pub step: u16,
    pub action: PlayerAction,
}

#[derive(serde::Deserialize, Debug, PartialEq, Eq, Clone)]
#[serde(tag = "step", rename_all = "snake_case")]
pub enum DealerStep {
    Committed,
    Opened,
    Started,
    Dealt { seq: u16 },
    TimedOut { hand: u8 },
    Revealed,
    Settled,
    WaitingOnPlayers,
    Idle,
}

#[derive(serde::Deserialize, Debug, PartialEq)]
pub struct SeatView {
    pub player: AgentPubKey,
    pub bet: Option<u32>,
    pub cards: Vec<Card>,
    pub status: String,
    pub step: u16,
    pub timed_out: bool,
    pub outcome: Option<Outcome>,
    pub delta: Option<i64>,
}
#[derive(serde::Deserialize, Debug)]
pub struct RoundView {
    pub phase: String,
    pub i_am_dealer: bool,
    pub my_seat: Option<u8>,
    pub seats: Vec<SeatView>,
    pub dealer_cards: Vec<Card>,
    pub shoe_revealed: bool,
    pub can_claim: bool,
}
#[derive(serde::Deserialize, Debug)]
pub struct History {
    pub balance: i64,
}

/// See `held` in the cheat zome.
#[derive(serde::Deserialize, Debug)]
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

pub const HONEST_DNA: &str = "../dnas/table/workdir/table.dna";
/// Same integrity zome, plus the `cheat` coordinator.
pub const CHEAT_DNA: &str = "cheat_dna/table_cheat.dna";

/// The dealer's index in `Table`; players follow in seat order.
pub const DEALER: usize = 0;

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
        // it (a bare DnaFile's role name is its DNA hash, not "table").
        let role = ("table".to_string(), dna);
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
                    role_name: "table".into(),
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

    /// A dealer and `players`, already seated.
    pub async fn seated(dna: &str, players: usize, move_timeout_secs: u32) -> Self {
        let lobby = Self::lobby(dna, players + 1).await;
        let props = TableProps {
            dealer: lobby.key(DEALER),
            players: (1..=players).map(|i| lobby.key(i)).collect(),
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
        self.try_zome("table", i, f, input).await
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
        self.peek(DEALER, "held", ROUND).await
    }
    pub async fn view(&self, i: usize) -> RoundView {
        self.call(i, "get_round", ROUND).await.unwrap()
    }

    /// Run the dealer until it needs somebody else; returns its last step.
    pub async fn drive_dealer(&self) -> DealerStep {
        for _ in 0..80 {
            let step: DealerStep = self.call(DEALER, "dealer_advance", ROUND).await.unwrap();
            if matches!(step, DealerStep::WaitingOnPlayers | DealerStep::Idle) {
                self.sync().await;
                return step;
            }
        }
        panic!("the dealer never stopped");
    }

    pub async fn bet(&self, i: usize) {
        let input = PlaceBetInput { round: ROUND, amount: BET };
        let _: ActionHash = self.call(i, "place_bet", input).await.unwrap();
        self.sync().await;
    }
    /// Seal, take everyone's bet, close betting. Seeds are still hidden.
    pub async fn bets_in(&self) {
        self.drive_dealer().await;
        for i in 1..self.cells.len() {
            self.bet(i).await;
        }
        self.drive_dealer().await;
        assert_eq!(self.view(1).await.phase, "shuffling");
    }
    pub async fn open_seed(&self, i: usize) {
        assert!(self.call::<_, bool>(i, "player_advance", ROUND).await.unwrap());
        self.sync().await;
    }
    /// An honest opening, up to the players' first decisions.
    pub async fn opened(&self) {
        self.bets_in().await;
        for i in 1..self.cells.len() {
            self.open_seed(i).await;
        }
        self.drive_dealer().await;
    }

    pub async fn act(&self, i: usize, action: PlayerAction) {
        let step = self.view(i).await.seats[i - 1].step;
        let input = PlayerMoveInput { round: ROUND, step, action };
        let _: ActionHash = self.call(i, "player_move", input).await.unwrap();
        self.sync().await;
    }
}

/// Opening hands are random: play again from a fresh table until the wanted
/// players have a decision to make (a natural leaves none).
pub async fn table_with_decisions(dna: &str, players: usize, limit: u32) -> Table {
    for _ in 0..6 {
        let t = Table::seated(dna, players, limit).await;
        t.opened().await;
        if t.view(1).await.seats.iter().all(|s| s.status == "deciding") {
            return t;
        }
    }
    panic!("six tables in a row opened with a natural");
}

pub fn refused<T: std::fmt::Debug>(result: Result<T, String>, why: &str) {
    let err = result.expect_err(&format!("should be refused: {why}"));
    assert!(err.contains(why), "expected {why:?}, got {err}");
}

pub async fn wait_secs(secs: u32) {
    tokio::time::sleep(Duration::from_secs(u64::from(secs))).await;
}

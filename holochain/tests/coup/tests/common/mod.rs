//! A dealer and some players on their own conductors, shared by the scenarios.
#![allow(dead_code)]

use std::path::PathBuf;
use std::time::Duration;

use blackjack_core::Card;
use coup_core::{poker::Category, Coup, Game, Outcome, Side, Stake};
use coup_integrity::*;
use holochain::prelude::*;
use holochain::sweettest::*;

pub const ROUND: u32 = 0;
pub const BET: u32 = 25;

// --- zome I/O mirrors (field names must match the coordinator) -------------

#[derive(serde::Serialize, Debug)]
pub struct PlaceBetInput {
    pub round: u32,
    pub stakes: Vec<Stake>,
}

#[derive(serde::Serialize, Debug)]
pub struct DecideInput {
    pub round: u32,
    pub play: bool,
}

#[derive(serde::Deserialize, Debug, PartialEq, Eq, Clone)]
#[serde(tag = "step", rename_all = "snake_case")]
pub enum DealerStep {
    Committed,
    Opened,
    Shown,
    Settled,
    WaitingOnPlayers,
    Idle,
}

#[derive(serde::Deserialize, Debug, PartialEq)]
pub struct SeatView {
    pub player: AgentPubKey,
    pub bet: Option<u32>,
    pub stakes: Vec<Stake>,
    pub cards: Option<[Card; 3]>,
    pub hand: Option<Category>,
    pub played: Option<bool>,
    pub outcome: Option<Outcome>,
    pub delta: Option<i64>,
}
#[derive(serde::Deserialize, Debug)]
pub struct RoundView {
    pub game: Game,
    pub phase: String,
    pub i_am_dealer: bool,
    pub my_seat: Option<u8>,
    pub seats: Vec<SeatView>,
    pub coup: Option<Coup>,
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
    pub shows: Vec<ActionHash>,
    pub decisions: Vec<ActionHash>,
    pub deals: Vec<ActionHash>,
}

pub const HONEST_DNA: &str = "../../dnas/coup/workdir/coup.dna";
/// Same integrity zome, plus the `cheat` coordinator.
pub const CHEAT_DNA: &str = "cheat_dna/coup_cheat.dna";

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
        // it (a bare DnaFile's role name is its DNA hash, not "coup").
        let role = ("coup".to_string(), dna);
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
                    role_name: "coup".into(),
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
    pub async fn seated(dna: &str, game: Game, players: usize, move_timeout_secs: u32) -> Self {
        let lobby = Self::lobby(dna, players + 1).await;
        let props = TableProps {
            game,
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
        self.try_zome("coup", i, f, input).await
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

    pub async fn bet(&self, i: usize, side: Side) {
        self.stake(i, vec![on(side)]).await;
    }
    pub async fn stake(&self, i: usize, stakes: Vec<Stake>) {
        let input = PlaceBetInput { round: ROUND, stakes };
        let _: ActionHash = self.call(i, "place_bet", input).await.unwrap();
        self.sync().await;
    }
    /// Seal, take a bet from each player in turn, close betting. Seeds are still
    /// hidden.
    pub async fn bets_in(&self, sides: &[Side]) {
        self.drive_dealer().await;
        for (i, side) in sides.iter().enumerate() {
            self.bet(i + 1, *side).await;
        }
        self.drive_dealer().await;
        assert_eq!(self.view(1).await.phase, "shuffling");
    }
    pub async fn decide(&self, i: usize, play: bool) -> Result<ActionHash, String> {
        let r = self.call(i, "decide", DecideInput { round: ROUND, play }).await;
        self.sync().await;
        r
    }
    pub async fn open_seed(&self, i: usize) {
        assert!(self.call::<_, bool>(i, "player_advance", ROUND).await.unwrap());
        self.sync().await;
    }
}

/// The usual stake.
pub fn on(side: Side) -> Stake {
    Stake { on: side, amount: BET }
}

pub fn refused<T: std::fmt::Debug>(result: Result<T, String>, why: &str) {
    let err = result.expect_err(&format!("should be refused: {why}"));
    assert!(err.contains(why), "expected {why:?}, got {err}");
}

pub async fn wait_secs(secs: u32) {
    tokio::time::sleep(Duration::from_secs(u64::from(secs))).await;
}

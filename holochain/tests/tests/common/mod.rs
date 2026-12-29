//! Two-conductor table shared by the scenario tests.
#![allow(dead_code)]

use std::path::PathBuf;

use blackjack_core::deck::Card;
use holochain::prelude::*;
use holochain::sweettest::*;

pub const ROUND: u32 = 0;

// --- zome I/O mirrors (field names must match the coordinator) -------------

#[derive(serde::Serialize, Debug)]
pub struct CommitShoeInput {
    pub round: u32,
    pub seed: [u8; 32],
}
#[derive(serde::Serialize, Debug)]
pub struct PlaceBetInput {
    pub round: u32,
    pub amount: u32,
    pub commit: ActionHash,
    pub cut_seed: Option<[u8; 32]>,
}
#[derive(serde::Serialize, Debug)]
pub struct PlayerMoveInput {
    pub round: u32,
    pub step: u16,
    pub action: String, // "hit" | "stand" | "double"
    pub bet: ActionHash,
}
#[derive(serde::Serialize, Debug)]
pub struct SettleClaimInput {
    pub round: u32,
    pub commit: ActionHash,
    pub bet: ActionHash,
}

#[derive(serde::Deserialize, Debug, PartialEq, Eq)]
#[serde(tag = "step", rename_all = "snake_case")]
pub enum DealerStep {
    Committed,
    Dealt { seq: u16 },
    Claimed,
    Revealed,
    WaitingOnPlayer,
    Idle,
}
impl DealerStep {
    pub fn acted(&self) -> bool {
        !matches!(self, DealerStep::WaitingOnPlayer | DealerStep::Idle)
    }
}

#[derive(serde::Deserialize, Debug)]
pub struct HandResultView {
    pub outcome: blackjack_core::deck::Outcome,
    pub delta: i64,
    pub player_total: u32,
    pub dealer_total: u32,
}
#[derive(serde::Deserialize, Debug)]
pub struct RoundView {
    pub bet_hash: Option<ActionHash>,
    pub cut_seed: Option<[u8; 32]>,
    pub actions: Vec<String>,
    pub commit_root: Option<[u8; 32]>,
    pub bet_amount: Option<u32>,
    pub player_cards: Vec<Card>,
    pub dealer_cards: Vec<Card>,
    pub settled: Option<HandResultView>,
    pub settle_claims: u8,
    pub settle_dispute: bool,
    pub shoe_revealed: bool,
}

pub const HONEST_DNA: &str = "../dnas/table/workdir/table.dna";
/// Same integrity zome, plus the `cheat` coordinator.
pub const CHEAT_DNA: &str = "cheat_dna/table_cheat.dna";

pub async fn load_dna(path: &str) -> DnaFile {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(path);
    SweetDnaFile::from_bundle(&path).await.unwrap()
}

pub struct Table {
    pub conductors: SweetConductorBatch,
    pub dealer_cell: SweetCell,
    pub player_cell: SweetCell,
}

impl Table {
    pub async fn setup(dna: &str) -> Self {
        let dna = load_dna(dna).await;
        let mut conductors = SweetConductorBatch::from_standard_config(2).await;
        let apps = conductors.setup_app("blackjack", [&dna]).await.unwrap();
        conductors.exchange_peer_info().await;
        let ((dealer_cell,), (player_cell,)): ((SweetCell,), (SweetCell,)) = apps.into_tuples();
        Table {
            conductors,
            dealer_cell,
            player_cell,
        }
    }

    /// Both agents clone the `table` DNA with the same `seed` — a private,
    /// per-game network — and play there instead of the base cell.
    pub async fn setup_game(seed: &str) -> Self {
        let dna = load_dna(HONEST_DNA).await;
        let mut conductors = SweetConductorBatch::from_standard_config(2).await;
        // install under an explicit role name so `create_clone_cell` can target
        // it (a bare DnaFile's role name is its DNA hash, not "table").
        let role = ("table".to_string(), dna);
        let _ = conductors.setup_app("blackjack", [&role]).await.unwrap();

        let payload = |seed: &str| CreateCloneCellPayload {
            role_name: "table".into(),
            modifiers: DnaModifiersOpt::none().with_network_seed(seed.to_string()),
            membrane_proof: None,
            name: Some(seed.to_string()),
        };
        let cd = conductors[0]
            .create_clone_cell(&"blackjack".to_string(), payload(seed))
            .await
            .unwrap();
        let cp = conductors[1]
            .create_clone_cell(&"blackjack".to_string(), payload(seed))
            .await
            .unwrap();
        let dealer_cell = conductors[0].get_sweet_cell(cd.cell_id.clone()).unwrap();
        let player_cell = conductors[1].get_sweet_cell(cp.cell_id.clone()).unwrap();

        conductors.exchange_peer_info().await;
        Table {
            conductors,
            dealer_cell,
            player_cell,
        }
    }

    pub fn dealer(&self) -> &SweetConductor {
        &self.conductors[0]
    }
    pub fn player(&self) -> &SweetConductor {
        &self.conductors[1]
    }
    pub async fn sync(&self) {
        await_consistency_s(30, [&self.dealer_cell, &self.player_cell])
            .await
            .unwrap();
    }

    /// Call `dealer_advance` until the dealer has nothing left to do without the
    /// player. Returns the terminal (`WaitingOnPlayer` | `Idle`) step.
    pub async fn drive_dealer(&self) -> DealerStep {
        let z = self.dealer_cell.zome("table");
        for _ in 0..80 {
            let step: DealerStep = self.dealer().call(&z, "dealer_advance", ROUND).await;
            self.sync().await;
            if !step.acted() {
                return step;
            }
        }
        panic!("dealer_advance did not settle in 80 steps");
    }
}

//! Coordinator zome for the coup DNA (Dragon Tiger, Baccarat, Andar Bahar,
//! Roulette, Sic Bo and Three Card Poker): the mechanical duties of each seat, and
//! one answer to "what is the state of this round?".
//!
//! The dealer's app loops `dealer_advance`, a player's loops `player_advance`,
//! and people only bet, and at poker decide what to do with their cards.

use std::collections::{HashMap, HashSet};

use hdk::prelude::*;

use blackjack_core::{
    build_layers, card_proof, deal_order, joint_seed, seed_hash, shoe_root, shuffle_with_seed, Card,
};
use coup_core::{check_stakes, needed, poker, total, Coup, Game, Outcome, Side, Stake};
use coup_integrity::*;

mod live;
mod lobby;

// ------------------------------------------------------------------ records

fn guest_err(msg: impl Into<String>) -> WasmError {
    wasm_error!(WasmErrorInner::Guest(msg.into()))
}

fn table_seats() -> ExternResult<Seats> {
    seats()?.ok_or_else(|| guest_err("this is the lobby; find a table first"))
}

fn me() -> ExternResult<AgentPubKey> {
    Ok(agent_info()?.agent_initial_pubkey)
}

fn seed32() -> ExternResult<[u8; 32]> {
    let mut out = [0u8; 32];
    out.copy_from_slice(random_bytes(32)?.as_ref());
    Ok(out)
}

/// Publish an entry and index it under its round.
fn publish(round: u32, entry: EntryTypes) -> ExternResult<ActionHash> {
    let ah = create_entry(entry)?;
    create_link(round_anchor(round)?, ah.clone(), LinkTypes::RoundToEntry, ())?;
    Ok(ah)
}

fn app_entry<T: GameEntry>(record: &Record) -> Option<T> {
    game_entry(record).and_then(T::pick)
}

fn fetch_app_entry<T: GameEntry>(hash: &ActionHash) -> ExternResult<T> {
    let record = get(hash.clone(), GetOptions::network())?
        .ok_or_else(|| guest_err("referenced record not found"))?;
    app_entry(&record).ok_or_else(|| guest_err("referenced record is not the expected entry type"))
}

/// My own entries of type `T`, oldest first.
fn my_entries<T: GameEntry>(unit: UnitEntryTypes) -> ExternResult<Vec<(Record, T)>> {
    let records = query(
        ChainQueryFilter::new()
            .entry_type(unit.try_into()?)
            .include_entries(true),
    )?;
    Ok(records
        .into_iter()
        .filter_map(|r| app_entry::<T>(&r).map(|e| (r, e)))
        .collect())
}

/// Fetch many records at once, asking the network only for those not held here:
/// nothing in this app is ever updated or deleted, so a copy cannot be stale.
fn fetch(hashes: Vec<ActionHash>) -> ExternResult<HashMap<ActionHash, Record>> {
    let mut found = HashMap::new();
    for options in [GetOptions::local(), GetOptions::network()] {
        let missing: Vec<_> = hashes
            .iter()
            .filter(|h| !found.contains_key(*h))
            .map(|h| GetInput::new(h.clone().into(), options.clone()))
            .collect();
        if missing.is_empty() {
            break;
        }
        let records = HDK.with(|h| h.borrow().get(missing))?;
        found.extend(records.into_iter().flatten().map(|r| (r.action_address().clone(), r)));
    }
    Ok(found)
}

/// How long after writing an entry its author may take to publish it. Ours do
/// both in one call, so an entry linked any later was being held back.
const PUBLISH_SLACK_MICROS: i64 = 5_000_000;

/// Everything this conductor can find for one round, in the order published.
///
/// An author's links are dated in the order of their chain, so an entry linked
/// late can neither pass for an earlier one nor claim to have been seen in time.
struct Book {
    records: Vec<Record>,
    /// Every link's author and date, repeats included.
    links: Vec<(AgentPubKey, Timestamp)>,
}

/// More than an honest player ever publishes in a round, several times over.
const MAX_LINKS: usize = 32;

struct Found<T> {
    hash: ActionHash,
    author: AgentPubKey,
    at: Timestamp,
    entry: T,
}

impl Book {
    fn load(round: u32) -> ExternResult<Self> {
        let mut links = get_links(
            LinkQuery::try_new(round_anchor(round)?, LinkTypes::RoundToEntry)?,
            GetStrategy::Network,
        )?;
        links.sort_by_key(|l| (l.timestamp, l.create_link_hash.clone()));
        let dated = links.iter().map(|l| (l.author.clone(), l.timestamp)).collect();
        let mut seen = HashSet::new();
        links.retain(|l| seen.insert(l.target.clone()));
        let targets = links.iter().filter_map(|l| l.target.clone().into_action_hash());
        let found = fetch(targets.collect())?;

        let mut out = Vec::new();
        for (i, l) in links.iter().enumerate() {
            let Some(r) = l.target.clone().into_action_hash().and_then(|ah| found.get(&ah)) else {
                continue;
            };
            let held_back = l.timestamp.as_micros().saturating_sub(r.action().timestamp().as_micros());
            if record_round(r) != Some(round) || held_back > PUBLISH_SLACK_MICROS {
                continue;
            }
            // Only a modified conductor dates two of its links alike.
            let twin = |j: usize| {
                links.get(j).is_some_and(|m| m.timestamp == l.timestamp && m.author == l.author)
            };
            let seq = if twin(i + 1) || i.checked_sub(1).is_some_and(twin) {
                get(l.create_link_hash.clone(), GetOptions::network())?
                    .map_or(u32::MAX, |r| r.action().action_seq())
            } else {
                0
            };
            out.push((l.timestamp, seq, r.clone()));
        }
        out.sort_by_key(|(at, seq, _)| (*at, *seq));
        let records: Vec<Record> = out.into_iter().map(|(_, _, r)| r).collect();
        Ok(Book {
            records,
            links: dated,
        })
    }

    fn all<T: GameEntry>(&self) -> impl Iterator<Item = Found<T>> + '_ {
        self.records.iter().filter_map(|r| {
            Some(Found {
                hash: r.action_address().clone(),
                author: r.action().author().clone(),
                at: r.action().timestamp(),
                entry: app_entry::<T>(r)?,
            })
        })
    }

    /// Had a player buried the round in entries by then? That can hold up an
    /// honest dealer for longer than its time limit.
    fn flooded(&self, players: &[AgentPubKey], by: Timestamp) -> bool {
        players.iter().any(|p| {
            let theirs = self.links.iter().filter(|(who, at)| who == p && *at <= by);
            theirs.count() > MAX_LINKS
        })
    }

    /// The entry that stands when its author published several: the first they
    /// published, so gossip order cannot matter and nobody can revise.
    fn first<T: GameEntry>(&self, wanted: impl Fn(&Found<T>) -> bool) -> Option<Found<T>> {
        self.all::<T>().find(|f| wanted(f))
    }
}

// -------------------------------------------------------- state of a round

/// How far ahead of this conductor's clock an entry may be dated. Nothing in
/// Holochain stops an agent future-dating its chain to fake having waited.
const CLOCK_SKEW_MICROS: i64 = 60_000_000;

fn latest_believable() -> ExternResult<Timestamp> {
    let now = sys_time()?.as_micros();
    Ok(Timestamp::from_micros(now.saturating_add(CLOCK_SKEW_MICROS)))
}

/// One round as this conductor knows it.
struct Table {
    seats: Seats,
    book: Book,
    commit: Option<Found<ShoeCommit>>,
    open: Option<Found<RoundOpen>>,
}

impl Table {
    fn load(round: u32) -> ExternResult<Self> {
        let seats = table_seats()?;
        let book = Book::load(round)?;
        // `validate` lets only the dealer author these.
        let commit = book.first::<ShoeCommit>(|_| true);
        let open = commit
            .as_ref()
            .and_then(|c| book.first::<RoundOpen>(|o| o.entry.commit == c.hash));
        Ok(Table {
            seats,
            book,
            commit,
            open,
        })
    }

    /// Each player's standing bet on this round's deck, in seat order.
    fn bets(&self) -> Vec<Found<Bet>> {
        let Some(commit) = &self.commit else {
            return Vec::new();
        };
        self.seats
            .players
            .iter()
            .filter_map(|p| {
                self.book
                    .first::<Bet>(|b| b.author == *p && b.entry.commit == commit.hash)
            })
            .collect()
    }

    /// Seeds revealed for the opened round, in the order its bets are listed.
    fn seeds(&self) -> Vec<Found<SeedReveal>> {
        let Some(open) = &self.open else {
            return Vec::new();
        };
        open.entry
            .bets
            .iter()
            .filter_map(|b| {
                self.book
                    .first::<SeedReveal>(|r| r.entry.open == open.hash && r.entry.bet == *b)
            })
            .collect()
    }

    /// The players' hands at poker, once they can be seen.
    fn show(&self) -> ExternResult<Option<Found<Show>>> {
        let Some(open) = &self.open else {
            return Ok(None);
        };
        let latest = latest_believable()?;
        Ok(self
            .book
            .first::<Show>(|s| s.entry.open == open.hash)
            .filter(|s| s.at <= latest))
    }

    /// What each player did with their hand, in seat order.
    fn decisions(&self, show: &Found<Show>) -> Vec<Found<Decision>> {
        self.seats
            .players
            .iter()
            .filter_map(|p| {
                self.book
                    .first::<Decision>(|d| d.author == *p && d.entry.show == show.hash)
            })
            .collect()
    }

    /// The hands that were shown, with the decisions so far.
    fn hands(&self) -> ExternResult<Option<Hands>> {
        let (Some(open), Some(show)) = (&self.open, self.show()?) else {
            return Ok(None);
        };
        let decisions: Vec<_> = self.decisions(&show).into_iter().map(|d| d.hash).collect();
        let round = open_round(&open.hash)?;
        hands(&open.hash, &round, &show.entry.reveals, &show.hash, &decisions).map(Some)
    }

    /// A bet sat out because its seed came too late is returned. Its player may
    /// have been shut out on purpose, and nobody else can tell. A seed that is
    /// never opened loses the stake.
    fn return_late_bets(&self, mut results: Vec<SettledBet>) -> Vec<SettledBet> {
        let seeds = self.seeds();
        for r in &mut results {
            let opened = seeds.iter().any(|s| s.entry.bet == r.bet.hash);
            if opened && r.result.outcome == Outcome::PlayerForfeit {
                r.result.outcome = Outcome::Push;
                r.result.delta = 0;
            }
        }
        results
    }

    fn judge(&self) -> ExternResult<Judgement> {
        let Some(open) = &self.open else {
            return Ok(Judgement::Open);
        };
        // Validation cannot see what an entry leaves out, but whoever holds a
        // seed that was opened in time can.
        let deadline = seed_deadline(&self.seats, open.at);
        let seeds = self.seeds();
        let published: Vec<_> = self.book.all::<SeedReveal>().collect();
        // Any copy of a seed will do: they are all alike.
        let ignores_a_seed = |used: &[ActionHash]| {
            let opened = |bet: &ActionHash| {
                published.iter().any(|r| r.entry.bet == *bet && used.contains(&r.hash))
            };
            seeds.iter().any(|r| r.at <= deadline && !opened(&r.entry.bet))
        };
        // A claim may cite only what was published to the table.
        let all_published = |used: &[ActionHash]| {
            used.iter().all(|h| published.iter().any(|r| r.hash == *h))
        };
        let latest = latest_believable()?;
        let dated_ahead = |at: Timestamp| at > latest;

        // The first hands shown stand, and so does each player's first decision.
        let show = self.show()?;
        if show.as_ref().is_some_and(|s| ignores_a_seed(&s.entry.reveals)) {
            return Ok(Judgement::Disputed);
        }
        let decisions = show.as_ref().map_or(Vec::new(), |s| self.decisions(s));
        let ignores_a_decision = |used: &[ActionHash], by: Timestamp| {
            decisions.iter().any(|d| d.at <= by && !used.contains(&d.hash))
        };
        let other_hands = |cited: &Option<ActionHash>, by: Timestamp| match &show {
            Some(s) if s.at <= by => cited.as_ref() != Some(&s.hash),
            // Hands the players were never shown.
            _ => cited.is_some(),
        };
        let all_standing = |used: &[ActionHash]| {
            used.iter().all(|h| decisions.iter().any(|d| d.hash == *h))
        };

        let deal = self
            .book
            .first::<Deal>(|d| {
                // Until its hands were shown to the players, a deal is no result.
                let shown = d.entry.show.as_ref().map_or(true, |cited| {
                    self.book.all::<Show>().any(|s| s.hash == *cited)
                });
                d.entry.open == open.hash && shown
            })
            .filter(|d| !dated_ahead(d.at));
        // A claim that hides a seed is just wrong; anyone can make a proper one.
        let claim = self
            .book
            .all::<Claim>()
            .filter(|c| c.entry.open == open.hash)
            .filter(|c| !dated_ahead(c.at) && !ignores_a_seed(&c.entry.reveals))
            .filter(|c| !self.book.flooded(&self.seats.players, c.at))
            .filter(|c| all_published(&c.entry.reveals) && all_standing(&c.entry.decisions))
            .filter(|c| !other_hands(&c.entry.show, c.at))
            .filter(|c| !ignores_a_decision(&c.entry.decisions, c.at))
            .min_by_key(|c| (c.at, c.hash.clone()));

        // Whichever came first stands: a late deal is still the true result, but
        // not once somebody has collected, nor the other way round.
        match (deal, claim) {
            (Some(d), c) if c.as_ref().map_or(true, |c| d.at <= c.at) => {
                if ignores_a_seed(&d.entry.reveals)
                    || other_hands(&d.entry.show, d.at)
                    || ignores_a_decision(&d.entry.decisions, latest)
                {
                    return Ok(Judgement::Disputed);
                }
                // An error means evidence is still on its way; look again later.
                Ok(match deal_result(self.seats.game, &d.entry) {
                    Ok((coup, results)) => Judgement::Settled(Some(coup), self.return_late_bets(results)),
                    Err(_) => Judgement::Open,
                })
            }
            (_, Some(c)) => Ok(match claim_result(&self.seats, &c.entry) {
                Ok((_, results)) => Judgement::Settled(None, self.return_late_bets(results)),
                Err(_) => Judgement::Open,
            }),
            _ => Ok(Judgement::Open),
        }
    }

    /// The claim that could be made if the dealer does nothing more.
    fn claim(&self, round: u32) -> ExternResult<Claim> {
        let open = self
            .open
            .as_ref()
            .ok_or_else(|| guest_err("nothing is at stake in this round yet"))?;
        let show = self.show()?;
        Ok(Claim {
            round,
            open: open.hash.clone(),
            reveals: match &show {
                Some(s) => s.entry.reveals.clone(),
                None => self.seeds().into_iter().map(|r| r.hash).collect(),
            },
            decisions: match &show {
                Some(s) => self.decisions(s).into_iter().map(|d| d.hash).collect(),
                None => Vec::new(),
            },
            show: show.map(|s| s.hash),
        })
    }
}

enum Judgement {
    Open,
    Disputed,
    /// With no coup if the dealer defaulted.
    Settled(Option<Coup>, Vec<SettledBet>),
}

// ------------------------------------------------------------------ dealer

/// How long the dealer waits for the rest of the table after the first bet.
const BETTING_WINDOW_MICROS: i64 = 20_000_000;

/// Extra patience before the dealer moves on without somebody, so that a seed
/// opened in time but slow to arrive does not turn into a dispute.
const GRACE_MICROS: i64 = 5_000_000;

/// Shuffle a deck, keep it privately, publish only its root.
fn commit_shoe(round: u32) -> ExternResult<ActionHash> {
    let salt = seed32()?;
    if my_entries::<ShoeCommit>(UnitEntryTypes::ShoeCommit)?
        .iter()
        .any(|(_, c)| c.round == round)
    {
        return Err(guest_err(format!("you already sealed a deck for round {round}")));
    }
    let cards = shuffle_with_seed(&salt);
    let merkle_root = shoe_root(&cards, &salt);
    create_entry(EntryTypes::SealedShoe(SealedShoe { round, cards, salt }))?;
    publish(
        round,
        EntryTypes::ShoeCommit(ShoeCommit {
            round,
            merkle_root,
            deck_count: 52,
        }),
    )
}

/// The private deck behind a root, so a stray extra one is never dealt from.
fn sealed_shoe(root: &[u8; 32]) -> ExternResult<SealedShoe> {
    my_entries::<SealedShoe>(UnitEntryTypes::SealedShoe)?
        .into_iter()
        .map(|(_, shoe)| shoe)
        .find(|s| shoe_root(&s.cards, &s.salt) == *root)
        .ok_or_else(|| guest_err("this is not a deck you sealed"))
}

/// What `dealer_advance` did on one call.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
#[serde(rename_all = "snake_case", tag = "step")]
pub enum DealerStep {
    /// Sealed a fresh deck.
    Committed,
    /// Closed betting.
    Opened,
    /// Poker: showed the players their cards.
    Shown,
    /// Opened the deck, which settles the round.
    Settled,
    /// Nothing to do until a player acts.
    WaitingOnPlayers,
    /// Nothing left to do in this round.
    Idle,
}

/// Do the single next thing the dealer owes. Every branch checks that it has
/// not been done already, so a bot can call this on a timer with no bookkeeping:
/// call again at once unless it returns `WaitingOnPlayers` or `Idle`.
#[hdk_extern]
pub fn dealer_advance(round: u32) -> ExternResult<DealerStep> {
    let t = Table::load(round)?;
    if t.seats.dealer != me()? {
        return Ok(DealerStep::Idle);
    }
    let now = sys_time()?.as_micros();

    let Some(commit) = &t.commit else {
        commit_shoe(round)?;
        return Ok(DealerStep::Committed);
    };

    let Some(open) = &t.open else {
        let bets = t.bets();
        let Some(first) = bets.iter().map(|b| b.at).min() else {
            return Ok(DealerStep::WaitingOnPlayers);
        };
        let closes = first.as_micros().saturating_add(BETTING_WINDOW_MICROS);
        if bets.len() < t.seats.players.len() && now < closes {
            return Ok(DealerStep::WaitingOnPlayers);
        }
        publish(
            round,
            EntryTypes::RoundOpen(RoundOpen {
                round,
                commit: commit.hash.clone(),
                bets: bets.into_iter().map(|b| b.hash).collect(),
            }),
        )?;
        return Ok(DealerStep::Opened);
    };

    // One deal per round, even if this conductor cannot yet judge it.
    let dealt = my_entries::<Deal>(UnitEntryTypes::Deal)?
        .iter()
        .any(|(_, d)| d.open == open.hash);
    if dealt || !matches!(t.judge()?, Judgement::Open) {
        return Ok(DealerStep::Idle);
    }

    if t.seats.game.own_cards() > 0 {
        if let Some(show) = t.show()? {
            let decisions = t.decisions(&show);
            let too_late = decision_deadline(&t.seats, show.at)
                .as_micros()
                .saturating_add(GRACE_MICROS);
            if decisions.len() < show.entry.hands.len() && now < too_late {
                return Ok(DealerStep::WaitingOnPlayers);
            }
            let shoe = sealed_shoe(&commit.entry.merkle_root)?;
            publish(
                round,
                EntryTypes::Deal(Deal {
                    round,
                    open: open.hash.clone(),
                    reveals: show.entry.reveals,
                    show: Some(show.hash),
                    decisions: decisions.into_iter().map(|d| d.hash).collect(),
                    cards: shoe.cards,
                    salt: shoe.salt,
                }),
            )?;
            return Ok(DealerStep::Settled);
        }
        // Published, but this conductor cannot see it by its links yet.
        let shown = my_entries::<Show>(UnitEntryTypes::Show)?;
        if shown.iter().any(|(_, s)| s.open == open.hash) {
            return Ok(DealerStep::WaitingOnPlayers);
        }
    }

    let seeds = t.seeds();
    let too_late = seed_deadline(&t.seats, open.at)
        .as_micros()
        .saturating_add(GRACE_MICROS);
    if seeds.len() < open.entry.bets.len() && now < too_late {
        return Ok(DealerStep::WaitingOnPlayers);
    }
    let shoe = sealed_shoe(&commit.entry.merkle_root)?;
    if t.seats.game.own_cards() > 0 {
        let hands = hands_to_show(&t, open, &seeds, &shoe);
        publish(
            round,
            EntryTypes::Show(Show {
                round,
                open: open.hash.clone(),
                reveals: seeds.into_iter().map(|r| r.hash).collect(),
                hands,
            }),
        )?;
        return Ok(DealerStep::Shown);
    }
    publish(
        round,
        EntryTypes::Deal(Deal {
            round,
            open: open.hash.clone(),
            reveals: seeds.into_iter().map(|r| r.hash).collect(),
            show: None,
            decisions: Vec::new(),
            cards: shoe.cards,
            salt: shoe.salt,
        }),
    )?;
    Ok(DealerStep::Settled)
}

/// The cards of everyone who opened their seed, with proof they are the right ones.
fn hands_to_show(
    t: &Table,
    open: &Found<RoundOpen>,
    seeds: &[Found<SeedReveal>],
    shoe: &SealedShoe,
) -> Vec<Vec<Shown>> {
    let values: Vec<_> = seeds.iter().map(|s| s.entry.seed).collect();
    let root = shoe_root(&shoe.cards, &shoe.salt);
    let order = deal_order(&root, &joint_seed(&values));
    let layers = build_layers(&shoe.cards, &shoe.salt);
    seeds
        .iter()
        .filter_map(|s| open.entry.bets.iter().position(|b| *b == s.entry.bet))
        .map(|seat| {
            hand_positions(t.seats.game, &order, seat)
                .into_iter()
                .map(|at| Shown {
                    card: shoe.cards[at as usize],
                    proof: card_proof(&layers, &shoe.salt, at),
                })
                .collect()
        })
        .collect()
}

// ----------------------------------------------------------------- players

#[derive(Serialize, Deserialize, Debug)]
pub struct PlaceBetInput {
    pub round: u32,
    pub stakes: Vec<Stake>,
}

#[hdk_extern]
pub fn place_bet(input: PlaceBetInput) -> ExternResult<ActionHash> {
    let PlaceBetInput { round, stakes } = input;
    let t = Table::load(round)?;
    check_stakes(t.seats.game, &stakes).map_err(guest_err)?;
    let commit = t
        .commit
        .as_ref()
        .ok_or_else(|| guest_err("the dealer has not sealed a deck yet"))?;
    if t.open.is_some() {
        return Err(guest_err("betting has closed for this round"));
    }
    if my_entries::<Bet>(UnitEntryTypes::Bet)?
        .iter()
        .any(|(_, b)| b.round == round)
    {
        return Err(guest_err("you already bet on this round"));
    }
    // Advisory only: nothing enforces a balance until there is a shared ledger.
    let balance = get_history(())?.balance;
    let amount = needed(t.seats.game, &stakes);
    if amount > balance {
        return Err(guest_err(match amount - i64::from(total(&stakes)) {
            0 => format!("bet {amount} exceeds your {balance} credits"),
            _ => format!("playing on would take {amount}, which exceeds your {balance} credits"),
        }));
    }
    let seed = seed32()?;
    create_entry(EntryTypes::SecretSeed(SecretSeed { round, seed }))?;
    publish(
        round,
        EntryTypes::Bet(Bet {
            round,
            stakes,
            seed_hash: seed_hash(&seed),
            commit: commit.hash.clone(),
        }),
    )
}

#[derive(Serialize, Deserialize, Debug)]
pub struct DecideInput {
    pub round: u32,
    pub play: bool,
}

/// Poker: play the hand, staking the ante again, or fold it.
#[hdk_extern]
pub fn decide(DecideInput { round, play }: DecideInput) -> ExternResult<ActionHash> {
    let t = Table::load(round)?;
    let me = me()?;
    if !matches!(t.judge()?, Judgement::Open) {
        return Err(guest_err("this round is already over"));
    }
    let show = t.show()?.ok_or_else(|| guest_err("no cards have been shown yet"))?;
    let decided = my_entries::<Decision>(UnitEntryTypes::Decision)?;
    if decided.iter().any(|(_, d)| d.show == show.hash) {
        return Err(guest_err("you already decided"));
    }
    let hands = t.hands()?.map_or(Vec::new(), |h| h.list);
    if !hands.iter().any(|h| h.player == me) {
        return Err(guest_err("you have no hand in this round"));
    }
    if sys_time()? > decision_deadline(&t.seats, show.at) {
        return Err(guest_err("the time to decide has run out"));
    }
    publish(
        round,
        EntryTypes::Decision(Decision {
            round,
            show: show.hash,
            play,
        }),
    )
}

/// The one duty a player has besides betting: open their seed once betting has
/// closed, however late: that still gets the bet back. Safe to call on a timer;
/// returns whether it did anything.
#[hdk_extern]
pub fn player_advance(round: u32) -> ExternResult<bool> {
    let t = Table::load(round)?;
    let me = me()?;
    let Some(open) = &t.open else {
        return Ok(false);
    };
    if t.seeds().iter().any(|r| r.author == me) {
        return Ok(false);
    }
    let Some(bet) = t
        .bets()
        .into_iter()
        .find(|b| b.author == me && open.entry.bets.contains(&b.hash))
    else {
        return Ok(false);
    };
    let seed = my_entries::<SecretSeed>(UnitEntryTypes::SecretSeed)?
        .into_iter()
        .map(|(_, s)| s.seed)
        .find(|s| seed_hash(s) == bet.entry.seed_hash)
        .ok_or_else(|| guest_err("lost the seed behind this bet"))?;
    publish(
        round,
        EntryTypes::SeedReveal(SeedReveal {
            round,
            open: open.hash.clone(),
            bet: bet.hash,
            seed,
        }),
    )?;
    Ok(true)
}

const FLOODED: &str = "a player flooded this round, so the dealer may take its time";

/// The dealer has kept the table waiting too long: collect. Pays every live bet
/// in the round, not just the caller's.
#[hdk_extern]
pub fn claim_default(round: u32) -> ExternResult<ActionHash> {
    let t = Table::load(round)?;
    if !matches!(t.judge()?, Judgement::Open) {
        return Err(guest_err("this round is already over"));
    }
    if t.seats.dealer == me()? {
        return Err(guest_err("the round is waiting on you"));
    }
    let claim = t.claim(round)?;
    let now = sys_time()?;
    if now < claim_result(&t.seats, &claim)?.0 {
        return Err(guest_err("the dealer still has time to act"));
    }
    if t.book.flooded(&t.seats.players, now) {
        return Err(guest_err(FLOODED));
    }
    publish(round, EntryTypes::Claim(claim))
}

// ------------------------------------------------------------------- reads

#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Phase {
    /// No deck yet, or not at a table.
    Waiting,
    Betting,
    /// Betting has closed; seeds are being opened.
    Shuffling,
    /// Poker: the players have their cards and are playing or folding.
    Deciding,
    Settled,
    /// Our records contradict the dealer's. Nothing moves a balance.
    Disputed,
}

#[derive(Serialize, Deserialize, Debug)]
pub struct SeatView {
    pub player: AgentPubKey,
    /// Everything staked, and on what.
    pub bet: Option<u32>,
    pub stakes: Vec<Stake>,
    /// Poker: this player's cards, what they make, and whether they were played.
    /// `played` is absent while the player is deciding.
    pub cards: Option<[Card; 3]>,
    pub hand: Option<poker::Category>,
    pub played: Option<bool>,
    pub outcome: Option<Outcome>,
    pub delta: Option<i64>,
}

#[derive(Serialize, Deserialize, Debug)]
pub struct RoundView {
    pub game: Game,
    pub phase: Phase,
    pub i_am_dealer: bool,
    /// Index into `seats`, if the caller is a player.
    pub my_seat: Option<u8>,
    pub seats: Vec<SeatView>,
    /// The cards, the pocket or the dice, once the round is settled. Absent if the dealer defaulted.
    pub coup: Option<Coup>,
    /// When the dealer closes betting, in ms since epoch, once a bet is in.
    pub betting_closes: Option<i64>,
    /// Poker: when undecided hands are played by the book.
    pub decide_by: Option<i64>,
    /// When the dealer defaults, if the round is waiting on it.
    pub dealer_deadline: Option<i64>,
    /// The caller may collect now: the dealer ran out of time.
    pub can_claim: bool,
}

#[hdk_extern]
pub fn get_round(round: u32) -> ExternResult<RoundView> {
    let t = Table::load(round)?;
    let me = me()?;
    let bets = t.bets();
    let mut v = RoundView {
        game: t.seats.game,
        phase: match (&t.commit, &t.open) {
            (None, _) => Phase::Waiting,
            (_, None) => Phase::Betting,
            _ => Phase::Shuffling,
        },
        i_am_dealer: t.seats.dealer == me,
        my_seat: t.seats.player_seat(&me).map(|i| i as u8),
        seats: Vec::new(),
        coup: None,
        betting_closes: match t.open {
            None => bets
                .iter()
                .map(|b| (b.at.as_micros() + BETTING_WINDOW_MICROS) / 1000)
                .min(),
            Some(_) => None,
        },
        decide_by: None,
        dealer_deadline: None,
        can_claim: false,
    };
    for p in &t.seats.players {
        let bet = bets
            .iter()
            .find(|b| b.author == *p)
            // Too late: betting closed without it.
            .filter(|b| t.open.as_ref().map_or(true, |o| o.entry.bets.contains(&b.hash)));
        v.seats.push(SeatView {
            player: p.clone(),
            bet: bet.map(|b| total(&b.entry.stakes)),
            stakes: bet.map_or(Vec::new(), |b| b.entry.stakes.clone()),
            cards: None,
            hand: None,
            played: None,
            outcome: None,
            delta: None,
        });
    }
    let hands = t.hands()?;

    match t.judge()? {
        Judgement::Disputed => v.phase = Phase::Disputed,
        Judgement::Settled(coup, results) => {
            v.phase = Phase::Settled;
            v.coup = coup;
            for r in results {
                if let Some(seat) = v.seats.iter_mut().find(|s| s.player == r.bet.player) {
                    seat.outcome = Some(r.result.outcome);
                    seat.delta = Some(r.result.delta);
                }
            }
        }
        Judgement::Open if t.open.is_some() => {
            let (due, _) = claim_result(&t.seats, &t.claim(round)?)?;
            v.dealer_deadline = Some(due.as_millis());
            let now = sys_time()?;
            v.can_claim =
                !v.i_am_dealer && now >= due && !t.book.flooded(&t.seats.players, now);
        }
        Judgement::Open => {}
    }
    if let Some(hands) = hands {
        if v.phase == Phase::Shuffling && hands.list.iter().any(|h| h.decision.is_none()) {
            v.phase = Phase::Deciding;
            v.decide_by = Some(decision_deadline(&t.seats, hands.at).as_millis());
        }
        for h in hands.list {
            if let Some(seat) = v.seats.iter_mut().find(|s| s.player == h.player) {
                seat.cards = Some(h.cards);
                seat.hand = Some(h.value().0);
                seat.played = match v.phase {
                    Phase::Settled => Some(h.played()),
                    _ => h.decision,
                };
            }
        }
    }
    Ok(v)
}

/// Everyone starts each table with this many points. The balance is *derived*
/// from settled rounds at this table; there is no ledger yet.
const STARTING_CHIPS: i64 = 1000;

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct RoundSummary {
    pub round: u32,
    /// Everything staked, and on what.
    pub bet: Option<u32>,
    pub stakes: Vec<Stake>,
    pub outcome: Option<Outcome>,
    /// What came up, unless the dealer defaulted. Always absent at poker, where
    /// each player comes to something else.
    pub winner: Option<Side>,
    /// Signed for the caller; a dealer's is the sum over the whole table.
    pub delta: Option<i64>,
    pub settled: bool,
    pub disputed: bool,
    /// Milliseconds since epoch.
    pub at: i64,
}

#[derive(Serialize, Deserialize, Debug)]
pub struct History {
    pub starting_chips: i64,
    pub balance: i64,
    /// Ascending by round.
    pub rounds: Vec<RoundSummary>,
}

#[hdk_extern]
pub fn get_history(_: ()) -> ExternResult<History> {
    let me = me()?;
    let i_deal = table_seats()?.dealer == me;

    // Rounds I had a part in.
    let mut mine: std::collections::BTreeMap<u32, (Option<Bet>, i64)> = Default::default();
    for (r, b) in my_entries::<Bet>(UnitEntryTypes::Bet)? {
        let at = r.action().timestamp().as_millis();
        mine.entry(b.round).or_insert((Some(b), at));
    }
    for (r, c) in my_entries::<ShoeCommit>(UnitEntryTypes::ShoeCommit)? {
        mine.entry(c.round)
            .or_insert((None, r.action().timestamp().as_millis()));
    }

    let mut history = History {
        starting_chips: STARTING_CHIPS,
        balance: STARTING_CHIPS,
        rounds: Vec::new(),
    };
    for (round, (bet, at)) in mine {
        let judged = Table::load(round)?.judge()?;
        let mut summary = RoundSummary {
            round,
            bet: bet.as_ref().map(|b| total(&b.stakes)),
            stakes: bet.map_or(Vec::new(), |b| b.stakes),
            outcome: None,
            winner: None,
            delta: None,
            settled: matches!(judged, Judgement::Settled(..)),
            disputed: matches!(judged, Judgement::Disputed),
            at,
        };
        if let Judgement::Settled(coup, results) = judged {
            summary.winner = coup.and_then(|c| c.winner());
            if i_deal {
                summary.delta = Some(-results.iter().map(|r| r.result.delta).sum::<i64>());
            } else if let Some(r) = results.iter().find(|r| r.bet.player == me) {
                summary.outcome = Some(r.result.outcome);
                summary.delta = Some(r.result.delta);
            }
        }
        history.balance += summary.delta.unwrap_or(0);
        history.rounds.push(summary);
    }
    Ok(history)
}

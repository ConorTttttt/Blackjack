//! Coordinator zome for the Blackjack DNA: the mechanical duties of each seat,
//! and one answer to "what is the state of this round?".
//!
//! No strategy lives here. The dealer's app loops `dealer_advance`, a player's
//! loops `player_advance`, and people only bet and decide.

use std::collections::{HashMap, HashSet};

use hdk::prelude::*;

use blackjack_core::{
    build_layers, card_proof, hand_value, round::LANE, seed_hash, shoe_root, shuffle_with_seed,
    Card, Next, Outcome, PlayerAction,
};
use table_integrity::*;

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
        let mut records: Vec<Record> = out.into_iter().map(|(_, _, r)| r).collect();
        let mut decided: Vec<(AgentPubKey, ActionHash, u16)> = Vec::new();
        records.retain(|r| {
            let Some(m) = app_entry::<PlayerMove>(r) else {
                return true;
            };
            // The first decision stands, and no hand takes more than a lane.
            let decision = (r.action().author().clone(), m.start, m.step);
            let stands = usize::from(m.step) < LANE && !decided.contains(&decision);
            if stands {
                decided.push(decision);
            }
            stands
        });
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

/// One round as this conductor knows it.
struct Table {
    seats: Seats,
    book: Book,
    commit: Option<Found<ShoeCommit>>,
    open: Option<Found<RoundOpen>>,
    start: Option<Found<RoundStart>>,
    evidence: Option<Evidence>,
    shoe_reveal: Option<ActionHash>,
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
        let start = open
            .as_ref()
            .and_then(|o| book.first::<RoundStart>(|s| s.entry.open == o.hash));
        let shoe_reveal = commit
            .as_ref()
            .and_then(|c| book.first::<ShoeReveal>(|r| r.entry.commit == c.hash))
            .map(|r| r.hash);
        let evidence = start.as_ref().map(|s| {
            let deals: Vec<_> = book
                .all::<Deal>()
                .filter(|d| d.entry.start == s.hash)
                .map(|d| d.hash)
                .collect();
            let moves = book
                .all::<PlayerMove>()
                .filter(|m| m.entry.start == s.hash)
                .map(|m| m.hash)
                .collect();
            // A player cannot be out of time over cards they were never shown.
            let timeouts = book
                .all::<Timeout>()
                .filter(|t| {
                    let seen = &t.entry.evidence;
                    seen.start == s.hash && cites_only(&seen.deals, &deals)
                })
                .map(|t| t.hash)
                .collect();
            Evidence {
                start: s.hash.clone(),
                deals,
                moves,
                timeouts,
            }
        });
        Ok(Table {
            seats,
            book,
            commit,
            open,
            start,
            evidence,
            shoe_reveal,
        })
    }

    /// Each player's standing bet on this round's shoe, in seat order.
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

    /// The last moment a seed may be revealed.
    fn seed_deadline(&self) -> Option<Timestamp> {
        self.open
            .as_ref()
            .map(|o| player_deadline(&self.seats, o.at))
    }

    /// Bets on the opened round whose seeds are not among `used`, though they
    /// were revealed in time. Any copy of a seed will do: they are all alike.
    fn ignores_a_seed(&self, used: &[ActionHash]) -> bool {
        let deadline = self.seed_deadline();
        let used: Vec<_> = self
            .book
            .all::<SeedReveal>()
            .filter(|r| used.contains(&r.hash))
            .map(|r| r.entry.bet)
            .collect();
        self.seeds()
            .iter()
            .any(|r| !used.contains(&r.entry.bet) && Some(r.at) <= deadline)
    }

    /// The dealer started without a seed that was revealed in time, or moved
    /// past a decision that was made in time. Validation cannot see what an
    /// entry leaves out, but whoever holds the missing record can.
    fn dealer_left_something_out(&self) -> bool {
        let Some(start) = &self.start else {
            return false;
        };
        self.ignores_a_seed(&start.entry.reveals) || self.timeout_contested()
    }

    /// The seeds behind `reveals`, in that order.
    fn seeds_used(&self, reveals: &[ActionHash]) -> Vec<Option<Found<SeedReveal>>> {
        reveals
            .iter()
            .map(|h| self.book.first::<SeedReveal>(|r| r.hash == *h))
            .collect()
    }

    fn timeout_contested(&self) -> bool {
        let Some(start) = &self.start else {
            return false;
        };
        // `hand` counts the bets whose seeds were used, in the order started.
        let players: Vec<_> = self
            .seeds_used(&start.entry.reveals)
            .into_iter()
            .map(|r| r.map(|r| r.author))
            .collect();
        self.book
            .all::<Timeout>()
            .filter(|t| t.entry.evidence.start == start.hash)
            .any(|t| {
                self.book.all::<PlayerMove>().any(|m| {
                    m.entry.start == start.hash
                        && Some(&Some(m.author)) == players.get(t.entry.hand as usize)
                        && m.entry.step == t.entry.step
                        && m.at <= t.entry.deadline
                })
            })
    }

    /// A bet sat out because its seed came too late is returned. Its player may
    /// have been shut out on purpose, and nobody else can tell. A seed that is
    /// never opened loses the stake.
    fn return_late_bets(&self, mut results: Vec<BetResult>) -> Vec<BetResult> {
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
        if self.dealer_left_something_out() {
            return Ok(Judgement::Disputed);
        }
        let now = sys_time()?.as_micros();
        let mut claims: Vec<_> = self
            .book
            .all::<Settlement>()
            .filter(|s| s.at.as_micros() <= now.saturating_add(CLOCK_SKEW_MICROS))
            .collect();
        claims.sort_by_key(|s| (s.at, s.hash.clone()));
        for s in claims {
            // Evidence may still be on its way to us; look again next time.
            let Ok(mut v) = verdict(&s.entry, &self.seats) else {
                continue;
            };
            // A settlement that leaves something out is just wrong; anyone can
            // make a proper one.
            if self.vouches_for(&s, &v) && !self.contradicts(&s, &v) {
                v.results = self.return_late_bets(v.results);
                return Ok(Judgement::Settled(v));
            }
        }
        Ok(Judgement::Open)
    }

    /// Is a settlement built only from what was published to the table, with
    /// every decision the players had made?
    fn vouches_for(&self, s: &Found<Settlement>, v: &Verdict) -> bool {
        // The dealer may still close a round in which nobody opened a seed.
        if v.dealer_overdue.is_some()
            && s.author != self.seats.dealer
            && self.book.flooded(&self.seats.players, s.at)
        {
            return false;
        }
        let Some(cited) = &s.entry.evidence else {
            let seeds: Vec<_> = self.book.all::<SeedReveal>().map(|r| r.hash).collect();
            return cites_only(&s.entry.reveals, &seeds);
        };
        let Some(known) = &self.evidence else {
            return false;
        };
        // Leaving a decision out makes the card it drew look like the dealer's
        // mistake. It cannot make an unfinished round look finished.
        let made: Vec<_> = self
            .book
            .all::<PlayerMove>()
            .filter(|m| known.moves.contains(&m.hash) && m.at <= s.at)
            .map(|m| m.hash)
            .collect();
        cites_only(&cited.deals, &known.deals)
            && cites_only(&cited.moves, &known.moves)
            && cites_only(&cited.timeouts, &known.timeouts)
            && (v.dealer_overdue.is_none() || cites_only(&made, &cited.moves))
    }

    /// Does a settlement leave out something that changes it? Only the dealer
    /// can be accused, so what matters is anything the dealer did in time.
    fn contradicts(&self, s: &Found<Settlement>, v: &Verdict) -> bool {
        if Some(&s.entry.open) != self.open.as_ref().map(|o| &o.hash) {
            return true;
        }
        let Some(overdue) = v.dealer_overdue else {
            return false;
        };
        let in_time = |at: Timestamp| at <= overdue;
        let Some(ev) = &s.entry.evidence else {
            return self.start.as_ref().is_some_and(|x| in_time(x.at))
                || self.ignores_a_seed(&s.entry.reveals);
        };
        let deals = self.book.all::<Deal>().any(|d| {
            d.entry.start == ev.start && !ev.deals.contains(&d.hash) && in_time(d.at)
        });
        let audit = s.entry.shoe_reveal.is_none()
            && self.book.all::<ShoeReveal>().any(|r| {
                self.commit.as_ref().is_some_and(|c| r.entry.commit == c.hash) && in_time(r.at)
            });
        Some(&ev.start) != self.start.as_ref().map(|x| &x.hash) || deals || audit
    }

    /// The settlement that would be published now.
    fn settlement(&self, round: u32) -> ExternResult<Settlement> {
        let open = self
            .open
            .as_ref()
            .ok_or_else(|| guest_err("nothing is at stake in this round yet"))?;
        Ok(Settlement {
            round,
            open: open.hash.clone(),
            reveals: if self.evidence.is_some() {
                Vec::new()
            } else {
                self.seeds().into_iter().map(|r| r.hash).collect()
            },
            evidence: self.evidence.clone(),
            shoe_reveal: self.shoe_reveal.clone(),
        })
    }
}

fn cites_only(cited: &[ActionHash], known: &[ActionHash]) -> bool {
    cited.iter().all(|h| known.contains(h))
}

enum Judgement {
    Open,
    Disputed,
    Settled(Verdict),
}

// ------------------------------------------------------------------ dealer

/// How long the dealer waits for the rest of the table after the first bet.
const BETTING_WINDOW_MICROS: i64 = 20_000_000;

/// Extra patience before the dealer moves on without somebody, so that an entry
/// made in time but slow to arrive does not turn into a dispute.
const GRACE_MICROS: i64 = 5_000_000;

fn past_grace(now: Timestamp, deadline: Timestamp) -> bool {
    now.as_micros() >= deadline.as_micros().saturating_add(GRACE_MICROS)
}

#[derive(Serialize, Deserialize, Debug)]
pub struct CommitShoeInput {
    pub round: u32,
    pub seed: [u8; 32],
}

/// Shuffle a shoe from the seed, keep it privately, publish only its root.
#[hdk_extern]
pub fn commit_shoe(input: CommitShoeInput) -> ExternResult<ActionHash> {
    let CommitShoeInput { round, seed: salt } = input;
    if my_entries::<ShoeCommit>(UnitEntryTypes::ShoeCommit)?
        .iter()
        .any(|(_, c)| c.round == round)
    {
        return Err(guest_err(format!("you already sealed a shoe for round {round}")));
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

/// The private shoe behind a root, so a stray extra shoe is never dealt from.
fn sealed_shoe(root: &[u8; 32]) -> ExternResult<SealedShoe> {
    my_entries::<SealedShoe>(UnitEntryTypes::SealedShoe)?
        .into_iter()
        .map(|(_, shoe)| shoe)
        .find(|s| shoe_root(&s.cards, &s.salt) == *root)
        .ok_or_else(|| guest_err("this is not a shoe you sealed"))
}

/// What `dealer_advance` did on one call.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
#[serde(rename_all = "snake_case", tag = "step")]
pub enum DealerStep {
    /// Sealed a fresh shoe.
    Committed,
    /// Closed betting.
    Opened,
    /// Fixed the deal order from everyone's seeds.
    Started,
    /// Placed the card at this position.
    Dealt { seq: u16 },
    /// Stood a silent player's hand.
    TimedOut { hand: u8 },
    /// Opened the shoe for audit.
    Revealed,
    /// Published the finished round.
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
    let now = sys_time()?;

    let Some(commit) = &t.commit else {
        commit_shoe(CommitShoeInput {
            round,
            seed: seed32()?,
        })?;
        return Ok(DealerStep::Committed);
    };

    let Some(open) = &t.open else {
        let bets = t.bets();
        let Some(first) = bets.iter().map(|b| b.at).min() else {
            return Ok(DealerStep::WaitingOnPlayers);
        };
        let closes = first.as_micros().saturating_add(BETTING_WINDOW_MICROS);
        if bets.len() < t.seats.players.len() && now.as_micros() < closes {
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

    if !matches!(t.judge()?, Judgement::Open) {
        return Ok(DealerStep::Idle);
    }

    let (Some(start), Some(evidence)) = (&t.start, &t.evidence) else {
        let seeds = t.seeds();
        let late = t.seed_deadline().is_some_and(|d| past_grace(now, d));
        if seeds.len() < open.entry.bets.len() && !late {
            return Ok(DealerStep::WaitingOnPlayers);
        }
        if seeds.is_empty() {
            return settle_if_due(round, &t, now);
        }
        publish(
            round,
            EntryTypes::RoundStart(RoundStart {
                round,
                open: open.hash.clone(),
                reveals: seeds.into_iter().map(|r| r.hash).collect(),
            }),
        )?;
        return Ok(DealerStep::Started);
    };

    let started = started_round(&start.hash)?;
    let w = weigh(&started, evidence)?;
    if w.round.fault {
        return Ok(DealerStep::Idle);
    }
    if let Some(card) = w.round.owed.first() {
        let deal_index = started.order[card.seq as usize];
        let (face, proof) = if card.face_up {
            let shoe = sealed_shoe(&started.root)?;
            let layers = build_layers(&shoe.cards, &shoe.salt);
            (
                Some(shoe.cards[deal_index as usize]),
                Some(card_proof(&layers, &shoe.salt, deal_index)),
            )
        } else {
            (None, None)
        };
        publish(
            round,
            EntryTypes::Deal(Deal {
                round,
                start: start.hash.clone(),
                seq: card.seq,
                deal_index,
                card: face,
                proof,
            }),
        )?;
        return Ok(DealerStep::Dealt { seq: card.seq });
    }
    for (i, hand) in w.round.hands.iter().enumerate() {
        let deadline = player_deadline(&t.seats, w.hand_last[i]);
        if hand.next == Next::Decide && past_grace(now, deadline) {
            publish(
                round,
                EntryTypes::Timeout(Timeout {
                    round,
                    hand: i as u8,
                    step: hand.used as u16,
                    deadline,
                    evidence: evidence.clone(),
                }),
            )?;
            return Ok(DealerStep::TimedOut { hand: i as u8 });
        }
    }
    if !w.round.played_out() {
        return Ok(DealerStep::WaitingOnPlayers);
    }
    if t.shoe_reveal.is_none() {
        let shoe = sealed_shoe(&started.root)?;
        publish(
            round,
            EntryTypes::ShoeReveal(ShoeReveal {
                round,
                commit: commit.hash.clone(),
                cards: shoe.cards,
                salt: shoe.salt,
            }),
        )?;
        return Ok(DealerStep::Revealed);
    }
    publish(round, EntryTypes::Settlement(t.settlement(round)?))?;
    Ok(DealerStep::Settled)
}

/// Close out a round in which nobody revealed a seed, once that is allowed.
fn settle_if_due(round: u32, t: &Table, now: Timestamp) -> ExternResult<DealerStep> {
    let s = t.settlement(round)?;
    match verdict(&s, &t.seats)?.dealer_overdue {
        Some(due) if now < due => Ok(DealerStep::WaitingOnPlayers),
        _ => {
            publish(round, EntryTypes::Settlement(s))?;
            Ok(DealerStep::Settled)
        }
    }
}

// ----------------------------------------------------------------- players

#[derive(Serialize, Deserialize, Debug)]
pub struct PlaceBetInput {
    pub round: u32,
    pub amount: u32,
}

#[hdk_extern]
pub fn place_bet(input: PlaceBetInput) -> ExternResult<ActionHash> {
    let PlaceBetInput { round, amount } = input;
    let t = Table::load(round)?;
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
    if i64::from(amount) > balance {
        return Err(guest_err(format!(
            "bet {amount} exceeds your {balance} credits"
        )));
    }
    let seed = seed32()?;
    create_entry(EntryTypes::SecretSeed(SecretSeed { round, seed }))?;
    publish(
        round,
        EntryTypes::Bet(Bet {
            round,
            amount,
            seed_hash: seed_hash(&seed),
            commit: commit.hash.clone(),
        }),
    )
}

/// The one duty a player has besides playing: open their seed once betting has
/// closed, however late: that still gets the bet back. Safe to call on a timer; returns whether it did anything.
#[hdk_extern]
pub fn player_advance(round: u32) -> ExternResult<bool> {
    let t = Table::load(round)?;
    let me = me()?;
    let Some(open) = &t.open else {
        return Ok(false);
    };
    let Some(bet) = t
        .bets()
        .into_iter()
        .find(|b| b.author == me && open.entry.bets.contains(&b.hash))
    else {
        return Ok(false);
    };
    if t.seeds().iter().any(|r| r.author == me) {
        return Ok(false);
    }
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

#[derive(Serialize, Deserialize, Debug)]
pub struct PlayerMoveInput {
    pub round: u32,
    pub step: u16,
    pub action: PlayerAction,
}

#[hdk_extern]
pub fn player_move(input: PlayerMoveInput) -> ExternResult<ActionHash> {
    let t = Table::load(input.round)?;
    let start = t
        .start
        .as_ref()
        .ok_or_else(|| guest_err("the round has not started yet"))?;
    if my_entries::<PlayerMove>(UnitEntryTypes::PlayerMove)?
        .iter()
        .any(|(_, m)| m.start == start.hash && m.step == input.step)
    {
        return Err(guest_err("you already made that move"));
    }
    publish(
        input.round,
        EntryTypes::PlayerMove(PlayerMove {
            round: input.round,
            start: start.hash.clone(),
            step: input.step,
            action: input.action,
        }),
    )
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
    let s = t.settlement(round)?;
    if let Some(due) = verdict(&s, &t.seats)?.dealer_overdue {
        if t.seats.dealer == me()? {
            return Err(guest_err("the round is waiting on you"));
        }
        let now = sys_time()?;
        if now < due {
            return Err(guest_err("the dealer still has time to act"));
        }
        if t.book.flooded(&t.seats.players, now) {
            return Err(guest_err(FLOODED));
        }
    }
    publish(round, EntryTypes::Settlement(s))
}

// ------------------------------------------------------------------- reads

#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum Phase {
    /// No shoe yet.
    #[default]
    Waiting,
    Betting,
    /// Betting has closed; seeds are being opened.
    Shuffling,
    Playing,
    Settled,
    /// Our records contradict the dealer's. Nothing moves a balance.
    Disputed,
}

#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum HandStatus {
    /// No live bet this round.
    Out,
    /// Waiting for a card.
    Card,
    /// Deciding.
    Deciding,
    Done,
}

#[derive(Serialize, Deserialize, Debug)]
pub struct SeatView {
    pub player: AgentPubKey,
    pub bet: Option<u32>,
    pub cards: Vec<Card>,
    pub doubled: bool,
    pub status: HandStatus,
    /// The step number this player's next decision takes.
    pub step: u16,
    /// Ran out of time at least once this round.
    pub timed_out: bool,
    /// When a deciding player will be stood, in ms since epoch.
    pub deadline: Option<i64>,
    pub outcome: Option<Outcome>,
    pub delta: Option<i64>,
}

#[derive(Serialize, Deserialize, Debug, Default)]
pub struct RoundView {
    pub phase: Phase,
    pub i_am_dealer: bool,
    /// Index into `seats`, if the caller is a player.
    pub my_seat: Option<u8>,
    pub seats: Vec<SeatView>,
    /// Face-up cards.
    pub dealer_cards: Vec<Card>,
    pub hole_down: bool,
    pub dealer_total: u32,
    pub shoe_revealed: bool,
    /// When the dealer closes betting, in ms since epoch, once a bet is in.
    pub betting_closes: Option<i64>,
    /// When the dealer defaults, if the round is waiting on it.
    pub dealer_deadline: Option<i64>,
    /// The caller may collect now: the dealer ran out of time.
    pub can_claim: bool,
}

#[hdk_extern]
pub fn get_round(round: u32) -> ExternResult<RoundView> {
    if seats()?.is_none() {
        return Ok(RoundView::default());
    }
    view(&Table::load(round)?, round)
}

fn view(t: &Table, round: u32) -> ExternResult<RoundView> {
    let me = me()?;
    let now = sys_time()?;
    let bets = t.bets();
    let mut v = RoundView {
        phase: match (&t.commit, &t.open, &t.start) {
            (None, ..) => Phase::Waiting,
            (_, None, _) => Phase::Betting,
            (_, _, None) => Phase::Shuffling,
            _ => Phase::Playing,
        },
        i_am_dealer: t.seats.dealer == me,
        my_seat: t.seats.player_seat(&me).map(|i| i as u8),
        shoe_revealed: t.shoe_reveal.is_some(),
        betting_closes: match t.open {
            None => bets
                .iter()
                .map(|b| (b.at.as_micros() + BETTING_WINDOW_MICROS) / 1000)
                .min(),
            Some(_) => None,
        },
        ..Default::default()
    };
    for p in &t.seats.players {
        let bet = bets
            .iter()
            .find(|b| b.author == *p)
            // Too late: betting closed without it.
            .filter(|b| t.open.as_ref().map_or(true, |o| o.entry.bets.contains(&b.hash)));
        v.seats.push(SeatView {
            player: p.clone(),
            bet: bet.map(|b| b.entry.amount),
            cards: Vec::new(),
            doubled: false,
            status: HandStatus::Out,
            step: 0,
            timed_out: false,
            deadline: None,
            outcome: None,
            delta: None,
        });
    }

    if let (Some(start), Some(ev)) = (&t.start, &t.evidence) {
        let started = started_round(&start.hash)?;
        // Contradictory evidence is a dispute, reported below.
        if let Ok(w) = weigh(&started, ev) {
            for (i, hand) in w.round.hands.iter().enumerate() {
                let who = &started.hands[i].player;
                let Some(seat) = v.seats.iter_mut().find(|s| s.player == *who) else {
                    continue;
                };
                seat.cards = hand.cards.clone();
                seat.doubled = hand.doubled;
                seat.step = hand.used as u16;
                seat.status = match hand.next {
                    Next::Card => HandStatus::Card,
                    Next::Decide => HandStatus::Deciding,
                    Next::Done => HandStatus::Done,
                };
                if hand.next == Next::Decide {
                    seat.deadline = Some(player_deadline(&t.seats, w.hand_last[i]).as_millis());
                }
                seat.timed_out = t.book.all::<Timeout>().any(|x| {
                    x.entry.evidence.start == start.hash && x.entry.hand as usize == i
                });
            }
            v.hole_down = w.round.dealer.len() < 2;
            v.dealer_total = hand_value(&w.round.dealer).total;
            v.dealer_cards = w.round.dealer;
        }
    }

    match t.judge()? {
        Judgement::Disputed => v.phase = Phase::Disputed,
        Judgement::Settled(verdict) => {
            v.phase = Phase::Settled;
            for r in verdict.results {
                if let Some(seat) = v.seats.iter_mut().find(|s| s.player == r.bet.player) {
                    seat.status = HandStatus::Done;
                    seat.deadline = None;
                    seat.outcome = Some(r.result.outcome);
                    seat.delta = Some(r.result.delta);
                }
            }
        }
        Judgement::Open if t.open.is_some() => {
            // An error here just means the round is waiting on players.
            if let Ok(verdict) = verdict(&t.settlement(round)?, &t.seats) {
                v.dealer_deadline = verdict.dealer_overdue.map(|d| d.as_millis());
                v.can_claim = !v.i_am_dealer
                    && !t.book.flooded(&t.seats.players, now)
                    && verdict.dealer_overdue.map_or(true, |due| now >= due);
            }
        }
        Judgement::Open => {}
    }
    Ok(v)
}

/// Everyone starts each table with this many points. The balance is *derived*
/// from settled rounds at this table; there is no ledger yet.
const STARTING_CHIPS: i64 = 1000;

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct RoundSummary {
    pub round: u32,
    pub bet: Option<u32>,
    pub outcome: Option<Outcome>,
    /// Signed for the caller; a dealer's is the sum over the whole table.
    pub delta: Option<i64>,
    pub settled: bool,
    pub disputed: bool,
    /// Milliseconds since epoch.
    pub at: i64,
}

#[derive(Serialize, Deserialize, Debug, Default)]
pub struct History {
    pub starting_chips: i64,
    pub balance: i64,
    /// Ascending by round.
    pub rounds: Vec<RoundSummary>,
}

#[hdk_extern]
pub fn get_history(_: ()) -> ExternResult<History> {
    let mut history = History {
        starting_chips: STARTING_CHIPS,
        balance: STARTING_CHIPS,
        rounds: Vec::new(),
    };
    let Some(seats) = seats()? else {
        return Ok(history);
    };
    let me = me()?;
    let i_deal = seats.dealer == me;

    // Rounds I had a part in: (my bet, when).
    let mut mine: std::collections::BTreeMap<u32, (Option<u32>, i64)> = Default::default();
    for (r, b) in my_entries::<Bet>(UnitEntryTypes::Bet)? {
        mine.entry(b.round)
            .or_insert((Some(b.amount), r.action().timestamp().as_millis()));
    }
    for (r, c) in my_entries::<ShoeCommit>(UnitEntryTypes::ShoeCommit)? {
        mine.entry(c.round)
            .or_insert((None, r.action().timestamp().as_millis()));
    }

    for (round, (bet, at)) in mine {
        let judged = Table::load(round)?.judge()?;
        let mut summary = RoundSummary {
            round,
            bet,
            outcome: None,
            delta: None,
            settled: matches!(judged, Judgement::Settled(_)),
            disputed: matches!(judged, Judgement::Disputed),
            at,
        };
        if let Judgement::Settled(v) = judged {
            if i_deal {
                summary.delta = Some(-v.results.iter().map(|r| r.result.delta).sum::<i64>());
            } else if let Some(r) = v.results.iter().find(|r| r.bet.player == me) {
                summary.outcome = Some(r.result.outcome);
                summary.delta = Some(r.result.delta);
            }
        }
        history.balance += summary.delta.unwrap_or(0);
        history.rounds.push(summary);
    }
    Ok(history)
}

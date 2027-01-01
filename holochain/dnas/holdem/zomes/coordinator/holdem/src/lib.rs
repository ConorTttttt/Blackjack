//! Coordinator zome for the `holdem` DNA. Everybody's app calls `advance` on a
//! timer, which does whatever its player owes the table: a key, a shuffle,
//! shares of cards, showing a hand. People only decide how to bet.

use std::collections::{HashMap, HashSet};

use hdk::prelude::*;

use holdem_core::deck::{Deck, SecretKey, Share};
use holdem_core::hand::{hole_positions, Action, Options, Street};
use holdem_core::shuffle::Shuffle;
use holdem_core::value::Category;
use holdem_core::Card;
use holdem_integrity::*;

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
    /// Decoded once, as following a hand looks through them at every step.
    entries: Vec<Found<EntryTypes>>,
    /// Every link's author and date, repeats included.
    links: Vec<(AgentPubKey, Timestamp)>,
}

/// More than an honest player ever publishes in a round, several times over.
const MAX_LINKS: usize = 200;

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

        let latest = latest_believable()?;
        let mut out = Vec::new();
        for (i, l) in links.iter().enumerate() {
            let Some(r) = l.target.clone().into_action_hash().and_then(|ah| found.get(&ah)) else {
                continue;
            };
            let Some(entry) = game_entry(r) else {
                continue;
            };
            let held_back = l.timestamp.as_micros().saturating_sub(r.action().timestamp().as_micros());
            let ahead = r.action().timestamp() > latest;
            if entry_round(&entry) != Some(round) || held_back > PUBLISH_SLACK_MICROS || ahead {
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
            let found = Found {
                hash: r.action_address().clone(),
                author: r.action().author().clone(),
                at: r.action().timestamp(),
                entry,
            };
            out.push((l.timestamp, seq, found));
        }
        out.sort_by_key(|(at, seq, _)| (*at, *seq));
        Ok(Book {
            entries: out.into_iter().map(|(_, _, f)| f).collect(),
            links: dated,
        })
    }

    fn all<T: GameEntry>(&self) -> impl Iterator<Item = Found<T>> + '_ {
        self.entries.iter().filter_map(|f| {
            Some(Found {
                entry: T::peek(&f.entry)?.clone(),
                hash: f.hash.clone(),
                author: f.author.clone(),
                at: f.at,
            })
        })
    }

    /// Had one of `players` buried the hand in entries by then? That can hold up
    /// the others for longer than their time limit.
    fn flooded(&self, mut players: impl Iterator<Item = AgentPubKey>, by: Timestamp) -> bool {
        players.any(|p| {
            let theirs = self.links.iter().filter(|(who, at)| *who == p && *at <= by);
            theirs.count() > MAX_LINKS
        })
    }

    /// The entry that stands when its author published several: the first they
    /// published, so gossip order cannot matter and nobody can revise.
    fn first<T: GameEntry>(&self, wanted: impl Fn(&Found<T>) -> bool) -> Option<Found<T>> {
        self.all::<T>().find(|f| wanted(f))
    }
}

/// How far ahead of this conductor's clock an entry may be dated. Nothing in
/// Holochain stops an agent future-dating its chain to fake having waited.
const CLOCK_SKEW_MICROS: i64 = 60_000_000;

fn latest_believable() -> ExternResult<Timestamp> {
    let now = sys_time()?.as_micros();
    Ok(Timestamp::from_micros(now.saturating_add(CLOCK_SKEW_MICROS)))
}

// --------------------------------------------------------- state of a hand

/// How a hand came out.
struct Settled {
    /// The `HandEnd` that says so, which the next hand follows on from.
    hash: Option<ActionHash>,
    /// By place in the hand.
    net: Vec<i64>,
    quitters: Vec<usize>,
}

/// One hand as this conductor knows it.
struct Round {
    seats: Seats,
    book: Book,
    open: Option<Opened>,
    /// The last shuffle that counts, and how many there have been.
    shuffled: (Option<ActionHash>, usize),
    /// Since when the next shuffle is owed.
    since: Timestamp,
    /// Once the deck is ready.
    dealt: Option<(Play, Point)>,
    /// At the showdown, by place in the hand.
    shows: Vec<Option<Found<Show>>>,
    settled: Option<Settled>,
}

impl Round {
    /// A hand that starts from anything but the result of the last one is no
    /// hand at all, or the host could deal one nobody honest would join and then
    /// have them all pay for walking out.
    fn load(round: u32) -> ExternResult<Self> {
        let seats = table_seats()?;
        let book = Book::load(round)?;
        let Some(open) = book.first::<HandOpen>(|_| true) else {
            return Self::from(seats, book, None);
        };
        let opened = Opened::load(&open.hash, &seats)?;
        // Having shuffled for it, I have checked already.
        let me = me()?;
        if book.first::<DeckShuffle>(|s| s.author == me && s.entry.open == open.hash).is_none() {
            match before(round, &seats)? {
                Some((_, stacks)) if stacks == opened.stacks => {}
                Some(_) => return Err(guest_err("the host started this hand from the wrong chips")),
                None => return Self::from(seats, book, None), // not all here yet
            }
        }
        Self::from(seats, book, Some(opened))
    }

    /// Without looking at the hand before it.
    fn load_alone(round: u32) -> ExternResult<Self> {
        let seats = table_seats()?;
        let book = Book::load(round)?;
        let open = match book.first::<HandOpen>(|_| true) {
            Some(o) => Some(Opened::load(&o.hash, &seats)?),
            None => None,
        };
        Self::from(seats, book, open)
    }

    fn from(seats: Seats, book: Book, open: Option<Opened>) -> ExternResult<Self> {
        let mut r = Round {
            since: open.as_ref().map_or(Timestamp::from_micros(0), |o| o.at),
            seats,
            book,
            open,
            shuffled: (None, 0),
            dealt: None,
            shows: Vec::new(),
            settled: None,
        };
        r.follow()?;
        Ok(r)
    }

    /// Has somebody declared that the players we wait for walked out? It counts
    /// unless one of them had done their part by then, whether or not whoever
    /// declared it knew.
    fn walked_out(
        &self,
        here: impl Fn(&Reached) -> bool,
        done: &[(usize, Timestamp)],
    ) -> ExternResult<Option<Settled>> {
        let Some(open) = &self.open else {
            return Ok(None);
        };
        for end in self.book.all::<HandEnd>() {
            if end.entry.open != open.hash || !here(&end.entry.reached) {
                continue;
            }
            // An error means evidence is still on its way; look again later.
            let Ok(e) = ending(&end.entry.open, &end.entry.reached, &self.seats) else {
                continue;
            };
            let wronged = done.iter().any(|(who, at)| e.quitters.contains(who) && *at <= end.at);
            let others = (0..open.players.len()).filter(|i| !e.quitters.contains(i));
            let others = others.map(|i| open.players[i].agent.clone());
            if e.quitters.is_empty() || wronged || self.book.flooded(others, end.at) {
                continue;
            }
            return Ok(Some(Settled { hash: Some(end.hash), net: e.net, quitters: e.quitters }));
        }
        Ok(None)
    }

    /// Follow the hand from its start through the first thing each player
    /// published at each step, to where it stands now.
    fn follow(&mut self) -> ExternResult<()> {
        let Some(open) = self.open.clone() else {
            return Ok(());
        };
        let mut deck: Option<Deck> = None;
        for (i, p) in open.players.iter().enumerate() {
            let last = self.shuffled.0.clone();
            let next = self.book.first::<DeckShuffle>(|s| {
                s.author == p.agent && s.entry.open == open.hash && s.entry.prev == last
            });
            let done: Vec<_> = next.iter().map(|s| (i, s.at)).collect();
            let here = |r: &Reached| *r == Reached::Shuffling(last.clone());
            self.settled = self.walked_out(here, &done)?;
            let (None, Some(s)) = (&self.settled, next) else {
                return Ok(());
            };
            deck = s.entry.shuffle.deck().ok();
            self.since = s.at;
            self.shuffled = (Some(s.hash), i + 1);
        }
        let (Some(deck), Some(deck_hash)) = (deck, self.shuffled.0.clone()) else {
            return Ok(());
        };
        let mut play = Play::new(open, deck, self.since)?;
        let mut point = Point { deck: deck_hash, after: None, shares: Vec::new() };
        loop {
            let going = self.step(&mut play, &mut point)?;
            if !going {
                break;
            }
        }
        self.dealt = Some((play, point));
        Ok(())
    }

    /// Take the hand one stage further. False once it has nowhere to go yet.
    fn step(&mut self, play: &mut Play, point: &mut Point) -> ExternResult<bool> {
        // Two entries at the same moment can cite different copies of the same
        // shares, so a moment is known by the deck and the last move alone.
        let same = |p: &Point| (&p.deck, &p.after) == (&point.deck, &point.after);
        let agent = |i: usize| play.open.players[i].agent.clone();
        let owing = play.owing();
        let base = point.shares.len();
        let here = |r: &Reached| match r {
            Reached::Dealt(p, _) => {
                same(p) && (base..base + owing.len()).contains(&p.shares.len())
            }
            Reached::Shuffling(_) => false,
        };
        match play.waiting.clone() {
            Waiting::Act(who) => {
                let m = self.book.first::<Move>(|m| m.author == agent(who) && same(&m.entry.at));
                let done: Vec<_> = m.iter().map(|m| (who, m.at)).collect();
                self.settled = self.walked_out(here, &done)?;
                let (None, Some(m)) = (&self.settled, m) else {
                    return Ok(false);
                };
                play.act(who, &m.entry, m.at)?;
                *point = Point { after: Some(m.hash), shares: Vec::new(), ..point.clone() };
                Ok(true)
            }
            Waiting::Holes(from) | Waiting::Board { from, .. } => {
                let holes = matches!(play.waiting, Waiting::Holes(_));
                let mut given = Vec::new();
                for who in &from {
                    let (a, deck) = (agent(*who), &point.deck);
                    let found = if holes {
                        let h = self.book.first::<HoleShares>(|h| h.author == a && h.entry.deck == *deck);
                        h.map(|h| (h.hash, h.at, h.entry.shares))
                    } else {
                        let b = self.book.first::<BoardShares>(|b| b.author == a && same(&b.entry.at));
                        b.map(|b| (b.hash, b.at, b.entry.shares))
                    };
                    given.extend(found.map(|f| (*who, f)));
                }
                let done: Vec<_> = given.iter().map(|(who, f)| (*who, f.1)).collect();
                self.settled = self.walked_out(here, &done)?;
                if self.settled.is_some() {
                    return Ok(false);
                }
                let all = given.len() == from.len();
                for (who, (hash, at, shares)) in given {
                    match holes {
                        true => play.give_holes(who, &shares, at)?,
                        false => play.give_board(who, &shares, at)?,
                    }
                    point.shares.push(hash);
                }
                Ok(all)
            }
            Waiting::Won => {
                let net = play.result(&[]).unwrap_or_default();
                self.settle(play, point, net);
                Ok(false)
            }
            Waiting::Showdown => {
                let show = |i: usize| {
                    let live = !play.hand.seats[i].folded;
                    live.then(|| self.book.first::<Show>(|s| s.author == agent(i) && same(&s.entry.at)))
                };
                let shows: Vec<_> = (0..play.open.players.len()).map(|i| show(i).flatten()).collect();
                let live = play.hand.live().count();
                let all_in = shows.iter().flatten().count() == live;
                let shown: Vec<_> = shows
                    .iter()
                    .enumerate()
                    .map(|(i, s)| s.as_ref().and_then(|s| play.holes(i, &s.entry.shares)))
                    .collect();
                self.shows = shows;
                self.settled = self.shown_in_time(play, point)?;
                if self.settled.is_none() && all_in {
                    let net = play.result(&shown).unwrap_or_default();
                    self.settle(play, point, net);
                }
                Ok(false)
            }
        }
    }

    /// The result is certain. See if somebody has written it down.
    fn settle(&mut self, play: &Play, point: &Point, net: Vec<i64>) {
        let stacks = play.open.stacks_after(&net);
        let end = self.book.first::<HandEnd>(|e| {
            let here = matches!(&e.entry.reached, Reached::Dealt(p, _)
                if (&p.deck, &p.after) == (&point.deck, &point.after));
            here && e.entry.open == play.open.hash && e.entry.stacks == stacks
        });
        self.settled = Some(Settled { hash: end.map(|e| e.hash), net, quitters: Vec::new() });
    }

    /// The end of a hand in which somebody never said whether they would show.
    /// It has to count every hand that had been shown by then.
    fn shown_in_time(&self, play: &Play, point: &Point) -> ExternResult<Option<Settled>> {
        for end in self.book.all::<HandEnd>() {
            let Reached::Dealt(p, cited) = &end.entry.reached else {
                continue;
            };
            let here = (&p.deck, &p.after) == (&point.deck, &point.after);
            let counted = |s: &Found<Show>| s.at > end.at || cited.contains(&s.hash);
            if !here || end.entry.open != play.open.hash || !self.shows.iter().flatten().all(counted) {
                continue;
            }
            if let Ok(e) = ending(&end.entry.open, &end.entry.reached, &self.seats) {
                return Ok(Some(Settled { hash: Some(end.hash), net: e.net, quitters: e.quitters }));
            }
        }
        Ok(None)
    }

    /// Players the hand is waiting for, and since when.
    fn owing(&self) -> (Vec<usize>, Timestamp) {
        match (&self.dealt, &self.open) {
            _ if self.settled.is_some() => (Vec::new(), self.since),
            (Some((play, _)), _) if play.waiting == Waiting::Showdown => {
                let silent = play.hand.live().filter(|i| self.shows[*i].is_none());
                (silent.collect(), play.since)
            }
            (Some((play, _)), _) => (play.owing(), play.since),
            (None, Some(_)) => (vec![self.shuffled.1], self.since),
            (None, None) => (Vec::new(), self.since),
        }
    }

    fn reached(&self) -> Reached {
        match &self.dealt {
            Some((_, point)) => {
                let shows = self.shows.iter().flatten().map(|s| s.hash.clone());
                Reached::Dealt(point.clone(), shows.collect())
            }
            None => Reached::Shuffling(self.shuffled.0.clone()),
        }
    }

    fn stacks(&self) -> Option<Vec<u32>> {
        let open = self.open.as_ref()?;
        Some(match &self.settled {
            Some(s) => open.stacks_after(&s.net),
            None => open.stacks.clone(),
        })
    }

    /// My place in the hand.
    fn mine(&self) -> ExternResult<Option<usize>> {
        let me = me()?;
        Ok(self.open.as_ref().and_then(|o| o.place(&me)))
    }
}

/// How the hand before `round` ended: the entry, and what everybody has.
fn before(round: u32, seats: &Seats) -> ExternResult<Option<(Option<ActionHash>, Vec<u32>)>> {
    if round == 0 {
        return Ok(Some((None, vec![STARTING_CHIPS; seats.players.len()])));
    }
    let last = Round::load_alone(round - 1)?;
    let hash = last.settled.as_ref().and_then(|s| s.hash.clone());
    Ok(hash.and_then(|h| last.stacks().map(|s| (Some(h), s))))
}

// ------------------------------------------------------------------ playing

/// How long the host waits for the rest of the table before dealing without them.
const GATHER_MICROS: i64 = 20_000_000;

/// Extra patience before calling somebody gone, for entries slow to arrive.
const GRACE_MICROS: i64 = 5_000_000;

/// The secret behind my key in this hand.
fn my_key(open: &Opened, who: usize) -> ExternResult<SecretKey> {
    let p = &open.players[who];
    let context = context(open.round, &p.agent)?;
    my_entries::<SecretSeed>(UnitEntryTypes::SecretSeed)?
        .into_iter()
        .filter(|(_, s)| s.round == open.round)
        .map(|(_, s)| SecretKey::new(&s.seed, &context))
        .find(|k| k.public == p.key)
        .ok_or_else(|| guest_err("lost the key to this hand"))
}

fn my_shares(play: &Play, who: usize, positions: &[usize]) -> ExternResult<Vec<Share>> {
    let key = my_key(&play.open, who)?;
    let context = context(play.open.round, &play.open.players[who].agent)?;
    let share = |at: &usize| Share::new(&key, &play.deck, *at, &context);
    let shares: Result<Vec<_>, _> = positions.iter().map(share).collect();
    shares.map_err(|e| guest_err(format!("{e:?}")))
}

#[derive(Serialize, Deserialize, Debug)]
pub struct AdvanceInput {
    pub round: u32,
    /// Ask for cards if the hand has not started yet.
    pub deal_me_in: bool,
}

/// Do the next thing I owe the table, if there is one. Every step checks that it
/// has not been done already, so an app can call this on a timer with no
/// bookkeeping: again at once if it returns true.
#[hdk_extern]
pub fn advance(AdvanceInput { round, deal_me_in }: AdvanceInput) -> ExternResult<bool> {
    let r = Round::load(round)?;
    let me = me()?;
    let now = sys_time()?;
    let Some(open) = &r.open else {
        return gather(&r, round, &me, deal_me_in, now);
    };
    let over = r.settled.as_ref();
    if let Some(s) = over {
        // Anybody can write down the result; leave it to the host at first.
        let since = r.dealt.as_ref().map_or(r.since, |(p, _)| p.since);
        let mine = me == *r.seats.host() || now.as_micros() - since.as_micros() > GRACE_MICROS;
        return Ok(s.hash.is_none() && mine && end(&r, open, &s.net)?);
    }
    let (owing, since) = r.owing();
    let who = r.mine()?;
    let Some(who) = who.filter(|w| owing.contains(w)) else {
        return call_time(&r, open, &owing, since, now);
    };

    let Some((play, point)) = &r.dealt else {
        if wrote::<DeckShuffle>(UnitEntryTypes::DeckShuffle, |s| s.round == round)? {
            return Ok(false);
        }
        let deck = match &r.shuffled.0 {
            Some(last) => fetch_app_entry::<DeckShuffle>(last)?.shuffle.deck().map_err(bad_deck)?,
            None => Deck::fresh(),
        };
        let shuffle = Shuffle::new(&open.joint_key()?, &deck, &seed32()?, &context(round, &me)?);
        let entry = DeckShuffle { round, open: open.hash.clone(), prev: r.shuffled.0.clone(), shuffle };
        publish(round, EntryTypes::DeckShuffle(entry))?;
        return Ok(true);
    };
    let point = point.clone();
    match &play.waiting {
        Waiting::Holes(_) => {
            // One deck per key, ever: shares of a second one, dealt with the same
            // key, would let whoever shuffled last read cards they should not.
            if wrote::<HoleShares>(UnitEntryTypes::HoleShares, |h| h.round == round)? {
                return Ok(false);
            }
            let shares = my_shares(play, who, &play.others_holes(who))?;
            publish(round, EntryTypes::HoleShares(HoleShares { round, deck: point.deck, shares }))?;
        }
        Waiting::Board { up_to, .. } => {
            let done = |b: &BoardShares| b.round == round && b.at.after == point.after;
            if wrote(UnitEntryTypes::BoardShares, done)? {
                return Ok(false);
            }
            let shares = my_shares(play, who, &play.board_to(*up_to))?;
            let at = at_start(&point, play);
            publish(round, EntryTypes::BoardShares(BoardShares { round, at, shares }))?;
        }
        Waiting::Act(_) => {
            let late = now >= last_call(&r.seats, since);
            let Some(action) = play.hand.silent().filter(|_| late) else {
                return Ok(false);
            };
            if acted(&point)? {
                return Ok(false);
            }
            make_move(play, who, point, action)?;
        }
        Waiting::Showdown => {
            if wrote::<Show>(UnitEntryTypes::Show, |s| s.round == round)? {
                return Ok(false);
            }
            let shares = my_shares(play, who, &hole_positions(who))?;
            let shares = if worth_showing(&r, play, who, &shares) { shares } else { Vec::new() };
            publish(round, EntryTypes::Show(Show { round, at: point, shares }))?;
        }
        Waiting::Won => return Ok(false),
    }
    Ok(true)
}

fn bad_deck(e: holdem_core::deck::DeckError) -> WasmError {
    guest_err(format!("{e:?}"))
}

/// Have I already published one of these?
fn wrote<T: GameEntry>(unit: UnitEntryTypes, which: impl Fn(&T) -> bool) -> ExternResult<bool> {
    Ok(my_entries::<T>(unit)?.iter().any(|(_, e)| which(e)))
}

/// `point` without the shares of the shared cards given so far on this street,
/// which are independent of each other.
fn at_start(point: &Point, play: &Play) -> Point {
    let holes = if point.after.is_none() { play.open.players.len() } else { 0 };
    let mut at = point.clone();
    at.shares.truncate(holes);
    at
}

/// Before a hand: put a key in, and as the host, start once everybody has.
fn gather(
    r: &Round,
    round: u32,
    me: &AgentPubKey,
    deal_me_in: bool,
    now: Timestamp,
) -> ExternResult<bool> {
    let Some((prev, stacks)) = before(round, &r.seats)? else {
        return Ok(false);
    };
    let mine = r.seats.seat(me).ok_or_else(|| guest_err("you have no seat here"))?;
    let asked = wrote::<HandKey>(UnitEntryTypes::HandKey, |k| k.round == round)?;
    if deal_me_in && !asked && stacks[mine] > 0 {
        let seed = seed32()?;
        create_entry(EntryTypes::SecretSeed(SecretSeed { round, seed }))?;
        let key = SecretKey::new(&seed, &context(round, me)?).public;
        publish(round, EntryTypes::HandKey(HandKey { round, key }))?;
        return Ok(true);
    }
    if me != r.seats.host() || wrote::<HandOpen>(UnitEntryTypes::HandOpen, |o| o.round == round)? {
        return Ok(false);
    }
    let able: Vec<_> = (0..stacks.len()).filter(|s| stacks[*s] > 0).collect();
    let key = |s: &usize| {
        let agent = &r.seats.players[*s];
        r.book.first::<HandKey>(|k| k.author == *agent).map(|k| (*s, k))
    };
    let keys: Vec<_> = able.iter().filter_map(key).collect();
    let first = keys.iter().map(|(_, k)| k.at.as_micros()).min().unwrap_or(0);
    if keys.len() < 2 || (keys.len() < able.len() && now.as_micros() < first + GATHER_MICROS) {
        return Ok(false);
    }
    let last = match &prev {
        Some(end) => {
            let end: HandEnd = fetch_app_entry(end)?;
            Some(fetch_app_entry::<HandOpen>(&end.open)?.button)
        }
        None => None,
    };
    let dealt_in: Vec<_> = keys.iter().map(|(s, _)| *s).collect();
    let button = next_button(last, &dealt_in).ok_or_else(|| guest_err("nobody to deal to"))?;
    let keys = keys.into_iter().map(|(_, k)| k.hash).collect();
    publish(round, EntryTypes::HandOpen(HandOpen { round, prev, button, keys }))?;
    Ok(true)
}

/// Write down how the hand ended, unless I have.
fn end(r: &Round, open: &Opened, net: &[i64]) -> ExternResult<bool> {
    let entry = HandEnd {
        round: open.round,
        open: open.hash.clone(),
        reached: r.reached(),
        stacks: open.stacks_after(net),
    };
    let same = |e: &HandEnd| e.open == entry.open && e.reached == entry.reached;
    if wrote(UnitEntryTypes::HandEnd, same)? {
        return Ok(false);
    }
    publish(open.round, EntryTypes::HandEnd(entry))?;
    Ok(true)
}

/// End the hand if whoever it waits for has run out of time.
fn call_time(
    r: &Round,
    open: &Opened,
    owing: &[usize],
    since: Timestamp,
    now: Timestamp,
) -> ExternResult<bool> {
    let due = r.seats.deadline(since).as_micros() + GRACE_MICROS;
    let others = (0..open.players.len()).filter(|i| !owing.contains(i));
    let others = others.map(|i| open.players[i].agent.clone());
    if r.mine()?.is_none() || owing.is_empty() || now.as_micros() < due || r.book.flooded(others, now) {
        return Ok(false);
    }
    end(r, open, &ending(&open.hash, &r.reached(), &r.seats)?.net)
}

/// When to fold for a player who has not decided, or check if that is free.
/// There has to be time left for it: running out counts as walking out.
fn last_call(seats: &Seats, since: Timestamp) -> Timestamp {
    let limit = i64::from(seats.move_timeout_secs) * 1_000_000;
    let early = (limit / 2).min(15_000_000);
    Timestamp::from_micros(seats.deadline(since).as_micros() - early)
}

/// Would showing win anything, going by what the others have shown?
fn worth_showing(r: &Round, play: &Play, who: usize, own: &[Share]) -> bool {
    let mut shown: Vec<_> = r
        .shows
        .iter()
        .enumerate()
        .map(|(i, s)| s.as_ref().and_then(|s| play.holes(i, &s.entry.shares)))
        .collect();
    if shown.iter().all(Option::is_none) {
        return true;
    }
    let hidden = play.result(&shown);
    shown[who] = play.holes(who, own);
    let open = play.result(&shown);
    match (hidden, open) {
        (Some(hidden), Some(open)) => open[who] > hidden[who],
        _ => true,
    }
}

fn acted(point: &Point) -> ExternResult<bool> {
    wrote::<Move>(UnitEntryTypes::Move, |m| {
        m.at.deck == point.deck && m.at.after == point.after
    })
}

fn make_move(play: &Play, who: usize, at: Point, action: Action) -> ExternResult<ActionHash> {
    let round = play.open.round;
    let shares = my_shares(play, who, &play.owed_with(action))?;
    publish(round, EntryTypes::Move(Move { round, at, action, shares }))
}

#[derive(Serialize, Deserialize, Debug)]
pub struct ActInput {
    pub round: u32,
    pub action: Action,
}

/// Fold, check, call or raise.
#[hdk_extern]
pub fn act(ActInput { round, action }: ActInput) -> ExternResult<ActionHash> {
    let r = Round::load(round)?;
    let who = r.mine()?.ok_or_else(|| guest_err("you are not in this hand"))?;
    let (play, point) = match &r.dealt {
        Some(dealt) if r.settled.is_none() => dealt,
        _ => return Err(guest_err("there is nothing to decide yet")),
    };
    if play.waiting != Waiting::Act(who) {
        return Err(guest_err("it is not your turn"));
    }
    if acted(point)? {
        return Err(guest_err("you already acted"));
    }
    make_move(play, who, point.clone(), action)
}

// ------------------------------------------------------------------- reads

#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Phase {
    /// Between hands: waiting for keys.
    Waiting,
    /// The players are shuffling and dealing.
    Shuffling,
    /// Somebody has to act.
    Betting,
    /// The next shared cards are being turned up.
    Dealing,
    Showdown,
    Settled,
}

#[derive(Serialize, Deserialize, Debug)]
pub struct SeatView {
    pub player: AgentPubKey,
    /// Chips not in the pot.
    pub stack: u32,
    /// Put in on this street, and over the whole hand.
    pub bet: u32,
    pub paid: u32,
    /// Dealt in, or asking to be.
    pub in_hand: bool,
    pub folded: bool,
    /// My own cards, and any shown at the end.
    pub cards: Option<[Card; 2]>,
    pub hand: Option<Category>,
    /// The hand is waiting for them.
    pub owing: bool,
    pub quit: bool,
    pub delta: Option<i64>,
}

#[derive(Serialize, Deserialize, Debug)]
pub struct RoundView {
    /// Always `holdem`; tells this apart from the other DNAs' views.
    pub game: String,
    pub phase: Phase,
    pub i_am_dealer: bool,
    /// Index into `seats`.
    pub my_seat: Option<u8>,
    pub seats: Vec<SeatView>,
    pub button: Option<u8>,
    pub street: Option<Street>,
    pub board: Vec<Card>,
    pub pot: u32,
    /// Whose turn it is, as an index into `seats`.
    pub to_act: Option<u8>,
    /// What I may do, if it is my turn.
    pub options: Option<Options>,
    /// When time runs out for whoever the hand waits for, in ms since epoch. If
    /// they are to act, their app then folds for them.
    pub deadline: Option<i64>,
}

#[hdk_extern]
pub fn get_round(round: u32) -> ExternResult<RoundView> {
    let r = Round::load(round)?;
    let me = me()?;
    let stacks = match r.stacks() {
        Some(s) => s,
        None => before(round, &r.seats)?.map_or(vec![0; r.seats.players.len()], |b| b.1),
    };
    let blank = |(i, p): (usize, &AgentPubKey)| SeatView {
        player: p.clone(),
        stack: stacks[i],
        bet: 0,
        paid: 0,
        in_hand: r.book.first::<HandKey>(|k| k.author == *p).is_some(),
        folded: false,
        cards: None,
        hand: None,
        owing: false,
        quit: false,
        delta: None,
    };
    let (owing, since) = r.owing();
    let mut v = RoundView {
        game: "holdem".into(),
        phase: Phase::Waiting,
        i_am_dealer: *r.seats.host() == me,
        my_seat: r.seats.seat(&me).map(|i| i as u8),
        seats: r.seats.players.iter().enumerate().map(blank).collect(),
        button: None,
        street: None,
        board: Vec::new(),
        pot: 0,
        to_act: None,
        options: None,
        deadline: (!owing.is_empty()).then(|| r.seats.deadline(since).as_millis()),
    };
    let Some(open) = &r.open else {
        return Ok(v);
    };
    v.phase = Phase::Shuffling;
    v.button = Some(open.players[open.button].seat as u8);
    v.seats.iter_mut().for_each(|s| s.in_hand = false);
    let blinds;
    let hand = match &r.dealt {
        Some((play, _)) => &play.hand,
        None => {
            blinds = open.hand()?;
            &blinds
        }
    };
    v.pot = hand.pot();
    for (i, p) in open.players.iter().enumerate() {
        let (seat, h) = (&mut v.seats[p.seat], &hand.seats[i]);
        (seat.in_hand, seat.folded) = (true, h.folded);
        (seat.bet, seat.paid) = (h.bet, h.paid);
        seat.owing = owing.contains(&i);
        match &r.settled {
            Some(s) => {
                seat.delta = Some(s.net[i]);
                seat.quit = s.quitters.contains(&i);
            }
            None => seat.stack = h.stack,
        }
    }
    let mine = r.mine()?;
    if let Some((play, _)) = &r.dealt {
        v.phase = match &play.waiting {
            Waiting::Holes(_) => Phase::Shuffling,
            Waiting::Board { .. } => Phase::Dealing,
            Waiting::Act(_) => Phase::Betting,
            Waiting::Showdown | Waiting::Won => Phase::Showdown,
        };
        v.street = Some(play.hand.street);
        v.board = play.board();
        for (i, p) in play.open.players.iter().enumerate() {
            let own;
            let shares = match r.shows.get(i).and_then(Option::as_ref) {
                Some(s) if !s.entry.shares.is_empty() => &s.entry.shares,
                _ if mine == Some(i) && !matches!(play.waiting, Waiting::Holes(_)) => {
                    own = my_shares(play, i, &hole_positions(i))?;
                    &own
                }
                _ => continue,
            };
            let seat = &mut v.seats[p.seat];
            seat.cards = play.holes(i, shares);
            seat.hand = seat.cards.and_then(|c| play.value(c)).map(|v| v.0);
        }
        if let (Waiting::Act(who), None) = (&play.waiting, &r.settled) {
            v.to_act = Some(play.open.players[*who].seat as u8);
            v.deadline = Some(last_call(&r.seats, since).as_millis());
            v.options = play.hand.options().filter(|_| mine == Some(*who));
        }
    }
    if r.settled.is_some() {
        v.phase = Phase::Settled;
    }
    Ok(v)
}

/// The hand to play next, or the one I am in.
#[hdk_extern]
pub fn current_round(_: ()) -> ExternResult<u32> {
    let keys = my_entries::<HandKey>(UnitEntryTypes::HandKey)?;
    let Some(last) = keys.iter().map(|(_, k)| k.round).max() else {
        return Ok(0);
    };
    let mut round = last;
    // Hands may have been played without me since.
    while Round::load(round)?.settled.is_some_and(|s| s.hash.is_some()) {
        round += 1;
    }
    Ok(round)
}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct RoundSummary {
    pub round: u32,
    /// What I gained or lost.
    pub delta: Option<i64>,
    pub settled: bool,
    /// Milliseconds since epoch.
    pub at: i64,
}

#[derive(Serialize, Deserialize, Debug, Default)]
pub struct History {
    pub starting_chips: i64,
    pub balance: i64,
    /// Hands that are over, ascending.
    pub rounds: Vec<RoundSummary>,
}

/// Read back from the last hand that is over, through the one each followed.
#[hdk_extern]
pub fn get_history(_: ()) -> ExternResult<History> {
    let start = i64::from(STARTING_CHIPS);
    let mut out = History { starting_chips: start, balance: start, rounds: Vec::new() };
    let Some(seats) = seats()? else {
        return Ok(out);
    };
    let seat = seats.seat(&me()?).ok_or_else(|| guest_err("you have no seat here"))?;
    let mut next = before(current_round(())?, &seats)?.and_then(|b| b.0);
    while let Some(hash) = next {
        let end = fact::<HandEnd>(&hash)?;
        let open = fact::<HandOpen>(&end.entry.open)?.entry;
        let had = match &open.prev {
            Some(prev) => fact::<HandEnd>(prev)?.entry.stacks[seat],
            None => STARTING_CHIPS,
        };
        let has = i64::from(end.entry.stacks[seat]);
        if out.rounds.is_empty() {
            out.balance = has;
        }
        out.rounds.push(RoundSummary {
            round: end.entry.round,
            delta: Some(has - i64::from(had)),
            settled: true,
            at: end.at.as_millis(),
        });
        next = open.prev;
    }
    out.rounds.reverse();
    Ok(out)
}

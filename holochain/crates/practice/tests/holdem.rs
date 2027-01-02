//! Hold'em against computer players.

use practice::{Practice, STARTING_CHIPS};
use serde_json::{json, Value};

struct Game {
    p: Practice,
    clock: i64,
    calls: u64,
}

impl Game {
    fn open(bots: usize, start: u64) -> Self {
        let mut g = Game { p: Practice::default(), clock: 0, calls: start << 32 };
        g.call("open", json!({ "game": "holdem", "bots": bots })).unwrap();
        g
    }

    fn call(&mut self, name: &str, payload: Value) -> Result<Value, String> {
        self.p.call(serde_json::from_value(json!({ "fn": name, "payload": payload })).unwrap())
    }

    fn advance(&mut self, round: u32, deal_me_in: bool) -> bool {
        self.calls += 1;
        let mut seed = vec![0u8; 32];
        seed[..8].copy_from_slice(&self.calls.to_le_bytes());
        let next = json!({ "round": round, "deal_me_in": deal_me_in, "seed": seed, "at": self.clock });
        self.call("advance", next).unwrap().as_bool().unwrap()
    }

    fn view(&mut self, round: u32) -> Value {
        self.call("get_round", json!(round)).unwrap()
    }

    fn act(&mut self, round: u32, action: Value) -> Result<Value, String> {
        let at = self.clock;
        self.call("act", json!({ "round": round, "action": action, "at": at }))
    }

    /// Play one hand, and give back how it ended.
    fn hand(&mut self, round: u32, mut play: impl FnMut(&Value) -> Value) -> Value {
        assert!(self.advance(round, true));
        let all = self.view(round)["seats"].as_array().unwrap().len() as u64 * STARTING_CHIPS as u64;
        for _ in 0..500 {
            let v = self.view(round);
            let seats = v["seats"].as_array().unwrap();
            let held: u64 = seats.iter().map(|s| s["stack"].as_u64().unwrap()).sum();
            let over = v["phase"] == "settled";
            assert_eq!(held + if over { 0 } else { v["pot"].as_u64().unwrap() }, all);
            if over {
                let net: i64 = seats.iter().filter_map(|s| s["delta"].as_i64()).sum();
                assert_eq!(net, 0);
                return v;
            }
            // Nobody else's cards are to be seen before the end.
            assert!(seats[1..].iter().all(|s| s["cards"].is_null() && s["hand"].is_null()));
            if v["options"].is_null() {
                self.clock += 2000;
                assert!(self.advance(round, true), "stuck at {v}");
            } else {
                assert!(!self.advance(round, true));
                self.act(round, play(&v)).unwrap();
            }
        }
        panic!("the hand never ended");
    }
}

/// Call anything, without ever betting.
fn meek(v: &Value) -> Value {
    json!(if v["options"]["call"] == 0 { "check" } else { "call" })
}

/// All in, always.
fn wild(v: &Value) -> Value {
    match v["options"]["raise_to"][1].as_u64() {
        Some(most) => json!({ "raise_to": most }),
        None => meek(v),
    }
}

fn stacks(v: &Value) -> Vec<u64> {
    v["seats"].as_array().unwrap().iter().map(|s| s["stack"].as_u64().unwrap()).collect()
}

#[test]
fn games_are_played_until_somebody_has_it_all() {
    for bots in 1..=5 {
        for (style, play) in [meek, wild].into_iter().enumerate() {
            let mut g = Game::open(bots, (bots * 2 + style) as u64);
            let (mut button, mut round) = (None, 0);
            loop {
                let v = g.hand(round, play);
                round += 1;
                assert_ne!(Some(v["button"].clone()), button, "the button moves on");
                button = Some(v["button"].clone());
                let left = stacks(&v);
                let h = g.call("get_history", Value::Null).unwrap();
                assert_eq!(h["balance"], left[0]);
                assert_eq!(h["rounds"].as_array().unwrap().len() as u32, round);
                if left[0] == 0 || left[1..].iter().all(|s| *s == 0) {
                    break;
                }
                assert!(round < 5000);
            }
            assert!(!g.advance(round, true), "there is nobody left to play");
            assert_eq!(g.view(round)["phase"], "waiting");
        }
    }
}

#[test]
fn the_others_take_their_time() {
    let mut g = Game::open(1, 7);
    g.clock = 1_000_000;
    assert!(!g.advance(0, false), "nobody asked for cards");
    assert!(g.advance(0, true));
    // The button goes to the computer first, which then also acts first.
    assert_eq!(g.view(0)["to_act"], 1);
    assert!(!g.advance(0, true));
    g.clock += 1000;
    assert!(!g.advance(0, true));
    assert!(g.act(0, json!("check")).is_err());
    g.clock += 1000;
    assert!(g.advance(0, true));
    assert!(!g.advance(1, true), "one hand at a time");
}

#[test]
fn there_are_one_to_five_of_them() {
    for bots in [0, 6, 100] {
        let open = json!({ "fn": "open", "payload": { "game": "holdem", "bots": bots } });
        assert!(Practice::default().call(serde_json::from_value(open).unwrap()).is_err());
    }
}

/// They have to be worth playing against: neither style above should make money.
#[test]
fn they_beat_a_player_who_does_not_think() {
    for play in [meek, wild] {
        let (mut won, mut games) = (0, 0);
        for start in 0..60 {
            let mut g = Game::open(1, 1000 + start);
            for round in 0..400 {
                let left = stacks(&g.hand(round, play));
                if left.contains(&0) {
                    won += u32::from(left[1] == 0);
                    games += 1;
                    break;
                }
            }
        }
        println!("won {won} of {games}");
        assert!(games > 40 && won * 100 < games * 45, "won {won} of {games}");
    }
}

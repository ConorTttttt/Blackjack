use practice::{Practice, STARTING_CHIPS};
use serde_json::{json, Value};

fn call(p: &mut Practice, name: &str, payload: Value) -> Result<Value, String> {
    p.call(serde_json::from_value(json!({ "fn": name, "payload": payload })).unwrap())
}

fn open(game: &str) -> Practice {
    let mut p = Practice::default();
    call(&mut p, "open", json!({ "game": game })).unwrap();
    p
}

fn bet(p: &mut Practice, round: u32, mut wager: Value) -> Result<Value, String> {
    wager["round"] = json!(round);
    wager["seed"] = json!(vec![round as u8; 32]);
    wager["at"] = json!(1);
    call(p, "place_bet", wager)
}

fn round(p: &mut Practice, n: u32) -> Value {
    call(p, "get_round", json!(n)).unwrap()
}

fn history(p: &mut Practice) -> Value {
    call(p, "get_history", Value::Null).unwrap()
}

/// The credits are what the table started with and every result since.
fn balance_adds_up(p: &mut Practice, rounds: u32) {
    let deltas: i64 =
        (0..rounds).map(|n| round(p, n)["seats"][0]["delta"].as_i64().unwrap()).sum();
    let h = history(p);
    assert_eq!(h["balance"], STARTING_CHIPS + deltas);
    assert_eq!(h["rounds"].as_array().unwrap().len() as u32, rounds);
}

#[test]
fn blackjack_is_played_to_the_end() {
    let mut p = open("blackjack");
    let mut decided = 0;
    for n in 0..40 {
        assert_eq!(round(&mut p, n)["phase"], "betting");
        bet(&mut p, n, json!({ "amount": 10 })).unwrap();
        loop {
            let v = round(&mut p, n);
            let seat = &v["seats"][0];
            if v["phase"] == "settled" {
                assert!(v["dealer_cards"].as_array().unwrap().len() >= 2);
                break;
            }
            // Until then, the dealer's second card is nobody's business.
            assert_eq!((&v["phase"], &v["hole_down"]), (&json!("playing"), &json!(true)));
            assert_eq!(v["dealer_cards"].as_array().unwrap().len(), 1);
            assert_eq!(seat["status"], "deciding");
            decided += 1;
            let action = ["hit", "stand", "double"][decided % 3];
            call(&mut p, "player_move", json!({ "round": n, "action": action })).unwrap();
        }
        assert!(call(&mut p, "player_move", json!({ "round": n, "action": "hit" })).is_err());
    }
    assert!(decided > 30);
    balance_adds_up(&mut p, 40);
}

#[test]
fn the_other_games_settle_at_once() {
    for (game, on) in [
        ("dragon_tiger", json!("dragon")),
        ("baccarat", json!("banker")),
        ("andar_bahar", json!("bahar")),
        ("roulette", json!({ "straight": 7 })),
        ("sic_bo", json!({ "combo": [1, 2] })),
    ] {
        let mut p = open(game);
        for n in 0..20 {
            assert_eq!(round(&mut p, n)["phase"], "betting");
            bet(&mut p, n, json!({ "stakes": [{ "on": on, "amount": 5 }] })).unwrap();
            let v = round(&mut p, n);
            assert_eq!((&v["game"], &v["phase"]), (&json!(game), &json!("settled")));
            assert!(v["coup"].is_object(), "{game}: {v}");
        }
        balance_adds_up(&mut p, 20);
    }
}

#[test]
fn poker_waits_for_the_player() {
    let mut p = open("three_card_poker");
    for n in 0..20 {
        bet(&mut p, n, json!({ "stakes": [{ "on": "ante", "amount": 10 }] })).unwrap();
        let v = round(&mut p, n);
        assert_eq!(v["phase"], "deciding");
        assert_eq!(v["seats"][0]["cards"].as_array().unwrap().len(), 3);
        assert!(v["coup"].is_null(), "the dealer's hand must stay hidden");
        assert!(bet(&mut p, n + 1, json!({ "stakes": [{ "on": "ante", "amount": 1 }] })).is_err());
        let play = n % 2 == 0;
        call(&mut p, "decide", json!({ "round": n, "play": play })).unwrap();
        let v = round(&mut p, n);
        assert_eq!(v["phase"], "settled");
        assert_eq!(v["seats"][0]["outcome"] == "fold", !play);
        assert!(call(&mut p, "decide", json!({ "round": n, "play": true })).is_err());
    }
    balance_adds_up(&mut p, 20);
}

#[test]
fn nobody_bets_what_they_do_not_have() {
    let mut p = open("blackjack");
    assert!(bet(&mut p, 0, json!({ "amount": 1001 })).unwrap_err().contains("1000 credits"));
    assert!(bet(&mut p, 0, json!({ "amount": 0 })).is_err());
    assert!(bet(&mut p, 1, json!({ "amount": 5 })).is_err());

    // Playing a poker hand costs the ante again.
    let mut p = open("three_card_poker");
    assert!(bet(&mut p, 0, json!({ "stakes": [{ "on": "ante", "amount": 501 }] })).is_err());
    bet(&mut p, 0, json!({ "stakes": [{ "on": "ante", "amount": 500 }] })).unwrap();

    let mut p = open("roulette");
    assert!(bet(&mut p, 0, json!({ "stakes": [{ "on": "dragon", "amount": 5 }] })).is_err());
}

#[test]
fn a_new_table_starts_afresh() {
    let mut p = open("roulette");
    bet(&mut p, 0, json!({ "stakes": [{ "on": "red", "amount": 5 }] })).unwrap();
    call(&mut p, "open", json!({ "game": "roulette" })).unwrap();
    assert_eq!(history(&mut p)["balance"], STARTING_CHIPS);
    assert_eq!(round(&mut p, 0)["phase"], "betting");
}

use holdem_core::hand::{Action::*, *};
use holdem_core::value::{Category, Value};

fn hand(stacks: &[u32]) -> Hand {
    Hand::new(stacks, 0, 5, 10).unwrap()
}
fn play(h: &mut Hand, moves: &[(usize, Action)]) {
    for (seat, action) in moves {
        assert_eq!(h.act(*seat, *action), Ok(()), "seat {seat} {action:?} in {h:?}");
    }
}
fn v(n: u8) -> Option<Value> {
    Some(Value(Category::Pair, [n, 0, 0, 0, 0]))
}

#[test]
fn blinds_and_turns() {
    let mut h = hand(&[1000; 4]);
    assert_eq!(h.seats.iter().map(|s| s.paid).collect::<Vec<_>>(), [0, 5, 10, 0]);
    assert_eq!(h.next, Next::Act(3));
    assert_eq!(h.options(), Some(Options { call: 10, raise_to: Some((20, 1000)) }));
    assert_eq!(h.act(3, Check), Err(IllegalMove::CannotCheck));
    assert_eq!(h.act(0, Call), Err(IllegalMove::NotYourTurn));
    assert_eq!(h.act(3, RaiseTo(19)), Err(IllegalMove::TooSmall));
    assert_eq!(h.act(3, RaiseTo(1001)), Err(IllegalMove::NotEnoughChips));
    play(&mut h, &[(3, Call), (0, Call), (1, Call)]);
    // The big blind may still raise what everybody only called.
    assert_eq!(h.options(), Some(Options { call: 0, raise_to: Some((20, 1000)) }));
    play(&mut h, &[(2, Check)]);
    assert_eq!(h.next, Next::Deal(Street::Flop));
    h.dealt().unwrap();
    assert_eq!(h.next, Next::Act(1), "after the flop the small blind opens");
    assert_eq!(h.options(), Some(Options { call: 0, raise_to: Some((10, 990)) }));
}

#[test]
fn heads_up_the_button_is_the_small_blind() {
    let mut h = hand(&[1000; 2]);
    assert_eq!((h.seats[0].paid, h.seats[1].paid, h.next), (5, 10, Next::Act(0)));
    play(&mut h, &[(0, Call), (1, Check)]);
    h.dealt().unwrap();
    assert_eq!(h.next, Next::Act(1));
}

#[test]
fn a_raise_must_match_the_last_one() {
    let mut h = hand(&[1000; 3]);
    play(&mut h, &[(0, RaiseTo(50))]);
    assert_eq!(h.options().unwrap().raise_to, Some((90, 1000)));
    play(&mut h, &[(1, RaiseTo(200))]);
    assert_eq!(h.options().unwrap().raise_to, Some((350, 1000)));
}

#[test]
fn a_short_all_in_does_not_let_you_raise_again() {
    let mut h = hand(&[1000, 130, 175, 1000]);
    play(&mut h, &[(3, RaiseTo(100)), (0, Call), (1, RaiseTo(130))]);
    // 30 more is less than a raise. Seat 2 has not acted yet, so it still may.
    assert_eq!(h.options().unwrap().raise_to, Some((175, 175)));
    let mut called = h.clone();
    play(&mut called, &[(2, Fold)]);
    assert_eq!(called.options(), Some(Options { call: 30, raise_to: None }));
    assert_eq!(called.act(3, RaiseTo(400)), Err(IllegalMove::MayNotRaise));
    // Together two of them can make a full raise (here 75 is still short of 90).
    play(&mut h, &[(2, RaiseTo(175))]);
    assert_eq!(h.options(), Some(Options { call: 75, raise_to: None }));
    let mut h = hand(&[1000, 130, 195, 1000]);
    play(&mut h, &[(3, RaiseTo(100)), (0, Call), (1, RaiseTo(130)), (2, RaiseTo(195))]);
    assert_eq!(h.options(), Some(Options { call: 95, raise_to: Some((285, 1000)) }));
}

#[test]
fn everybody_all_in_makes_side_pots() {
    let mut h = hand(&[300, 50, 120, 1000]);
    play(&mut h, &[(3, RaiseTo(1000)), (0, Call), (1, Call), (2, Call)]);
    for street in [Street::Flop, Street::Turn, Street::River] {
        assert_eq!(h.next, Next::Deal(street), "nobody is left to bet");
        h.dealt().unwrap();
    }
    assert_eq!(h.next, Next::Showdown);
    // The shortest stack has the best hand, then the next: 700 was never called.
    let out = h.showdown(&[v(2), v(9), v(8), v(3)]).unwrap();
    assert_eq!(out, [0, 200, 210, 360 + 700]);
    // A hand that is not shown cannot win.
    assert_eq!(h.showdown(&[v(2), None, None, v(3)]).unwrap(), [0, 0, 0, 1470]);
}

#[test]
fn the_odd_chip_goes_left_of_the_button() {
    let mut h = Hand::new(&[100, 100, 100], 1, 5, 11).unwrap();
    assert_eq!(h.next, Next::Act(1));
    play(&mut h, &[(1, RaiseTo(25)), (2, Fold), (0, Call)]);
    assert_eq!(h.pot(), 55);
    while let Next::Deal(_) = h.next {
        h.dealt().unwrap();
        while let Next::Act(seat) = h.next {
            h.act(seat, Check).unwrap();
        }
    }
    assert_eq!(h.showdown(&[v(5), v(5), None]).unwrap(), [28, 27, 0]);
}

#[test]
fn a_short_blind_cannot_be_overcalled() {
    let mut h = hand(&[1000, 3]);
    // The big blind is all in for 3, and the small blind has already covered it.
    assert_eq!(h.next, Next::Deal(Street::Flop));
    h.dealt().unwrap();
    assert_eq!(h.next, Next::Deal(Street::Turn));
    let h = hand(&[1000, 7]);
    assert_eq!(h.options(), Some(Options { call: 2, raise_to: None }));
}

#[test]
fn walking_out_never_pays() {
    let mut h = hand(&[1000; 3]);
    play(&mut h, &[(0, RaiseTo(100)), (1, Call), (2, Fold)]);
    // The 100 they paid, and 210 more: the whole pot again.
    assert_eq!(h.abandoned(&[1]), [320, -310, -10]);
    let mut h = hand(&[1000; 3]);
    play(&mut h, &[(0, RaiseTo(100)), (1, Call), (2, Call)]);
    assert_eq!(h.abandoned(&[1]), [200, -400, 200]);
    assert_eq!(h.abandoned(&[0, 1]), [-400, -400, 800]);
    assert_eq!(h.abandoned(&[0, 1, 2]), [0, 0, 0], "nobody is left to pay");
    let mut h = hand(&[1000, 150, 1000]);
    play(&mut h, &[(0, RaiseTo(100)), (1, Call), (2, Call)]);
    assert_eq!(h.abandoned(&[1]), [75, -150, 75], "no more than they have");
}

#[test]
fn bad_tables_are_refused() {
    for (stacks, button, small, big) in [
        (&[100][..], 0, 5, 10),
        (&[100; 7][..], 0, 5, 10),
        (&[100, 0][..], 0, 5, 10),
        (&[100, 100][..], 2, 5, 10),
        (&[100, 100][..], 0, 0, 10),
        (&[100, 100][..], 0, 11, 10),
        (&[100, u32::MAX][..], 0, 5, 10),
    ] {
        assert_eq!(Hand::new(stacks, button, small, big), Err(IllegalMove::BadTable));
    }
}

/// Play at random and check what must hold in every hand there is.
#[test]
fn no_hand_gets_stuck_or_loses_a_chip() {
    let mut x = 99u64;
    let mut roll = |n: u32| {
        x = x.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (x >> 33) as u32 % n
    };
    let (mut showdowns, mut raises) = (0, 0);
    for _ in 0..60_000 {
        let n = 2 + roll(5) as usize;
        let mut stack = |_| {
            let deep = if roll(3) == 0 { 40 } else { 600 };
            1 + roll(deep)
        };
        let stacks: Vec<u32> = (0..n).map(&mut stack).collect();
        let total: u32 = stacks.iter().sum();
        let mut h = Hand::new(&stacks, roll(n as u32) as usize, 5, 10).unwrap();
        let mut steps = 0;
        let paid_out = loop {
            steps += 1;
            assert!(steps < 400, "stuck: {h:?}");
            assert_eq!(h.pot() + h.seats.iter().map(|s| s.stack).sum::<u32>(), total);
            match h.next {
                Next::Act(seat) => {
                    let s = &h.seats[seat];
                    assert!(!s.folded && s.stack > 0);
                    let o = h.options().unwrap();
                    let action = match (roll(8), o.raise_to) {
                        (0..=1, Some((least, most))) => {
                            assert!(least <= most && least > h.bet);
                            raises += 1;
                            RaiseTo(if roll(4) == 0 { most } else { least + roll(most - least + 1) / 3 })
                        }
                        (2, _) => Fold,
                        (3, _) => h.silent().unwrap(),
                        _ if o.call > 0 => Call,
                        _ => Check,
                    };
                    let mut copy = h.clone();
                    assert!(copy.act((seat + 1) % n, action).is_err(), "out of turn");
                    h.act(seat, action).unwrap();
                }
                Next::Deal(_) => {
                    for quitter in 0..n {
                        let out = h.abandoned(&[quitter]);
                        assert_eq!(out.iter().sum::<i64>(), 0);
                        assert!(out[quitter] <= -i64::from(h.seats[quitter].paid));
                        assert!(out[quitter] >= -i64::from(stacks[quitter]));
                        assert!(h.live().all(|i| i == quitter || out[i] >= 0));
                    }
                    h.dealt().unwrap()
                }
                Next::Won(_) => break h.uncontested().unwrap(),
                Next::Showdown => {
                    showdowns += 1;
                    let values: Vec<_> = h
                        .seats
                        .iter()
                        .map(|s| if s.folded || roll(9) == 0 { None } else { v(2 + roll(6) as u8) })
                        .collect();
                    let out = h.showdown(&values).unwrap();
                    for i in 0..n {
                        // Nobody wins more from another than they put in themselves.
                        let cap: u32 = h.seats.iter().map(|s| s.paid.min(h.seats[i].paid)).sum();
                        let top = h.live().map(|j| h.seats[j].paid).max().unwrap();
                        assert!(h.seats[i].paid == top || out[i] <= cap);
                        assert!(!h.seats[i].folded || out[i] == 0);
                    }
                    break out;
                }
            }
        };
        assert_eq!(paid_out.iter().sum::<u32>(), h.pot());
    }
    assert!(showdowns > 10_000 && raises > 10_000, "{showdowns} showdowns, {raises} raises");
}

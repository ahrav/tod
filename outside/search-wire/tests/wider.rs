use std::sync::Arc;

use search_wire::compare::{faulty, plain};
use search_wire::further::{Rig, further};
use search_wire::provider::{Fault, Provider};
use search_wire::wider::{Cover, Found, Held, Missed, Narrow, Retrieve, WideSearch};
use tod_core::ports::search::{Search, conformance};
use tod_core::records::{CompartmentId, Key, ScopeId, SubjectId, Timestamp};

fn narrowed(provider: Arc<Provider>) -> Box<dyn Search> {
    Box::new(Narrow::new(WideSearch::new(provider)))
}

#[test]
fn the_narrowed_adapter_serves_the_port() {
    let provider = Arc::new(Provider::default());
    let rig = Rig {
        search: narrowed(provider.clone()),
        other: narrowed(provider.clone()),
        provider,
    };
    for run in [1, 2] {
        conformance(&*rig.search, run);
        further(&rig, run);
    }
    for seed in 1..=5 {
        assert_eq!(plain(seed, 300, &narrowed).differing, 0, "seed {seed}");
        let tally = faulty(seed, 300, &narrowed);
        let wrong = (
            tally.wrong_ok,
            tally.wrong_kind,
            tally.quiet_err,
            tally.odd_kind,
        );
        assert_eq!(wrong, (0, 0, 0, 0), "seed {seed}");
    }
}

struct Made {
    provider: Arc<Provider>,
    wide: WideSearch,
    home: CompartmentId,
    bare: CompartmentId,
    keys: Vec<Key>,
}

fn made() -> Made {
    let at = Timestamp::from_millis(0);
    let mint = "time 0 lies inside the id range";
    let [home, bare] = [1, 2].map(|n| CompartmentId::of(ScopeId::mint(at, n).expect(mint)));
    let key = |n: u128| Key::Subject(SubjectId::mint(at, n).expect(mint));
    let provider = Arc::new(Provider::default());
    let made = Made {
        wide: WideSearch::new(provider.clone()),
        provider,
        home,
        bare,
        keys: (3..7).map(key).collect(),
    };
    for (at, key) in made.keys.iter().enumerate() {
        let write = at as u64 + 1;
        let held = made.wide.index(home, key.clone(), "amber");
        assert_eq!(held, Ok(Held { write, view: write }));
    }
    made
}

fn shape(answer: &Result<Found, Missed>) -> String {
    match answer {
        Ok(found) => {
            let (count, cover, more, view) =
                (found.keys.len(), found.cover, found.more, found.view);
            format!("{count} keys, {cover:?}, more {more}, view {view}")
        }
        Err(missed) => format!("{missed:?}"),
    }
}

#[test]
fn each_outcome_has_a_value_of_its_own() {
    let made = made();
    let (wide, provider, home) = (&made.wide, &made.provider, made.home);
    let mut rows: Vec<(&str, String)> = Vec::new();
    let mut ask = |name: &'static str, text: &str, limit: usize, after: u64| {
        let answer = wide.query(home, text, limit, after);
        provider.settle();
        rows.push((name, shape(&answer)));
    };
    ask("keys", "amber", 8, 0);
    ask("empty", "zircon", 8, 0);
    ask("more match than limit", "amber", 2, 0);
    provider.down(0, true);
    ask("partial, one shard down", "amber", 8, 0);
    provider.cut_after(Some(1));
    ask("partial, the reply cut", "amber", 8, 0);
    provider.rewind(1);
    ask("stale, the caller names write 4", "amber", 8, 4);
    provider.rewind(1);
    ask("stale, the caller names no write", "amber", 8, 0);
    provider.deny(&home.scope().to_bytes(), true);
    ask("denied", "amber", 8, 0);
    ask("rejected", "", 8, 0);
    provider.arm(Fault::NotReached);
    ask("unavailable, not reached", "amber", 8, 0);
    provider.arm(Fault::Status(503));
    ask("unavailable, declined", "amber", 8, 0);
    provider.arm(Fault::Dropped);
    ask("unavailable, no reply", "amber", 8, 0);
    let bare = wide.query(made.bare, "amber", 8, 0);
    rows.push(("empty, the compartment holds no text", shape(&bare)));
    for (name, value) in &rows {
        println!("{name}\t{value}");
    }
    let values: Vec<&str> = rows.iter().map(|row| row.1.as_str()).collect();
    let expected = [
        "4 keys, Whole, more false, view 4",
        "0 keys, Whole, more false, view 4",
        "2 keys, Whole, more true, view 4",
        "3 keys, Part { answered: 3, of: 4, cut: false }, more false, view 4",
        "1 keys, Part { answered: 4, of: 4, cut: true }, more false, view 4",
        "Behind { view: 3 }",
        "3 keys, Whole, more false, view 3",
        "Denied",
        "Rejected",
        "Unavailable",
        "Unavailable",
        "NoAnswer",
        "0 keys, Whole, more false, view 4",
    ];
    assert_eq!(values, expected);
}

#[test]
fn a_second_handle_tells_a_view_behind_a_write_it_was_handed() {
    let made = made();
    let other = WideSearch::new(made.provider.clone());
    let first = made.keys[0].clone();
    let held = other
        .index(made.home, first, "emerald")
        .expect("the index call is held");
    assert_eq!(held, Held { write: 5, view: 5 });
    made.provider.rewind(1);
    let behind = made.wide.query(made.home, "amber", 8, held.write);
    assert_eq!(behind, Err(Missed::Behind { view: 4 }));
    made.provider.settle();
    let found = made.wide.query(made.home, "amber", 8, held.write);
    let whole = found.is_ok_and(|found| found.keys.len() == 3 && found.cover == Cover::Whole);
    assert!(
        whole,
        "the view that holds the write gives the three other keys"
    );
    made.provider.stall(true);
    let unseen = other.index(made.home, made.keys[1].clone(), "emerald");
    assert_eq!(unseen, Ok(Held { write: 6, view: 5 }));
}

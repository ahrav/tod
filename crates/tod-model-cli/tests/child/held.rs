use std::io::Write;
use std::sync::mpsc;
use std::{fs, thread};

use tod_core::ports::model_access::ModelFault;
use tod_core::records::Cost;
use tod_model_cli::{Ending, Exchange, LIVE_ATTEMPTS};

use crate::budget::{called, forwarded, full, limited, refused};
use crate::home::{Home, LONG};
use crate::support::{ANSWER, Scripted, answered};

const HELD: (ModelFault, &str) = (
    ModelFault::Overloaded,
    "the host held the call ahead of its client's start",
);

#[test]
fn a_held_call_is_overloaded_charges_nothing_and_keeps_its_id_and_its_units() {
    for send in [forwarded, called] {
        let client = Scripted::new();
        client.ends(Exchange {
            ending: Ending::Held,
            ..answered(ANSWER)
        });
        let (adapter, _) = limited(&["region-a"], 100, Box::new(client.clone()));
        let (class, detail) = refused(send(&adapter, 1));
        assert_eq!((class, detail.as_str()), HELD);
        assert_eq!(class.charge(Cost::from_billionths(123)).billionths(), 0);
        let spent = "the correlation id is spent".to_owned();
        assert_eq!(refused(send(&adapter, 1)), (ModelFault::Invalid, spent));
        assert_eq!(refused(send(&adapter, 2)), full());
        assert_eq!(client.sent().len(), 1);
    }
}

const POLLS: u32 = 10_000_000;

fn seen<T>(mut ready: impl FnMut() -> Option<T>) -> T {
    for _ in 0..POLLS {
        if let Some(seen) = ready() {
            return seen;
        }
        thread::yield_now();
    }
    panic!("nothing came in {POLLS} polls");
}

#[test]
fn a_call_past_the_live_attempts_starts_nothing_until_one_of_them_has_ended() {
    let home = Home::new("live");
    let mut hold = home.hold();
    let script = r#"[ -e open ] || { exec 3< hold; echo >> waiting; read -r line <&3; }
/bin/cat answer"#;
    let (client, _) = home.client(script, 10 * LONG);
    let (adapter, _) = limited(&["region-a"], u64::MAX, Box::new(client));
    let waiting = || fs::read(home.0.join("waiting")).map_or(0, |marks| marks.len());
    let (ended, ends) = mpsc::channel();
    let call = |draw| {
        let (adapter, ended) = (adapter.clone(), ended.clone());
        thread::spawn(move || ended.send((draw, forwarded(&adapter, draw))));
    };
    let next = || seen(|| ends.try_recv().ok());
    for draw in 1..=LIVE_ATTEMPTS {
        call(draw as u128);
        seen(|| {
            assert_eq!(ends.try_recv().ok(), None, "each child waits for the word");
            (waiting() == draw).then_some(())
        });
    }
    assert_eq!((waiting(), home.starts()), (LIVE_ATTEMPTS, LIVE_ATTEMPTS));

    fs::write(home.0.join("open"), "").expect("a later child waits for no word");
    call(101);
    let (draw, outcome) = next();
    assert_eq!(draw, 101);
    let (class, detail) = refused(outcome);
    assert_eq!((class, detail.as_str()), HELD);
    assert_eq!(class.charge(Cost::from_billionths(123)).billionths(), 0);
    assert_eq!(home.starts(), LIVE_ATTEMPTS);

    hold.write_all(b"\n").expect("the hold takes a line");
    assert_eq!(next().1, Ok(()), "one child ends by the case's word");
    call(102);
    assert_eq!(next(), (102, Ok(())));
    assert_eq!(home.starts(), LIVE_ATTEMPTS + 1);

    drop(hold);
    let rest = [(); LIVE_ATTEMPTS - 1].map(|()| next().1);
    assert_eq!(rest, [const { Ok(()) }; LIVE_ATTEMPTS - 1]);
}

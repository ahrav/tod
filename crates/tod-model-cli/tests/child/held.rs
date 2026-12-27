use std::io::Write;
use std::sync::{Arc, mpsc};
use std::{fs, thread};

use tod_core::ports::clock::InMemoryClock;
use tod_core::ports::model_access::ModelFault;
use tod_core::records::{Cost, ModelVersion, Timestamp};
use tod_model_cli::{ChildClient, Client, Ending, Exchange, LIVE_ATTEMPTS};

use crate::budget::{called, forwarded, full, limited, refused};
use crate::home::{Home, LONG};
use crate::support::{ANSWER, Scripted, answered, model};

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

struct Shared(Arc<ChildClient>);

impl Client for Shared {
    fn attempt(&self, region: &str, model: &ModelVersion, body: &[u8]) -> Exchange {
        self.0.attempt(region, model, body)
    }
}

#[test]
fn a_process_that_holds_an_ended_calls_pipes_takes_one_place_until_it_ends() {
    let home = Home::new("holder");
    let mut holder = home.hold();
    fs::rename(home.0.join("hold"), home.0.join("holder")).expect("the holder's own pipe");
    let hold = home.hold();
    let script = r#"if [ -e open ]; then /bin/cat answer; exit; fi
if [ -e waiting ]; then exec 3< hold; echo >> waiting; read -r line <&3; /bin/cat answer; exit; fi
( exec 3< holder; echo >> waiting; read -r line <&3 ) &"#;
    let (client, _) = home.client(script, LONG);
    let clock = Arc::new(InMemoryClock::new(Timestamp::from_millis(1)));
    let client = Arc::new(ChildClient {
        clock: clock.clone(),
        ..client
    });
    let shared = Box::new(Shared(client.clone()));
    let (adapter, _) = limited(&["region-a"], u64::MAX, shared);
    let waiting = || fs::read(home.0.join("waiting")).map_or(0, |marks| marks.len());
    let call = |draw: usize| {
        let adapter = adapter.clone();
        let call = thread::spawn(move || forwarded(&adapter, draw as u128));
        seen(|| {
            assert!(!call.is_finished(), "each call waits for the case");
            (waiting() == draw).then_some(())
        });
        call
    };
    let shown = || format!("{:?}", client.attempts);

    let held = call(1);
    clock.advance(LONG);
    seen(|| held.is_finished().then_some(()));
    let (class, _) = refused(held.join().expect("the call ends at its deadline"));
    assert_eq!(class, ModelFault::Unknown);
    assert_eq!(shown(), "Attempts { in_flight: 0, kept: 1 }");

    let calls: Vec<_> = (2..=LIVE_ATTEMPTS).map(call).collect();
    assert_eq!(shown(), "Attempts { in_flight: 7, kept: 1 }");
    fs::write(home.0.join("open"), "").expect("a later child waits for no word");
    let (class, detail) = refused(forwarded(&adapter, 101));
    assert_eq!((class, detail.as_str()), HELD);
    assert_eq!(class.charge(Cost::from_billionths(123)).billionths(), 0);
    assert_eq!(home.starts(), LIVE_ATTEMPTS);

    holder.write_all(b"\n").expect("the holder takes a line");
    let ending = || client.attempt("region-a", &model(), b"").ending;
    let ended = seen(|| Some(ending()).filter(|ending| *ending != Ending::Held));
    assert_eq!(ended, Ending::Exited(0));
    assert_eq!(home.starts(), LIVE_ATTEMPTS + 1);
    assert_eq!(shown(), "Attempts { in_flight: 7, kept: 0 }");
    assert_eq!(forwarded(&adapter, 102), Ok(()));

    drop(hold);
    for call in calls {
        assert_eq!(call.join().expect("the call returns"), Ok(()));
    }
}

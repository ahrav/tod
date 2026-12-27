use std::io::Write;
use std::sync::{Arc, mpsc};
use std::{fs, thread};

use tod_core::ports::clock::InMemoryClock;
use tod_core::ports::model_access::ModelFault;
use tod_core::records::{Cost, Timestamp};
use tod_model_cli::{ChildClient, Ending, Exchange, LIVE_ATTEMPTS};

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

#[test]
fn a_call_past_the_live_attempts_starts_nothing_until_one_of_them_has_ended() {
    let home = Home::new("live");
    let mut hold = home.hold();
    let script = r#"[ -e open ] || { exec 3< hold; echo >> waiting; read -r line <&3; }
/bin/cat answer"#;
    let (client, _) = home.client(script, LONG);
    let client = ChildClient {
        clock: Arc::new(InMemoryClock::new(Timestamp::from_millis(1))),
        ..client
    };
    let (adapter, _) = limited(&["region-a"], u64::MAX, Box::new(client));
    let waiting = || fs::read(home.0.join("waiting")).map_or(0, |marks| marks.len());
    let (ended, ends) = mpsc::channel();
    let mut calls = Vec::new();
    for draw in 1..=LIVE_ATTEMPTS {
        let (adapter, ended) = (adapter.clone(), ended.clone());
        let call = move || ended.send(forwarded(&adapter, draw as u128));
        calls.push(thread::spawn(call));
        while waiting() < draw && !calls[draw - 1].is_finished() {
            thread::yield_now();
        }
    }
    assert_eq!((waiting(), home.starts()), (LIVE_ATTEMPTS, LIVE_ATTEMPTS));

    fs::write(home.0.join("open"), "").expect("a later child waits for no word");
    let (class, detail) = refused(forwarded(&adapter, 101));
    assert_eq!((class, detail.as_str()), HELD);
    assert_eq!(class.charge(Cost::from_billionths(123)).billionths(), 0);
    assert_eq!(home.starts(), LIVE_ATTEMPTS);

    hold.write_all(b"\n").expect("the hold takes a line");
    assert_eq!(ends.recv(), Ok(Ok(())), "one child ends by the case's word");
    assert_eq!(forwarded(&adapter, 102), Ok(()));
    assert_eq!(home.starts(), LIVE_ATTEMPTS + 1);

    drop(hold);
    for call in calls {
        let sent = call.join().expect("a call returns");
        sent.expect("the case still receives");
    }
    assert_eq!(
        ends.try_iter().collect::<Vec<_>>(),
        [const { Ok(()) }; LIVE_ATTEMPTS - 1]
    );
}

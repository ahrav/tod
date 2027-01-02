use std::num::NonZeroU64;
use std::sync::{Arc, Barrier, Mutex};
use std::thread;

use tod_core::ports::clock::InMemoryClock;
use tod_core::ports::model_access::{ModelAccess, ModelError, ModelFault, ModelRequest};
use tod_core::records::{Cost, InstructionVersion, Timestamp};
use tod_model_cli::{Client, Ending, Exchange, ModelCli, Values};

use crate::home::{Home, LONG};
use crate::support::{ANSWER, LIMIT, REGIONS, Scripted, answered, forward, id, model, values};

const WINDOW: u64 = 1_000;
const EMPTY: &str = r#"{"anthropic_version":"bedrock-2023-05-31","max_tokens":16,"messages":[]}"#;
/// A body or a prompt of 76 bytes, a framing of 8 and a limit of 16 make a call of 100 units.
const LEN: usize = 76;
pub const FRAMING: u64 = 8;

pub fn limited(
    regions: &[&str],
    budget: u64,
    client: Box<dyn Client>,
) -> (Arc<ModelCli>, Arc<InMemoryClock>) {
    let values = Values {
        framing: FRAMING,
        budget,
        window_ms: NonZeroU64::new(WINDOW).expect("a window"),
        ..values(regions)
    };
    let clock = Arc::new(InMemoryClock::new(Timestamp::from_millis(5)));
    let adapter = ModelCli::new(values, client, clock.clone());
    (Arc::new(adapter), clock)
}

fn sized(adapter: &ModelCli, draw: u128, len: usize) -> Result<(), ModelError> {
    let body = format!("{EMPTY:<len$}");
    forward(adapter, draw, body.as_bytes()).map(drop)
}

pub fn forwarded(adapter: &ModelCli, draw: u128) -> Result<(), ModelError> {
    sized(adapter, draw, LEN)
}

fn prompted(adapter: &ModelCli, draw: u128, byte: u8) -> Result<(), ModelError> {
    let request = ModelRequest {
        prompt: &[byte; LEN],
        breakpoints: &[],
        model: &model(),
        instructions: &InstructionVersion::new("instructions-1").expect("a valid label"),
        max_output: LIMIT,
    };
    adapter.call(id(draw), &request).map(drop)
}

pub fn called(adapter: &ModelCli, draw: u128) -> Result<(), ModelError> {
    prompted(adapter, draw, b'p')
}

pub fn refused(outcome: Result<(), ModelError>) -> (ModelFault, String) {
    let error = outcome.expect_err("no answer");
    (error.fault(), error.detail().to_owned())
}

pub fn full() -> (ModelFault, String) {
    let detail = "no region has room for the call";
    (ModelFault::Overloaded, detail.to_owned())
}

fn regions(client: &Scripted) -> Vec<String> {
    client.sent().into_iter().map(|sent| sent.region).collect()
}

#[test]
fn concurrent_calls_leave_each_region_within_its_budget_in_each_window() {
    let client = Scripted::new();
    let (adapter, clock) = limited(&REGIONS, 799, Box::new(client.clone()));
    let released = |first: u128, calls: usize| {
        let barrier = Barrier::new(calls);
        let one = |draw: u128| {
            barrier.wait();
            let send = if draw.is_multiple_of(2) {
                called
            } else {
                forwarded
            };
            send(&adapter, draw)
        };
        let outcomes: Vec<_> = thread::scope(|scope| {
            let draws = (first..).take(calls);
            let threads: Vec<_> = draws.map(|draw| scope.spawn(move || one(draw))).collect();
            let ended = threads.into_iter().map(|thread| thread.join());
            ended
                .map(|outcome| outcome.expect("a call returns"))
                .collect()
        });
        let (answers, refusals): (Vec<_>, Vec<_>) = outcomes.into_iter().partition(Result::is_ok);
        let refusals = refusals.into_iter().map(refused);
        (
            answers.len(),
            refusals.filter(|refusal| *refusal == full()).count(),
        )
    };
    let exchanges = || {
        let sent = regions(&client);
        REGIONS.map(|region| sent.iter().filter(|sent| *sent == region).count())
    };
    assert_eq!(released(0, 40), (14, 26));
    assert_eq!(exchanges(), [7, 7]);
    clock.advance(WINDOW - 1);
    assert_eq!(released(100, 8), (0, 8));
    clock.advance(1);
    assert_eq!(released(200, 40), (14, 26));
    assert_eq!(exchanges(), [14, 14]);
}

#[test]
fn a_call_goes_to_the_region_with_the_most_room_and_each_record_leaves_at_its_own_time() {
    let client = Scripted::new();
    let (adapter, clock) = limited(&REGIONS, 299, Box::new(client.clone()));
    let mut draws = 1..;
    let mut call = || forwarded(&adapter, draws.next().expect("a draw"));
    assert_eq!(call(), Ok(()));
    clock.advance(400);
    assert_eq!([call(), call(), call()], [Ok(()), Ok(()), Ok(())]);
    assert_eq!(refused(call()), full());
    clock.advance(600);
    assert_eq!(call(), Ok(()));
    assert_eq!(refused(call()), full());
    clock.advance(400);
    assert_eq!(call(), Ok(()));
    let [a, b] = REGIONS;
    assert_eq!(regions(&client), [a, b, a, b, a, b]);
}

#[test]
fn a_call_is_recorded_ahead_of_its_send_and_a_call_without_room_starts_no_child() {
    let client = Scripted::new();
    let (adapter, _) = limited(&REGIONS, 100, Box::new(client.clone()));
    let seen = Arc::new(Mutex::new(None));
    let (inner, kept) = (Arc::downgrade(&adapter), seen.clone());
    client.during_next(Box::new(move || {
        let adapter = inner.upgrade().expect("the adapter stands");
        let outcomes = [forwarded(&adapter, 2), forwarded(&adapter, 3)];
        *kept.lock().unwrap() = Some(outcomes);
    }));
    assert_eq!(forwarded(&adapter, 1), Ok(()));
    let [second, third] = seen
        .lock()
        .unwrap()
        .take()
        .expect("two calls inside the first");
    assert_eq!((second, refused(third)), (Ok(()), full()));
    assert_eq!(regions(&client), REGIONS);
    let spent = "the correlation id is spent".to_owned();
    assert_eq!(
        refused(forwarded(&adapter, 3)),
        (ModelFault::Invalid, spent)
    );

    let home = Home::new("room");
    let (client, _) = home.client("/bin/cat answer", LONG);
    let (adapter, _) = limited(&REGIONS, 100, Box::new(client));
    assert_eq!(
        [forwarded(&adapter, 1), called(&adapter, 2)],
        [Ok(()), Ok(())]
    );
    assert_eq!(refused(forwarded(&adapter, 3)), full());
    assert_eq!(home.starts(), 2);
}

#[test]
fn a_region_named_twice_has_one_budget_also_at_the_clocks_greatest_reading() {
    let client = Scripted::new();
    let (adapter, clock) = limited(&["region-a", "region-a"], 100, Box::new(client.clone()));
    clock.set(Timestamp::from_millis(u64::MAX));
    assert_eq!(forwarded(&adapter, 1), Ok(()));
    assert_eq!(refused(forwarded(&adapter, 2)), full());
    assert_eq!(client.sent().len(), 1);
}

#[test]
fn a_call_above_a_regions_whole_budget_is_invalid_and_one_at_it_is_sent() {
    let above = "the call is above a region's whole budget".to_owned();
    for send in [forwarded, called] {
        let client = Scripted::new();
        let (adapter, _) = limited(&REGIONS, 99, Box::new(client.clone()));
        assert_eq!(
            refused(send(&adapter, 1)),
            (ModelFault::Invalid, above.clone())
        );
        assert_eq!(client.sent(), []);
        let (adapter, _) = limited(&REGIONS, 100, Box::new(client.clone()));
        assert_eq!(send(&adapter, 1), Ok(()));
        assert_eq!(client.sent().len(), 1);
    }

    let above = (ModelFault::Invalid, above);
    let client = Scripted::new();
    let (adapter, _) = limited(&["region-a"], 199, Box::new(client.clone()));
    assert_eq!(refused(sized(&adapter, 1, LEN + 100)), above);
    assert_eq!(forwarded(&adapter, 2), Ok(()));
    assert_eq!(refused(sized(&adapter, 3, LEN + 100)), above);
    assert_eq!(client.sent().len(), 1);
    assert_eq!(sized(&adapter, 4, LEN - 1), Ok(()));
    assert_eq!(client.sent().len(), 2);
}

#[test]
fn refused_bodies_and_spent_ids_take_no_room() {
    let home = Home::new("refused");
    let (client, _) = home.client("/bin/cat answer", LONG);
    let (adapter, _) = limited(&["region-a"], 700, Box::new(client));
    let streamed = EMPTY.replace("[]", r#"[],"stream":true"#);
    for draw in 1..=5 {
        let refusal = forward(&adapter, draw, streamed.as_bytes()).map(drop);
        assert_eq!(refused(refusal).0, ModelFault::Invalid);
        assert_eq!(refused(forwarded(&adapter, draw)).0, ModelFault::Invalid);
        assert_eq!(refused(called(&adapter, draw)).0, ModelFault::Invalid);
        let outside = prompted(&adapter, 100 + draw, 0xff);
        assert_eq!(refused(outside).0, ModelFault::Invalid);
    }
    assert_eq!(home.starts(), 0);
    for draw in 11..=17 {
        assert_eq!(forwarded(&adapter, draw), Ok(()));
    }
    assert_eq!(refused(forwarded(&adapter, 18)), full());
    assert_eq!(home.starts(), 7);
}

#[test]
fn room_is_counted_in_units_and_a_failed_call_keeps_its_record() {
    let client = Scripted::new();
    let (adapter, _) = limited(&REGIONS, 399, Box::new(client.clone()));
    assert_eq!(sized(&adapter, 1, LEN + 100), Ok(()));
    for draw in 2..=5 {
        assert_eq!(forwarded(&adapter, draw), Ok(()));
    }
    assert_eq!(refused(forwarded(&adapter, 6)), full());
    let [a, b] = REGIONS;
    assert_eq!(regions(&client), [a, b, b, a, b]);

    let throttled = r#"{"Code":"ThrottlingException","Message":"m"}"#;
    for (ending, class) in [
        (Ending::NotStarted, ModelFault::Invalid),
        (Ending::Exited(254), ModelFault::Throttled),
    ] {
        client.ends(Exchange {
            ending,
            output: Vec::new(),
            error: Some(throttled.into()),
        });
        let (adapter, _) = limited(&[a], 100, Box::new(client.clone()));
        assert_eq!(refused(forwarded(&adapter, 1)).0, class);
        assert_eq!(refused(forwarded(&adapter, 2)), full());
    }
}

#[test]
fn units_and_room_do_not_wrap_at_the_greatest_count() {
    let client = Scripted::new();
    let over = |framing: u64, budget: u64| {
        let values = Values {
            framing,
            budget,
            window_ms: NonZeroU64::new(WINDOW).expect("a window"),
            ..values(&["region-a"])
        };
        let clock = Arc::new(InMemoryClock::new(Timestamp::from_millis(5)));
        ModelCli::new(values, Box::new(client.clone()), clock)
    };
    let above = "the call is above a region's whole budget".to_owned();
    let adapter = over(u64::MAX, u64::MAX - 1);
    for (send, draw) in [forwarded, called].into_iter().zip(1..) {
        assert_eq!(
            refused(send(&adapter, draw)),
            (ModelFault::Invalid, above.clone())
        );
    }
    assert_eq!(client.sent(), []);
    let adapter = over(1 << 63, u64::MAX);
    assert_eq!(forwarded(&adapter, 1), Ok(()));
    assert_eq!(refused(called(&adapter, 2)), full());
    assert_eq!(client.sent().len(), 1);
    let adapter = over(u64::MAX, u64::MAX);
    for (send, draw) in [forwarded, called].into_iter().zip(1..) {
        assert_eq!(
            refused(send(&adapter, draw)),
            (ModelFault::Invalid, above.clone())
        );
    }
    assert_eq!(client.sent().len(), 1);
    let adapter = over(u64::MAX - LEN as u64 - u64::from(LIMIT), u64::MAX);
    assert_eq!(called(&adapter, 1), Ok(()));
    assert_eq!(client.sent().len(), 2);
}

#[test]
fn an_overflow_in_either_addition_is_invalid_and_takes_no_room() {
    let client = Scripted::new();
    let values = Values {
        framing: u64::MAX - LEN as u64 - u64::from(LIMIT),
        budget: u64::MAX,
        window_ms: NonZeroU64::new(WINDOW).expect("a window"),
        ..values(&["region-a"])
    };
    let clock = Arc::new(InMemoryClock::new(Timestamp::from_millis(5)));
    let adapter = ModelCli::new(values, Box::new(client.clone()), clock);
    let above = "the call is above a region's whole budget".to_owned();
    let above = (ModelFault::Invalid, above);
    let no_output = ModelRequest {
        prompt: &[b'p'; LEN + 17],
        breakpoints: &[],
        model: &model(),
        instructions: &InstructionVersion::new("instructions-1").expect("a valid label"),
        max_output: 0,
    };
    let first = adapter.call(id(1), &no_output).map(drop);
    assert_eq!(refused(first), above, "the length and the framing");
    let second = sized(&adapter, 2, LEN + 1);
    assert_eq!(refused(second), above, "their sum and the output limit");
    assert_eq!(refused(adapter.room(LEN as u64 + 17, 0)), above);
    assert_eq!(refused(adapter.room(LEN as u64 + 1, LIMIT)), above);
    assert_eq!(client.sent(), []);
    assert_eq!(forwarded(&adapter, 3), Ok(()), "the whole budget is free");
    assert_eq!(refused(forwarded(&adapter, 4)), full());
    assert_eq!(client.sent().len(), 1);
}

#[test]
fn a_call_whose_second_pass_fails_keeps_its_quotes_units_until_the_window_has_passed() {
    let textless = ANSWER.replace(r#", "text": "ok""#, "");
    assert_ne!(textless, ANSWER);
    let client = Scripted::new();
    client.ends(answered(&textless));
    let (adapter, clock) = limited(&["region-a"], 199, Box::new(client.clone()));
    let during = Arc::new(Mutex::new(None));
    let (inner, kept) = (Arc::downgrade(&adapter), during.clone());
    client.during_next(Box::new(move || {
        let adapter = inner.upgrade().expect("the adapter stands");
        *kept.lock().unwrap() = Some(forwarded(&adapter, 2));
    }));
    let (class, _) = refused(called(&adapter, 1));
    assert_eq!(class, ModelFault::Unknown);
    let hold = adapter.quote(&model(), LEN as u64, LIMIT);
    assert_eq!(hold, Cost::from_billionths(15_000 * 84 + 75_000 * 16));
    assert_eq!(class.charge(hold), hold);
    let during = during.lock().unwrap().take();
    assert_eq!(refused(during.expect("a call inside the first")), full());
    assert_eq!(refused(forwarded(&adapter, 3)), full());
    let first_pass = sized(&adapter, 4, LEN - 1);
    assert_eq!(first_pass, Ok(()), "99 units have room beside 100");
    clock.advance(WINDOW - 1);
    assert_eq!(refused(forwarded(&adapter, 5)), full());
    clock.advance(1);
    assert_eq!(forwarded(&adapter, 6), Ok(()));
}

#[test]
fn ten_looks_record_no_call_and_answer_as_the_budget_would() {
    let client = Scripted::new();
    let (adapter, clock) = limited(&REGIONS, 100, Box::new(client.clone()));
    let look = |len: usize| adapter.room(len as u64, LIMIT).map_err(|e| e.fault());
    let looks = |len| [(); 10].map(|()| look(len));
    assert_eq!(looks(LEN), [Ok(()); 10]);
    assert_eq!(forwarded(&adapter, 1), Ok(()));
    assert_eq!(looks(LEN), [Ok(()); 10], "one region is free");
    assert_eq!(forwarded(&adapter, 2), Ok(()), "the looks took no room");
    assert_eq!(looks(LEN), [Err(ModelFault::Overloaded); 10]);
    assert_eq!(looks(LEN + 1), [Err(ModelFault::Invalid); 10]);
    assert_eq!(refused(sized(&adapter, 3, LEN + 1)).0, ModelFault::Invalid);
    clock.advance(WINDOW - 1);
    assert_eq!(look(LEN), Err(ModelFault::Overloaded));
    clock.advance(1);
    assert_eq!(look(LEN), Ok(()));
    assert_eq!(client.sent().len(), 2);
}

/// A look finds the room of either region and adds no two regions' room together.
#[test]
fn a_look_judges_each_region_alone() {
    let (adapter, clock) = limited(&REGIONS, 150, Box::new(Scripted::new()));
    assert_eq!(forwarded(&adapter, 1), Ok(()));
    clock.advance(1);
    assert_eq!(forwarded(&adapter, 2), Ok(()));
    assert_eq!(refused(adapter.room(LEN as u64, LIMIT)), full());
    clock.advance(WINDOW - 1);
    assert_eq!(adapter.room(LEN as u64, LIMIT), Ok(()));
}

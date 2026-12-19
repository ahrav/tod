use std::sync::Arc;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::Duration;

use model_wire::broken::{FLAWS, Flaw, Sentence};
use model_wire::further::{CASES, Case, Event, Harness, SIDES, Verdict};
use model_wire::rig;
use tod_core::ports::model_access::{
    AnswerShape, InMemoryModelAccess, ModelError, ModelFault, StopReason,
};

fn cases() -> Vec<(&'static str, Case)> {
    CASES.into_iter().chain(SIDES).collect()
}

#[test]
fn the_wire_adapter_passes_each_case() {
    for (run, (name, case)) in (1..).zip(cases()) {
        for round in 0..3 {
            let verdict = rig::judge(&rig::sound(), case, run * 10 + round);
            assert_eq!(verdict, Ok(()), "{name}, round {round}");
        }
    }
}

fn over_the_stand_in(case: Case, run: u64) -> (Verdict, bool) {
    let stand_in = Arc::new(InMemoryModelAccess::new(11));
    let unplayed = AtomicBool::new(false);
    let fail = |class| stand_in.fail_next(ModelError::new(class, "scripted"));
    let shape = |shape| stand_in.shape_next(shape);
    let arm = |event: Event| match event {
        Event::Plain => stand_in.on_call(Box::new(|| {})),
        Event::RateLimited => fail(ModelFault::Throttled),
        Event::Capacity => fail(ModelFault::Overloaded),
        Event::TooLong => fail(ModelFault::TooLong),
        Event::ServerFailed => fail(ModelFault::Server),
        Event::NoReply => fail(ModelFault::Unknown),
        Event::Rejected => fail(ModelFault::Invalid),
        Event::Denied => fail(ModelFault::Unauthorized),
        Event::Refuses => shape(AnswerShape {
            stop: Some(StopReason::Refused),
            ..AnswerShape::default()
        }),
        Event::Fills => shape(AnswerShape {
            stop: Some(StopReason::OutputLimit),
            ..AnswerShape::default()
        }),
        Event::ServedBy(model) => shape(AnswerShape {
            served_by: Some(rig::model(model)),
            ..AnswerShape::default()
        }),
        Event::Late(millis) => stand_in.on_call(Box::new(move || {
            std::thread::sleep(Duration::from_millis(millis));
        })),
        Event::OddStop | Event::Overrun | Event::Closed => unplayed.store(true, Ordering::SeqCst),
    };
    let (cheap, dear, rules) = (rig::model("small"), rig::model("large"), rig::rules());
    let harness = Harness {
        model: &*stand_in,
        arm: &arm,
        sends: &|| stand_in.calls().len(),
        billed: &|| 0,
        roles: None,
        unit: 1,
        cheap: &cheap,
        stand_in: "medium",
        dear: &dear,
        rules: &rules,
        run,
    };
    let verdict = case(&harness);
    (verdict, unplayed.load(Ordering::SeqCst))
}

#[test]
fn the_cases_over_the_in_memory_adapter() {
    for (run, (name, case)) in (1..).zip(cases()) {
        let row = match name.as_bytes()[0] {
            b'E' => "cannot be played: the stand-in has no provider's bill".to_owned(),
            b'G' => "cannot be played: the stand-in encodes no role".to_owned(),
            _ => match over_the_stand_in(case, run) {
                (_, true) => "cannot be played: the stand-in has no such script".to_owned(),
                (Ok(()), false) => "passes".to_owned(),
                (Err(text), false) => format!("fails: {text}"),
            },
        };
        println!("in-memory\t{name}\t{row}");
    }
}

#[test]
fn the_cases_over_each_variant() {
    let next = AtomicUsize::new(0);
    let rows = Mutex::new(Vec::new());
    std::thread::scope(|scope| {
        for _ in 0..4 {
            scope.spawn(|| {
                loop {
                    let at = next.fetch_add(1, Ordering::SeqCst);
                    let Some(&(flaw, sentence)) = FLAWS.get(at) else {
                        break;
                    };
                    let reds = reds_of(flaw, at as u64);
                    rows.lock().unwrap().push((at, flaw, sentence, reds));
                }
            });
        }
    });
    let mut rows = rows.into_inner().unwrap();
    rows.sort_by_key(|row| row.0);
    let mut dark = Vec::new();
    for (_, flaw, sentence, reds) in &rows {
        let letters: Vec<&str> = reds.iter().map(|(name, _)| &name[..1]).collect();
        println!("{sentence:?}\t{flaw:?}\tred in {}", letters.join(" "));
        for (name, text) in reds {
            println!("\t{name}: {text}");
        }
        let stated = reds.iter().any(|(name, _)| name.as_bytes()[0] <= b'L');
        if *sentence != Sentence::Guess && !stated {
            dark.push(*flaw);
        }
    }
    println!("stated variants that pass the twelve cases: {dark:?}");
}

fn reds_of(flaw: Flaw, at: u64) -> Vec<(&'static str, String)> {
    let mut reds = Vec::new();
    for (n, (name, case)) in (1..).zip(cases()) {
        let verdict = rig::judge(&rig::broken(flaw), case, 1_000 + at * 100 + n);
        if let Err(text) = verdict {
            reds.push((name, text));
        }
    }
    reds
}

#[cfg(billed_cost)]
#[test]
fn a_bill_above_the_quote_is_reported_whole_over_the_adapter_and_each_variant() {
    use model_wire::further::RULED;
    let [(name, case)] = RULED;
    for round in 0..3 {
        let verdict = rig::judge(&rig::sound(), case, 900 + round);
        assert_eq!(verdict, Ok(()), "{name}, round {round}");
    }
    let mut reds = Vec::new();
    for (at, &(flaw, sentence)) in (0..).zip(FLAWS.iter()) {
        if let Err(text) = rig::judge(&rig::broken(flaw), case, 2_000 + at) {
            println!("{sentence:?}\t{flaw:?}\tred in R\t{text}");
            reds.push(flaw);
        }
    }
    println!("variants red in R: {reds:?}");
    assert!(reds.contains(&Flaw::OverBillIsAnAnswerCutToTheQuote));
    assert!(!reds.contains(&Flaw::PassesABillAboveTheQuote));
}

//! Seeded sequences compare `SourceConnector` with the port's scripted connector, answer by answer.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use connector_wire::connector::SourceConnector;
use connector_wire::flaw::Flaw;
use connector_wire::source::{Mode, Source};
use tod_core::ports::connector::{
    Answer, Connector, Cover, Fault, InMemoryConnector, Read, Window,
};
use tod_core::records::{ConnectorName, Locator, Timestamp};

const NAMES: [&str; 6] = ["r", "r1", "r10", "R1", "dir/", "never"];
const SEQUENCES: u64 = 2_000;
const STEPS: usize = 14;

struct Draw(u64);

impl Draw {
    fn next(&mut self, below: u64) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (self.0 >> 33) % below
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Class {
    Same,
    NeverHeldRevision,
    NeverHeldCover,
    CutWithNoWindow,
    Other,
}

fn count(answer: &Answer) -> Option<u64> {
    let text = answer.revision()?.as_str();
    let digits = text.rsplit(['@', 'w']).next()?;
    digits.parse().ok()
}

fn class(read: &Read, fault: Option<Fault>, held: bool, ours: &Answer, theirs: &Answer) -> Class {
    let shape = |answer: &Answer| {
        (
            answer.reference().clone(),
            answer.observed(),
            answer.cover(),
            answer.window(),
        )
    };
    let same = shape(ours) == shape(theirs)
        && ours.content() == theirs.content()
        && count(ours) == count(theirs);
    if same {
        Class::Same
    } else if !held && shape(ours) == shape(theirs) && ours.content() == theirs.content() {
        Class::NeverHeldRevision
    } else if !held {
        Class::NeverHeldCover
    } else if fault == Some(Fault::InPart) && read.window.is_none() {
        let cover = Cover::Part(tod_core::ports::connector::Freshness::Unstated);
        let agreed = ours.cover() == cover && shape(ours) == shape(theirs);
        if agreed && count(ours) == count(theirs) {
            Class::CutWithNoWindow
        } else {
            Class::Other
        }
    } else {
        Class::Other
    }
}

fn play(seed: u64, flaw: Option<Flaw>) -> BTreeMap<Class, u64> {
    let mut tally = BTreeMap::new();
    let mut draw = Draw(seed);
    let at = Timestamp::from_millis;
    for _ in 0..SEQUENCES {
        let name = ConnectorName::new("scripted").expect("a label");
        let scripted = InMemoryConnector::new(name);
        let (source, clock) = (Arc::new(Source::default()), Arc::new(AtomicU64::new(0)));
        let ours = SourceConnector::new(source.clone(), clock.clone(), flaw);
        let mut held = [false; NAMES.len()];
        let mut fault = None;
        for _ in 0..STEPS {
            let place = draw.next(NAMES.len() as u64) as usize;
            let resource = Locator::new(NAMES[place]).expect("a short locator");
            match draw.next(10) {
                0..=3 if place < NAMES.len() - 1 => {
                    let time = draw.next(400) * if draw.next(8) == 0 { 1_000 } else { 1 };
                    let long = if draw.next(40) == 0 {
                        5_000
                    } else {
                        1 + draw.next(6)
                    };
                    let bytes = vec![b'a' + draw.next(26) as u8; long as usize];
                    scripted.hold(resource, at(time), bytes.clone());
                    source.write(NAMES[place], time, bytes);
                    held[place] = true;
                }
                4 => {
                    let time = draw.next(1 << 20) << (draw.next(3) * 12);
                    scripted.set_clock(at(time));
                    clock.store(time, Ordering::SeqCst);
                }
                5 => {
                    let (laid, mode) = match draw.next(4) {
                        0 => (Fault::Denied, Mode::Refuses),
                        1 => (Fault::Down, Mode::Down),
                        2 => (Fault::InPart, Mode::Cut),
                        _ => (Fault::Lag, Mode::Lagging),
                    };
                    scripted.fail(laid);
                    source.set(mode);
                    fault = Some(laid);
                }
                _ => {
                    let window = (draw.next(3) > 0).then(|| {
                        let scale = if draw.next(6) == 0 { 1_000 } else { 1 };
                        let from = draw.next(300) * scale;
                        let to = from + (1 + draw.next(200)) * scale;
                        Window::new(at(from), at(to)).expect("from lies before to")
                    });
                    let read = Read { resource, window };
                    let (mine, theirs) = (ours.read(&read), scripted.read(&read));
                    let class = class(&read, fault, held[place], &mine, &theirs);
                    *tally.entry(class).or_insert(0) += 1;
                }
            }
        }
    }
    tally
}

#[test]
fn the_connector_differs_from_the_scripted_one_at_a_resource_never_held_and_at_a_cut_with_no_window()
 {
    let mut whole = BTreeMap::new();
    for seed in 1..=5 {
        for (class, count) in play(seed, None) {
            *whole.entry(class).or_insert(0) += count;
        }
    }
    eprintln!("the right connector over five seeds: {whole:?}");
    assert_eq!(whole.get(&Class::Other), None);
}

#[test]
fn the_seeded_comparison_shows_twenty_five_of_twenty_eight_flaws() {
    let mut hidden = Vec::new();
    for flaw in Flaw::ALL {
        let tally = play(1, Some(flaw));
        let other = tally.get(&Class::Other).copied().unwrap_or(0);
        eprintln!("compare {flaw:?}: {other} answers of another class, {tally:?}");
        if other == 0 {
            hidden.push(flaw);
        }
    }
    let unseen = [
        Flaw::ReadsTwice,
        Flaw::GarbledReadsAsEmpty,
        Flaw::PartAndLagStatesPartAlone,
    ];
    assert_eq!(hidden, unseen);
}

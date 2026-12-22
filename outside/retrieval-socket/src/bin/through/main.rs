mod told;

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Instant;

use retrieval_port::seeded::{Draws, SOURCES, Step, principals, step};
use retrieval_socket::control::RESET;
use retrieval_socket::desk::{Desk, list, wall};
use retrieval_socket::hooked::Hooked;
use retrieval_socket::link::{Mend, Sending, Wait};
use retrieval_socket::relay::{
    CUT_DOWN, CUT_UP, DELAY_DOWN, DELAY_UP, LOSE_DOWN, LOSE_UP, SPLIT_DOWN, SPLIT_UP, SWAP_DOWN,
    TRICKLE_DOWN, TWICE_DOWN, TWICE_UP,
};
use retrieval_socket::remote::Hand;
use retrieval_socket::scene::{Scene, query};
use tod_core::ports::retrieval::{InMemoryRetrieval, Retrieval, Revision, SourceName, Staging};
use tod_kernel::Retriever;

use crate::told::{Labels, class, heard};

const SLOTS: usize = 4;

const FAULTS: [(u8, &str); 12] = [
    (DELAY_UP, "a request delayed"),
    (DELAY_DOWN, "a reply delayed"),
    (SPLIT_UP, "a request in two pieces"),
    (SPLIT_DOWN, "a reply in two pieces"),
    (TRICKLE_DOWN, "a reply byte by byte"),
    (CUT_UP, "a request cut"),
    (CUT_DOWN, "a reply cut"),
    (LOSE_UP, "a request lost"),
    (LOSE_DOWN, "a reply lost"),
    (TWICE_UP, "a request twice"),
    (TWICE_DOWN, "a reply twice"),
    (SWAP_DOWN, "a reply behind the next"),
];
const PLACES: [&str; 4] = ["Bind", "Find", "first Read", "second Read"];

fn value(kind: u8, wire: &mut Draws) -> u64 {
    match kind {
        DELAY_UP | DELAY_DOWN => 1 + wire.below(20) as u64,
        SPLIT_UP | SPLIT_DOWN => (1 + wire.below(30) as u64) | (wire.below(5) as u64) << 16,
        CUT_UP | CUT_DOWN => 1 + wire.below(30) as u64,
        TRICKLE_DOWN => 50,
        _ => 0,
    }
}

fn met(words: &[&'static str]) -> String {
    let mut kinds = words.to_vec();
    kinds.sort_unstable();
    kinds.dedup();
    if kinds.is_empty() {
        return "no Read".to_owned();
    }
    kinds.join(" + ")
}

fn lay(provider: &InMemoryRetrieval, staging: &Staging) -> Option<Revision> {
    match staging {
        Staging::Record(entry) => return Some(provider.record(entry.clone())),
        Staging::Delete(workspace, source, key) => {
            provider.delete(*workspace, source.clone(), key.clone());
        }
        Staging::Hide(identity, source, key) => {
            provider.hide(*identity, source.clone(), key.clone());
        }
        Staging::TakeSource(identity, source) => provider.take_source(*identity, source.clone()),
        Staging::Available(up) => provider.set_available(*up),
        Staging::Restart => provider.restart(),
        Staging::Fault(workspace, source, fault) => {
            provider.fault(*workspace, source.clone(), *fault);
        }
        Staging::ClearFaults => provider.clear_faults(),
        Staging::HoldReply => {}
    }
    None
}

fn main() {
    let mut args = std::env::args().skip(1);
    let base = PathBuf::from(args.next().expect("a directory for the run"));
    let mut number = |default: u64| args.next().and_then(|n| n.parse().ok()).unwrap_or(default);
    let (seed, sequences, steps, deadline) = (number(1), number(1_000), number(30), number(1_000));
    let (inside, first) = (number(0) == 1, number(0) == 1);
    let relayed = number(0) == 1;
    let faults = number(0) as usize;
    let listing = number(0) == 1;
    assert!(relayed || faults == 0, "a fault is laid in the relay");
    let mut wired: BTreeMap<String, (u64, String)> = BTreeMap::new();
    let mut faulted = 0_u64;
    let people = principals();
    let program = std::env::current_exe().expect("the program's path");
    let program = program.with_file_name("provider");
    std::fs::create_dir_all(&base).expect("the run's directory");
    let mut scene = if relayed {
        Scene::relayed(
            &program,
            &base,
            &people,
            Mend::Fresh,
            None,
            Sending::ByDeadline,
        )
    } else {
        Scene::new(
            &program,
            &base,
            &people,
            Arc::new(wall),
            Wait::Clock,
            Mend::Fresh,
        )
    };
    let mut by_call: [BTreeMap<String, u64>; 2] = Default::default();
    let mut by_read: [BTreeMap<&'static str, u64>; 2] = Default::default();
    let mut sides: BTreeMap<(String, String), u64> = BTreeMap::new();
    let mut second = Desk::new(None, &people, 8);
    let mut classes: BTreeMap<String, (u64, String)> = BTreeMap::new();
    let (mut calls, mut own, mut other, mut longest) = (0_u64, 0_u128, 0_u128, 0_u128);
    let (mut hooked, mut uneven, mut fired) = (0_u64, 0_u64, 0_u64);
    for sequence in 0..sequences {
        let mut draws = Draws(seed << 32 | sequence);
        let mut inner = Draws(!(seed << 32 | sequence));
        let mut wire = Draws((seed << 32 | sequence).rotate_left(17) ^ 0x5eed);
        scene.remote.set(RESET, 0);
        let scripted = Arc::new(InMemoryRetrieval::default());
        let theirs_hook = Arc::new(Hooked::new(scripted.clone() as Arc<dyn Retrieval>));
        let retriever = Retriever::new(Some(theirs_hook.clone() as Arc<dyn Retrieval>), list());
        retriever.enable();
        let (mut mine, mut theirs) = (Labels::new(), Labels::new());
        let (mut opened, mut place) = (0, 0);
        while place < steps {
            let drawn = step(&mut draws, SLOTS);
            let opening = opened < 6;
            match &drawn {
                Step::Stage(staging) if !opening || matches!(staging, Staging::Record(_)) => {
                    let (made, told) = (scene.remote.lay(staging), lay(&scripted, staging));
                    if let Staging::Record(entry) = staging {
                        let key = (entry.workspace, entry.source.clone(), entry.key.clone());
                        mine.entry(key.clone()).or_default().extend(made);
                        theirs.entry(key).or_default().extend(told);
                        opened += 1;
                    }
                }
                Step::Find {
                    slot,
                    query: text,
                    sources,
                    limit,
                    ..
                } if !opening => {
                    let seat = slot % people.len();
                    let mut names: Vec<&str> = sources.iter().map(SourceName::as_str).collect();
                    names.sort_unstable();
                    names.dedup();
                    if names.is_empty() {
                        names = SOURCES.to_vec();
                    }
                    let asked = query(text.as_str(), limit.get(), deadline, &names);
                    let staged = (inside && inner.below(2) == 0).then(|| {
                        let staging = loop {
                            if let Step::Stage(staging) = step(&mut inner, SLOTS) {
                                break staging;
                            }
                        };
                        let offset = inner.below(3);
                        (if first { 0 } else { offset }, staging)
                    });
                    let laid = [Arc::new(Mutex::new(None)), Arc::new(Mutex::new(None))];
                    if let Some((offset, staging)) = &staged {
                        let (dir, staging, kept) = (base.clone(), staging.clone(), laid[0].clone());
                        let (provider, again, told) =
                            (scripted.clone(), staging.clone(), laid[1].clone());
                        scene.hook.ahead(*offset, move || {
                            let made = Hand::open(&dir).lay(&staging);
                            *kept.lock().unwrap_or_else(PoisonError::into_inner) = Some(made);
                        });
                        theirs_hook.ahead(*offset, move || {
                            let made = lay(&provider, &again);
                            *told.lock().unwrap_or_else(PoisonError::into_inner) = Some(made);
                        });
                    }
                    let laid_fault = (faults > 0 && wire.below(faults) == 0).then(|| {
                        let (kind, name) = *wire.pick(&FAULTS);
                        let (ahead, value) = (wire.below(PLACES.len()), value(kind, &mut wire));
                        let relay = scene.relay.as_ref().expect("a relayed scene");
                        (0..ahead).for_each(|_| relay.arm(0, 0, 0));
                        relay.arm(kind, 0, value);
                        format!("{name} at the {}", PLACES[ahead])
                    });
                    let began = Instant::now();
                    let told = scene.desk.gather(&scene.retriever, seat, &asked);
                    let took = began.elapsed().as_micros();
                    (own, longest) = (own + took, longest.max(took));
                    let began = Instant::now();
                    let said = second.gather(&retriever, seat, &asked);
                    other += began.elapsed().as_micros();
                    calls += 1;
                    let words = [scene.hook.met(), theirs_hook.met()];
                    let keys = [scene.hook.keys(), theirs_hook.keys()];
                    for (side, words) in words.iter().enumerate() {
                        *by_call[side].entry(met(words)).or_default() += 1;
                        for word in words {
                            *by_read[side].entry(word).or_default() += 1;
                        }
                    }
                    *sides.entry((met(&words[0]), met(&words[1]))).or_default() += 1;
                    let mut even = true;
                    let mut fired_on = [false, false];
                    if let Some((_, staging)) = &staged {
                        hooked += 1;
                        scene.hook.cancel();
                        theirs_hook.cancel();
                        let taken = |at: usize| {
                            laid[at]
                                .lock()
                                .unwrap_or_else(PoisonError::into_inner)
                                .take()
                        };
                        let (first, second) = (taken(0), taken(1));
                        even = first.is_some() == second.is_some();
                        fired_on = [first.is_some(), second.is_some()];
                        uneven += u64::from(!even);
                        fired += u64::from(first.is_some());
                        let made = first.unwrap_or_else(|| scene.remote.lay(staging));
                        let told = second.unwrap_or_else(|| lay(&scripted, staging));
                        if let Staging::Record(entry) = staging {
                            let key = (entry.workspace, entry.source.clone(), entry.key.clone());
                            mine.entry(key.clone()).or_default().extend(made);
                            theirs.entry(key).or_default().extend(told);
                        }
                    }
                    let workspace = people[seat].workspace();
                    let (told, said) = (
                        heard(&told, &mine, workspace),
                        heard(&said, &theirs, workspace),
                    );
                    if listing {
                        let kind = staged.as_ref().map_or_else(String::new, |(_, staging)| {
                            let text = format!("{staging:?}");
                            let end = text.find(|c: char| !c.is_alphanumeric());
                            text[..end.unwrap_or(text.len())].to_owned()
                        });
                        let side = |heard: &told::Heard| {
                            let items = heard.ranked.join("|");
                            format!("{}\t{}\t{}\t{items}", heard.kind, heard.more, heard.gaps)
                        };
                        println!(
                            "call\t{sequence}\t{place}\t{seat}\t{}\t{kind}\t{}\t{}\t{}\t{}\t{}\t{}",
                            laid_fault.as_deref().unwrap_or(""),
                            fired_on[0],
                            fired_on[1],
                            side(&told),
                            side(&said),
                            keys[0].join(","),
                            keys[1].join(","),
                        );
                    }
                    if let Some(fault) = &laid_fault {
                        scene.relay.as_ref().expect("a relayed scene").clear();
                        faulted += 1;
                        let within = told.ranked.iter().all(|item| said.ranked.contains(item));
                        let judged = match class(&told, &said) {
                            None => "the same answer".to_owned(),
                            Some(_) if within && told.gaps.contains("unavailable") => {
                                "a gap of the transport and no item the other side lacks".to_owned()
                            }
                            Some(class) => class,
                        };
                        if judged != "the same answer" {
                            println!("differing call\t{sequence}\t{place}\t{judged}\t{fault}");
                        }
                        let example = format!(
                            "{fault}; sequence {sequence} step {place}: {told:?} | {said:?}"
                        );
                        wired.entry(judged).or_insert((0, example)).0 += 1;
                    } else if let Some(class) = class(&told, &said).filter(|_| even) {
                        println!("differing call\t{sequence}\t{place}\t{class}\t");
                        let example =
                            format!("sequence {sequence} step {place}: {told:?} | {said:?}");
                        classes.entry(class).or_insert((0, example)).0 += 1;
                    }
                }
                Step::Stage(_) | Step::Bind { .. } | Step::Find { .. } | Step::Read { .. } => {}
            }
            place += u64::from(!opening);
        }
    }
    let differing: u64 = classes.values().map(|(count, _)| count).sum();
    println!(
        "seed {seed}\tsequences {sequences}\tgathers {calls}\tdiffering {differing}\tstaged {hooked}\tlaid ahead of a Read {fired}\tuneven {uneven}\tmean us over the socket {}\tlongest us {longest}\tmean us in memory {}",
        own / u128::from(calls.max(1)),
        other / u128::from(calls.max(1))
    );
    for (class, (count, example)) in &classes {
        println!("\t{count}\t{class}\t{example}");
    }
    for (class, (count, example)) in &wired {
        println!("faulted calls {faulted}\t{count}\t{class}\t{example}");
    }
    for (side, name) in ["over the socket", "in memory"].iter().enumerate() {
        for (kinds, count) in &by_call[side] {
            println!("calls by the outcomes of their Reads\t{name}\t{count}\t{kinds}");
        }
        for (kind, count) in &by_read[side] {
            println!("Reads by outcome\t{name}\t{count}\t{kind}");
        }
    }
    for ((mine, theirs), count) in &sides {
        println!("calls by both sides\t{count}\t{mine}\t{theirs}");
    }
}

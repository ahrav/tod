mod told;

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Instant;

use retrieval_port::seeded::{Draws, SOURCES, Step, principals, step};
use retrieval_socket::control::RESET;
use retrieval_socket::desk::{Desk, list, wall};
use retrieval_socket::hooked::Hooked;
use retrieval_socket::link::{Mend, Wait};
use retrieval_socket::remote::Hand;
use retrieval_socket::scene::{Scene, query};
use tod_core::ports::retrieval::{InMemoryRetrieval, Retrieval, Revision, SourceName, Staging};
use tod_kernel::Retriever;

use crate::told::{Labels, class, heard};

const SLOTS: usize = 4;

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
    let people = principals();
    let program = std::env::current_exe().expect("the program's path");
    let program = program.with_file_name("provider");
    std::fs::create_dir_all(&base).expect("the run's directory");
    let mut scene = Scene::new(
        &program,
        &base,
        &people,
        Arc::new(wall),
        Wait::Clock,
        Mend::Fresh,
    );
    let mut second = Desk::new(None, &people, 8);
    let mut classes: BTreeMap<String, (u64, String)> = BTreeMap::new();
    let (mut calls, mut own, mut other, mut longest) = (0_u64, 0_u128, 0_u128, 0_u128);
    let (mut hooked, mut uneven, mut fired) = (0_u64, 0_u64, 0_u64);
    for sequence in 0..sequences {
        let mut draws = Draws(seed << 32 | sequence);
        let mut inner = Draws(!(seed << 32 | sequence));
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
                    let began = Instant::now();
                    let told = scene.desk.gather(&scene.retriever, seat, &asked);
                    let took = began.elapsed().as_micros();
                    (own, longest) = (own + took, longest.max(took));
                    let began = Instant::now();
                    let said = second.gather(&retriever, seat, &asked);
                    other += began.elapsed().as_micros();
                    calls += 1;
                    let mut even = true;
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
                    if let Some(class) = class(&told, &said).filter(|_| even) {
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
}

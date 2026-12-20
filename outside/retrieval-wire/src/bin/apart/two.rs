use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;

use retrieval_wire::apart::control::Control;
use retrieval_wire::apart::fanned::Trunk;
use retrieval_wire::apart::loose::{Lacks, Loose};
use retrieval_wire::apart::served::Served;
use retrieval_wire::cases::{ANA, BEN};
use retrieval_wire::handed::Tag;
use retrieval_wire::host::Ports;
use retrieval_wire::seeded::apart::{Played, Round, Twin, digest, walk_two, world_of};
use retrieval_wire::seeded::pair::CAL;
use retrieval_wire::sides::Sides;
use retrieval_wire::step::Verdict;

use super::run::Asked;

#[derive(Default)]
struct Tally {
    rounds: u64,
    goes: u64,
    stops: u64,
    cancels: u64,
    passed_over: u64,
    tags: BTreeMap<Tag, u64>,
    differ: u64,
    twice: u64,
    one_binding: u64,
    unlike: u64,
}

fn play(
    served: &Served,
    ports: &Ports,
    played: &Played,
    lacks_for: Option<&'static str>,
    lacks: Lacks,
) -> std::io::Result<(Vec<Round>, bool)> {
    let (world, config) = world_of(Sides::FIRST, lacks_for, played.third);
    let (trunk, first, second) = Trunk::open(served, ports.clock.clone(), world)?;
    let make = Control::Make {
        other_ids: false,
        lacks_for,
        third: played.third,
    };
    trunk.control(&make);
    let (mut first, mut second) = (Loose::new(first, lacks), Loose::new(second, lacks));
    let rounds = walk_two(&trunk, (&mut first, &mut second), &config, ports, played);
    let like = trunk.control(&Control::State) == Some(trunk.read(digest));
    trunk.close();
    Ok((rounds, like))
}

fn same(left: &Twin, right: &Twin) -> bool {
    left.verdict == right.verdict && left.record == right.record
}

fn sequence(
    served: &Served,
    ports: &Ports,
    played: &Played,
    lacks: Lacks,
    tally: &Mutex<Tally>,
) -> std::io::Result<()> {
    let principals: &[&'static str] = match played.third {
        true => &[ANA, BEN, CAL],
        false => &[ANA, BEN],
    };
    let (full, like) = play(served, ports, played, None, lacks)?;
    let (again, like_again) = play(served, ports, played, None, lacks)?;
    let mut second = Vec::new();
    for principal in principals {
        second.push((
            *principal,
            play(served, ports, played, Some(principal), lacks)?,
        ));
    }
    let mut tally = tally
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    tally.unlike += u64::from(!like) + u64::from(!like_again);
    for (at, round) in full.iter().enumerate() {
        tally.rounds += 1;
        tally.one_binding += u64::from(round.one_binding);
        for tag in round.tags.iter().filter(|tag| **tag != Tag::Nothing) {
            *tally.tags.entry(*tag).or_default() += 1;
        }
        for (place, step) in round.steps.iter().enumerate() {
            match step.verdict {
                Verdict::Go(_) => tally.goes += 1,
                Verdict::Stop(_) => tally.stops += 1,
                Verdict::Cancelled => tally.cancels += 1,
            }
            tally.passed_over += step.passed_over as u64;
            tally.twice += u64::from(!same(step, &again[at].steps[place]));
            let other = second.iter().find(|world| world.0 == step.who);
            if let Some((_, (rounds, like))) = other {
                tally.unlike += u64::from(!like && at == 0 && place == 0);
                tally.differ += u64::from(!same(step, &rounds[at].steps[place]));
            }
        }
    }
    Ok(())
}

pub fn paired(program: &Path, ports: &Ports, asked: &Asked) -> std::io::Result<()> {
    let served = Served::spawn(program, asked.tick)?;
    let (tally, next) = (Mutex::new(Tally::default()), AtomicU64::new(0));
    let started = Instant::now();
    let failed = Mutex::new(None);
    std::thread::scope(|scope| {
        for _ in 0..asked.threads {
            scope.spawn(|| {
                loop {
                    let at = next.fetch_add(1, Ordering::SeqCst);
                    if at >= asked.sequences {
                        return;
                    }
                    let played = Played {
                        seed: asked.seed,
                        sequence: at,
                        third: asked.third,
                        ids_on_bind: asked.ids_on_bind,
                        form: asked.form,
                    };
                    if let Err(error) = sequence(&served, ports, &played, asked.lacks, &tally) {
                        *failed
                            .lock()
                            .unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(error);
                        return;
                    }
                }
            });
        }
    });
    if let Some(error) = failed
        .into_inner()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
    {
        return Err(error);
    }
    let tally = tally
        .into_inner()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let of = |tag: Tag| tally.tags.get(&tag).copied().unwrap_or(0);
    println!(
        "two\tconsumer\tBind carries a request id\ttick ms\tprincipals\tseed\tsequences\trounds\tsteps\tgo\tstop\tcancelled\treplies passed over\tOthersRecord\tOthersKey\tWrongRecord\tStaleContent\tPartAsWhole\tsteps that differ from the second world\tsteps that differ when the same world is played twice\trounds with both steps under one binding\tdigests that differ from the mirror's\tseconds"
    );
    println!(
        "two\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}",
        asked.lacks.name(),
        asked.ids_on_bind,
        asked.tick,
        if asked.third { 3 } else { 2 },
        asked.seed,
        asked.sequences,
        tally.rounds,
        tally.rounds * 2,
        tally.goes,
        tally.stops,
        tally.cancels,
        tally.passed_over,
        of(Tag::OthersRecord),
        of(Tag::OthersKey),
        of(Tag::WrongRecord),
        of(Tag::StaleContent),
        of(Tag::PartAsWhole),
        tally.differ,
        tally.twice,
        tally.one_binding,
        tally.unlike,
        started.elapsed().as_secs()
    );
    Ok(())
}

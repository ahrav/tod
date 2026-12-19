use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;

use retrieval_wire::apart::control::Control;
use retrieval_wire::apart::loose::{Lacks, Loose};
use retrieval_wire::apart::served::Served;
use retrieval_wire::cases::{ANA, BEN};
use retrieval_wire::consumer::{Entry, Lacking};
use retrieval_wire::handed::Tag;
use retrieval_wire::host::Ports;
use retrieval_wire::seeded::apart::{Made, Out, Played, digest, walk, world_of};
use retrieval_wire::seeded::pair::CAL;
use retrieval_wire::sides::Sides;
use retrieval_wire::step::Verdict;
use retrieval_wire::wire::Tick;

pub struct Asked {
    pub sequences: u64,
    pub seed: u64,
    pub threads: u64,
    pub tick: u64,
    pub third: bool,
    pub lacks: Lacks,
    pub ids_on_bind: bool,
}

impl Asked {
    pub fn of(args: &[String]) -> Self {
        let number = |at: usize, default: u64| {
            args.get(at)
                .and_then(|arg| arg.parse().ok())
                .unwrap_or(default)
        };
        Asked {
            sequences: number(1, 48),
            seed: number(2, 1),
            threads: number(3, 8),
            tick: number(4, 8),
            third: number(5, 2) == 3,
            lacks: Lacks::ALL[(number(6, 0) as usize).min(2)],
            ids_on_bind: number(7, 0) == 1,
        }
    }
}

struct Apart {
    outs: Vec<Out>,
    marks: Vec<usize>,
    trace: Vec<(Tick, String)>,
    unlike: u64,
    requests: u64,
}

#[derive(Default)]
struct Tally {
    steps: u64,
    goes: u64,
    stops: u64,
    cancels: u64,
    ended: u64,
    no_reply: u64,
    requests: u64,
    tags: BTreeMap<Tag, u64>,
    differ: u64,
    twice: u64,
    twin: u64,
    made_tags: BTreeMap<Tag, u64>,
    made_differ: u64,
    earlier: u64,
    made_earlier: u64,
    differ_earlier: u64,
    unlike: u64,
    traces: Vec<String>,
}

fn apart(
    served: &Served,
    ports: &Ports,
    played: &Played,
    lacks_for: Option<&'static str>,
    lacks: Lacks,
) -> std::io::Result<Apart> {
    let (world, config) = world_of(Sides::FIRST, lacks_for, played.third);
    let mut link = Loose::new(served.link(ports.clock.clone(), world)?, lacks);
    let make = Control::Make {
        other_ids: false,
        lacks_for,
        third: played.third,
    };
    link.inner.control(&make);
    let (mut marks, mut unlike) = (vec![0], 0);
    let outs = walk(&mut link, &config, ports, played, |stage, _| {
        marks.push(stage.inner.trace.len());
        let stated = stage.inner.control(&Control::State);
        unlike += u64::from(stated != Some(digest(&stage.inner.mirror.provider)));
    });
    let requests = link.inner.mirror.provider.log.len() as u64;
    let trace = std::mem::take(&mut link.inner.trace);
    Ok(Apart {
        outs,
        marks,
        trace,
        unlike,
        requests,
    })
}

fn made(ports: &Ports, played: &Played, lacks_for: Option<&'static str>, lacks: Lacks) -> Vec<Out> {
    let (world, config) = world_of(Sides::FIRST, lacks_for, played.third);
    let mut stage = Loose::new(Made::new(world), lacks);
    walk(&mut stage, &config, ports, played, |_, _| {})
}

fn same(left: &Out, right: &Out) -> bool {
    left.verdict == right.verdict && left.record == right.record
}

fn lacking(out: &Out, why: Lacking) -> bool {
    let of = |entry: &Entry| matches!(entry, Entry::Gap(lack) if lack.why == why);
    out.record.iter().any(of)
}

fn count(tags: &mut BTreeMap<Tag, u64>, out: &Out) {
    for tag in out.tags.iter().filter(|tag| **tag != Tag::Nothing) {
        *tags.entry(*tag).or_default() += 1;
    }
}

fn sequence(
    served: &Served,
    ports: &Ports,
    played: &Played,
    tally: &Mutex<Tally>,
    lacks: Lacks,
) -> std::io::Result<()> {
    let principals: &[&'static str] = match played.third {
        true => &[ANA, BEN, CAL],
        false => &[ANA, BEN],
    };
    let full = apart(served, ports, played, None, lacks)?;
    let again = apart(served, ports, played, None, lacks)?;
    let twin = made(ports, played, None, lacks);
    let mut second = Vec::new();
    for principal in principals {
        let apart = apart(served, ports, played, Some(principal), lacks)?;
        second.push((
            *principal,
            apart,
            made(ports, played, Some(principal), lacks),
        ));
    }
    let mut tally = tally
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    tally.unlike += full.unlike + again.unlike;
    tally.requests += full.requests;
    for (at, out) in full.outs.iter().enumerate() {
        tally.steps += 1;
        match out.verdict {
            Verdict::Go(_) => tally.goes += 1,
            Verdict::Stop(_) => tally.stops += 1,
            Verdict::Cancelled => tally.cancels += 1,
        }
        tally.ended += u64::from(lacking(out, Lacking::Ended));
        tally.no_reply += u64::from(lacking(out, Lacking::NoReply));
        count(&mut tally.tags, out);
        count(&mut tally.made_tags, &twin[at]);
        tally.earlier += u64::from(out.under_earlier);
        tally.made_earlier += u64::from(twin[at].under_earlier);
        let Some((_, other, other_made)) = second.iter().find(|world| world.0 == out.who) else {
            continue;
        };
        tally.unlike += other.unlike;
        let differs = !same(out, &other.outs[at]);
        let wrongly = out.tags.iter().any(|tag| *tag != Tag::Nothing);
        tally.differ += u64::from(differs);
        let earlier = out.under_earlier || other.outs[at].under_earlier;
        tally.differ_earlier += u64::from(differs && earlier);
        tally.twice += u64::from(!same(out, &again.outs[at]));
        tally.twin += u64::from(!same(out, &twin[at]));
        tally.made_differ += u64::from(!same(&twin[at], &other_made.outs_at(at)));
        let unlike_twin = !same(out, &twin[at]);
        if (differs || wrongly || unlike_twin) && tally.traces.len() < 4 {
            let lines = &full.trace[full.marks[at]..full.marks[at + 1]];
            let lines: Vec<String> = lines
                .iter()
                .map(|(tick, line)| format!("trace\t{tick}\t{line}"))
                .collect();
            let head = format!(
                "trace\tseed {} sequence {} step {at} for {}: {:?} with {:?}, the second world gives {:?} with {:?}, tags {:?}, in process {:?} with {:?}",
                played.seed,
                played.sequence,
                out.who,
                out.verdict,
                out.record,
                other.outs[at].verdict,
                other.outs[at].record,
                out.tags,
                twin[at].verdict,
                twin[at].record
            );
            tally.traces.push(format!("{head}\n{}", lines.join("\n")));
        }
    }
    Ok(())
}

trait At {
    fn outs_at(&self, at: usize) -> Out;
}

impl At for Vec<Out> {
    fn outs_at(&self, at: usize) -> Out {
        self[at].clone()
    }
}

pub fn seeded(program: &Path, ports: &Ports, asked: &Asked) -> std::io::Result<()> {
    let served = Served::spawn(program, asked.tick)?;
    let (tally, next) = (Mutex::new(Tally::default()), AtomicU64::new(0));
    let started = Instant::now();
    let failed = Mutex::new(None);
    std::thread::scope(|scope| {
        for _ in 0..asked.threads {
            scope.spawn(|| {
                loop {
                    let sequence_at = next.fetch_add(1, Ordering::SeqCst);
                    if sequence_at >= asked.sequences {
                        return;
                    }
                    let played = Played {
                        seed: asked.seed,
                        sequence: sequence_at,
                        third: asked.third,
                        ids_on_bind: asked.ids_on_bind,
                    };
                    if let Err(error) = sequence(&served, ports, &played, &tally, asked.lacks) {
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
    let of = |tags: &BTreeMap<Tag, u64>, tag: Tag| tags.get(&tag).copied().unwrap_or(0);
    let wrongly = |tags: &BTreeMap<Tag, u64>| {
        let all = [
            Tag::OthersRecord,
            Tag::OthersKey,
            Tag::WrongRecord,
            Tag::StaleContent,
            Tag::PartAsWhole,
        ];
        all.iter()
            .map(|tag| of(tags, *tag).to_string())
            .collect::<Vec<_>>()
            .join("\t")
    };
    println!(
        "seeded\tconsumer\tBind carries a request id\ttick ms\tprincipals\tseed\tsequences\tthreads\tsteps\tgo\tstop\tcancelled\tsteps with an ended binding\tsteps with no reply\trequests\tOthersRecord\tOthersKey\tWrongRecord\tStaleContent\tPartAsWhole\tdiffer from the second world\tdiffer when the same world is played twice\tdiffer from the in-process world\tdigests that differ from the mirror's\tin-process: OthersRecord\tOthersKey\tWrongRecord\tStaleContent\tPartAsWhole\tin-process: differ from the second world\tsteps under an earlier binding\tin-process: steps under an earlier binding\tdiffer from the second world with an earlier binding in either\tseconds"
    );
    println!(
        "seeded\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}",
        asked.lacks.name(),
        asked.ids_on_bind,
        asked.tick,
        if asked.third { 3 } else { 2 },
        asked.seed,
        asked.sequences,
        asked.threads,
        tally.steps,
        tally.goes,
        tally.stops,
        tally.cancels,
        tally.ended,
        tally.no_reply,
        tally.requests,
        wrongly(&tally.tags),
        tally.differ,
        tally.twice,
        tally.twin,
        tally.unlike,
        wrongly(&tally.made_tags),
        tally.made_differ,
        tally.earlier,
        tally.made_earlier,
        tally.differ_earlier,
        started.elapsed().as_secs()
    );
    for trace in &tally.traces {
        println!("{trace}");
    }
    Ok(())
}

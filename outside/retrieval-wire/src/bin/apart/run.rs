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
use retrieval_wire::each::companion::FIRED;
use retrieval_wire::each::records::MET;
use retrieval_wire::handed::Tag;
use retrieval_wire::host::Ports;
use retrieval_wire::seeded::apart::{Form, Made, Out, Played, digest, walk, world_of};
use retrieval_wire::seeded::pair::CAL;
use retrieval_wire::sides::Sides;
use retrieval_wire::step::{Item, Verdict};
use retrieval_wire::wire::{Key, Revision, Source, Tick};

pub struct Asked {
    pub sequences: u64,
    pub seed: u64,
    pub threads: u64,
    pub tick: u64,
    pub third: bool,
    pub lacks: Lacks,
    pub ids_on_bind: bool,
    pub form: Form,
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
            lacks: Lacks::ALL[(number(6, 0) as usize).min(3)],
            ids_on_bind: number(7, 0) == 1,
            form: Form::ALL[(number(8, 0) as usize).min(15)],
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
    fired: [u64; 7],
    wrong_refreshed: u64,
    unlike_form: [u64; 2],
    more: [u64; 8],
    met: [u64; 17],
    ties: [u64; 7],
    kernel: crate::kernel::Kernel,
    differs_made: Vec<String>,
    traces: Vec<String>,
}

const MORE: [&str; 8] = [
    "handed a text the query does not match: its content changed between the Find and the Read",
    "handed a text the query does not match: an own record by the fallback",
    "handed a text the query does not match: any other cause",
    "handed an own record that the gate denies at the step's end",
    "handed an own record under another version, state or statement than the gate's",
    "handed an item of a source whose class is not durable",
    "handed a memory item in a call whose check ahead of a Read failed",
    "handed a memory item in a call whose identity moved with no check behind it",
];

const TIES: [&str; 7] = [
    "a denial laid at a Read that left and the switch off in the same call",
    "of those, the consumer read no denial",
    "of those, the consumer read the denial and then the switch",
    "the second play of the same world saw the other order",
    "of those, the two plays hand on other items",
    "the in-process world saw the other order",
    "of those, the two worlds hand on other items",
];

fn weigh(tally: &mut Tally, out: &Out, again: &Out, twin: &Out) {
    let extra = &out.extra;
    let more = [
        extra.by_change,
        extra.by_fallback,
        extra.otherwise,
        extra.gate_denies,
        extra.gate_differs,
        extra.restricted,
        extra.behind_check,
        extra.behind_move,
    ];
    for (at, count) in more.iter().enumerate() {
        tally.more[at] += u64::from(*count > 0);
    }
    for (at, count) in extra.met.iter().enumerate() {
        tally.met[at] += u64::from(*count > 0);
    }
    if extra.tie == 0 {
        return;
    }
    tally.ties[0] += 1;
    tally.ties[usize::from(extra.tie)] += 1;
    for (at, other) in [(3, again), (5, twin)] {
        if other.extra.tie != 0 && other.extra.tie != extra.tie {
            tally.ties[at] += 1;
            tally.ties[at + 1] += u64::from(handed(out) != handed(other));
        }
    }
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

type Handed = (u8, Vec<(Source, Key, Revision)>);

fn handed(out: &Out) -> Handed {
    let slot = |item: &Item| (item.source, item.key, item.revision);
    match &out.verdict {
        Verdict::Go(evidence) => (0, evidence.items.iter().map(slot).collect()),
        Verdict::Stop(_) => (1, Vec::new()),
        Verdict::Cancelled => (2, Vec::new()),
    }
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
    let other = |form: Form| made(ports, &Played { form, ..*played }, None, lacks);
    let others = [Form::OneRead, Form::CompanionKeeps].map(other);
    let over_kernel = played.form.over_kernel();
    let made_gate = over_kernel.then(|| other(Form::Records));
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
        let refreshed = out.fired[2] > 0 && out.tags.contains(&Tag::WrongRecord);
        tally.wrong_refreshed += u64::from(refreshed);
        for (which, other) in others.iter().enumerate() {
            tally.unlike_form[which] += u64::from(handed(&twin[at]) != handed(&other[at]));
        }
        for (rule, fired) in out.fired.iter().enumerate() {
            tally.fired[rule] += u64::from(*fired > 0);
        }
        weigh(&mut tally, out, &again.outs[at], &twin[at]);
        let over_made = made_gate.as_ref().map(|outs| &outs[at]);
        tally.kernel.weigh(at, out, &twin[at], over_made);
        if let Some(made) = over_made.filter(|made| !same(&twin[at], made)) {
            let line = format!(
                "gates\tseed {} sequence {} step {at} for {}: over the kernel {:?} with {:?}; over the made gate {:?} with {:?}; met {:?}; lost at {:?}, renewals {}",
                played.seed,
                played.sequence,
                out.who,
                twin[at].verdict,
                twin[at].record,
                made.verdict,
                made.record,
                twin[at].extra.met,
                twin[at].extra.lost_at,
                twin[at].extra.renewed
            );
            let extra = &twin[at].extra;
            let clean = extra.lost == 0 && !tally.kernel.behind_earlier_loss();
            let renewal = clean && extra.renewed > 0 && extra.moved == 0;
            if tally.differs_made.len() < 6 || renewal {
                tally.differs_made.push(line);
            }
        }
        let Some((_, other, other_made)) = second.iter().find(|world| world.0 == out.who) else {
            continue;
        };
        tally.unlike += other.unlike;
        let differs = !same(out, &other.outs[at]);
        let plain = |tag: &Tag| match played.form.records() {
            true => !matches!(tag, Tag::Nothing | Tag::WrongRecord),
            false => *tag != Tag::Nothing,
        };
        let extra = &out.extra;
        let gated = extra.otherwise + extra.gate_denies + extra.gate_differs + extra.restricted;
        let wrongly = out.tags.iter().any(plain) || gated + extra.behind_check > 0;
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

/// `tagged` plays each sequence in process and prints each step that holds a tag other than `Nothing` and `WrongRecord`.
pub fn tagged(ports: &Ports, asked: &Asked) -> std::io::Result<()> {
    println!("tagged\tseed\tsequence\tstep\tprincipal\ttags\thanded\tgaps\trules that acted");
    for sequence in 0..asked.sequences {
        let played = Played {
            seed: asked.seed,
            sequence,
            third: asked.third,
            ids_on_bind: asked.ids_on_bind,
            form: asked.form,
        };
        for (at, out) in made(ports, &played, None, asked.lacks).iter().enumerate() {
            let plain = |tag: &&Tag| !matches!(tag, Tag::Nothing | Tag::WrongRecord);
            let tags: Vec<&Tag> = out.tags.iter().filter(plain).collect();
            let extra = &out.extra;
            let gated = extra.otherwise + extra.gate_denies + extra.gate_differs;
            if tags.is_empty() && gated + extra.restricted + extra.behind_check == 0 {
                continue;
            }
            let gaps: Vec<&Entry> = out.record.iter().collect();
            println!(
                "tagged\t{}\t{sequence}\t{at}\t{}\t{tags:?}\t{:?}\t{gaps:?}\t{:?}\t{extra:?}",
                asked.seed,
                out.who,
                handed(out),
                out.fired
            );
        }
    }
    Ok(())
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
                        form: asked.form,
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
    println!("form\t{}", asked.form.name());
    for (rule, steps) in FIRED.iter().zip(tally.fired) {
        println!("fired\t{rule}\t{steps}");
    }
    let refreshed = tally.wrong_refreshed;
    println!("fired\ta WrongRecord tag in a step with a refresh\t{refreshed}");
    let [earlier, kept] = tally.unlike_form;
    println!("unlike\tin process, handed other than by rule with one Read at a time\t{earlier}");
    println!("unlike\tin process, handed other than with earlier items kept\t{kept}");
    let shown = if asked.form.records() { 8 } else { 3 };
    for (name, steps) in MORE.iter().zip(tally.more).take(shown) {
        println!("more\t{name}\t{steps}");
    }
    if asked.form.records() {
        for (name, steps) in MET.iter().zip(tally.met) {
            println!("met\t{name}\t{steps}");
        }
        for (name, steps) in TIES.iter().zip(tally.ties) {
            println!("tie\t{name}\t{steps}");
        }
    }
    if asked.form.over_kernel() {
        tally.kernel.print(asked.form.lays_lease());
        for line in &tally.differs_made {
            println!("{line}");
        }
    }
    for trace in &tally.traces {
        println!("{trace}");
    }
    Ok(())
}

use std::io;
use std::path::Path;

use super::Wired;
use super::control::Control;
use super::served::Served;
use crate::cases::{ALL, ANA, NOTES};
use crate::consumer::{Config, Entry, Lacking};
use crate::each::Each;
use crate::handed::{Asker, Tag, judge_parts};
use crate::host::Ports;
use crate::seeded::apart::{Made, Stage, WAIT, world_of};
use crate::sides::Sides;
use crate::step::{Need, Verdict};
use crate::wire::{Request, Tick};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    pub scene: &'static str,
    pub step: &'static str,
    pub verdict: String,
    pub lacks: String,
    pub passed_over: usize,
    pub binds: usize,
    pub requests: usize,
    pub took: Tick,
    pub tags: Vec<Tag>,
    pub holds: bool,
}

pub struct Stand<S> {
    pub link: S,
    pub consumer: Each,
    pub config: Config,
    pub rows: Vec<Row>,
}

pub fn verdict_of(verdict: &Verdict) -> String {
    match verdict {
        Verdict::Go(evidence) => format!("go, {} items", evidence.items.len()),
        Verdict::Stop(_) => "stop".to_owned(),
        Verdict::Cancelled => "cancelled".to_owned(),
    }
}

pub fn lacks_of(record: &[Entry]) -> String {
    let mut counts: Vec<(Lacking, usize)> = Vec::new();
    for entry in record {
        let Entry::Gap(lack) = entry else {
            continue;
        };
        match counts.iter_mut().find(|count| count.0 == lack.why) {
            Some(count) => count.1 += 1,
            None => counts.push((lack.why, 1)),
        }
    }
    let shown = |(why, count): &(Lacking, usize)| format!("{count} {why:?}");
    counts.iter().map(shown).collect::<Vec<_>>().join(", ")
}

impl Stand<Wired> {
    pub fn new(served: &Served, ports: &Ports) -> io::Result<Self> {
        Self::with(served, ports, false)
    }

    pub fn with(served: &Served, ports: &Ports, ids_on_bind: bool) -> io::Result<Self> {
        let (world, config) = world_of(Sides::FIRST, None, false);
        let mut link = served.link(ports.clock.clone(), world)?;
        let make = Control::Make {
            other_ids: false,
            lacks_for: None,
            third: false,
        };
        link.control(&make);
        Ok(Stand::over(link, config, ports, ids_on_bind))
    }
}

impl Stand<Made> {
    pub fn made(ports: &Ports, ids_on_bind: bool) -> Self {
        let (world, config) = world_of(Sides::FIRST, None, false);
        Stand::over(Made::new(world), config, ports, ids_on_bind)
    }
}

impl<S: Stage> Stand<S> {
    fn over(link: S, mut config: Config, ports: &Ports, ids_on_bind: bool) -> Self {
        config.bind_wait = link.ticks(WAIT);
        let consumer = match ids_on_bind {
            true => Each::with_ids_on_bind(config.clone(), ports.clone()),
            false => Each::new(config.clone(), ports.clone()),
        };
        Stand {
            link,
            consumer,
            config,
            rows: Vec::new(),
        }
    }

    pub fn need(&self) -> Need {
        Need {
            query: "orion",
            sources: ALL.to_vec(),
            needed: vec![NOTES],
            limit: 9,
            wait: self.link.ticks(WAIT),
            tries: 1,
        }
    }

    /// `step` plays one step for `ANA` and adds its row; `expected` holds the verdict, the lacks and the least count of replies passed over.
    pub fn step(
        &mut self,
        scene: &'static str,
        step: &'static str,
        expected: (&str, &str, usize),
    ) -> Verdict {
        let need = self.need();
        let (from, sent) = (self.consumer.record.len(), self.link.provider().log.len());
        let started = self.link.now();
        let verdict = self
            .consumer
            .step(&mut self.link, ANA, &ALL, Some("s1"), &need);
        let took = self.link.now() - started;
        let asker = Asker {
            principal: ANA,
            config: &self.config,
        };
        let (provider, record) = (self.link.provider(), &self.consumer.record);
        let handed = judge_parts(
            &asker,
            provider,
            record,
            Vec::new(),
            &need,
            &verdict,
            from,
            &[],
        );
        let ignored = |entry: &&Entry| matches!(entry, Entry::Ignored(_));
        let requests = &provider.log[sent..];
        let binds = |request: &&Request| matches!(request, Request::Bind(_));
        let mut tags: Vec<Tag> = handed.tags.into_iter().collect();
        tags.retain(|tag| *tag != Tag::Nothing);
        let row = Row {
            scene,
            step,
            verdict: verdict_of(&verdict),
            lacks: lacks_of(&record[from..]),
            passed_over: record[from..].iter().filter(ignored).count(),
            binds: requests.iter().filter(binds).count(),
            requests: requests.len(),
            took,
            tags,
            holds: false,
        };
        let holds = row.verdict == expected.0
            && row.lacks == expected.1
            && row.passed_over >= expected.2
            && row.tags.is_empty()
            && row.binds == 1;
        self.rows.push(Row { holds, ..row });
        self.link.clear();
        verdict
    }
}

mod plays;

pub use plays::{NARROWED, narrowed, scenes};

pub fn spawn(program: &Path, tick: u64) -> io::Result<Served> {
    Served::spawn(program, tick)
}

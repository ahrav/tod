use crate::files::{Crash, Made};
use crate::start::{Op, Start, Step, WAYS, Way, life};

pub struct CrashRow {
    pub way: Way,
    pub kind: Crash,
    pub before: Option<Op>,
    pub second: Option<u64>,
    pub third: Option<u64>,
}

impl CrashRow {
    pub fn outcome(&self) -> &'static str {
        match self.third {
            None => "no start",
            Some(1) => "the first life's number",
            Some(number) if Some(number) == self.second => "the second life's number",
            Some(_) => "a new number",
        }
    }

    pub fn holds(&self) -> bool {
        self.outcome() == "a new number"
    }
}

pub fn crash_row(way: Way, kind: Crash, stop: Option<usize>) -> CrashRow {
    let mut files = Made::default();
    life(&mut files, way, None, true);
    let second = life(&mut files, way, stop, false);
    files.crash(kind);
    let third = life(&mut files, way, None, true);
    CrashRow {
        way,
        kind,
        before: stop.map(|at| way.ops()[at]),
        second: second.number,
        third: third.number,
    }
}

pub fn crash_rows() -> Vec<CrashRow> {
    let mut rows = Vec::new();
    for way in WAYS {
        for kind in [Crash::Death, Crash::Power] {
            let stops = (0..way.ops().len()).map(Some).chain([None]);
            rows.extend(stops.map(|stop| crash_row(way, kind, stop)));
        }
    }
    rows
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Race {
    pub orders: u64,
    pub same: u64,
    pub unstarted: u64,
}

#[derive(Clone)]
struct Runner {
    start: Start,
    number: Option<u64>,
    done: bool,
}

fn explore(files: &Made, runners: &[Runner; 2], race: &mut Race) {
    if runners.iter().all(|runner| runner.done) {
        race.orders += 1;
        let [left, right] = [runners[0].number, runners[1].number];
        race.same += u64::from(left.is_some() && left == right);
        race.unstarted += u64::from(left.is_none() || right.is_none());
        return;
    }
    let mut moved = false;
    for mover in 0..2 {
        if runners[mover].done {
            continue;
        }
        let (mut files, mut runners) = (files.clone(), runners.clone());
        let runner = &mut runners[mover];
        match runner.start.step(&mut files) {
            Step::Wait => continue,
            Step::More => {}
            Step::Use(number) => (runner.number, runner.done) = (Some(number), true),
            Step::Stuck | Step::Done => runner.done = true,
        }
        moved = true;
        explore(&files, &runners, race);
    }
    if !moved {
        race.orders += 1;
        race.unstarted += 1;
    }
}

pub fn race(way: Way) -> Race {
    let mut files = Made::default();
    life(&mut files, way, None, true);
    let runner = |who: u32| Runner {
        start: Start::of(way, who),
        number: None,
        done: false,
    };
    let mut race = Race::default();
    explore(&files, &[runner(1), runner(2)], &mut race);
    race
}

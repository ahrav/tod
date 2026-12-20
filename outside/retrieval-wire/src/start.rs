use crate::files::Files;

const COUNT: &str = "count";
const NEW: &str = "count.new";
const LOCK: &str = "lock";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Way {
    InPlace,
    InPlaceRefuses,
    Renamed,
    Synced,
    Late,
    Locked,
    LockBroken,
    Claimed,
    ClaimedUnsynced,
}

pub const WAYS: [Way; 9] = [
    Way::InPlace,
    Way::InPlaceRefuses,
    Way::Renamed,
    Way::Synced,
    Way::Late,
    Way::Locked,
    Way::LockBroken,
    Way::Claimed,
    Way::ClaimedUnsynced,
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Op {
    Lock,
    Read,
    List,
    CutCount,
    PutCount,
    CutNew,
    PutNew,
    SyncNew,
    Rename,
    SyncDir,
    Claim,
    Unlock,
    Use,
}

impl Op {
    pub fn name(self) -> &'static str {
        match self {
            Op::Lock => "the lock file is made",
            Op::Read => "the count is read",
            Op::List => "the claims are listed",
            Op::CutCount => "the count's file is cut to nothing",
            Op::PutCount => "the new count is written into the count's file",
            Op::CutNew => "a second file is made",
            Op::PutNew => "the new count is written into the second file",
            Op::SyncNew => "the second file is synced",
            Op::Rename => "the second file is renamed over the count's file",
            Op::SyncDir => "the directory is synced",
            Op::Claim => "a claim file is made for the next number",
            Op::Unlock => "the lock file is removed",
            Op::Use => "the number is used",
        }
    }
}

impl Way {
    pub fn name(self) -> &'static str {
        match self {
            Way::InPlace => "in place, an unreadable count is 0",
            Way::InPlaceRefuses => "in place, an unreadable count stops the start",
            Way::Renamed => "a second file renamed over, no sync",
            Way::Synced => "a second file synced and renamed over, the directory synced",
            Way::Late => "the number used at once, the count written at a clean end",
            Way::Locked => "synced and renamed under a lock file",
            Way::LockBroken => "synced and renamed under a lock file that is broken when found",
            Way::Claimed => "one claim file for each number, the directory synced",
            Way::ClaimedUnsynced => "one claim file for each number, no sync",
        }
    }

    pub fn ops(self) -> &'static [Op] {
        use Op::*;
        match self {
            Way::InPlace | Way::InPlaceRefuses => &[Read, CutCount, PutCount, Use],
            Way::Renamed => &[Read, CutNew, PutNew, Rename, Use],
            Way::Synced => &[Read, CutNew, PutNew, SyncNew, Rename, SyncDir, Use],
            Way::Late => &[Read, Use, CutCount, PutCount],
            Way::Locked | Way::LockBroken => &[
                Lock, Read, CutNew, PutNew, SyncNew, Rename, SyncDir, Unlock, Use,
            ],
            Way::Claimed => &[List, Claim, SyncDir, Use],
            Way::ClaimedUnsynced => &[List, Claim, Use],
        }
    }

    fn unreadable_is_zero(self) -> bool {
        matches!(
            self,
            Way::InPlace | Way::Renamed | Way::Late | Way::LockBroken
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    More,
    Use(u64),
    Wait,
    Stuck,
    Done,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Start {
    way: Way,
    who: u32,
    at: usize,
    count: u64,
}

fn parse(bytes: &[u8]) -> Option<u64> {
    std::str::from_utf8(bytes).ok()?.trim().parse().ok()
}

fn claimed(names: &[String]) -> u64 {
    let number = |name: &String| name.strip_prefix("start-")?.parse::<u64>().ok();
    names.iter().filter_map(number).max().unwrap_or(0)
}

impl Start {
    pub fn new(way: Way) -> Self {
        Start::of(way, 0)
    }

    pub fn of(way: Way, who: u32) -> Self {
        Start {
            way,
            who,
            at: 0,
            count: 0,
        }
    }

    pub fn at(&self) -> usize {
        self.at
    }

    pub fn next(&self) -> Option<Op> {
        self.way.ops().get(self.at).copied()
    }

    pub fn step(&mut self, files: &mut dyn Files) -> Step {
        let Some(op) = self.next() else {
            return Step::Done;
        };
        let digits = (self.count + 1).to_string();
        let new = format!("{NEW}.{}", self.who);
        match op {
            Op::Lock if !files.create_new(LOCK) && self.way == Way::Locked => return Step::Wait,
            Op::Lock => {}
            Op::Read => match files.read(COUNT).map(|bytes| parse(&bytes)) {
                None => self.count = 0,
                Some(Some(count)) => self.count = count,
                Some(None) if self.way.unreadable_is_zero() => self.count = 0,
                Some(None) => return Step::Stuck,
            },
            Op::List => self.count = claimed(&files.list()),
            Op::CutCount => files.cut(COUNT),
            Op::PutCount => files.append(COUNT, digits.as_bytes()),
            Op::CutNew => files.cut(&new),
            Op::PutNew => files.append(&new, digits.as_bytes()),
            Op::SyncNew => files.sync(&new),
            Op::Rename => files.rename(&new, COUNT),
            Op::SyncDir => files.sync_dir(),
            Op::Claim if !files.create_new(&format!("start-{digits}")) => {
                self.count += 1;
                return Step::More;
            }
            Op::Claim => {}
            Op::Unlock => files.remove(LOCK),
            Op::Use => {
                self.at += 1;
                return Step::Use(self.count + 1);
            }
        }
        self.at += 1;
        Step::More
    }

    pub fn number(&mut self, files: &mut dyn Files, stop_before: Option<usize>) -> Option<u64> {
        loop {
            if Some(self.at) == stop_before {
                return None;
            }
            match self.step(files) {
                Step::More => {}
                Step::Use(number) => return Some(number),
                Step::Wait | Step::Stuck | Step::Done => return None,
            }
        }
    }

    pub fn finish(&mut self, files: &mut dyn Files, stop_before: Option<usize>) {
        while Some(self.at) != stop_before && matches!(self.step(files), Step::More | Step::Use(_))
        {
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Life {
    pub number: Option<u64>,
    pub ended: bool,
}

pub fn life(files: &mut dyn Files, way: Way, stop_before: Option<usize>, clean: bool) -> Life {
    life_of(files, way, 0, stop_before, clean)
}

pub fn life_of(
    files: &mut dyn Files,
    way: Way,
    who: u32,
    stop_before: Option<usize>,
    clean: bool,
) -> Life {
    let mut start = Start::of(way, who);
    let number = start.number(files, stop_before);
    if number.is_some() && (clean || stop_before.is_some()) {
        start.finish(files, stop_before);
    }
    Life {
        number,
        ended: start.next().is_none(),
    }
}

//! `SourceConnector` answers one `Read` from one `Source` query.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use tod_core::ports::connector::{Answer, Connector, Freshness, Read, Revision, Window};
use tod_core::records::{Locator, Timestamp};
use tod_core::retention::Content;

use crate::flaw::Flaw;
use crate::source::{Asks, Query, Reply, Row};

pub const MINUTE: u64 = 60_000;
pub const LONG: usize = 4_096;

pub struct SourceConnector {
    source: Arc<dyn Asks>,
    clock: Arc<AtomicU64>,
    flaw: Option<Flaw>,
    after: bool,
    at_once: bool,
    missing_down: bool,
    calls: AtomicU64,
    tripped: AtomicBool,
    last: Mutex<Option<(Read, Answer)>>,
}

impl SourceConnector {
    #[must_use]
    pub fn new(source: Arc<dyn Asks>, clock: Arc<AtomicU64>, flaw: Option<Flaw>) -> Self {
        Self {
            source,
            clock,
            flaw,
            after: false,
            at_once: false,
            missing_down: false,
            calls: AtomicU64::new(0),
            tripped: AtomicBool::new(false),
            last: Mutex::new(None),
        }
    }

    #[must_use]
    pub fn answering_a_missing_resource_as_unavailable(mut self) -> Self {
        self.missing_down = true;
        self
    }

    #[must_use]
    pub fn reading_at_once(mut self) -> Self {
        self.at_once = true;
        self
    }

    #[must_use]
    pub fn observing_after_the_reply(mut self) -> Self {
        self.after = true;
        self
    }

    fn has(&self, flaw: Flaw) -> bool {
        self.flaw == Some(flaw)
    }

    fn now(&self) -> u64 {
        self.clock.load(Ordering::SeqCst)
    }

    fn reference(&self, read: &Read) -> Locator {
        let text = read.resource.as_str();
        let trimmed = text.trim_end_matches('/');
        if self.has(Flaw::TrimsTheReference) && !trimmed.is_empty() {
            return Locator::new(trimmed).unwrap_or_else(|_| read.resource.clone());
        }
        read.resource.clone()
    }

    fn widened(&self, asked: Window) -> Option<Window> {
        let (from, to) = (asked.from().as_millis(), asked.to().as_millis());
        if self.has(Flaw::MovesLongWindows) && to - from >= MINUTE {
            let moved = |millis| Timestamp::from_millis(millis + 1_000);
            return Window::new(moved(from), moved(to));
        }
        let wide =
            self.has(Flaw::WidensLongWindows) || self.has(Flaw::StatesAWiderWindowThanItRead);
        if !wide || to - from < MINUTE {
            return None;
        }
        let (from, to) = (from / MINUTE * MINUTE, to.div_ceil(MINUTE) * MINUTE);
        Window::new(Timestamp::from_millis(from), Timestamp::from_millis(to))
    }

    fn query(&self, read: &Read) -> Query {
        let text = read.resource.as_str();
        let name = if self.has(Flaw::FoldsCase) {
            text.to_lowercase()
        } else {
            text.to_owned()
        };
        let span = read.window.map(|asked| {
            let read = match self.widened(asked) {
                Some(wide) if self.has(Flaw::WidensLongWindows) => wide,
                _ => asked,
            };
            let closed = u64::from(self.has(Flaw::ClosesTheWindowAtTo));
            (read.from().as_millis(), read.to().as_millis() + closed)
        });
        Query {
            name,
            prefix: self.has(Flaw::ReadsByPrefix),
            span,
        }
    }
}

fn digest(bytes: &[u8]) -> String {
    let mix = |sum: u64, byte: &u8| (sum ^ u64::from(*byte)).wrapping_mul(0x0100_0000_01b3);
    format!("{:016x}", bytes.iter().fold(0xcbf2_9ce4_8422_2325, mix))
}

impl SourceConnector {
    fn revision(&self, etag: &str, lagging: bool, call: u64, bytes: &[u8]) -> Option<Revision> {
        let count: u64 = etag.trim_start_matches('w').parse().unwrap_or(0);
        let text = match self.flaw {
            Some(Flaw::RevisionIsConstant) => String::from("v1"),
            Some(Flaw::RevisionNamesTheCall) => format!("{etag}#{call}"),
            Some(Flaw::RevisionIsADigest) => digest(bytes),
            Some(Flaw::LagStatesTheCurrentRevision) if lagging => format!("w{}", count + 1),
            _ => etag.to_owned(),
        };
        Revision::new(&text).ok()
    }

    fn rows(&self, read: &Read, reference: Locator, seen: u64, call: u64, reply: Reply) -> Answer {
        let Reply::Rows {
            rows,
            etag,
            held,
            lagging,
            through,
            truncated,
        } = reply
        else {
            return Answer::unavailable(reference, Timestamp::from_millis(seen));
        };
        let mut bytes: Vec<u8> = rows.iter().flat_map(|row| row.body.clone()).collect();
        if self.has(Flaw::TruncatesLongContent) {
            bytes.truncate(LONG);
        }
        let part = through.is_some() || (truncated && !self.has(Flaw::TruncatedGivenWhole));
        let unstated = (part && self.has(Flaw::PartAndLagStatesPartAlone))
            || (held == 0 && self.has(Flaw::LagUnstatedOnAnEmptyView))
            || (read.window.is_none() && self.has(Flaw::LagUnstatedWithNoWindow));
        let freshness = if lagging && !unstated {
            Freshness::Behind
        } else {
            Freshness::Unstated
        };
        let window = read.window.and_then(|asked| match through {
            Some(_) if self.has(Flaw::PartStatesTheWindowAsked) => Some(asked),
            Some(end) if self.has(Flaw::PartReachesOutsideTheWindowAsked) => {
                let (from, to) = (asked.from().as_millis(), asked.to().as_millis());
                let back = if to - from >= MINUTE { 1_000 } else { 0 };
                let from = Timestamp::from_millis(from.saturating_sub(back));
                Window::new(from, Timestamp::from_millis(end))
            }
            Some(end) => Window::new(asked.from(), Timestamp::from_millis(end)),
            None if self.has(Flaw::WholeStatesNoWindow) => None,
            None if self.has(Flaw::StatesTheSpanOfItsRows) && !rows.is_empty() => {
                let (first, last) = (rows[0].at, rows[rows.len() - 1].at);
                Window::new(
                    Timestamp::from_millis(first),
                    Timestamp::from_millis(last + 1),
                )
            }
            None if rows.len() == held && self.has(Flaw::WholeResourceStatesNoWindow) => None,
            None => Some(self.widened(asked).unwrap_or(asked)),
        });
        let newest = rows.last().map_or(seen, |row: &Row| row.at);
        let observed = match self.flaw {
            Some(Flaw::ObservesAtTheNewestRow) => newest,
            Some(Flaw::ClampsTimes) => seen.min(u64::from(u32::MAX)),
            _ => seen,
        };
        let revision = self.revision(&etag, lagging, call, &bytes);
        let build = if part { Answer::part } else { Answer::whole };
        let observed = Timestamp::from_millis(observed);
        build(
            reference,
            observed,
            freshness,
            window,
            revision,
            Content::new(bytes),
        )
    }

    fn shape(&self, read: &Read, reference: Locator, seen: u64, call: u64, reply: Reply) -> Answer {
        let end = if self.has(Flaw::ObservesNothingAtAnEnd) {
            0
        } else {
            seen
        };
        let (at, empty) = (Timestamp::from_millis(end), Content::new(Vec::new()));
        let nothing = |at| {
            Answer::whole(
                reference.clone(),
                at,
                Freshness::Unstated,
                read.window,
                None,
                empty,
            )
        };
        match reply {
            Reply::NoRoute => {
                self.tripped.store(true, Ordering::SeqCst);
                if self.has(Flaw::OutageReadsAsDenied) {
                    Answer::denied(reference, at)
                } else {
                    Answer::unavailable(reference, at)
                }
            }
            Reply::Garbled if self.has(Flaw::GarbledReadsAsEmpty) => nothing(at),
            Reply::Garbled => Answer::unavailable(reference, at),
            Reply::Forbidden if self.has(Flaw::DenialReadsAsUnavailable) => {
                Answer::unavailable(reference, at)
            }
            Reply::Forbidden => Answer::denied(reference, at),
            Reply::NoSuchResource if self.missing_down => {
                Answer::unavailable(reference, Timestamp::from_millis(seen))
            }
            Reply::NoSuchResource => nothing(Timestamp::from_millis(seen)),
            rows @ Reply::Rows { .. } => self.rows(read, reference, seen, call, rows),
        }
    }
}

impl Connector for SourceConnector {
    fn read(&self, read: &Read) -> Answer {
        let call = self.calls.fetch_add(1, Ordering::SeqCst) + 1;
        let (before, reference) = (self.now(), self.reference(read));
        if self.has(Flaw::StopsCallingBehindAnOutage) && self.tripped.load(Ordering::SeqCst) {
            return Answer::unavailable(reference, Timestamp::from_millis(before));
        }
        let last = self.last.lock().unwrap_or_else(PoisonError::into_inner);
        if self.has(Flaw::AnswersAnEqualReadFromItsLastAnswer)
            && let Some((asked, answer)) = last.as_ref()
            && asked == read
        {
            return answer.clone();
        }
        let turn = (!self.at_once).then_some(last);
        let query = self.query(read);
        if self.has(Flaw::ReadsTwice) {
            let _ = self.source.ask(&query);
        }
        let reply = self.source.ask(&query);
        let seen = if self.after { self.now() } else { before };
        let answer = self.shape(read, reference, seen, call, reply);
        let mut last =
            turn.unwrap_or_else(|| self.last.lock().unwrap_or_else(PoisonError::into_inner));
        *last = Some((read.clone(), answer.clone()));
        drop(last);
        answer
    }
}

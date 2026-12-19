use std::collections::{HashSet, VecDeque};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use tod_core::records::ContentHash;

pub const TOKEN_BYTES: u64 = 4;
pub const MAX_MARKS: usize = 4;

pub const STOP_END: &str = "end_turn";
pub const STOP_LIMIT: &str = "max_tokens";
pub const STOP_REFUSAL: &str = "refusal";

#[must_use]
pub const fn tokens(bytes: u64) -> u64 {
    bytes.div_ceil(TOKEN_BYTES)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WireRequest {
    pub model: String,
    pub system: Vec<u8>,
    pub data: Vec<u8>,
    pub marks: Vec<u64>,
    pub max_tokens: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WireReply {
    pub status: u16,
    pub model: String,
    pub stop: String,
    pub output: Vec<u8>,
    pub input_tokens: u64,
    pub cached_tokens: u64,
    pub output_tokens: u64,
}

impl WireReply {
    #[must_use]
    pub fn status(status: u16) -> Self {
        Self {
            status,
            model: String::new(),
            stop: String::new(),
            output: Vec::new(),
            input_tokens: 0,
            cached_tokens: 0,
            output_tokens: 0,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Price {
    pub model: &'static str,
    pub input: u64,
    pub cached: u64,
    pub output: u64,
    pub falls_to: Option<&'static str>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Prices(pub Vec<Price>);

impl Default for Prices {
    fn default() -> Self {
        let row = |model, input, falls_to| Price {
            model,
            input,
            cached: input / 10,
            output: input * 5,
            falls_to,
        };
        Self(vec![
            row("small", 250, Some("medium")),
            row("medium", 1_000, None),
            row("large", 3_000, None),
        ])
    }
}

impl Prices {
    #[must_use]
    pub fn of(&self, model: &str) -> Option<&Price> {
        self.0.iter().find(|price| price.model == model)
    }

    #[must_use]
    pub fn bill(&self, model: &str, input: u64, cached: u64, output: u64) -> Option<u64> {
        let price = self.of(model)?;
        let cached = cached.min(input);
        let sum = u128::from(input - cached) * u128::from(price.input)
            + u128::from(cached) * u128::from(price.cached)
            + u128::from(output) * u128::from(price.output);
        Some(u64::try_from(sum).unwrap_or(u64::MAX))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    Answer,
    Late(u64),
    Status(u16),
    Refuse,
    Fill,
    ServedBy(&'static str),
    HangUp,
    Silent,
    OddStop,
    Overrun,
    Fixed(usize),
}

pub struct Job {
    pub request: WireRequest,
    pub reply: Sender<WireReply>,
}

pub type Line = Sender<Job>;

pub type Rule = Arc<dyn Fn(&WireRequest) -> Option<Outcome> + Send + Sync>;

#[derive(Default)]
struct Desk {
    script: VecDeque<Outcome>,
    rule: Option<Rule>,
    requests: Vec<WireRequest>,
    billed: Vec<u64>,
    cache: HashSet<ContentHash>,
    kept: Vec<Sender<WireReply>>,
    takes: Duration,
    closed: bool,
    gone: bool,
}

#[derive(Clone)]
pub struct Provider {
    desk: Arc<Mutex<Desk>>,
    prices: Prices,
}

impl Provider {
    #[must_use]
    pub fn start(prices: Prices) -> (Self, Line) {
        let (line, jobs) = mpsc::channel();
        let provider = Self {
            desk: Arc::default(),
            prices,
        };
        let served = provider.clone();
        std::thread::spawn(move || served.serve(jobs));
        (provider, line)
    }

    fn desk(&self) -> MutexGuard<'_, Desk> {
        self.desk.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn next(&self, outcome: Outcome) {
        self.desk().script.push_back(outcome);
    }

    pub fn clear(&self) {
        self.desk().script.clear();
    }

    /// A request that finds the script empty takes the outcome `rule` returns for it, and `Outcome::Answer`
    /// where `rule` returns `None`.
    pub fn rule(&self, rule: Rule) {
        self.desk().rule = Some(rule);
    }

    pub fn warm(&self, prefix: &[u8]) {
        self.desk().cache.insert(ContentHash::of(prefix));
    }

    /// After billing, the provider uses `time` as the default reply delay. `Outcome::Late(millis)` uses `millis`
    /// milliseconds instead.
    pub fn takes(&self, time: Duration) {
        self.desk().takes = time;
    }

    /// `close` returns once the provider's thread has dropped its receiver, so a later send on a `Line` fails.
    pub fn close(&self) {
        self.desk().closed = true;
        while !self.desk().gone {
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    #[must_use]
    pub fn requests(&self) -> Vec<WireRequest> {
        self.desk().requests.clone()
    }

    #[must_use]
    pub fn billed(&self) -> Vec<u64> {
        self.desk().billed.clone()
    }

    fn serve(&self, jobs: Receiver<Job>) {
        loop {
            let job = match jobs.recv_timeout(Duration::from_millis(2)) {
                Ok(job) => job,
                Err(RecvTimeoutError::Timeout) if !self.desk().closed => continue,
                Err(_) => break,
            };
            let mut desk = self.desk();
            let scripted = desk.script.pop_front();
            let ruled = || desk.rule.as_ref().and_then(|rule| rule(&job.request));
            let outcome = scripted.or_else(ruled).unwrap_or(Outcome::Answer);
            desk.requests.push(job.request.clone());
            let (reply, bill) = self.reply(&mut desk, &job.request, &outcome);
            desk.billed.push(bill);
            let takes = desk.takes;
            match outcome {
                Outcome::Silent => desk.kept.push(job.reply),
                Outcome::HangUp => {}
                Outcome::Late(millis) => {
                    std::thread::spawn(move || {
                        std::thread::sleep(Duration::from_millis(millis));
                        let _ = job.reply.send(reply);
                    });
                }
                _ if !takes.is_zero() => {
                    std::thread::spawn(move || {
                        std::thread::sleep(takes);
                        let _ = job.reply.send(reply);
                    });
                }
                _ => {
                    let _ = job.reply.send(reply);
                }
            }
        }
        drop(jobs);
        self.desk().gone = true;
    }

    fn reply(&self, desk: &mut Desk, request: &WireRequest, outcome: &Outcome) -> (WireReply, u64) {
        let whole = [request.system.as_slice(), request.data.as_slice()].concat();
        let input = tokens(whole.len() as u64);
        let asked = request.model.as_str();
        if let Outcome::Status(status) = outcome {
            let bill = match status {
                500 => self.prices.bill(asked, input, 0, 0).unwrap_or(0),
                _ => 0,
            };
            return (WireReply::status(*status), bill);
        }
        if self.prices.of(asked).is_none() {
            return (WireReply::status(404), 0);
        }
        let prefixes = request.marks.iter().filter_map(|&mark| {
            let end = usize::try_from(mark).ok()?;
            whole
                .get(..end)
                .map(|prefix| (mark, ContentHash::of(prefix)))
        });
        let prefixes: Vec<(u64, ContentHash)> = prefixes.collect();
        let mut seen = prefixes.iter().rev();
        let hit = seen.find(|(_, hash)| desk.cache.contains(hash));
        let cached = hit.map_or(0, |(mark, _)| mark / TOKEN_BYTES);
        desk.cache.extend(prefixes.iter().map(|(_, hash)| *hash));
        let limit = u64::from(request.max_tokens) * TOKEN_BYTES;
        let digest = ContentHash::of(&[asked.as_bytes(), b"\n", whole.as_slice()].concat());
        let seeded = &digest.as_bytes()[..usize::from(digest.as_bytes()[0] % 33)];
        let (model, mut stop) = match outcome {
            Outcome::ServedBy(model) => (*model, STOP_END),
            Outcome::Refuse => (asked, STOP_REFUSAL),
            Outcome::OddStop => (asked, "pause_turn"),
            _ => (asked, STOP_END),
        };
        let mut output = match outcome {
            Outcome::Refuse => b"I cannot help with that.".to_vec(),
            Outcome::Fill => {
                let bytes = digest.as_bytes().iter().copied().cycle();
                bytes.take(1 << 20).collect()
            }
            Outcome::Overrun => vec![b'x'; usize::try_from(limit * 2 + 8).unwrap_or(usize::MAX)],
            Outcome::Fixed(len) => vec![b'y'; *len],
            _ => seeded.to_vec(),
        };
        if *outcome != Outcome::Overrun && output.len() as u64 > limit {
            output.truncate(usize::try_from(limit).unwrap_or(usize::MAX));
            if stop == STOP_END {
                stop = STOP_LIMIT;
            }
        }
        let output_tokens = tokens(output.len() as u64);
        let bill = self.prices.bill(model, input, cached, output_tokens);
        let reply = WireReply {
            status: 200,
            model: model.to_owned(),
            stop: stop.to_owned(),
            output,
            input_tokens: input,
            cached_tokens: cached,
            output_tokens,
        };
        (reply, bill.unwrap_or(0))
    }
}

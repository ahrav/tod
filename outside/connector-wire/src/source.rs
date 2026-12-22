//! The scripted source stores named resources in source time.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Up,
    Refuses,
    Down,
    Garbled,
    Cut,
    Lagging,
    CutAndLagging,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    pub at: u64,
    pub serial: u64,
    pub body: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Query {
    pub name: String,
    pub prefix: bool,
    pub span: Option<(u64, u64)>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Reply {
    Rows {
        rows: Vec<Row>,
        etag: String,
        held: usize,
        lagging: bool,
        through: Option<u64>,
        truncated: bool,
    },
    Forbidden,
    NoSuchResource,
    Garbled,
    NoRoute,
}

#[derive(Debug)]
pub struct Source {
    state: Mutex<State>,
}

#[derive(Debug)]
struct State {
    rows: BTreeMap<String, Vec<Row>>,
    mode: Mode,
    queries: Vec<Query>,
    pace: Option<(Arc<AtomicU64>, u64)>,
}

impl Default for Source {
    fn default() -> Self {
        let state = State {
            rows: BTreeMap::new(),
            mode: Mode::Up,
            queries: Vec::new(),
            pace: None,
        };
        Self {
            state: Mutex::new(state),
        }
    }
}

impl Source {
    pub fn write(&self, name: &str, at: u64, body: Vec<u8>) {
        let mut state = self.lock();
        let rows = state.rows.entry(name.to_owned()).or_default();
        let serial = rows.len() as u64 + 1;
        rows.push(Row { at, serial, body });
    }

    pub fn takes(&self, clock: Arc<AtomicU64>, millis: u64) {
        self.lock().pace = Some((clock, millis));
    }

    pub fn set(&self, mode: Mode) {
        self.lock().mode = mode;
    }

    #[must_use]
    pub fn queries(&self) -> Vec<Query> {
        self.lock().queries.clone()
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

pub trait Asks: Send + Sync {
    fn ask(&self, query: &Query) -> Reply;
}

impl Asks for Source {
    fn ask(&self, query: &Query) -> Reply {
        Self::ask(self, query)
    }
}

impl Source {
    pub fn ask(&self, query: &Query) -> Reply {
        let mut state = self.lock();
        state.queries.push(query.clone());
        if let Some((clock, millis)) = &state.pace {
            clock.fetch_add(*millis, Ordering::SeqCst);
        }
        let (cut, lagging) = match state.mode {
            Mode::Refuses => return Reply::Forbidden,
            Mode::Down => return Reply::NoRoute,
            Mode::Garbled => return Reply::Garbled,
            Mode::Up => (false, false),
            Mode::Cut => (true, false),
            Mode::Lagging => (false, true),
            Mode::CutAndLagging => (true, true),
        };
        let named = |name: &&String| {
            if query.prefix {
                name.starts_with(&query.name)
            } else {
                **name == query.name
            }
        };
        let names: Vec<&String> = state.rows.keys().filter(named).collect();
        if names.is_empty() {
            return Reply::NoSuchResource;
        }
        let mut view = Vec::new();
        let mut writes = 0;
        for name in names {
            let rows = &state.rows[name];
            let seen = rows.len() - usize::from(lagging && !rows.is_empty());
            writes += seen;
            view.extend(rows[..seen].iter().cloned());
        }
        view.sort_by_key(|row| (row.at, row.serial));
        let held = view.len();
        let through = query
            .span
            .filter(|_| cut)
            .map(|(since, until)| since + (until - since).div_ceil(2));
        let inside = |row: &Row| {
            query
                .span
                .is_none_or(|(since, until)| since <= row.at && row.at < through.unwrap_or(until))
        };
        let mut rows: Vec<Row> = view.into_iter().filter(inside).collect();
        let truncated = cut && query.span.is_none();
        if truncated {
            rows.truncate(rows.len().div_ceil(2));
        }
        Reply::Rows {
            rows,
            etag: format!("w{writes}"),
            held,
            lagging,
            through,
            truncated,
        }
    }
}

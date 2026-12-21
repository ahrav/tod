use std::collections::{BTreeMap, BTreeSet};

use crate::flaw::Flaw;

pub type Id = [u8; 16];

pub const DOWN: u8 = 1;
pub const PART: u8 = 2;
pub const LAG: u8 = 3;

#[derive(Clone, PartialEq, Eq)]
pub(crate) struct Item {
    pub revision: String,
    pub text: Vec<u8>,
    pub readers: BTreeSet<Id>,
    pub provenance: String,
}

pub(crate) struct Bound {
    pub workspace: Id,
    pub principal: Id,
    pub sources: BTreeSet<String>,
    pub find: bool,
    pub read: bool,
    pub epoch: u64,
    pub ends: u64,
    pub session: String,
}

pub(crate) type Log = Vec<(String, Option<Item>)>;

pub(crate) struct Seen {
    pub items: BTreeMap<String, Item>,
    pub view: String,
    pub behind: bool,
}

pub struct Provider {
    pub(crate) logs: BTreeMap<(Id, String), Log>,
    pub(crate) counts: BTreeMap<(Id, String, String), u64>,
    pub(crate) writes: u64,
    pub(crate) hidden: BTreeMap<(Id, Id, String, String), usize>,
    pub(crate) taken: BTreeSet<(Id, Id, String)>,
    pub(crate) up: bool,
    pub(crate) epoch: u64,
    pub(crate) minted: u64,
    pub(crate) bindings: BTreeMap<String, Bound>,
    pub(crate) scopes: BTreeMap<(Id, String), Id>,
    pub(crate) faults: BTreeMap<(Id, String), u8>,
    pub term: u64,
    pub needs_session: bool,
    pub earlier: bool,
    pub speaks: Option<u32>,
    pub party: Option<(Id, Id)>,
    pub(crate) asked: BTreeMap<(Id, Id), Id>,
    pub flaw: Flaw,
}

impl Provider {
    pub fn new(flaw: Flaw) -> Self {
        Self {
            logs: BTreeMap::new(),
            counts: BTreeMap::new(),
            writes: 0,
            hidden: BTreeMap::new(),
            taken: BTreeSet::new(),
            up: true,
            epoch: 0,
            minted: 0,
            bindings: BTreeMap::new(),
            scopes: BTreeMap::new(),
            faults: BTreeMap::new(),
            term: 600_000,
            needs_session: false,
            earlier: false,
            speaks: None,
            party: None,
            asked: BTreeMap::new(),
            flaw,
        }
    }

    pub(crate) fn is(&self, flaw: Flaw) -> bool {
        cfg!(feature = "mutants") && self.flaw == flaw
    }

    pub(crate) fn place(&self, workspace: Id) -> Id {
        if self.is(Flaw::EntriesKeyedWithoutTheWorkspace) {
            [0; 16]
        } else {
            workspace
        }
    }

    pub fn record(
        &mut self,
        workspace: Id,
        source: &str,
        key: &str,
        text: &[u8],
        readers: BTreeSet<Id>,
        provenance: &str,
    ) -> String {
        let workspace = self.place(workspace);
        self.writes += 1;
        let located = (workspace, source.to_owned(), key.to_owned());
        let count = self.counts.entry(located).or_default();
        *count += 1;
        let revision = match self.flaw {
            Flaw::RevisionsFromOneCount if cfg!(feature = "mutants") => format!("w{}", self.writes),
            Flaw::RevisionHoldsADigest if cfg!(feature = "mutants") => {
                let sum = text
                    .iter()
                    .fold(0u64, |sum, byte| sum.wrapping_mul(31) + u64::from(*byte));
                format!("d{sum:x}-{count}")
            }
            Flaw::RevisionHoldsTheText if cfg!(feature = "mutants") => {
                format!("{count}:{}", String::from_utf8_lossy(text))
            }
            _ => format!("r{count}"),
        };
        let item = Item {
            revision: revision.clone(),
            text: text.to_vec(),
            readers,
            provenance: provenance.to_owned(),
        };
        let log = self.logs.entry((workspace, source.to_owned())).or_default();
        log.push((key.to_owned(), Some(item)));
        revision
    }
}

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use tod_core::ports::clock::{Clock, InMemoryClock};
use tod_core::ports::retrieval::fixture::Set;
use tod_core::ports::retrieval::{
    Declined, Factory, InMemoryRetrieval, Logged, Retrieval, Revision, Staging,
};
use tod_core::records::Timestamp;

pub const FILES: [&str; 6] = [
    "records.json",
    "cases/outcomes.json",
    "cases/hidden-match.json",
    "cases/changed-revision.json",
    "cases/replay-and-fresh.json",
    "cases/faults-and-recovery.json",
];

pub fn directory() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/retrieval/v1")
}

pub fn layout(root: &Path) -> Vec<String> {
    let mut found = Vec::new();
    let mut folders = vec![(root.to_path_buf(), String::new())];
    while let Some((folder, prefix)) = folders.pop() {
        for entry in std::fs::read_dir(folder).expect("the fixture directory reads") {
            let entry = entry.expect("an entry reads");
            let name = format!("{prefix}{}", entry.file_name().to_string_lossy());
            let kind = entry.file_type().expect("an entry's type reads");
            if kind.is_dir() {
                folders.push((entry.path(), format!("{name}/")));
            } else if !kind.is_file() {
                found.push(format!("{name} is no regular file"));
            } else if name.ends_with(".json") {
                found.push(name);
            }
        }
    }
    found.sort();
    found
}

pub fn texts() -> Vec<(&'static str, String)> {
    let read = |name: &'static str| {
        let text = std::fs::read_to_string(directory().join(name));
        (name, text.unwrap_or_else(|error| panic!("{name}: {error}")))
    };
    FILES.map(read).to_vec()
}

pub fn load() -> Set {
    parse(&texts()).unwrap_or_else(|refusal| panic!("{refusal}"))
}

#[derive(serde::Deserialize)]
struct Header {
    #[serde(default)]
    format: serde_json::Value,
    #[serde(default)]
    contract: serde_json::Value,
}

pub fn parse(texts: &[(&str, String)]) -> Result<Set, String> {
    let mut records = None;
    let mut files = Vec::new();
    for (name, text) in texts {
        let malformed = |error: serde_json::Error| format!("{name}: {error}");
        let header: Header = serde_json::from_str(text).map_err(malformed)?;
        if header.format != 1 {
            return Err(format!("{name}: the fixture's format is 1"));
        }
        if header.contract != 1 {
            return Err(format!("{name}: the fixture's contract version is 1"));
        }
        if *name == FILES[0] {
            records = Some(serde_json::from_str(text).map_err(malformed)?);
        } else {
            files.push((
                (*name).to_owned(),
                serde_json::from_str(text).map_err(malformed)?,
            ));
        }
    }
    let records = records.ok_or_else(|| format!("the set holds {}", FILES[0]))?;
    Ok(Set { records, files })
}

pub type Staged = Arc<Mutex<Vec<(Staging, Option<Revision>)>>>;

pub type Lay = fn(&InMemoryRetrieval, &Staging, &[(Staging, Option<Revision>)]) -> Option<Revision>;

pub struct Scripted {
    pub provider: Arc<InMemoryRetrieval>,
    pub port: Arc<dyn Retrieval>,
    pub clock: Arc<InMemoryClock>,
    pub staged: Staged,
    pub lay: Lay,
}

impl Scripted {
    pub fn new() -> Self {
        Self::wrapped(|provider, _| provider)
    }

    pub fn wrapped(
        port: impl FnOnce(Arc<InMemoryRetrieval>, Staged) -> Arc<dyn Retrieval>,
    ) -> Self {
        let provider = Arc::new(InMemoryRetrieval::default());
        let staged = Staged::default();
        Self {
            port: port(Arc::clone(&provider), Arc::clone(&staged)),
            provider,
            clock: Arc::new(InMemoryClock::new(Timestamp::from_millis(1_000_000))),
            staged,
            lay,
        }
    }
}

pub fn lay(
    provider: &InMemoryRetrieval,
    staging: &Staging,
    _: &[(Staging, Option<Revision>)],
) -> Option<Revision> {
    match staging {
        Staging::Record(entry) => return Some(provider.record(entry.clone())),
        Staging::Delete(workspace, source, key) => {
            provider.delete(*workspace, source.clone(), key.clone())
        }
        Staging::Hide(identity, source, key) => {
            provider.hide(*identity, source.clone(), key.clone())
        }
        Staging::TakeSource(identity, source) => provider.take_source(*identity, source.clone()),
        Staging::Available(available) => provider.set_available(*available),
        Staging::Restart => provider.restart(),
        Staging::Fault(workspace, source, fault) => {
            provider.fault(*workspace, source.clone(), *fault)
        }
        Staging::HoldReply | Staging::ClearFaults => {}
    }
    None
}

impl Factory for Scripted {
    fn port(&self) -> &dyn Retrieval {
        &*self.port
    }

    fn now(&self) -> Timestamp {
        self.clock.now()
    }

    fn stage(&self, staging: &Staging) -> Result<Option<Revision>, Declined> {
        let mut staged = self.staged.lock().unwrap_or_else(PoisonError::into_inner);
        let revision = (self.lay)(&self.provider, staging, &staged);
        match staging {
            Staging::HoldReply => {
                let (provider, clock) = (Arc::downgrade(&self.provider), Arc::clone(&self.clock));
                self.provider.on_call(Box::new(move || {
                    let requests = provider.upgrade().map(|provider| provider.requests());
                    let deadline =
                        requests
                            .as_ref()
                            .and_then(|requests| requests.last())
                            .map(|request| match request {
                                Logged::Bind(request) => request.call.deadline,
                                Logged::Find(request) => request.call.deadline,
                                Logged::Read(request) => request.call.deadline,
                            });
                    if let Some(deadline) = deadline {
                        clock.set(Timestamp::from_millis(deadline.as_millis() + 1));
                    }
                }));
            }
            Staging::ClearFaults => {
                self.provider.clear_faults();
                self.provider.on_call(Box::new(|| {}));
            }
            Staging::Record(_)
            | Staging::Delete(..)
            | Staging::Hide(..)
            | Staging::TakeSource(..)
            | Staging::Available(_)
            | Staging::Restart
            | Staging::Fault(..) => {}
        }
        staged.push((staging.clone(), revision.clone()));
        Ok(revision)
    }
}

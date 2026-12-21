use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use tod_core::ports::clock::{Clock, InMemoryClock};
use tod_core::ports::retrieval::fixture::Set;
use tod_core::ports::retrieval::{
    BindAnswer, BindRequest, Binding, BindingId, Declined, Factory, InMemoryRetrieval, Logged,
    Reply, Retrieval, Revision, Staging,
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
    texts_in(&directory())
}

pub fn texts_in(root: &Path) -> Vec<(&'static str, String)> {
    let mut files = FILES.map(str::to_owned).to_vec();
    files.sort();
    let folder = std::fs::symlink_metadata(root).is_ok_and(|meta| meta.is_dir());
    assert!(folder, "SP-11 row 1: the fixture directory is a folder");
    assert_eq!(
        layout(root),
        files,
        "SP-11 row 1: the directory holds the six files"
    );
    let read = |name: &'static str| {
        let text = std::fs::read_to_string(root.join(name));
        (name, text.unwrap_or_else(|error| panic!("{name}: {error}")))
    };
    FILES.map(read).to_vec()
}

pub fn load() -> Set {
    parse(&texts()).unwrap_or_else(|refusal| panic!("{refusal}"))
}

pub fn only(file: &str, case: Option<&str>) -> Set {
    let mut set = load();
    set.files.retain(|(name, _)| name == file);
    for (_, cases) in &mut set.files {
        cases
            .cases
            .retain(|played| case.is_none_or(|case| played.id == case));
    }
    set
}

#[derive(Default)]
pub struct Bindings(Mutex<BTreeMap<BindingId, Binding>>);

impl Bindings {
    pub fn bind(&self, provider: &dyn Retrieval, request: &BindRequest) -> Reply<BindAnswer> {
        let reply = provider.bind(request);
        let answer = reply.clone().accept(&request.call, request.call.deadline);
        if let Ok(BindAnswer::Bound(offer)) = answer {
            let binding = request
                .take(offer)
                .expect("the provider's binding stands within its request");
            let mut bindings = self.0.lock().unwrap_or_else(PoisonError::into_inner);
            bindings.insert(binding.id().clone(), binding);
        }
        reply
    }

    pub fn get(&self, id: &BindingId) -> Option<Binding> {
        let bindings = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        bindings.get(id).cloned()
    }
}

#[derive(serde::Deserialize)]
struct Format {
    #[serde(default)]
    format: serde_json::Value,
}

#[derive(serde::Deserialize)]
struct Contract {
    #[serde(default)]
    contract: serde_json::Value,
}

pub fn parse(texts: &[(&str, String)]) -> Result<Set, String> {
    let mut records = None;
    let mut files = Vec::new();
    for (name, text) in texts {
        let malformed = |error: serde_json::Error| format!("{name}: {error}");
        let header: Format = serde_json::from_str(text).map_err(malformed)?;
        if header.format != 1 {
            return Err(format!("{name}: the fixture's format is 1"));
        }
        let header: Contract = serde_json::from_str(text).map_err(malformed)?;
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
    fn clear_faults(&self) {
        self.provider.clear_faults();
        self.provider.on_call(Box::new(|| {}));
    }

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
            Staging::ClearFaults => self.clear_faults(),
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

    fn reset_after_decline(&self) {
        self.clear_faults();
        self.provider.set_available(true);
    }
}

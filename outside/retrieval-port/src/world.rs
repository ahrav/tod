use std::collections::BTreeMap;

use tod_core::identity::WorkspaceId;
use tod_core::ports::retrieval::{
    BindAnswer, BindRequest, Binding, Call, Cover, Factory, FindAnswer, FindRequest, Freshness,
    Hit, InMemoryRetrieval, MemoryKey, ReadAnswer, ReadRequest, Refusal, Retrieval, Revision,
    SourceName, Staging,
};
use tod_core::records::{CorrelationId, Timestamp};

use crate::seeded::{Expected, Step};
use crate::wire::Made;

pub trait World {
    fn port(&self) -> &dyn Retrieval;
    fn lay(&self, staging: &Staging) -> Option<Revision>;
    fn now(&self) -> Timestamp;
}

impl World for Made {
    fn port(&self) -> &dyn Retrieval {
        Factory::port(self)
    }

    fn lay(&self, staging: &Staging) -> Option<Revision> {
        self.stage(staging).ok().flatten()
    }

    fn now(&self) -> Timestamp {
        Factory::now(self)
    }
}

#[derive(Default)]
pub struct Scripted(pub InMemoryRetrieval);

impl World for Scripted {
    fn port(&self) -> &dyn Retrieval {
        &self.0
    }

    fn lay(&self, staging: &Staging) -> Option<Revision> {
        match staging {
            Staging::Record(entry) => return Some(self.0.record(entry.clone())),
            Staging::Delete(workspace, source, key) => {
                self.0.delete(*workspace, source.clone(), key.clone())
            }
            Staging::Hide(identity, source, key) => {
                self.0.hide(*identity, source.clone(), key.clone())
            }
            Staging::TakeSource(identity, source) => self.0.take_source(*identity, source.clone()),
            Staging::Available(up) => self.0.set_available(*up),
            Staging::Restart => self.0.restart(),
            Staging::Fault(workspace, source, fault) => {
                self.0.fault(*workspace, source.clone(), *fault)
            }
            Staging::ClearFaults => self.0.clear_faults(),
            Staging::HoldReply => {}
        }
        None
    }

    fn now(&self) -> Timestamp {
        Timestamp::from_millis(1_000_000)
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Told {
    pub kind: String,
    pub covers: String,
    pub more: bool,
    pub count: usize,
    pub set: String,
    pub ranked: String,
    pub every: bool,
    pub body: String,
}

type Labels = BTreeMap<(WorkspaceId, SourceName, MemoryKey), Vec<Revision>>;

pub struct Player<'a> {
    pub world: &'a dyn World,
    labels: Labels,
    slots: Vec<Option<Binding>>,
    calls: u128,
}

impl<'a> Player<'a> {
    pub fn new(world: &'a dyn World, slots: usize) -> Self {
        Self {
            world,
            labels: Labels::new(),
            slots: vec![None; slots],
            calls: 0,
        }
    }

    fn call(&mut self) -> Call {
        self.calls += 1;
        let id = CorrelationId::mint(Timestamp::from_millis(0), self.calls).expect("time 0");
        Call {
            id,
            deadline: Timestamp::from_millis(self.world.now().as_millis() + 1_000),
        }
    }

    fn label(
        &self,
        workspace: WorkspaceId,
        source: &SourceName,
        key: &MemoryKey,
        revision: &Revision,
    ) -> String {
        let made = self.labels.get(&(workspace, source.clone(), key.clone()));
        let place = made.and_then(|made| made.iter().position(|known| known == revision));
        place.map_or_else(|| "unknown".to_owned(), |place| (place + 1).to_string())
    }

    pub fn play(&mut self, step: &Step) -> Option<Told> {
        match step {
            Step::Stage(staging) => {
                let made = self.world.lay(staging);
                if let (Staging::Record(entry), Some(revision)) = (staging, made) {
                    let located = (entry.workspace, entry.source.clone(), entry.key.clone());
                    self.labels.entry(located).or_default().push(revision);
                }
                None
            }
            Step::Bind {
                slot,
                identity,
                sources,
                operations,
                session,
                versions,
            } => {
                let request = BindRequest {
                    call: self.call(),
                    identity: *identity,
                    sources: sources.iter().cloned().collect(),
                    operations: operations.clone(),
                    session: session.clone(),
                    versions: versions.clone(),
                };
                let reply = self.world.port().bind(&request);
                let kind = match reply.accept(&request.call, self.world.now()) {
                    Ok(BindAnswer::Bound(offer)) => match request.take(offer) {
                        Some(binding) => {
                            let told = (binding.version(), binding.sources(), binding.operations());
                            self.slots[*slot] = Some(binding.clone());
                            format!("bound {told:?}")
                        }
                        None => "bound and not taken".to_owned(),
                    },
                    Ok(BindAnswer::Refused(Refusal::Version(accepts))) => {
                        format!("refused version {accepts:?}")
                    }
                    Ok(BindAnswer::Refused(refusal)) => format!("refused {refusal:?}"),
                    Err(dropped) => format!("dropped {dropped:?}"),
                };
                if !kind.starts_with("bound (") {
                    self.slots[*slot] = None;
                }
                Some(Told {
                    kind,
                    ..Told::default()
                })
            }
            Step::Find {
                slot,
                query,
                sources,
                candidates,
                limit,
            } => {
                let binding = self.slots[*slot].clone()?;
                let request = FindRequest {
                    call: self.call(),
                    binding: binding.id().clone(),
                    query: query.clone(),
                    sources: sources.clone(),
                    candidates: candidates.clone(),
                    limit: *limit,
                };
                let reply = self.world.port().find(&request);
                Some(
                    match reply.accept(&request.call, self.world.now(), &binding) {
                        Ok(FindAnswer::Found(found)) => {
                            let workspace = binding.identity().workspace();
                            let names = found.hits.iter().map(|hit| match hit {
                                Hit::Record(key, version) => format!("{key:?}@{version}"),
                                Hit::Memory(source, key, revision) => {
                                    let label = self.label(workspace, source, key, revision);
                                    format!("{}.{}@{label}", source.as_str(), key.as_str())
                                }
                            });
                            let ranked: Vec<String> = names.collect();
                            let mut set = ranked.clone();
                            set.sort();
                            let words = found.covers.iter().map(|(source, cover)| {
                                let word = match cover {
                                    Cover::Whole(Freshness::Behind(_)) => "whole behind",
                                    Cover::Whole(Freshness::Current(_) | Freshness::Unstated) => {
                                        "whole"
                                    }
                                    Cover::Part(Freshness::Behind(_)) => "part behind",
                                    Cover::Part(Freshness::Current(_) | Freshness::Unstated) => {
                                        "part"
                                    }
                                    Cover::Denied => "denied",
                                    Cover::Unavailable => "unavailable",
                                };
                                format!("{}:{word}", source.as_str())
                            });
                            let covers = words.collect::<Vec<_>>().join(",");
                            Told {
                                kind: "found".to_owned(),
                                every: !found.more && !covers.contains("part"),
                                covers,
                                more: found.more,
                                count: ranked.len(),
                                set: set.join(","),
                                ranked: ranked.join(","),
                                body: String::new(),
                            }
                        }
                        Ok(answer) => Told {
                            kind: format!("{answer:?}"),
                            ..Told::default()
                        },
                        Err(dropped) => Told {
                            kind: format!("dropped {dropped:?}"),
                            ..Told::default()
                        },
                    },
                )
            }
            Step::Read {
                slot,
                source,
                key,
                expected,
            } => {
                let binding = self.slots[*slot].clone()?;
                let workspace = binding.identity().workspace();
                let made = self.labels.get(&(workspace, source.clone(), key.clone()));
                let expected = match expected {
                    Expected::Label(place) => made.and_then(|made| made.get(place - 1)).cloned(),
                    Expected::Text(_) => None,
                };
                let expected =
                    expected.unwrap_or_else(|| Revision::new("unrecorded").expect("a revision"));
                let request = ReadRequest {
                    call: self.call(),
                    binding: binding.id().clone(),
                    source: source.clone(),
                    key: key.clone(),
                    expected,
                };
                let reply = self.world.port().read(&request);
                Some(
                    match reply.accept(&request.call, self.world.now(), &binding) {
                        Ok(ReadAnswer::Content(served)) => {
                            let label = self.label(workspace, source, key, &served.revision);
                            let behind = matches!(served.freshness, Freshness::Behind(_));
                            let text =
                                String::from_utf8_lossy(served.content.as_bytes()).into_owned();
                            let body = format!(
                                "{text} @{label} {} behind={behind}",
                                served.provenance.as_str()
                            );
                            Told {
                                kind: "content".to_owned(),
                                body,
                                ..Told::default()
                            }
                        }
                        Ok(ReadAnswer::Changed(revision)) => {
                            let body = self.label(workspace, source, key, &revision);
                            Told {
                                kind: "changed".to_owned(),
                                body,
                                ..Told::default()
                            }
                        }
                        Ok(answer) => Told {
                            kind: format!("{answer:?}"),
                            ..Told::default()
                        },
                        Err(dropped) => Told {
                            kind: format!("dropped {dropped:?}"),
                            ..Told::default()
                        },
                    },
                )
            }
        }
    }
}

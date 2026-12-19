use crate::consumer::{Consumer, Entry, FindEnd, Lack, Lacking, ReadEnd};
use crate::flaw::Flaw;
use crate::wire::{Cause, Coverage, Freshness, Gap, Key, Provenance, Revision, Source, Tick};
use crate::world::Link;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Need {
    pub query: &'static str,
    pub sources: Vec<Source>,
    pub needed: Vec<Source>,
    pub limit: usize,
    pub wait: Tick,
    pub tries: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    pub source: Source,
    pub key: Key,
    pub revision: Revision,
    pub content: String,
    pub provenance: Provenance,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Evidence {
    pub items: Vec<Item>,
    pub count: usize,
    pub more: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Verdict {
    Go(Evidence),
    Stop(Vec<Lack>),
    Cancelled,
}

impl Consumer {
    pub fn gather(&mut self, link: &mut dyn Link, need: &Need) -> Verdict {
        let mut tries = need.tries.max(1);
        loop {
            tries -= 1;
            let Some((evidence, lacks)) = self.attempt(link, need) else {
                return Verdict::Cancelled;
            };
            let needed = |lack: &Lack| need.needed.contains(&lack.source);
            let denied = |lack: &Lack| lack.why == Lacking::Denied && needed(lack);
            let settled = lacks.iter().any(denied) && self.flaw != Flaw::RetriesDenial;
            if !lacks.is_empty() && tries > 0 && !settled {
                continue;
            }
            if self.flaw != Flaw::DropsGaps {
                self.record.extend(lacks.iter().copied().map(Entry::Gap));
            }
            if lacks.iter().any(needed) && self.flaw != Flaw::GoesOn {
                return Verdict::Stop(lacks);
            }
            return Verdict::Go(evidence);
        }
    }

    fn attempt(&mut self, link: &mut dyn Link, need: &Need) -> Option<(Evidence, Vec<Lack>)> {
        let every = |why: Lacking| {
            let lack = |source: &Source| Lack {
                source: *source,
                key: None,
                why,
            };
            Some((Evidence::default(), need.sources.iter().map(lack).collect()))
        };
        let found = match self.find(link, need.query, &need.sources, need.limit, need.wait) {
            FindEnd::Found(found) => found,
            FindEnd::Cancelled => return None,
            FindEnd::NoReply if self.flaw == Flaw::NoReplyAsEmpty => {
                return Some((Evidence::default(), Vec::new()));
            }
            FindEnd::NoReply => return every(Lacking::NoReply),
            FindEnd::Rejected(_) => return every(Lacking::Rejected),
            FindEnd::Unbound => return every(Lacking::Denied),
        };
        let mut lacks = Vec::new();
        for source in &need.sources {
            let mut lack = |why: Lacking| {
                lacks.push(Lack {
                    source: *source,
                    key: None,
                    why,
                })
            };
            let has = |cause: Cause| {
                let gap = Gap {
                    source: *source,
                    cause,
                };
                found.gaps.contains(&gap)
            };
            let bare_denial = self.picks.bare_gap_is_denial && has(Cause::Unstated);
            let Some(report) = found.sources.get(source) else {
                if found.unreported.contains(source) {
                    lack(Lacking::Unreported);
                }
                continue;
            };
            match report.coverage {
                Coverage::Whole => {}
                Coverage::Part => lack(Lacking::Part),
                Coverage::None if has(Cause::Denied) || bare_denial => lack(Lacking::Denied),
                Coverage::None => lack(Lacking::Unavailable),
            }
            if report.freshness == Some(Freshness::Behind) {
                lack(Lacking::Stale);
            }
        }
        let mut items = Vec::new();
        for hit in &found.hits {
            let why = match self.read(link, hit.source, hit.key, need.wait) {
                ReadEnd::Content {
                    content,
                    revision,
                    provenance,
                } => {
                    items.push(Item {
                        source: hit.source,
                        key: hit.key,
                        revision,
                        content,
                        provenance,
                    });
                    continue;
                }
                ReadEnd::Missing => continue,
                ReadEnd::Cancelled => return None,
                ReadEnd::Changed => Lacking::Changed,
                ReadEnd::Denied | ReadEnd::Unbound => Lacking::Denied,
                ReadEnd::Unavailable => Lacking::Unavailable,
                ReadEnd::NoReply => Lacking::NoReply,
                ReadEnd::Rejected(_) | ReadEnd::Unseen => Lacking::Rejected,
            };
            lacks.push(Lack {
                source: hit.source,
                key: Some(hit.key),
                why,
            });
        }
        let denied_read = |lack: &Lack| lack.key.is_some() && lack.why == Lacking::Denied;
        let blocked = lacks.iter().any(|lack| need.needed.contains(&lack.source));
        let confirms = self.picks.confirms_by_find && !items.is_empty() && !blocked;
        let asks_after = self.picks.finds_after_denied && lacks.iter().any(denied_read);
        if confirms || asks_after {
            match self.find(link, need.query, &need.sources, need.limit, need.wait) {
                FindEnd::Found(second) => {
                    let picks = self.picks;
                    for (source, key) in
                        crate::confirm::confirm(picks, &second, &mut items, &mut lacks)
                    {
                        self.forget(source, key);
                    }
                }
                FindEnd::Cancelled => return None,
                _ => return every(Lacking::NoReply),
            }
        }
        let count = match self.flaw {
            Flaw::CountsHits => found.hits.len(),
            _ => items.len(),
        };
        let evidence = Evidence {
            items,
            count,
            more: found.cut,
        };
        Some((evidence, lacks))
    }
}

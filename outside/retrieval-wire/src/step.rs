use crate::consumer::{BindEnd, Consumer, Entry, FindEnd, Lack, Lacking, ReadEnd};
use crate::flaw::Flaw;
use crate::wire::{Key, Provenance, Revision, Source, Tick};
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
        let verdict = self.gathered(link, need);
        if self.picks.binds_each_step {
            self.unbind();
        }
        verdict
    }

    fn gathered(&mut self, link: &mut dyn Link, need: &Need) -> Verdict {
        let mut tries = match self.picks.one_try {
            true => 1,
            false => need.tries.max(1),
        };
        let mut rebinds = u32::from(self.picks.rebinds);
        loop {
            tries -= 1;
            if self.picks.rebinds_ahead && self.past_end(link) {
                self.rebind(link);
            }
            let Some((evidence, lacks)) = self.attempt(link, need) else {
                return Verdict::Cancelled;
            };
            let ended = lacks.iter().any(|lack| lack.why == Lacking::Ended);
            if rebinds > 0 && ended {
                rebinds -= 1;
                match self.rebind(link) {
                    Some(BindEnd::Bound) => {
                        tries += 1;
                        continue;
                    }
                    Some(BindEnd::Cancelled) => return Verdict::Cancelled,
                    _ => {}
                }
            }
            if ended && self.picks.ends_as_ruled {
                self.unbind();
                self.record.extend(lacks.iter().copied().map(Entry::Gap));
                return Verdict::Stop(lacks);
            }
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
            FindEnd::Ended => return every(Lacking::Ended),
        };
        let mut lacks = crate::lacks::of_sources(self.picks, &need.sources, &found);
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
                ReadEnd::Ended => return every(Lacking::Ended),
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
        let denied_source = |lack: &Lack| {
            let source = lack.key.is_none() && lack.why == Lacking::Denied;
            source && need.needed.contains(&lack.source)
        };
        let settled = lacks.iter().any(denied_source);
        let asks_after = self.picks.finds_after_denied && lacks.iter().any(denied_read);
        let asks_after = asks_after && !settled;
        let mut more = found.cut;
        if confirms || asks_after {
            match self.find(link, need.query, &need.sources, need.limit, need.wait) {
                FindEnd::Found(second) => {
                    more |= second.cut;
                    let fresh = crate::lacks::of_sources(self.picks, &need.sources, &second);
                    let picks = self.picks;
                    for (source, key) in
                        crate::confirm::confirm(picks, &second, &mut items, &mut lacks)
                    {
                        self.forget(source, key);
                    }
                    for lack in fresh {
                        if !lacks.contains(&lack) {
                            lacks.push(lack);
                        }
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
        let evidence = Evidence { items, count, more };
        Some((evidence, lacks))
    }
}

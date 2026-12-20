use super::Each;
use super::lacks::of_sources;
use crate::consumer::{BindEnd, Entry, FindEnd, Lack, Lacking, ReadEnd};
use crate::step::{Evidence, Item, Need, Verdict};
use crate::wire::Source;
use crate::world::Link;

pub(super) type Attempt = Option<(Evidence, Vec<Lack>)>;

impl Each {
    /// All attempts of one step share one binding, and `step` releases it before it returns.
    pub fn step(
        &mut self,
        link: &mut dyn Link,
        principal: &'static str,
        sources: &[Source],
        session: Option<&'static str>,
        need: &Need,
    ) -> Verdict {
        if self.by.records.is_on() {
            return self.recorded(link, principal, session, need);
        }
        let verdict = match self.bind(link, principal, sources, session) {
            BindEnd::Bound if self.by.companion => self.gather(link, need),
            BindEnd::Bound => self.call(link, need),
            BindEnd::Cancelled => Verdict::Cancelled,
            end => {
                let lacks = Self::every(need, Self::lack_of_bind(&end));
                self.conclude(need, Evidence::default(), lacks)
            }
        };
        self.held = None;
        verdict
    }

    fn call(&mut self, link: &mut dyn Link, need: &Need) -> Verdict {
        let mut tries = need.tries.max(1);
        loop {
            tries -= 1;
            let Some((evidence, lacks)) = self.attempt(link, need) else {
                return Verdict::Cancelled;
            };
            if lacks.iter().any(|lack| lack.why == Lacking::Ended) {
                return self.conclude(need, evidence, lacks);
            }
            if !lacks.is_empty() && tries > 0 && !Self::settled(&lacks) {
                continue;
            }
            return self.conclude(need, evidence, lacks);
        }
    }

    fn stop(&mut self, lacks: Vec<Lack>) -> Verdict {
        self.record.extend(lacks.iter().copied().map(Entry::Gap));
        Verdict::Stop(lacks)
    }

    fn settled(lacks: &[Lack]) -> bool {
        lacks.iter().any(|lack| lack.why == Lacking::Denied)
    }

    pub fn conclude(&mut self, need: &Need, evidence: Evidence, lacks: Vec<Lack>) -> Verdict {
        if lacks.iter().any(|lack| need.needed.contains(&lack.source)) {
            return self.stop(lacks);
        }
        self.record.extend(lacks.iter().copied().map(Entry::Gap));
        Verdict::Go(evidence)
    }

    fn every(need: &Need, why: Lacking) -> Vec<Lack> {
        let lack = |source| Lack {
            source,
            key: None,
            why,
        };
        need.sources.iter().copied().map(lack).collect()
    }

    fn lack_of_bind(end: &BindEnd) -> Lacking {
        match end {
            BindEnd::NoReply => Lacking::NoReply,
            BindEnd::Rejected(_) => Lacking::Rejected,
            _ => Lacking::Denied,
        }
    }

    pub(super) fn lack_of_find(end: &FindEnd) -> Lacking {
        match end {
            FindEnd::NoReply => Lacking::NoReply,
            FindEnd::Rejected(_) => Lacking::Rejected,
            FindEnd::Ended => Lacking::Ended,
            _ => Lacking::Denied,
        }
    }

    pub(super) fn lack_of_read(end: &ReadEnd) -> Lacking {
        match end {
            ReadEnd::Changed => Lacking::Changed,
            ReadEnd::Unavailable => Lacking::Unavailable,
            ReadEnd::NoReply => Lacking::NoReply,
            ReadEnd::Rejected(_) | ReadEnd::Unseen => Lacking::Rejected,
            _ => Lacking::Denied,
        }
    }
}

impl Each {
    fn attempt(&mut self, link: &mut dyn Link, need: &Need) -> Attempt {
        let found = match self.find(link, need.query, &need.sources, need.limit, need.wait) {
            FindEnd::Found(found) => found,
            FindEnd::Cancelled => return None,
            end => {
                let lacks = Self::every(need, Self::lack_of_find(&end));
                return Some((Evidence::default(), lacks));
            }
        };
        let mut lacks = of_sources(&need.sources, &found);
        let mut items = Vec::new();
        let ends = self.reads(link, &found.hits, need.wait)?;
        for (hit, end) in found.hits.iter().zip(ends) {
            let (source, key) = (hit.source, hit.key);
            match end {
                ReadEnd::Content {
                    content,
                    revision,
                    provenance,
                } => items.push(Item {
                    source,
                    key,
                    revision,
                    content,
                    provenance,
                }),
                ReadEnd::Missing => {}
                ReadEnd::Ended => {
                    lacks.extend(Self::every(need, Lacking::Ended));
                    break;
                }
                ReadEnd::Denied => {
                    let lack = Lack {
                        source,
                        key: None,
                        why: Lacking::Denied,
                    };
                    if !lacks.contains(&lack) {
                        lacks.push(lack);
                    }
                }
                end => lacks.push(Lack {
                    source,
                    key: Some(key),
                    why: Self::lack_of_read(&end),
                }),
            }
        }
        let lost = |source| {
            let denied = Lack {
                source,
                key: None,
                why: Lacking::Denied,
            };
            lacks.contains(&denied)
        };
        items.retain(|item: &Item| !lost(item.source));
        let count = items.len();
        let more = found.cut;
        Some((Evidence { items, count, more }, lacks))
    }
}

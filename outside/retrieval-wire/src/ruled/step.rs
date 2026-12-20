use super::Ruled;
use super::lacks::of_sources;
use crate::consumer::{BindEnd, Entry, FindEnd, Lack, Lacking, ReadEnd};
use crate::step::{Evidence, Item, Need, Verdict};
use crate::world::Link;

type Attempt = Option<(Evidence, Vec<Lack>)>;

impl Ruled {
    pub fn gather(&mut self, link: &mut dyn Link, need: &Need) -> Verdict {
        let mut tries = need.tries.max(1);
        let mut rebinds = 1;
        loop {
            tries -= 1;
            let Some((evidence, lacks)) = self.attempt(link, need) else {
                return Verdict::Cancelled;
            };
            let ended = lacks.iter().any(|lack| lack.why == Lacking::Ended);
            if ended && rebinds > 0 {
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
            if ended {
                return self.stop_at_an_end(lacks);
            }
            if !lacks.is_empty() && tries > 0 && !Self::settled(need, &lacks) {
                continue;
            }
            return self.conclude(need, evidence, lacks);
        }
    }

    fn stop_at_an_end(&mut self, lacks: Vec<Lack>) -> Verdict {
        self.forget();
        self.record.extend(lacks.iter().copied().map(Entry::Gap));
        Verdict::Stop(lacks)
    }

    fn settled(need: &Need, lacks: &[Lack]) -> bool {
        let denied =
            |lack: &Lack| lack.why == Lacking::Denied && need.needed.contains(&lack.source);
        lacks.iter().any(denied)
    }

    fn conclude(&mut self, need: &Need, evidence: Evidence, lacks: Vec<Lack>) -> Verdict {
        self.record.extend(lacks.iter().copied().map(Entry::Gap));
        if lacks.iter().any(|lack| need.needed.contains(&lack.source)) {
            return Verdict::Stop(lacks);
        }
        Verdict::Go(evidence)
    }

    fn every(need: &Need, why: Lacking) -> Attempt {
        let lack = |source| Lack {
            source,
            key: None,
            why,
        };
        let lacks = need.sources.iter().copied().map(lack).collect();
        Some((Evidence::default(), lacks))
    }

    fn lack_of_find(end: &FindEnd) -> Lacking {
        match end {
            FindEnd::NoReply => Lacking::NoReply,
            FindEnd::Rejected(_) => Lacking::Rejected,
            FindEnd::Ended => Lacking::Ended,
            _ => Lacking::Denied,
        }
    }

    fn lack_of_read(end: &ReadEnd) -> Lacking {
        match end {
            ReadEnd::Changed => Lacking::Changed,
            ReadEnd::Unavailable => Lacking::Unavailable,
            ReadEnd::NoReply => Lacking::NoReply,
            ReadEnd::Rejected(_) | ReadEnd::Unseen => Lacking::Rejected,
            _ => Lacking::Denied,
        }
    }

    fn attempt(&mut self, link: &mut dyn Link, need: &Need) -> Attempt {
        let found = match self.find(link, need.query, &need.sources, need.limit, need.wait) {
            FindEnd::Found(found) => found,
            FindEnd::Cancelled => return None,
            end => return Self::every(need, Self::lack_of_find(&end)),
        };
        let mut lacks = of_sources(&need.sources, &found);
        let mut items = Vec::new();
        for hit in &found.hits {
            let (source, key) = (hit.source, hit.key);
            match self.read(link, source, key, need.wait) {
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
                ReadEnd::Cancelled => return None,
                ReadEnd::Ended => return Self::every(need, Lacking::Ended),
                end => lacks.push(Lack {
                    source,
                    key: Some(key),
                    why: Self::lack_of_read(&end),
                }),
            }
        }
        let count = items.len();
        let more = found.cut;
        Some((Evidence { items, count, more }, lacks))
    }
}

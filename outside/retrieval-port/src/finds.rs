use std::collections::BTreeSet;

use crate::flaw::Flaw;
use crate::frames::{In, Out};
use crate::provider::{DOWN, LAG, PART, Provider};
use crate::serve::holds;

enum Hit {
    Record(u32, u64),
    Memory(String, String, String),
}

impl Provider {
    pub(crate) fn find(
        &self,
        head: Out,
        binding: &str,
        frame: &mut In<'_>,
        now: u64,
    ) -> Option<Out> {
        let (query, sources) = (frame.text()?, frame.texts()?);
        let carried =
            (0..frame.word()?).map(|_| Some((frame.bytes()?, frame.long()?, frame.text()?)));
        let candidates: Vec<(&[u8], u64, String)> = carried.collect::<Option<_>>()?;
        let limit = usize::try_from(frame.word()?).ok()?;
        let late = self.is(Flaw::AnEndedBindingIsToldAheadOfAnOutage);
        if !self.up && !(late && self.live(binding, now).is_none()) {
            return Some(match self.is(Flaw::AnOutageAnswersAnEmptyResult) {
                true => sources.iter().fold(
                    head.byte(0).word(0).byte(0).word(sources.len() as u32),
                    |out, s| out.text(s).byte(0).byte(2).text(""),
                ),
                false => head.byte(1),
            });
        }
        let Some(bound) = self.live(binding, now) else {
            return Some(head.byte(if self.is(Flaw::AnEndedBindingReadsUnavailable) {
                1
            } else {
                2
            }));
        };
        let named: BTreeSet<&String> = sources.iter().collect();
        let keys: BTreeSet<&[u8]> = candidates.iter().map(|candidate| candidate.0).collect();
        let held = sources.iter().all(|source| bound.sources.contains(source));
        let formed = named.len() == sources.len()
            && keys.len() == candidates.len()
            && candidates.len() <= 64
            && !(sources.is_empty() && candidates.is_empty())
            && (1..=4096).contains(&query.len())
            && (1..=64).contains(&limit)
            && (bound.find || self.is(Flaw::AFindIsServedUnderABindingForRead))
            && (held || self.is(Flaw::AFindServesASourceNeverHeld));
        if !formed {
            return Some(head.byte(3));
        }
        let (workspace, principal) = (bound.workspace, self.served(bound));
        let (mut ranked, mut covers, mut unseen) = (Vec::new(), Vec::new(), false);
        if !candidates.is_empty() {
            let fault = self.faults.get(&(workspace, "tod".to_owned())).copied();
            let matched = candidates
                .iter()
                .enumerate()
                .filter(|(_, c)| holds(c.2.as_bytes(), query.as_bytes()));
            let matched: Vec<_> = if fault == Some(DOWN) {
                Vec::new()
            } else {
                matched.collect()
            };
            let half = if fault == Some(PART) {
                matched.len() / 2
            } else {
                matched.len()
            };
            let moved = u64::from(self.is(Flaw::ARecordHitStatesAnotherVersion));
            for (place, (index, candidate)) in matched.into_iter().enumerate() {
                ranked.push((Hit::Record(index as u32, candidate.1 + moved), place < half));
            }
            let word = match fault {
                Some(DOWN) => 3,
                Some(PART) if !self.is(Flaw::APartIsHandedOnAsTheWhole) => 1,
                _ => 0,
            };
            let stated = fault == Some(LAG) && !self.is(Flaw::ALagOfTheCandidatesIsNotStated);
            let (fresh, view) = if stated { (1, "t0") } else { (2, "") };
            if !self.is(Flaw::TheCoverOfTheCandidatesIsLeftOut) {
                covers.push(("tod".to_owned(), word, fresh, view.to_owned()));
            }
        }
        for source in &sources {
            let taken = self.taken.contains(&(workspace, principal, source.clone()));
            if taken && !self.is(Flaw::ATakenSourceStillGivesHits) {
                covers.push((source.clone(), 2, 2, String::new()));
                continue;
            }
            let fault = self.faults.get(&(workspace, source.clone())).copied();
            if fault == Some(DOWN) {
                let word = if self.is(Flaw::ASourceThatIsDownReadsWhole) {
                    0
                } else {
                    3
                };
                covers.push((source.clone(), word, 2, String::new()));
                continue;
            }
            let seen = self.seen(workspace, principal, source, fault == Some(LAG));
            let selects = self.is(Flaw::ASessionNameSelects);
            let matched = seen.items.iter().filter(|(_, item)| {
                let session = !selects
                    || item
                        .provenance
                        .contains(&format!("session={}", bound.session));
                session && holds(&item.text, query.as_bytes())
            });
            let matched: Vec<_> = matched.collect();
            let half = if fault == Some(PART) {
                matched.len() / 2
            } else {
                matched.len()
            };
            for (place, (key, item)) in matched.into_iter().enumerate() {
                let hit = Hit::Memory(source.clone(), key.clone(), item.revision.clone());
                ranked.push((hit, place < half));
            }
            let whole = self.whole(workspace, source);
            unseen |= whole.iter().any(|(key, item)| {
                !seen.items.contains_key(key) && holds(&item.text, query.as_bytes())
            });
            let part = fault == Some(PART) && !self.is(Flaw::APartIsHandedOnAsTheWhole);
            let word = if taken { 2 } else { u8::from(part) };
            let behind = seen.behind && !self.is(Flaw::ALagIsNotStated);
            covers.push((source.clone(), word, u8::from(behind), seen.view));
        }
        if unseen && self.is(Flaw::AHiddenMatchTurnsTheOrder) {
            ranked.reverse();
        }
        let room = limit + usize::from(self.is(Flaw::AFindPassesItsLimit));
        let searched = ranked.iter().filter(|(_, searched)| *searched).count();
        let mut hits: Vec<&Hit> = ranked
            .iter()
            .take(room)
            .filter(|(_, searched)| *searched)
            .map(|(hit, _)| hit)
            .collect();
        let mut more = searched > hits.len() && !self.is(Flaw::MoreIsNeverStated);
        more |= unseen && self.is(Flaw::AHiddenMatchMovesMore);
        more |= hits.is_empty() && self.is(Flaw::AnEmptyFindStatesMore);
        if let (Some(first), true) = (hits.first().copied(), self.is(Flaw::AHitIsGivenTwice)) {
            hits.push(first);
        }
        let out = head.byte(0).word(hits.len() as u32);
        let out = hits.iter().fold(out, |out, hit| match hit {
            Hit::Record(index, version) => out.byte(0).word(*index).long(*version),
            Hit::Memory(source, key, revision) => out.byte(1).text(source).text(key).text(revision),
        });
        let out = out.byte(u8::from(more)).word(covers.len() as u32);
        Some(covers.iter().fold(out, |out, (source, word, fresh, view)| {
            out.text(source).byte(*word).byte(*fresh).text(view)
        }))
    }
}

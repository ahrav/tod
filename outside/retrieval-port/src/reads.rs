use crate::flaw::Flaw;
use crate::frames::{In, Out};
use crate::provider::{DOWN, Item, LAG, Provider};

impl Provider {
    pub(crate) fn read(
        &self,
        head: Out,
        binding: &str,
        frame: &mut In<'_>,
        now: u64,
    ) -> Option<Out> {
        let (mut source, mut key, expected) = (frame.text()?, frame.text()?, frame.text()?);
        if self.is(Flaw::AKeyIsComparedWithoutItsCase) {
            key = key.to_lowercase();
        }
        if self.is(Flaw::ASourceNameIsComparedWithoutItsTrailingSpace) {
            source = source.trim_end().to_owned();
        }
        let late = self.is(Flaw::AnEndedBindingIsToldAheadOfAnOutage);
        if !self.up && !(late && self.live(binding, now).is_none()) {
            return Some(head.byte(4));
        }
        let Some(bound) = self.live(binding, now) else {
            return Some(head.byte(if self.is(Flaw::AnEndedBindingReadsUnavailable) {
                4
            } else {
                5
            }));
        };
        if !bound.read || !bound.sources.contains(&source) {
            return Some(head.byte(if self.is(Flaw::ASourceNeverHeldReadsDenied) {
                3
            } else {
                6
            }));
        }
        let (workspace, principal) = (bound.workspace, self.served(bound));
        let seen = self.seen(workspace, principal, &source, false);
        let current = seen.items.get(&key);
        if self.taken.contains(&(workspace, principal, source.clone())) {
            let absent = current.is_none() && self.is(Flaw::ADenialSpeaksOfTheKeysTheSourceHolds);
            let missing = absent || self.is(Flaw::ATakenSourceReadsMissing);
            return Some(head.byte(if missing { 2 } else { 3 }));
        }
        let fault = self.faults.get(&(workspace, source.clone())).copied();
        if fault == Some(DOWN) {
            return Some(head.byte(4));
        }
        let content = |item: &Item, behind: bool, view: &str| {
            let text = match self.is(Flaw::ContentIsCutAtSixteenBytes) {
                true => &item.text[..item.text.len().min(16)],
                false => &item.text[..],
            };
            let out = head_of(&head)
                .byte(0)
                .bytes(text)
                .text(&item.revision)
                .text(&item.provenance);
            out.byte(u8::from(behind)).text(view)
        };
        let Some(current) = current else {
            let kept = self.whole(workspace, &source).contains_key(&key);
            let denied = kept && self.is(Flaw::AHiddenKeyReadsDenied);
            return Some(head.byte(if denied { 3 } else { 2 }));
        };
        if fault == Some(LAG) {
            let old = self.seen(workspace, principal, &source, true);
            let stated = !self.is(Flaw::AReadStatesNoLag);
            match old.items.get(&key) {
                Some(item) if item.revision == expected => {
                    return Some(content(item, stated, &old.view));
                }
                Some(item) if current.revision != expected => {
                    return Some(head.byte(1).text(&item.revision));
                }
                None if current.revision != expected => return Some(head.byte(2)),
                Some(_) | None => {}
            }
        }
        let marked = fault == Some(LAG) && self.is(Flaw::TheCurrentContentIsMarkedBehindUnderALag);
        if current.revision == expected {
            return Some(content(current, marked, &seen.view));
        }
        if self.is(Flaw::TheCurrentContentIsServedInPlaceOfChanged) {
            let served = Item {
                revision: expected,
                ..current.clone()
            };
            return Some(content(&served, false, &seen.view));
        }
        let stands = match self.is(Flaw::ChangedCarriesTheExpectedRevision) {
            true => &expected,
            false => &current.revision,
        };
        Some(head.byte(1).text(stands))
    }
}

fn head_of(head: &Out) -> Out {
    Out(head.0.clone())
}

use std::collections::BTreeSet;

use crate::flaw::Flaw;
use crate::frames::{BIND, FIND, In, Out, READ, REPLY};
use crate::provider::{Bound, Id, Provider};

pub(crate) const VERSION: u32 = 1;

impl Provider {
    pub fn serve(&mut self, frame: &[u8], now: u64) -> Option<Vec<u8>> {
        let mut frame = In(frame);
        let (tag, id, _deadline) = (frame.byte()?, frame.id()?, frame.long()?);
        if tag == BIND {
            return self
                .bind(Out::tag(BIND | REPLY).id(id), id, &mut frame, now)
                .map(|out| out.0);
        }
        let binding = frame.text()?;
        let named = if self.is(Flaw::AReplyNamesNoBinding) {
            ""
        } else {
            binding.as_str()
        };
        let spoken = VERSION + u32::from(self.is(Flaw::AReplySpeaksAnotherVersion));
        let head = Out::tag(tag | REPLY).id(id).text(named).word(spoken);
        let answered = match tag {
            FIND => self.find(head, &binding, &mut frame, now),
            READ => self.read(head, &binding, &mut frame, now),
            _ => None,
        };
        answered.map(|out| out.0)
    }

    pub(crate) fn live(&self, binding: &str, now: u64) -> Option<&Bound> {
        let bound = self.bindings.get(binding)?;
        let started = bound.epoch == self.epoch || self.is(Flaw::ABindingOutlivesARestart);
        let timed = now < bound.ends || self.is(Flaw::ABindingOutlivesItsStatedEnd);
        (started && timed).then_some(bound)
    }

    pub(crate) fn served(&self, bound: &Bound) -> Id {
        let keyed = (bound.workspace, bound.session.clone());
        match self.scopes.get(&keyed) {
            Some(principal) if self.is(Flaw::AScopeIsKeyedBySessionName) => *principal,
            _ => bound.principal,
        }
    }

    fn bind(&mut self, out: Out, id: Id, frame: &mut In<'_>, now: u64) -> Option<Out> {
        let (workspace, principal) = (frame.id()?, frame.id()?);
        let (sources, operations) = (frame.texts()?, frame.texts()?);
        let session = match frame.byte()? {
            0 => String::new(),
            _ => frame.text()?,
        };
        let versions: Vec<u32> = (0..frame.word()?)
            .map(|_| frame.word())
            .collect::<Option<_>>()?;
        let offered = versions.contains(&VERSION) || self.is(Flaw::ABindAtAVersionNotOffered);
        let kept = self.is(Flaw::ABindGrantsATakenSource);
        let free = |source: &&String| {
            kept || !self
                .taken
                .contains(&(workspace, principal, (*source).clone()))
        };
        let granted: BTreeSet<&String> = sources.iter().filter(free).collect();
        let early = self.is(Flaw::ABindRefusesTheVersionAheadOfAnOutage) && !offered;
        if !self.up && !early {
            return Some(out.byte(4));
        }
        if operations.is_empty() && !self.is(Flaw::ABindWithNoOperationIsBound) {
            return Some(out.byte(5));
        }
        if self.needs_session && session.is_empty() {
            return Some(out.byte(3));
        }
        if !offered {
            let accepts: &[u32] = match self.flaw {
                Flaw::AVersionRefusalListsNothing if cfg!(feature = "mutants") => &[],
                Flaw::AVersionRefusalListsAnOfferedVersion if cfg!(feature = "mutants") => {
                    &versions
                }
                _ => &[VERSION],
            };
            let out = out.byte(1).word(u32::try_from(accepts.len()).ok()?);
            return Some(accepts.iter().fold(out, |out, version| out.word(*version)));
        }
        if !sources.is_empty() && granted.is_empty() {
            return Some(out.byte(2));
        }
        self.minted += 1;
        let name = if self.is(Flaw::ABindingIdIsGivenAgainBehindARestart) {
            format!(
                "b-{}",
                self.bindings
                    .values()
                    .filter(|b| b.epoch == self.epoch)
                    .count()
            )
        } else {
            format!("b{}-{}", self.epoch, self.minted)
        };
        let ends = now + self.term;
        let stated_end = if self.is(Flaw::ABindingStatesAnEndBehindItsBind) {
            1
        } else {
            ends
        };
        let known = |operation: &str| operations.iter().any(|asked| asked == operation);
        let (find, read) = (known("find"), known("read"));
        let stated = if self.is(Flaw::ABindingStatesAnotherPrincipal) {
            workspace
        } else {
            principal
        };
        let ops = [("find", find), ("read", read)];
        let ops = ops.iter().filter(|(_, held)| *held).map(|(word, _)| *word);
        let made_by = match self.asked.insert((workspace, principal), id) {
            Some(earlier) if std::mem::take(&mut self.earlier) => earlier,
            Some(_) | None => id,
        };
        let out = out
            .byte(0)
            .text(&name)
            .id(made_by)
            .id(self.party.map_or(workspace, |party| party.0))
            .id(self.party.map_or(stated, |party| party.1))
            .word(self.speaks.unwrap_or(VERSION));
        let out = out.texts(granted.iter().map(|source| source.as_str()));
        let out = out
            .texts(ops.collect::<Vec<_>>().into_iter())
            .long(stated_end);
        let sources = granted.into_iter().cloned().collect();
        self.scopes.insert((workspace, session.clone()), principal);
        let bound = Bound {
            workspace,
            principal,
            sources,
            find,
            read,
            epoch: self.epoch,
            ends,
            session,
        };
        self.bindings.insert(name, bound);
        Some(out)
    }
}

pub(crate) fn holds(text: &[u8], query: &[u8]) -> bool {
    !query.is_empty() && text.windows(query.len()).any(|window| window == query)
}

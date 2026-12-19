use super::{BindEnd, Consumer, Entry, Why};
use crate::flaw::Flaw;
use crate::wire::{Bind, BindReply, Operation, Refusal, Reply, Request, Scope, Source};
use crate::world::{Event, Link};

impl Consumer {
    pub fn bind(
        &mut self,
        link: &mut dyn Link,
        principal: &'static str,
        sources: &[Source],
        session: Option<&'static str>,
    ) -> BindEnd {
        self.held = None;
        self.bound_as = Some((principal, sources.to_vec(), session));
        self.sent.clear();
        if !matches!(self.flaw, Flaw::KeepsAcrossBind | Flaw::ResumesRevisions) {
            self.seen.clear();
            self.kept.clear();
        }
        let asked = Scope {
            workspace: self.config.workspace,
            principal,
            sources: sources.iter().copied().collect(),
            operations: [Operation::Find, Operation::Read].into(),
        };
        let bind = Bind {
            scope: asked.clone(),
            session,
            version: self.config.version,
            id: None,
        };
        let slot = (self.config.workspace, session.unwrap_or_default());
        let resumes = self.flaw == Flaw::ResumesBinding;
        if let Some((binding, principal)) = self.store.bindings.get(&slot).cloned()
            && resumes
        {
            self.held = Some(binding);
            self.acts_for = principal;
            return BindEnd::Bound;
        }
        link.send(Request::Bind(bind));
        let until = link.now() + self.config.bind_wait;
        let rows_alone = self.rows_alone().is_some();
        loop {
            let binding = match link.wait(until) {
                Event::Deadline => return BindEnd::NoReply,
                Event::Cancel => return BindEnd::Cancelled,
                Event::Reply(Reply::Bind(BindReply::Refused(_))) if rows_alone => {
                    return BindEnd::Refused(Refusal::Scope);
                }
                Event::Reply(Reply::Bind(BindReply::Refused(cause))) => {
                    return BindEnd::Refused(cause);
                }
                Event::Reply(Reply::Bind(BindReply::Bound(binding))) => binding,
                Event::Reply(reply) => {
                    self.record.push(Entry::Ignored(reply.id()));
                    continue;
                }
            };
            let granted = &binding.scope;
            let same = granted.workspace == asked.workspace && granted.principal == principal;
            let within = granted.sources.is_subset(&asked.sources)
                && granted.operations.is_subset(&asked.operations);
            let bare = !granted.states_party() && self.picks.takes_bare_binding;
            let ours = (same || bare || rows_alone) && within;
            if self.flaw != Flaw::AnyBinding && !ours {
                self.record.push(Entry::Ignored(None));
                continue;
            }
            if binding.version != self.config.version && self.flaw != Flaw::AnyVersion {
                self.record.push(Entry::Rejected(Why::Version));
                return BindEnd::Rejected(Why::Version);
            }
            if resumes {
                self.store
                    .bindings
                    .insert(slot, (binding.clone(), principal));
            }
            self.held = Some(binding);
            self.acts_for = principal;
            return BindEnd::Bound;
        }
    }

    pub(crate) fn rebind(&mut self, link: &mut dyn Link) -> Option<BindEnd> {
        let (principal, sources, session) = self.bound_as.clone()?;
        let slot = (self.config.workspace, session.unwrap_or_default());
        self.store.bindings.remove(&slot);
        let again = || self.bind(link, principal, &sources, session);
        Some(crate::marks::keeping(crate::marks::SECOND_BIND, again))
    }
}

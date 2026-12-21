use super::Ruled;
use crate::consumer::{BindEnd, Entry, Why};
use crate::wire::{Bind, BindReply, Binding, Operation, Reply, Request, Scope, Source};
use crate::world::{Event, Link};

impl Ruled {
    pub fn bind(
        &mut self,
        link: &mut dyn Link,
        principal: &'static str,
        sources: &[Source],
        session: Option<&'static str>,
    ) -> BindEnd {
        self.forget();
        self.bound_as = Some((principal, sources.to_vec(), session));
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
        link.send(Request::Bind(bind));
        let until = link.now() + self.config.bind_wait;
        loop {
            let binding = match link.wait(until) {
                Event::Deadline => return BindEnd::NoReply,
                Event::Cancel => return BindEnd::Cancelled,
                Event::Reply(Reply::Bind(BindReply::Refused(cause))) => {
                    return BindEnd::Refused(cause);
                }
                Event::Reply(Reply::Bind(BindReply::Bound(binding))) => binding,
                Event::Reply(reply) => {
                    self.record.push(Entry::Ignored(reply.id()));
                    continue;
                }
            };
            if let Some(end) = self.take(binding, &asked) {
                return end;
            }
        }
    }

    fn take(&mut self, binding: Binding, asked: &Scope) -> Option<BindEnd> {
        if !Self::is_made_for(&binding, asked) {
            self.record.push(Entry::Ignored(None));
            return None;
        }
        if binding.version != self.config.version {
            self.record.push(Entry::Rejected(Why::Version));
            return Some(BindEnd::Rejected(Why::Version));
        }
        self.held = Some(binding);
        Some(BindEnd::Bound)
    }

    fn is_made_for(binding: &Binding, asked: &Scope) -> bool {
        let granted = &binding.scope;
        let same = granted.workspace == asked.workspace && granted.principal == asked.principal;
        let within = granted.sources.is_subset(&asked.sources)
            && granted.operations.is_subset(&asked.operations);
        same && within
    }

    pub(super) fn rebind(&mut self, link: &mut dyn Link) -> Option<BindEnd> {
        let (principal, sources, session) = self.bound_as.clone()?;
        Some(self.bind(link, principal, &sources, session))
    }
}

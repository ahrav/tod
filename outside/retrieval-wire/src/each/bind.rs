use super::Each;
use crate::consumer::{BindEnd, Entry, Why};
use crate::gate::Gate;
use crate::wire::{
    Bind, BindReply, Binding, Operation, Reply, Request, RequestId, Scope, Source, Tick,
};
use crate::world::{Event, Link};

impl Each {
    pub fn bind(
        &mut self,
        link: &mut dyn Link,
        principal: &'static str,
        sources: &[Source],
        session: Option<&'static str>,
    ) -> BindEnd {
        self.held = None;
        let asked = Scope {
            workspace: self.config.workspace,
            principal,
            sources: sources.iter().copied().collect(),
            operations: [Operation::Find, Operation::Read].into(),
        };
        let id = match self.bind_id() {
            Ok(id) => id,
            Err(end) => return end,
        };
        let bind = Bind {
            scope: asked.clone(),
            session,
            version: self.config.version,
            id,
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
            if let Some(end) = self.take(binding, &asked, id) {
                return end;
            }
        }
    }

    fn bind_id(&mut self) -> Result<Option<RequestId>, BindEnd> {
        if !self.ids_on_bind {
            return Ok(None);
        }
        let Some(id) = self.mint() else {
            self.record.push(Entry::Rejected(Why::Clock));
            return Err(BindEnd::Rejected(Why::Clock));
        };
        Ok(Some(id))
    }

    fn take(&mut self, binding: Binding, asked: &Scope, id: Option<RequestId>) -> Option<BindEnd> {
        if !Self::is_made_for(&binding, asked) || binding.request != id {
            self.record.push(Entry::Ignored(binding.request));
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
}

impl Each {
    pub(super) fn bind_under(
        &mut self,
        link: &mut dyn Link,
        gate: &Gate,
        asked: Scope,
        session: Option<&'static str>,
        deadline: Tick,
    ) -> BindEnd {
        self.held = None;
        let id = match self.bind_id() {
            Ok(id) => id,
            Err(end) => return end,
        };
        let bind = Request::Bind(Bind {
            scope: asked.clone(),
            session,
            version: self.config.version,
            id,
        });
        link.send(bind.clone());
        gate.left(&bind);
        loop {
            let binding = match link.wait(deadline) {
                Event::Deadline => return BindEnd::NoReply,
                Event::Cancel => {
                    gate.held().disabled = true;
                    continue;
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
            if let Some(end) = self.take(binding, &asked, id) {
                return end;
            }
        }
    }
}

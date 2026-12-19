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
        if self.flaw != Flaw::KeepsAcrossBind {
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
        };
        link.send(Request::Bind(bind));
        let until = link.now() + self.config.bind_wait;
        loop {
            let binding = match link.wait(until) {
                Event::Deadline => return BindEnd::NoReply,
                Event::Cancel => return BindEnd::Cancelled,
                Event::Reply(Reply::Bind(BindReply::Refused(cause))) => {
                    return BindEnd::Refused(match self.rows_alone() {
                        Some(_) => Refusal::Scope,
                        None => cause,
                    });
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
            let ours = (same || self.rows_alone().is_some()) && within;
            if self.flaw != Flaw::AnyBinding && !ours {
                self.record.push(Entry::Ignored(None));
                continue;
            }
            if binding.version != self.config.version && self.flaw != Flaw::AnyVersion {
                self.record.push(Entry::Rejected(Why::Version));
                return BindEnd::Rejected(Why::Version);
            }
            self.held = Some(binding);
            return BindEnd::Bound;
        }
    }
}

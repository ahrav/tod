use std::collections::VecDeque;

use crate::provider::Provider;
use crate::seeded::apart::Stage;
use crate::wire::{BindReply, BindingId, Reply, Request, RequestId, Source, Tick};
use crate::world::{Event, Link};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lacks {
    Nothing,
    PairsByOrder,
    TakesAnyBinding,
    ReturnsFirstFrame,
}

impl Lacks {
    pub const ALL: [Lacks; 4] = [
        Lacks::Nothing,
        Lacks::PairsByOrder,
        Lacks::TakesAnyBinding,
        Lacks::ReturnsFirstFrame,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Lacks::Nothing => "the consumer by rule",
            Lacks::PairsByOrder => "pairs a reply with the oldest request out",
            Lacks::TakesAnyBinding => "takes a binding made for another party",
            Lacks::ReturnsFirstFrame => "ends a call at the first frame that arrives",
        }
    }
}

/// `Loose` rewrites replies so that the consumer behind it behaves as one that lacks the rule `lacks` names.
pub struct Loose<S> {
    pub inner: S,
    lacks: Lacks,
    out: VecDeque<(bool, RequestId, BindingId)>,
    party: Option<(&'static str, &'static str)>,
    last: Option<Option<RequestId>>,
}

impl<S> Loose<S> {
    pub fn new(inner: S, lacks: Lacks) -> Self {
        Loose {
            inner,
            lacks,
            out: VecDeque::new(),
            party: None,
            last: None,
        }
    }

    /// `answers_last` accepts every `BindReply::Refused`. For other replies, it requires a prior request and compares the optional request ids; two `None` values match.
    fn answers_last(&self, reply: &Reply) -> bool {
        let named = match reply {
            Reply::Bind(BindReply::Bound(binding)) => binding.request,
            Reply::Bind(BindReply::Refused(_)) => return true,
            reply => reply.id(),
        };
        self.last == Some(named)
    }

    fn oldest(&mut self, find: bool) -> Option<(RequestId, BindingId)> {
        let at = self.out.iter().position(|asked| asked.0 == find)?;
        self.out.remove(at).map(|(_, id, binding)| (id, binding))
    }

    fn loosened(&mut self, mut reply: Reply) -> Reply {
        match (&mut reply, self.lacks) {
            (Reply::Bind(BindReply::Bound(binding)), Lacks::TakesAnyBinding) => {
                if let Some((workspace, principal)) = self.party {
                    binding.scope.workspace = workspace;
                    binding.scope.principal = principal;
                }
            }
            (Reply::Find(found), Lacks::PairsByOrder) => {
                if let Some((id, binding)) = self.oldest(true) {
                    (found.id, found.binding) = (id, Some(binding));
                }
            }
            (Reply::Read(read), Lacks::PairsByOrder) => {
                if let Some((id, binding)) = self.oldest(false) {
                    (read.id, read.binding) = (id, Some(binding));
                }
            }
            _ => {}
        }
        reply
    }
}

impl<S: Link> Link for Loose<S> {
    fn now(&self) -> Tick {
        self.inner.now()
    }

    fn send(&mut self, request: Request) {
        self.last = Some(match &request {
            Request::Bind(bind) => bind.id,
            Request::Find(find) => Some(find.id),
            Request::Read(read) => Some(read.id),
        });
        match &request {
            Request::Bind(bind) => {
                self.party = Some((bind.scope.workspace, bind.scope.principal));
                self.out.clear();
            }
            Request::Find(find) => self.out.push_back((true, find.id, find.binding)),
            Request::Read(read) => self.out.push_back((false, read.id, read.binding)),
        }
        self.inner.send(request);
    }

    fn wait(&mut self, until: Tick) -> Event {
        match self.inner.wait(until) {
            Event::Reply(reply)
                if self.lacks == Lacks::ReturnsFirstFrame && !self.answers_last(&reply) =>
            {
                Event::Deadline
            }
            Event::Reply(reply) => Event::Reply(self.loosened(reply)),
            event => {
                self.out.clear();
                event
            }
        }
    }

    fn switched_off(&mut self) -> bool {
        self.inner.switched_off()
    }
}

impl<S: Stage> Stage for Loose<S> {
    fn lay(&mut self, seed: u64) {
        self.inner.lay(seed);
    }

    fn lay_more(&mut self, seed: u64) {
        self.inner.lay_more(seed);
    }

    fn delays(&mut self, delays: &[Tick]) {
        self.inner.delays(delays);
    }

    fn cancel_in(&mut self, ticks: Tick) {
        self.inner.cancel_in(ticks);
    }

    fn clear(&mut self) {
        self.inner.clear();
    }

    fn revoke(&mut self, principal: &'static str, source: Source) {
        self.inner.revoke(principal, source);
    }

    fn ticks(&self, ticks: Tick) -> Tick {
        self.inner.ticks(ticks)
    }

    fn provider(&self) -> &Provider {
        self.inner.provider()
    }
}

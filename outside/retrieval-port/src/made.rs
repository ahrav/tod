use std::collections::BTreeSet;

use tod_core::identity::Identity;
use tod_core::ports::record_store::PageLimit;
use tod_core::ports::retrieval::{
    BindAnswer, BindRequest, Binding, Call, Content, Entry, Factory, FindRequest, MemoryKey,
    Operation, Provenance, Query, ReadRequest, Revision, SessionName, SourceName, Staging, VERSION,
};
use tod_core::records::{
    Authority, Budget, CompartmentId, CorrelationId, Cost, Scope, ScopeId, Timestamp,
};

use crate::wire::Made;

fn scope(id: u128, parent: Option<ScopeId>) -> Scope {
    let id: ScopeId = format!("{id:032x}").parse().expect("32 hex digits");
    let budget = Budget::capped_at(Cost::from_billionths(0));
    let at = Timestamp::from_millis(0);
    let mut scope = Scope::new(id, Authority::empty(), budget, CompartmentId::of(id), at);
    scope.parent = parent;
    scope
}

pub fn identity(workspace: u128, child: Option<u128>) -> Identity {
    let root = scope(workspace, None);
    let own = child.map(|id| scope(id, Some(root.id)));
    Identity::of_chain(own.iter().chain([&root])).expect("a chain of one or two scopes")
}

pub fn source(name: &str) -> SourceName {
    SourceName::new(name).expect("a source name")
}

impl Made {
    pub fn call(&self, draw: u128) -> Call {
        let id = CorrelationId::mint(Timestamp::from_millis(0), draw).expect("time 0");
        let deadline = Timestamp::from_millis(self.now().as_millis() + 1_000);
        Call { id, deadline }
    }

    pub fn record(
        &self,
        of: Identity,
        source: &str,
        key: &str,
        text: &str,
        readers: &[Identity],
    ) -> Revision {
        let entry = Entry {
            workspace: of.workspace(),
            source: self::source(source),
            key: MemoryKey::new(key).expect("a key"),
            content: Content::new(text.as_bytes().to_vec()),
            readers: readers.iter().map(|reader| reader.principal()).collect(),
            provenance: Provenance::new("session=made").expect("a provenance"),
        };
        let made = self
            .stage(&Staging::Record(entry))
            .expect("a state is laid");
        made.expect("a record gives its revision")
    }

    pub fn bind_request(&self, draw: u128, identity: Identity, sources: &[&str]) -> BindRequest {
        BindRequest {
            call: self.call(draw),
            identity,
            sources: sources.iter().map(|name| source(name)).collect(),
            operations: BTreeSet::from([Operation::Find, Operation::Read]),
            session: SessionName::new("made-session").ok(),
            versions: BTreeSet::from([VERSION]),
        }
    }

    pub fn bound(&self, request: &BindRequest) -> Option<Binding> {
        let reply = self.port().bind(request);
        match reply.accept(&request.call, self.now()) {
            Ok(BindAnswer::Bound(offer)) => request.take(offer),
            Ok(BindAnswer::Refused(_)) | Err(_) => None,
        }
    }

    pub fn find_request(
        &self,
        draw: u128,
        binding: &Binding,
        query: &str,
        sources: &[&str],
    ) -> FindRequest {
        FindRequest {
            call: self.call(draw),
            binding: binding.id().clone(),
            query: Query::new(query).expect("a query"),
            sources: sources.iter().map(|name| source(name)).collect(),
            candidates: Vec::new(),
            limit: PageLimit::new(8).expect("a limit"),
        }
    }

    pub fn read_request(
        &self,
        draw: u128,
        binding: &Binding,
        source: &str,
        key: &str,
        expected: &Revision,
    ) -> ReadRequest {
        ReadRequest {
            call: self.call(draw),
            binding: binding.id().clone(),
            source: self::source(source),
            key: MemoryKey::new(key).expect("a key"),
            expected: expected.clone(),
        }
    }
}

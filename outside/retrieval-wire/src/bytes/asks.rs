use std::collections::BTreeSet;

use super::{In, Out};
use crate::wire::{
    Bind, BindingId, Find, Key, Operation, Read, Request, RequestId, Revision, Scope, Source,
    Version,
};

fn operation_code(operation: Operation) -> u8 {
    match operation {
        Operation::Find => 0,
        Operation::Read => 1,
    }
}

fn operation_of(code: u8) -> Option<Operation> {
    match code {
        0 => Some(Operation::Find),
        1 => Some(Operation::Read),
        _ => None,
    }
}

pub(super) fn scope_into(out: &mut Out, scope: &Scope) {
    out.text(scope.workspace);
    out.text(scope.principal);
    out.texts(scope.sources.iter().map(|source| source.0));
    out.word(scope.operations.len() as u64);
    for operation in &scope.operations {
        out.byte(operation_code(*operation));
    }
}

pub(super) fn scope_from(bytes: &mut In) -> Option<Scope> {
    let (workspace, principal) = (bytes.text()?, bytes.text()?);
    let sources = bytes.texts()?.into_iter().map(Source).collect();
    let count = bytes.count()?;
    let operations: Option<BTreeSet<Operation>> =
        (0..count).map(|_| operation_of(bytes.byte()?)).collect();
    Some(Scope {
        workspace,
        principal,
        sources,
        operations: operations?,
    })
}

pub fn request_into(request: &Request) -> Vec<u8> {
    let mut out = Out::default();
    match request {
        Request::Bind(bind) => {
            out.byte(0);
            scope_into(&mut out, &bind.scope);
            out.byte(u8::from(bind.session.is_some()));
            out.text(bind.session.unwrap_or_default());
            out.word(u64::from(bind.version.0));
            out.maybe_wide(bind.id.map(|id| id.0));
        }
        Request::Find(find) => {
            out.byte(1);
            out.word(find.binding.0);
            out.wide(find.id.0);
            out.text(find.query);
            out.texts(find.sources.iter().map(|source| source.0));
            out.texts(find.candidates.iter().map(|key| key.0));
            out.word(find.limit as u64);
            out.word(find.deadline);
        }
        Request::Read(read) => {
            out.byte(2);
            out.word(read.binding.0);
            out.wide(read.id.0);
            out.text(read.source.0);
            out.text(read.key.0);
            out.word(read.expected.0);
            out.word(read.deadline);
        }
    }
    out.0
}

/// `request_from` returns a request only when decoding it consumes the entire `body`.
pub fn request_from(body: &[u8]) -> Option<Request> {
    let mut bytes = In(body);
    let request = match bytes.byte()? {
        0 => {
            let scope = scope_from(&mut bytes)?;
            let (stated, session) = (bytes.byte()?, bytes.text()?);
            Request::Bind(Bind {
                scope,
                session: (stated == 1).then_some(session),
                version: Version(u32::try_from(bytes.word()?).ok()?),
                id: bytes.maybe_wide()?.map(RequestId),
            })
        }
        1 => Request::Find(Find {
            binding: BindingId(bytes.word()?),
            id: RequestId(bytes.wide()?),
            query: bytes.text()?,
            sources: bytes.texts()?.into_iter().map(Source).collect(),
            candidates: bytes.texts()?.into_iter().map(Key).collect(),
            limit: usize::try_from(bytes.word()?).ok()?,
            deadline: bytes.word()?,
        }),
        2 => Request::Read(Read {
            binding: BindingId(bytes.word()?),
            id: RequestId(bytes.wide()?),
            source: Source(bytes.text()?),
            key: Key(bytes.text()?),
            expected: Revision(bytes.word()?),
            deadline: bytes.word()?,
        }),
        _ => return None,
    };
    bytes.is_empty().then_some(request)
}

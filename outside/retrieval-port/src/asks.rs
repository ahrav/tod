use tod_core::ports::retrieval::{
    Content, Provenance, ReadAnswer, ReadRequest, Reply, Revision, Served,
};

use crate::adapter::{Transport, Wired};
use crate::flaw::Flaw;
use crate::frames::{In, READ};

impl<T: Transport> Wired<T> {
    fn content(&self, request: &ReadRequest, body: &mut In<'_>) -> Option<ReadAnswer> {
        Some(match body.byte()? {
            0 => {
                let content = Content::new(body.bytes()?.to_vec());
                let stated = Revision::new(&body.text()?).ok()?;
                let provenance = Provenance::new(&body.text()?).ok()?;
                let freshness = self.freshness(body)?;
                let revision = match self.is(Flaw::AnAdapterGivesContentTheExpectedRevision) {
                    true => request.expected.clone(),
                    false => stated,
                };
                ReadAnswer::Content(Served {
                    content,
                    revision,
                    provenance,
                    freshness,
                })
            }
            1 => ReadAnswer::Changed(Revision::new(&body.text()?).ok()?),
            2 if self.is(Flaw::AnAdapterReadsMissingAsDenied) => ReadAnswer::Denied,
            2 => ReadAnswer::Missing,
            3 => ReadAnswer::Denied,
            4 => ReadAnswer::Unavailable,
            5 if self.is(Flaw::AnAdapterReadsEndedAsUnavailable) => ReadAnswer::Unavailable,
            5 => ReadAnswer::Ended,
            6 => ReadAnswer::Rejected,
            _ => return None,
        })
    }

    pub(crate) fn reads(&self, request: &ReadRequest) -> Reply<ReadAnswer> {
        let call = &request.call;
        let out = Self::head(call, READ)
            .text(request.binding.as_str())
            .text(request.source.as_str())
            .text(request.key.as_str())
            .text(request.expected.as_str());
        let made = |body| {
            Reply::served(
                call.id,
                request.binding.clone(),
                self.spoken(&request.binding),
                body,
            )
        };
        let mut asked = out.0.clone();
        asked.drain(1..25);
        let keeps = self.is(Flaw::AnAdapterKeepsContentBetweenCalls);
        let found = self.kept().get(&asked).filter(|_| keeps).cloned();
        let body = match found {
            Some(body) => body,
            None => match self.awaited(call, READ, out.0) {
                Some(body) => body,
                None => return made(ReadAnswer::Unavailable),
            },
        };
        let mut read = In(&body);
        let Some((binding, version)) = self.served(&request.binding, &mut read) else {
            return made(ReadAnswer::Unavailable);
        };
        match self.content(request, &mut read) {
            Some(answer) => {
                if keeps && matches!(answer, ReadAnswer::Content(_)) {
                    self.kept().insert(asked, body);
                }
                Reply::served(call.id, binding, version, answer)
            }
            None => made(ReadAnswer::Unavailable),
        }
    }
}

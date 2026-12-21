use std::collections::BTreeMap;
use tod_core::ports::retrieval::{
    BindingId, Cover, FindAnswer, FindRequest, Found, Freshness, Hit, MemoryKey, Reply, Revision,
    SourceName, View,
};

use crate::adapter::{Transport, Wired};
use crate::flaw::Flaw;
use crate::frames::{FIND, In};

impl<T: Transport> Wired<T> {
    pub(crate) fn freshness(&self, body: &mut In<'_>) -> Option<Freshness> {
        let (word, view) = (body.byte()?, body.text()?);
        Some(match word {
            0 => Freshness::Current(View::new(&view).ok()?),
            1 if self.is(Flaw::AnAdapterReadsBehindAsCurrent) => {
                Freshness::Current(View::new(&view).ok()?)
            }
            1 => Freshness::Behind(View::new(&view).ok()?),
            2 => Freshness::Unstated,
            _ => return None,
        })
    }

    pub(crate) fn served(&self, asked: &BindingId, body: &mut In<'_>) -> Option<(BindingId, u32)> {
        let named = BindingId::new(&body.text()?).ok()?;
        let spoken = body.word()?;
        let binding = if self.is(Flaw::AnAdapterNamesTheBindingItAsked) {
            asked.clone()
        } else {
            named
        };
        let version = if self.is(Flaw::AnAdapterSpeaksItsOwnVersion) {
            self.spoken(asked)
        } else {
            spoken
        };
        Some((binding, version))
    }

    fn found(&self, request: &FindRequest, body: &mut In<'_>) -> Option<FindAnswer> {
        Some(match body.byte()? {
            0 => {
                let mut hits = Vec::new();
                for _ in 0..body.word()? {
                    hits.push(match body.byte()? {
                        0 => {
                            let index = usize::try_from(body.word()?).ok()?;
                            let (candidate, stated) =
                                (request.candidates.get(index)?, body.long()?);
                            let own = self.is(Flaw::AnAdapterGivesARecordHitItsCandidatesVersion);
                            Hit::Record(
                                candidate.key.clone(),
                                if own { candidate.version } else { stated },
                            )
                        }
                        1 => Hit::Memory(
                            SourceName::new(&body.text()?).ok()?,
                            MemoryKey::new(&body.text()?).ok()?,
                            Revision::new(&body.text()?).ok()?,
                        ),
                        _ => return None,
                    });
                }
                let more = body.byte()? != 0;
                let mut covers = BTreeMap::new();
                for _ in 0..body.word()? {
                    let (source, word) = (SourceName::new(&body.text()?).ok()?, body.byte()?);
                    let freshness = self.freshness(body)?;
                    let cover = match word {
                        0 => Cover::Whole(freshness),
                        1 if self.is(Flaw::AnAdapterReadsAPartAsTheWhole) => {
                            Cover::Whole(freshness)
                        }
                        1 => Cover::Part(freshness),
                        2 if self.is(Flaw::AnAdapterReadsADeniedCoverAsUnavailable) => {
                            Cover::Unavailable
                        }
                        2 => Cover::Denied,
                        3 => Cover::Unavailable,
                        _ => return None,
                    };
                    covers.insert(source, cover);
                }
                if self.is(Flaw::AnAdapterFillsAnUnreportedCover) {
                    for source in &request.sources {
                        covers
                            .entry(source.clone())
                            .or_insert(Cover::Whole(Freshness::Unstated));
                    }
                }
                FindAnswer::Found(Found { hits, more, covers })
            }
            1 => FindAnswer::Unavailable,
            2 if self.is(Flaw::AnAdapterReadsEndedAsUnavailable) => FindAnswer::Unavailable,
            2 => FindAnswer::Ended,
            3 => FindAnswer::Rejected,
            _ => return None,
        })
    }

    pub(crate) fn finds(&self, request: &FindRequest) -> Reply<FindAnswer> {
        let call = &request.call;
        let mut sources: Vec<&str> = request.sources.iter().map(SourceName::as_str).collect();
        if self.is(Flaw::AnAdapterSendsEachSourceOnce) {
            sources.dedup();
        }
        let out = Self::head(call, FIND)
            .text(request.binding.as_str())
            .text(request.query.as_str());
        let out = out
            .texts(sources.into_iter())
            .word(request.candidates.len() as u32);
        let out = request.candidates.iter().fold(out, |out, candidate| {
            let key = format!("{:?}", candidate.key);
            out.bytes(key.as_bytes())
                .long(candidate.version)
                .text(candidate.text.as_str())
        });
        let out = out.word(request.limit.get() as u32);
        let made = |body| {
            Reply::served(
                call.id,
                request.binding.clone(),
                self.spoken(&request.binding),
                body,
            )
        };
        let Some(body) = self.awaited(call, FIND, out.0) else {
            return made(FindAnswer::Unavailable);
        };
        let mut body = In(&body);
        let Some((binding, version)) = self.served(&request.binding, &mut body) else {
            return made(FindAnswer::Unavailable);
        };
        match self.found(request, &mut body) {
            Some(answer) => Reply::served(call.id, binding, version, answer),
            None if self.is(Flaw::AnAdapterReadsAnUnreadableReplyAsEmpty) => {
                let covers = request
                    .sources
                    .iter()
                    .map(|s| (s.clone(), Cover::Whole(Freshness::Unstated)));
                let found = Found {
                    hits: Vec::new(),
                    more: false,
                    covers: covers.collect(),
                };
                Reply::served(call.id, binding, version, FindAnswer::Found(found))
            }
            None => made(FindAnswer::Unavailable),
        }
    }
}

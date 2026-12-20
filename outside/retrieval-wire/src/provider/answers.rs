use std::collections::BTreeMap;

use super::{Outage, Provider, Stray};
use crate::marks::{REFUSED, mark};
use crate::sides::Rebind;
use crate::wire::{
    Bind, BindReply, Binding, BindingId, Cause, Coverage, Find, FindReply, Freshness, Gap, Hit,
    Key, OWN, Operation, Provenance, Read, ReadOutcome, ReadReply, Refusal, Reply, Request,
    RequestId, Revision, Scope, Source, SourceReport, Tick,
};

const NO_COVER: SourceReport = SourceReport {
    coverage: Coverage::None,
    freshness: None,
};

const WHOLE_CURRENT: SourceReport = SourceReport {
    coverage: Coverage::Whole,
    freshness: Some(Freshness::Current),
};

fn named(workspace: &str, session: &str) -> u64 {
    let bytes = workspace.bytes().chain([0]).chain(session.bytes());
    let mix = |hash: u64, byte: u8| (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3);
    (bytes.fold(0xcbf2_9ce4_8422_2325, mix) & 0x3fff_ffff) + 1_000
}

pub(super) fn score(query: &str, text: &str) -> usize {
    let count = |word: &str| text.split_whitespace().filter(|part| *part == word).count();
    let counts: Vec<usize> = query.split_whitespace().map(count).collect();
    if counts.contains(&0) {
        0
    } else {
        counts.iter().sum()
    }
}

fn other(id: RequestId) -> RequestId {
    RequestId(id.0.wrapping_add(7919))
}

impl Provider {
    /// Each returned `Tick` marks the arrival of its paired `Reply`.
    pub fn handle(&mut self, now: Tick, request: &Request) -> Vec<(Tick, Reply)> {
        self.note(request);
        self.log.push(request.clone());
        self.expire(now);
        if self.controls.outage == Outage::Silent {
            return Vec::new();
        }
        let at = now + 1 + self.controls.delay;
        let (reply, stray) = match request {
            Request::Bind(_) if self.controls.outage == Outage::Stated => return Vec::new(),
            Request::Bind(bind) => {
                let reply = self.bind(bind, now);
                if matches!(reply, BindReply::Refused(_)) {
                    mark(REFUSED);
                }
                return vec![(at, Reply::Bind(reply))];
            }
            Request::Find(find) => {
                self.at_find = self.docs.clone();
                let reply = self.find(find);
                for edit in std::mem::take(&mut self.controls.after_find) {
                    self.apply(edit);
                }
                if self.controls.end_after_finds > 0 {
                    self.controls.end_after_finds -= 1;
                    self.end_all();
                }
                let hit = Hit {
                    source: *find.sources.first().unwrap_or(&OWN),
                    key: Key("stray"),
                    revision: Revision(0),
                };
                let stray = FindReply {
                    id: other(find.id),
                    hits: vec![hit],
                    ..reply.clone()
                };
                (Reply::Find(reply), Reply::Find(stray))
            }
            Request::Read(read) => {
                self.at_this_read(read);
                let (outcome, stands) = self.read(read);
                let stray = ReadOutcome::Content {
                    content: "stray".to_owned(),
                    revision: read.expected,
                    provenance: Provenance {
                        origin: "stray",
                        written: 0,
                    },
                };
                let stray = ReadReply {
                    id: other(read.id),
                    binding: self.names(read.binding),
                    outcome: stray,
                    stands: None,
                };
                let reply = ReadReply {
                    id: read.id,
                    binding: self.names(read.binding),
                    outcome,
                    stands,
                };
                (Reply::Read(reply), Reply::Read(stray))
            }
        };
        let echo = self.controls.echo.then(|| (at + 1, reply.clone()));
        let mut replies = match self.controls.stray {
            Stray::None => vec![(at, reply)],
            Stray::Instead => vec![(at, renumbered(reply))],
            Stray::Ahead => vec![(at, stray), (at + 1, reply)],
        };
        replies.extend(echo);
        replies
    }

    fn names(&self, binding: BindingId) -> Option<BindingId> {
        (!self.sides.unnamed_replies).then_some(binding)
    }

    fn at_this_read(&mut self, read: &Read) {
        self.controls.reads_seen += 1;
        let seen = self.controls.reads_seen;
        let due = |laid: &(u32, super::Edit)| (laid.0 == seen).then_some(laid.1);
        let edits: Vec<super::Edit> = self.controls.at_read.iter().filter_map(due).collect();
        for edit in edits {
            match edit {
                super::Edit::DenyRead => {
                    self.controls.denied.insert(read.source);
                }
                edit => self.apply(edit),
            }
        }
        let slot = (read.source, read.key);
        let first = self.controls.read_before.insert(slot);
        let left = match first {
            true => &mut self.controls.rewrites,
            false => &mut self.controls.rewrites_again,
        };
        if *left > 0
            && let Some(doc) = self.docs.get_mut(&slot)
        {
            *left -= 1;
            doc.text.push_str(" again");
            doc.revision = Revision(doc.revision.0 + (1 << 32));
        }
    }

    fn bind(&mut self, bind: &Bind, now: Tick) -> BindReply {
        let asked = &bind.scope;
        if !self.workspaces.contains(asked.workspace) {
            return BindReply::Refused(Refusal::Workspace);
        }
        let Some(granted) = self.grants.get(asked.principal) else {
            return BindReply::Refused(Refusal::Principal);
        };
        if self.needs_session && bind.session.is_none() {
            return BindReply::Refused(Refusal::Session);
        }
        let version = match self.controls.lower_version {
            _ if self.versions.contains(&bind.version) => bind.version,
            Some(lower) => lower,
            None => return BindReply::Refused(Refusal::Version),
        };
        let sources: Vec<Source> = match self.controls.widens {
            true => granted.iter().copied().collect(),
            false => asked.sources.intersection(granted).copied().collect(),
        };
        if sources.is_empty() {
            return BindReply::Refused(Refusal::Scope);
        }
        let id = match self.sides.binding_id_by_session {
            true => named(asked.workspace, bind.session.unwrap_or_default()),
            false => self.bindings.len() as u64 + 1,
        };
        let held = self.bindings.get(&BindingId(id)).cloned();
        let by_session = self.sides.binding_id_by_session;
        let mut binding = match (held.filter(|_| by_session), self.sides.rebind) {
            (Some(_), Rebind::Refuses) => return BindReply::Refused(Refusal::Session),
            (Some(held), Rebind::Keeps) => held,
            _ => Binding {
                id: BindingId(id),
                version,
                scope: Scope {
                    workspace: asked.workspace,
                    principal: asked.principal,
                    sources: sources.into_iter().collect(),
                    operations: asked.operations.clone(),
                },
                ends: self.term.or(self.sides.term).map(|term| now + term),
                request: None,
            },
        };
        binding.request = bind.id;
        self.bindings.insert(binding.id, binding.clone());
        self.sessions
            .insert(binding.id, (asked.workspace, bind.session));
        if self.controls.ends_next > 0 {
            self.controls.ends_next -= 1;
            self.ended.insert(binding.id);
        }
        if self.sides.bare_binding {
            binding.scope.workspace = "";
            binding.scope.principal = "";
        }
        BindReply::Bound(binding)
    }

    fn allows(&self, binding: BindingId, source: Source, operation: Operation) -> Option<&Scope> {
        if self.ended.contains(&binding) {
            return None;
        }
        let scope = &self.bindings.get(&binding)?.scope;
        let within = scope.sources.contains(&source) && scope.operations.contains(&operation);
        (within && !self.controls.denied.contains(&source)).then_some(scope)
    }

    fn is_down(&self, source: Source) -> bool {
        self.controls.outage == Outage::Stated || self.controls.down.contains(&source)
    }

    fn states_end(&self, binding: BindingId) -> bool {
        self.ended.contains(&binding) && !self.sides.ended_as_denied
    }

    fn find(&self, find: &Find) -> FindReply {
        if self.states_end(find.binding) {
            let ended = |source: &Source| Gap {
                source: *source,
                cause: Cause::Ended,
            };
            return FindReply {
                id: find.id,
                binding: self.names(find.binding),
                hits: Vec::new(),
                sources: find.sources.iter().map(|at| (*at, NO_COVER)).collect(),
                gaps: find.sources.iter().map(ended).collect(),
                cut: false,
            };
        }
        let mut scored = Vec::new();
        let mut sources = BTreeMap::new();
        let mut gaps = Vec::new();
        let mut searched: Vec<Source> = find.sources.iter().copied().collect();
        if self.controls.spill {
            let granted = self
                .bindings
                .get(&find.binding)
                .map(|binding| &binding.scope.sources);
            let unasked = |source: &&Source| !find.sources.contains(*source);
            searched.extend(granted.into_iter().flatten().filter(unasked));
        }
        for source in searched {
            let asked = find.sources.contains(&source);
            let Some(scope) = self.allows(find.binding, source, Operation::Find) else {
                sources.insert(source, NO_COVER);
                gaps.push(Gap {
                    source,
                    cause: Cause::Denied,
                });
                continue;
            };
            if self.is_down(source) {
                sources.insert(source, NO_COVER);
                gaps.push(Gap {
                    source,
                    cause: Cause::Unavailable,
                });
                continue;
            }
            let truth = self.truth(source);
            let view = self.controls.frozen.get(&source).unwrap_or(&truth);
            let unreached = self.controls.unreached.get(&source);
            for (key, doc) in view {
                let reached = unreached.is_none_or(|part| !part.contains(key));
                let shown = !self.hidden.contains(&(scope.principal, source, *key));
                let offered = source != OWN || find.candidates.contains(key);
                let offered = offered || self.controls.offers_all;
                let score = score(find.query, &doc.text);
                if reached && shown && offered && score > 0 {
                    let hit = Hit {
                        source,
                        key: *key,
                        revision: doc.revision,
                    };
                    scored.push((score, hit));
                }
            }
            if !asked {
                continue;
            }
            let (coverage, freshness) = match (unreached, *view == truth) {
                (Some(_), true) => (Coverage::Part, Freshness::Current),
                (Some(_), false) => (Coverage::Part, Freshness::Behind),
                (None, true) => (Coverage::Whole, Freshness::Current),
                (None, false) => (Coverage::Whole, Freshness::Behind),
            };
            if coverage == Coverage::Part {
                gaps.push(Gap {
                    source,
                    cause: Cause::Unavailable,
                });
            }
            if freshness == Freshness::Behind && self.sides.stale_among_gaps {
                gaps.push(Gap {
                    source,
                    cause: Cause::Stale,
                });
            }
            let unjudged = self.sides.stale_among_gaps && self.sides.stale_without_freshness;
            let stated = (freshness == Freshness::Current || !unjudged).then_some(freshness);
            let report = SourceReport {
                coverage,
                freshness: stated,
            };
            sources.insert(source, report);
        }
        scored.sort_by(|left, right| right.0.cmp(&left.0).then(left.1.cmp(&right.1)));
        let cut = scored.len() > find.limit;
        if !self.controls.overfull {
            scored.truncate(find.limit);
        }
        if self.sides.bare_gap {
            for gap in &mut gaps {
                gap.cause = Cause::Unstated;
            }
        }
        if self.sides.reports_lacks_alone {
            sources.retain(|_, report| *report != WHOLE_CURRENT);
        }
        for source in &self.controls.forgets {
            sources.remove(source);
            gaps.retain(|gap| gap.source != *source);
        }
        FindReply {
            id: find.id,
            binding: self.names(find.binding),
            hits: scored.into_iter().map(|(_, hit)| hit).collect(),
            sources,
            gaps,
            cut,
        }
    }

    fn read(&self, read: &Read) -> (ReadOutcome, Option<Revision>) {
        let doc = self.doc_for(read);
        let stands = doc.map(|doc| doc.revision);
        match self.outcome(read, doc) {
            ReadOutcome::Changed => (ReadOutcome::Changed, stands),
            outcome => (outcome, None),
        }
    }

    fn doc_for(&self, read: &Read) -> Option<&super::Doc> {
        let frozen = self.controls.frozen.get(&read.source);
        let frozen = frozen.filter(|_| self.controls.stale_reads);
        let lagging = self.controls.read_lag.get(&read.source);
        let lagging = lagging.filter(|_| self.sides.reads_lag);
        match frozen.or(lagging) {
            Some(view) => view.get(&read.key),
            None => self.docs.get(&(read.source, read.key)),
        }
    }

    fn outcome(&self, read: &Read, doc: Option<&super::Doc>) -> ReadOutcome {
        if self.states_end(read.binding) {
            return ReadOutcome::Ended;
        }
        let Some(scope) = self.allows(read.binding, read.source, Operation::Read) else {
            return ReadOutcome::Denied;
        };
        if self.is_down(read.source) {
            return ReadOutcome::Unavailable;
        }
        if self
            .hidden
            .contains(&(scope.principal, read.source, read.key))
        {
            return match self.controls.hidden_reads_denied || self.sides.hidden_reads_denied {
                true => ReadOutcome::Denied,
                false => ReadOutcome::Missing,
            };
        }
        let Some(doc) = doc else {
            return ReadOutcome::Missing;
        };
        let serves_newer = self.controls.silent_change || self.sides.serves_newer;
        if doc.revision != read.expected && !serves_newer {
            return ReadOutcome::Changed;
        }
        ReadOutcome::Content {
            content: doc.text.clone(),
            revision: doc.revision,
            provenance: Provenance {
                origin: doc.origin,
                written: doc.written,
            },
        }
    }
}

fn renumbered(reply: Reply) -> Reply {
    match reply {
        Reply::Find(found) => Reply::Find(FindReply {
            id: other(found.id),
            ..found
        }),
        Reply::Read(read) => Reply::Read(ReadReply {
            id: other(read.id),
            ..read
        }),
        bind => bind,
    }
}

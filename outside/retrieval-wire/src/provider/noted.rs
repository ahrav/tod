use super::{Outage, Provider, Stray};
use crate::marks::{HIDDEN, NARROW_GRANT, OWN_UNSEEN, SECOND_BIND, SECOND_PRINCIPAL, mark};
use crate::sides::Rebind;
use crate::wire::{OWN, Request};

impl Provider {
    pub(super) fn note(&self, request: &Request) {
        let (controls, sides) = (&self.controls, &self.sides);
        let bind = matches!(request, Request::Bind(_));
        let find = matches!(request, Request::Find(_));
        let read = matches!(request, Request::Read(_));
        let on = |holds: bool, name: &'static str| {
            if holds {
                mark(name);
            }
        };
        on(
            find && !controls.unreached.is_empty(),
            "a part of a source out of reach",
        );
        let frozen = !controls.frozen.is_empty();
        on(find && frozen, "a source answered from an older view");
        on(
            read && frozen && controls.stale_reads,
            "a Read answered from an older view",
        );
        on(
            find && !controls.denied.is_empty(),
            "a source denied at a Find",
        );
        on(
            read && !controls.denied.is_empty(),
            "a source denied at a Read",
        );
        on(find && !controls.down.is_empty(), "a source out at a Find");
        on(read && !controls.down.is_empty(), "a source out at a Read");
        on(controls.outage == Outage::Silent, "no reply at all");
        on(
            controls.outage == Outage::Stated,
            "every source out and a Bind unanswered",
        );
        on(
            bind && controls.lower_version.is_some(),
            "a Bind bound under another version",
        );
        on(
            !bind && controls.stray != Stray::None,
            "a reply under another request id",
        );
        on(controls.delay > 0, "a reply held back");
        on(!bind && controls.echo, "a reply sent twice");
        on(bind && controls.widens, "a binding wider than asked");
        on(
            find && controls.offers_all,
            "own records returned that were not offered",
        );
        on(
            read && (controls.silent_change || sides.serves_newer),
            "content under another revision in place of `changed`",
        );
        on(
            read && (controls.hidden_reads_denied || sides.hidden_reads_denied),
            "a hidden key answered `denied` at a Read",
        );
        on(find && controls.overfull, "more hits than the limit");
        on(
            find && controls.spill,
            "hits of a source that was not asked",
        );
        on(
            find && !controls.forgets.is_empty(),
            "a source's report left out",
        );
        on(
            read && sides.reads_lag && !controls.read_lag.is_empty(),
            "a Read from a view that lags",
        );
        let ended = !bind && !self.ended.is_empty();
        on(ended && !sides.ended_as_denied, "the binding ended, stated");
        on(
            ended && sides.ended_as_denied,
            "the binding ended, answered as a denial",
        );
        on(bind && sides.bare_binding, "a binding that states no party");
        let by_name = bind && sides.binding_id_by_session;
        on(
            by_name && sides.rebind == Rebind::Replaces,
            "a binding id made from the workspace and session name",
        );
        on(
            by_name && sides.rebind == Rebind::Keeps,
            "a binding id made from the names, a second Bind keeping the first scope",
        );
        on(
            by_name && sides.rebind == Rebind::Refuses,
            "a binding id made from the names, a second Bind refused",
        );
        on(find && sides.bare_gap, "a gap with no cause");
        on(
            find && sides.reports_lacks_alone,
            "a whole source left out of the reply",
        );
        let among = find && sides.stale_among_gaps && frozen;
        on(
            among && !sides.stale_without_freshness,
            "a stale source listed among the gaps",
        );
        on(
            among && sides.stale_without_freshness,
            "a stale source listed among the gaps with no freshness",
        );
        on(!bind && self.hidden.len() > self.hidden_late, HIDDEN);
        self.note_inputs(request);
    }

    fn note_inputs(&self, request: &Request) {
        let earlier = |principal: &str| {
            let of = |request: &Request| match request {
                Request::Bind(bind) => Some(bind.scope.principal != principal),
                _ => None,
            };
            self.log.iter().filter_map(of).collect::<Vec<bool>>()
        };
        match request {
            Request::Bind(bind) => {
                let before = earlier(bind.scope.principal);
                if !before.is_empty() {
                    mark(SECOND_BIND);
                }
                if before.contains(&true) {
                    mark(SECOND_PRINCIPAL);
                }
                let granted = self.grants.get(bind.scope.principal);
                if granted.is_some_and(|granted| !bind.scope.sources.is_subset(granted)) {
                    mark(NARROW_GRANT);
                }
            }
            Request::Find(find) => {
                let unoffered = |slot: &(crate::wire::Source, crate::wire::Key)| {
                    slot.0 == OWN && !find.candidates.contains(&slot.1)
                };
                if find.sources.contains(&OWN) && self.docs.keys().any(unoffered) {
                    mark(OWN_UNSEEN);
                }
            }
            Request::Read(_) => {}
        }
    }
}

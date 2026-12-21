# The retrieval consumer stands beside the kernel behind the feature retrieval
Area: Kernel verbs

Ticket 404 is the third pull request of the first retrieval contract. It adds the consumer of the port
`Retrieval` in `crates/tod-kernel/src/retrieval/mod.rs`, compiled only where the kernel's Cargo feature
`retrieval` is on. The feature is `retrieval = []` in the kernel's manifest. The command line enables it;
`required-features` skips the test target `retrieval` unless the feature is enabled. No `default` list, dependency line or
dev-dependency line of any manifest names it. Every default build, every bench and the workspace run compile no
line of the module.

## What the consumer holds

`Retriever` holds the provider as an optional `Arc<dyn Retrieval>`, the host's list of sources with a retention
class for each (`Durable`, `ReferenceOnly`, `Transient`), and a switch. `Retriever::new` builds the switch off,
`enable` turns it on and `disable` turns it off, both through `&self`, so a provider's hook can turn it off while a
call is out. No code under `crates/` outside the tests calls `enable`. A restart builds a new `Retriever`, which
starts off whatever the old one was. A call records the enabled generation before reading the identity.
Disabling ends that generation. The checks before Bind and after each provider call reject an ended generation,
even if the host has enabled retrieval again. A request past its last check can still leave the host.

The switch and the host's list are one process's state (limit L9). A second process that lists a source under
another class asks that source under that class, and one list for every worker is the wiring's duty; no binary
wires the port in this increment.

## The first form of `gather`

`Retriever::gather(kernel, lease, run, query)` judges the lease by `Kernel::running` and the run as
`Kernel::model_call` judges it, by the run's checkpoint entry. It sets the call's one deadline from one reading of
the store's clock. It then judges, in this order, the provider, the switch, `Kernel::identity` for the lease's
task, the home-compartment rule, and the host's list with its class, and sends at most one Bind and one Find,
each under a request id minted as the kernel mints its ids. After each provider call returns it reads the store's
clock once after checking the lease and switch. It checks the task and scope versions of the home read and
resolves the current grant again if a version changed. Loss of the grant or a different identity gives `Denied`;
the consumer sends no Find after that answer to Bind and uses no keys after that answer to Find. It then judges
`accept` and the outcome. A binding is taken only through
`BindRequest::take`. A binding that grants no Find, as one whose operations hold Read alone, gives `Denied` on
each source it granted and sends no Find; the companion's forms name no gap for that case, and this ticket adds
it. In this form an item is a ranked hit of a durable provider source (its source, key and
revision); the Find carries no candidate, and Tod's own records, the Reads and the content come with ticket 405.

The lease is judged twice more by one get of the task row each: ahead of the Bind, beside a second judgement of
the switch, so a lease lost or a switch turned off while the call reads the identity's rows sends no request; and
ahead of the result, so a call whose lease is lost between its last provider judgement and that check ends with
the kernel's answer (`LeaseLost` or `TaskCancelled`), no result and no gap entry, and a store error of that get
ends it with the store's error. A lease lost or a task cancelled behind that check still leaves the result and
its gap entry (the gap decision's limit L16). Each check is the caller's own: the Bind and
the Find carry no fencing token, so a lease lost after the last check and before a request still sends that
request, and the kernel's fence stands at the caller's later model call.

The companion's step 4.7 orders the judgments behind a provider call: "After the call returns, in this order: the
lease (its error is returned), the switch (off drops the reply with the reason switched off), `accept` (a drop
gives the reason dropped)". The code judges them in that order. Once the lease is judged ahead of every result, a
disable and a cancel that both land inside one provider call answer `TaskCancelled` whichever of the two is
judged first, so that call's answer does not show the order; CN-4 row 5 holds that answer.

## The query and the result

`GatherQuery::new` gives a query only for a text of 1 to 4,096 bytes, a limit of 1 to 64, a deadline length of 1
to 10,000 ms (a third of `LEASE_TERM_MS`), at least one asked source and no source named twice, and it refuses the
reserved name `tod` as an asked source and a source name that holds a whitespace character (`char::is_whitespace`)
or a control character (`char::is_control`), since the gap entry's payload writes one line of space-separated
words for each gap. `Gathered` is `Whole` (the items and `more`) or `Partial` (the items that may be used, `more`
and a set of gaps), is `#[must_use]`, and `Whole` is built by one expression of the module,
where the gap set is empty. `Gathered::whole` gives the items of a `Whole` or the gaps of a `Partial`. `more` is
false in a result that used no Find reply.

A reply to a Find that holds one hit twice, the same source and key, is dropped whole with `Unavailable`,
dropped, on each asked source, beside the three ways of breaking a request that the contract names (a hit past
the limit, a hit of a source not asked, a record hit outside the candidates).

## The limit on request ids

Under a clock that reads in seconds and an entropy source that gives each draw twice, request ids can repeat
inside one call's binding. This is a limit that this ticket states: an independent consumer's seeded run under
that pair differed from its second world in 704 of 120,000 steps, one port of the pair is red in the entropy
port's own suite, and the rule that a consumer sends no request id twice under one binding is a condition of the
later form (OQ14).

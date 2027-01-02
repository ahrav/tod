# The first retrieval contract, version 1

This directory holds version 1 of the retrieval contract between Tod and a knowledge provider: its sentences, the
form of its fixture set, and the one command that plays the set against a provider. The port is
`tod_core::ports::retrieval::Retrieval` with three operations, Bind, Find and Read portable memory. The consumer test
is the function `conformance(factory, set)` of that module, and the set is the six JSON files beside this document.

Another repository pins this repository's commit and the path `fixtures/retrieval/v1/`, writes a factory for its own
provider, and runs the same function over the same files. From a clean clone of this repository, with the
toolchain file and the lock file alone, one command plays the set against the scripted provider, the eight wrong
adapters and the fixture refusal:

```
cargo nextest run --locked -p tod-core conformance::retrieval::
```

`cargo test --locked -p tod-core conformance::retrieval::` runs the same ten cases. The workspace test run also
checks the suite itself, including how it handles invalid answers, repeated revision labels and declined controls.

## The values

All answers are closed values and all texts are bounded. A value added later, a changed bound and a changed
written form of an id take a new contract version.

| Value | Form | Bound or rule |
|---|---|---|
| Contract version | a number | Tod supports 1. Version 0 is assigned to no contract |
| Workspace id, principal id | 16 bytes each, written in the fixtures as 32 lowercase hex digits | two kinds, compared with ids of their own kind alone |
| Request id | a minted id | used once in the life of a consumer, across its restarts |
| Deadline | a time of the reader's clock | one for each call |
| Source name | text | 1 to 64 bytes; `tod` names Tod's own records |
| Memory key | opaque text | 1 to 512 bytes; compared for equality alone |
| Revision, view, binding id | opaque texts | 1 to 128 bytes each; compared for equality alone |
| Session name | text | 1 to 256 bytes; a claim inside one binding, which selects nothing |
| Provenance | the provider's text | 1 to 1,024 bytes; may name a path; selects nothing |
| Query | text | 1 to 4,096 bytes |
| Limit | a number | 1 to 64 |
| Candidate | a key of a Tod record, the record store's row version and one text | at most 64 for each Find; the text is 1 to 4,096 bytes |
| Operation | `find`, `read` | a provider leaves an operation it does not know out of the grant |
| Content | bytes | unbounded in version 1; its debug text shows its length |

Every text is compared byte for byte: two texts that differ in case, in a trailing space or in Unicode composition
are two texts.

| Operation | The request states | The answer is one of |
|---|---|---|
| Bind | the call (request id, deadline), the workspace, the principal, one set of sources, one set of operations, a session name where the caller gives one, the versions offered | a binding: its id, the request id of the Bind that made it, the workspace and principal it was made for, the accepted version, the granted sources and operations (a subset of each set asked), and the time by which it ends; or a refusal: `Version` with the versions the provider accepts, `Scope`, `Session`, `Unavailable`, `Rejected` |
| Find | the binding, the call, the query, the sources, the candidates, the limit | `Found`: ranked hits (a record with its key and the row version its candidate carried, or a memory with its source, key and revision), `more`, and one cover for each asked source; or `Unavailable`, `Ended`, `Rejected` for the request as a whole |
| Read | the binding, the call, the source, the key, the expected revision | `Content` (content, revision, provenance, freshness); `Changed` with the revision that now stands; `Missing`; `Denied`; `Unavailable`; `Ended`; `Rejected` |

A cover is `Whole`, `Part`, `Denied` or `Unavailable`. A whole or partial cover carries a freshness: `Current(view)`,
`Behind(view)` or `Unstated`. `Unavailable` carries no kind of outage. Where a Find carries candidates, its answer
holds one cover for them under the source name `tod`, and every record hit belongs to it.

## Accepting a reply

Every reply states the request id it answers. A reply to a Find and to a Read also states the binding id it was
served under and the contract version it speaks. `Reply::accept` is the consumer's reading of a reply, judged in
this order over every combination:

| The reply names the call and, at a Find and a Read, the binding | It speaks the binding's version | It is read at or before the deadline | `accept` gives |
|---|---|---|---|
| yes | yes | yes | the body |
| yes | yes | no | `Late` |
| yes | no | yes or no | `Version` |
| no | yes or no | yes or no | `Mismatched` |

A Bind's reply is judged on its request id and its deadline. The consumer then takes the binding through
`BindRequest::take`, which keeps a binding made for that request's id and identity, at a version the request
offered, granting a subset of what it asked, and drops every other binding. A reply or a binding of an earlier
Bind is taken for no later Bind, also for the same principal.

An adapter over a transport that carries replies as messages returns to a call of `bind`, `find` or `read` only a
reply that names the call's own request id, passes every other reply over until the call's deadline, and leaves
`accept` as the check behind it.

## The contract's sentences

Each sentence states what the three rows of the first contract leave open.

| # | Sentence |
|---|---|
| C1 | Bind carries a request id and a deadline, and its reply is accepted on both as a Find's and a Read's is. The version of a binding is judged when the binding is taken |
| C2 | A binding states the workspace and the principal it was made for, and the consumer takes a binding only for the identity it sent. A binding grants at most the sources and operations that were asked |
| C3 | A Bind refusal states its cause: the version, with the versions the provider accepts; a scope it does not grant (a workspace, a principal, or every asked source); a session that is needed; unavailable; a rejected request. The five are the whole set in every version |
| C4 | A binding ends at the time it states (C23), when its session ends, at the provider's restart or by the provider's word, and a request under it then answers `Ended`, a value of its own at a Find and at a Read, apart from a denial and an outage |
| C5 | A request id is used once in the life of a consumer, across its restarts |
| C6 | A gap is a source and a cause |
| C7 | A Find whose whole request fails answers `Unavailable`, or `Ended` where the binding ended, or `Rejected` |
| C8 | A source that the Find asked and the reply does not report is not covered, and a step that needs it stops |
| C9 | Content under another revision than the expected one is dropped |
| C10 | At Read, `Denied` speaks of a source or an operation that the principal lost since Bind. A hidden key, and a key whose current revision is hidden, answer `Missing`, the value of a key the source does not hold. `Changed` carries the revision that now stands. A source or an operation that the binding never held is `Rejected`. A denial is asked once |
| C11 | A Read states the freshness of what it read where the provider states one; C20 binds the provider there |
| C12 | Stale data is a lack that stops a step which needs the source. A key of a source whose cover is behind stays unused |
| C13 | A part is a value of its own, apart from an error and from the whole. A view behind is stated where the provider can tell. A denial is `Denied` or a refusal for scope, apart from a rejected request. A failed read is `Unavailable` |
| C14 | An empty query, a query over 4,096 bytes and a limit outside 1 to 64 build no request. A Find is one request, with no paging |
| C15 | What a match is and how ranks are made are the provider's. An answer is a function of the request and of the items the binding may see: a key outside the binding's view changes no hit, order, `more` or cover |
| C16 | A key, a revision, a view and a binding's id hold no content and no digest of content. A revision of one key does not change with a write to another key |
| C17 | A consumer may keep, within one start, its binding and each hit's source, key and revision, and no content; across a start it keeps a source of request ids and nothing of a binding. Tod's consumer keeps nothing between two calls |
| C18 | Each Bind makes a binding with an id of its own. A later Bind receives a new id, under the same workspace and session name or any other, and each request of a principal is served under the scope made for that principal |
| C19 | Under a binding of version n each side sends the values and meanings of version n. The Bind request with its offered versions, the refusal for the version with its list, the request id that every reply states, and the version and binding id that every reply to a Find and a Read states keep one meaning in every version |
| C20 | A Read is served at or after the view of the Find that named its key, and it states its view where the provider states views. This binds any provider; a consumer sends no confirming Find |
| C21 | Read serves portable memory alone. A consumer serves a read of its own record from its own store |
| C22 | A reply to a Find and to a Read names the binding it was served under. A consumer takes a reply where its request id and its binding are the ones it has outstanding |
| C23 | A binding states at its Bind the time by which it ends. A provider ends it by itself at that time or when its session ends, whichever comes first, and a request under it then answers `Ended` |
| C24 | An ended binding is told by `Ended`. A consumer that reads it may bind again once for the principal it acts for and run the step again from its Find; a second end inside the same step stops the step with a gap that states the cause |

### What a consumer cannot check

Three sentences bind any provider and show to no consumer at run time: C16 (no content or digest in a key, a
revision, a view or a binding id; a revision of one key unchanged by a write to another key), C18 (a binding id of
its own for each Bind) and C20 (a Read at or after its Find's view). Beside them stands the end at the stated time of
C23: the scripted provider holds no clock and ends bindings at its restart, so no case of this set plays a binding's
end at its stated time. The scripted provider keeps C16, C18 and C20 and ends no binding at its stated time, and the
ruling that pins a real provider reads all four against that provider. The suite holds C16 and C20 where one play can show them: no answer's names hold a fixture
token, and a Read after its Find gives content at the Find's revision. The case `in_memory` holds over the scripted
provider that a key with equal histories in two workspaces reads equal there also after a hidden write beside it in
one of them. The suite cannot tell an opaque text from a
digest of content.

### Two choices that stay open

1. A cover for a source that the Find did not ask is ignored by Tod and by the suite, which still reads its source
   name and its view under the token rule, and a hit of such a source breaks the request. This is the default until the two teams' joint test rules on it.
2. Where a denied source and an outage, or an outage and a missing or changed key, hold at one Read, the contract
   fixes no order between them, and no row of `cases/outcomes.json` lays such a pair at one Read. The orders the rows
   fix: `Unavailable` of a provider that is not available ahead of `Ended`, of a refusal for the version, of `Found`
   and of `Content`; `Ended` ahead of `Found` and of `Content`; `Denied` for every key of a taken source; and
   `Missing` ahead of `Changed`.

## The provider's states and faults

A factory lays each control through `Factory::stage` and gives one provider for the whole set, which holds no entry,
binding or request id of an earlier play when the play starts: the suite sends the same ids on every play. The
scripted
provider, `InMemoryRetrieval`, keys every entry by workspace first, judges its own access rule by principal, makes
its own revisions as a count for each key, and names a view under the stated lag alone, from a count of the writes
that the binding's principal sees in the source. A fault acts on every call until `clear`; the set follows each fault
with exactly one call that expects it and then `clear`, so a factory whose control acts on the next call alone passes
too.

| Stage word | Kind | The outcome it makes |
|---|---|---|
| `record` | state | a new revision of a key with its readers and provenance: a hit, `Content` at that revision, and `Changed` for an older expected revision |
| `delete` | state | the key gives no hit and reads `Missing`, also after a restart |
| `hide` | state | the entry is hidden from one principal: no hit and no change of `more` or of a cover for that principal, and `Missing` at Read |
| `take_source` | state | before Bind the source is not granted, and a Bind whose every asked source is taken is refused for `Scope`; since Bind the cover is `Denied` and a Read is `Denied` |
| `available` | state | `false`: every call answers `Unavailable`, never an empty result; `true` lifts it |
| `restart` | state | every binding ends: a request under an earlier binding answers `Ended` |
| `source_down` | fault | the source's cover is `Unavailable` beside the other sources' hits, and a Read of it is `Unavailable` |
| `source_part` | fault | the source's cover is `Part`, and its hits are hits of the plain Find at the same limit: the scripted provider searches the first half of the source's plain matches, rounded down, in key order and for `tod` in the order the candidates were sent, and drops the plain Find's hits of the other half |
| `lag_stated` | fault | the source answers from its state before the last `record` or `delete` that changes what the principal reads, with the freshness `Behind(view)`: the lag serves an earlier revision of a key the principal still reads, marked behind, and never serves a key that the principal's current view hides, so a key that a `delete` or a record the principal does not read took from it gives no hit and reads `Missing` at once; a write that changes nothing the principal reads, and a `hide`, move neither the state nor the view |
| `hold_reply` | the factory's hook | the factory moves its reading of the clock past the call's deadline inside the next call, so `accept` gives `Late` |
| `clear` | the end of faults | lifts every fault and the held reply; lifts no state |

Each fault row has a matching plain call under the same binding and state before the fault. Under `lag_stated`, a
Read that expects the current revision can serve it even when the lagged view predates it. Such content is not
marked `Behind`; a hidden or deleted key still reads `Missing`.

The controls name a workspace and a source, and a source control takes the candidates' source `tod` as any other.
A factory that cannot lay a state panics, and the suite names the step. A factory that cannot lay a fault, a held
reply or `clear` answers `Declined`; the suite then plays nothing more of that case and returns the declined step and
every later step of it by file, case and step in `Played::not_played`, which the caller asserts. The factory's
`reset_after_decline` restores availability and releases faults and held replies before another case runs. Skipped
rows stay unplayed.

## The files

| File | Holds |
|---|---|
| `records.json` | three workspaces of two organizations, `a1` and `a2` of `org-a` and `b1` of `org-b`; the principals `a-user-1` and `a-harness-2` of `a1`, `a-user-2` of `a2` and `b-user-1` of `b1`; the sources `notes`, `decisions` and `handoffs`; the seeded entries; the named candidates |
| `cases/outcomes.json` | one case for each answer of a Bind, a Find and a Read that a state, a fault or an input makes; `clear` lifting faults and keeping states; `Unavailable` ahead of `Ended`, of a refusal for the version and of a rejected request; a key recorded again behind its `delete`; a `hide` that leaves the same key text of another source; a taken source behind a restart; a stated lag beside a hidden write and beside a `hide`, and after a `delete` and a record the principal does not read; the scene of two principals bound at once under one session name; a Bind that follows an earlier Bind of the same principal; a Find under a binding for `read` alone; and the candidates' source `tod` down |
| `cases/hidden-match.json` | the provider's side of shared case 1, the row of a second principal over an entry hidden from it, and the row of a revision beside a hidden write. A revision is compared inside one workspace alone: the first case gives the same Find ahead of and behind the hidden record, and each Read of the third case states its text, revision and provenance in its own workspace |
| `cases/changed-revision.json` | the provider's side of shared case 2, with and without a project path in the provenance; the row of a Read after its Find; the row of one key in two organizations |
| `cases/replay-and-fresh.json` | the provider's side of shared case 3 |
| `cases/faults-and-recovery.json` | the provider's side of shared case 4, in the order timeout, mismatched version, late reply, deletion, restart, outage, recovery |

The form of every file:

- Each file is one JSON object whose first two keys are `format` (1) and `contract` (1). A reader judges `format`
  and then `contract` before any other key; a `format` other than 1, a contract version it does not support, or files
  whose numbers differ refuse the whole set, and a refused set is a failure. The directory name `v1` names the
  contract version, and `format` counts the form of the files inside that version.
- Every object refuses a key it does not name. While `format` stays 1 one kind of change is read: a further element
  of a list (an entry, a case, a step). A further case stands after the last case of the last file and a further step
  after the last step of its case, so each standing case keeps its place; a further entry's token stands in no
  standing query, and no standing row names its workspace, source and key. A further row asserts only what contract
  version 1 states and changes no standing row's expectation. A new, dropped or renamed key, a new word,
  a further file, a changed written form of a file's values and a changed meaning of a key or a word take `format: 2`; a changed written form of the two
  ids takes a new contract version. A reader built on derived JSON types takes an array in an object's place, a
  `null` in an absent key's place, and the last of two equal keys of a map such as `covers`.
- `records.json` holds `format`, `contract`, `workspaces` (each `name`, `organization` and `id`), `principals` (each
  `name`, `workspace` and an optional `id`; a principal with no `id` is the user at its workspace's root scope, and one
  with an `id` is a child scope of that root), `sources`, `entries` (each with the keys of the stage word `record`) and
  `candidates` (each `name`, `record` with `claim` and `version`, and `text`). A case file holds `format`, `contract`
  and `cases`. `records.json` states `sources`, and each workspace its `organization`; both describe the set, and no rule of the
  suite reads them. A key that the step list below marks may be left out, and every other key is required.
- A name is 1 to 64 of `a` to `z`, `0` to `9` and `-`. An id is 32 lowercase hex digits. A workspace id and a
  principal id are two kinds; a user at a root scope holds the same 16 bytes in both, and `a-harness-2` is a child
  scope of `a1` with an id of its own. A key left out means absent; the files hold no `null`.
- Each case stands in workspaces of its own. Its place is its position in the set, counted from 1 over the case
  files in the order above and the cases in each file's order. The scope id of a fixture id in the case at place `p`
  is the fixture id with its first four hex digits replaced by `p` as four lowercase hex digits. Before each case
  the suite stages every entry of `records.json` under that case's ids. The workspace ids and the principal ids of one set
  differ from each other after their first four hex digits; the workspaces, the principals and the candidates have
  distinct names; the steps of a case have
  distinct ids; a set holds at most 65,535 cases; and each case ends with the provider available and no fault laid.
- A revision in a file is a label. A `record` step returns the revision the provider made, and the suite sends and
  compares that revision wherever a row names the label under the same workspace, source and key; the newest
  revision of a label stands. An unmapped label uses its own text unless that text collides with a revision mapped
  for the same key. On collision the suite chooses a revision distinct from the mapped values.
- Each text ends in a made token of eight characters, seven lowercase letters and one digit. The texts one query must match end in that
  query's token, and every other text ends in a token no other text holds. Every query is such a token or a text no
  entry holds, so a matcher by substring, by word or by meaning agrees on which texts hold it. No row asserts an
  order of hits: rows assert membership, a count, `more` and the equality of two answers.
- Paths start `/srv/`, no file holds an address or twelve decimal digits in a row, and every name is made up.

### Steps and their closed words

A case is `id` and `steps`. A step is `id` with exactly one of `stage`, `bind`, `find` and `read`, and the suite
refuses a step that holds a key of another kind. A `find` and a `read` name in `under` the bind step whose binding
they run under. A call step carries `expect` and `rule`; it may carry `"deadline": "past"`, which sets the call's
deadline one millisecond before the reader's clock, and a bind step may carry `earlier`, which names an earlier bind
step: the suite requires that reply and that binding dropped for this Bind, a check of the port's own `accept` and
`BindRequest::take`, and a binding of this Bind that `take` drops fails under this step's rule.

- `stage` words: `record` (`workspace`, `source`, `key`, `revision`, `text`, `readers`, `provenance`), `delete`
  (`workspace`, `source`, `key`), `hide` (`principal`, `source`, `key`), `take_source` (`principal`, `source`),
  `available` (`true` or `false`), `restart`, `source_down`, `source_part` and `lag_stated` (`workspace`,
  `source`), `hold_reply`, `clear`.
- `bind`: `principal`, `sources`, `operations` (`find`, `read`), `session`, `versions`.
- `find`: `query`, `sources`, `candidates` (names of `records.json`), `limit`.
- `read`: `source`, `key`, `expected` (a label).
- Keys that may be left out: `session` of a `bind`, which then names no session; `candidates` of a `find`, `holds` and
  `behind` of a `found`, each then an empty list; `count` of a `found` as stated below; `behind` of a `content`, then
  false; and `under`, `deadline` and `earlier` where a step carries none.
- `expect` words of a Bind: `bound` (`sources`, `operations`, `version`), `refused_version` (`accepts`, the versions
  the answer must hold), `refused_scope`, `unavailable`, `rejected`. A version refusal may list additional supported
  versions, but none may also appear in the offer.
- `expect` words of a Find: `found` (`among`, the hits any returned hit is one of; `count`, which a row with a `part` cover may leave out and every other row states; `more`; `covers`, a word
  for each asked source out of `whole`, `part`, `denied` and `unavailable`; `holds`, the hits the answer must hold;
  `behind`, the sources whose freshness is behind, every other source's freshness being not behind), `unavailable`,
  `ended`, `rejected`.
- `expect` words of a Read: `content` (`text`, `revision`, `provenance`, `behind`), `changed` (a label), `missing`,
  `denied`, `unavailable`, `ended`, `rejected`.
- `expect` words of any call: `same_as` (an earlier step of the case whose body is equal; of two bindings the version
  and the granted sources and operations are compared, and the id and the end are not) and `dropped` (`late`). For
  Find, `same_as` compares the ordered hits, `more`, and the covers for the requested sources, including freshness.
- A hit is `{"memory": {"source", "key", "revision"}}` or `{"record": {"claim", "version"}}`, the claim as 32 hex
  digits and the version as the record store's row version.

### The rules

Each call step names a rule word, and the suite panics with that rule's sentence, the file, the case and the step
where the step's expectation fails.

| Rule word | Sentence |
|---|---|
| `binding-states-the-request` | a binding grants what its Bind asked, at a version it offered |
| `refusal-states-its-cause` | a Bind refusal states its cause |
| `rejected-request` | a request outside the contract's form is rejected |
| `earlier-bind-is-dropped` | a reply or a binding of an earlier Bind is never taken for a later one |
| `answer-follows-the-request` | an answer is a function of the request and of what the binding may see |
| `empty-is-a-value` | a complete search with no match is a value of its own |
| `hidden-changes-nothing` | a hidden entry changes no hit, no more and no cover |
| `hidden-reads-as-absent` | a hidden key reads as a key never recorded |
| `absent-reads-missing` | a key the source does not hold reads Missing |
| `denied-speaks-of-a-source` | a denial speaks of a source the principal lost since Bind |
| `never-held-is-rejected` | a source or an operation that the binding never held is rejected |
| `outage-is-not-empty` | a provider that is not available never answers empty |
| `outage-of-a-source` | a source that is down is unavailable beside the other sources |
| `part-is-not-whole` | a part is never handed on as the whole |
| `lag-is-stated` | a view behind is stated where the provider can tell |
| `late-reply-is-dropped` | a reply read after its deadline is dropped as late |
| `ended-binding` | a request under an ended binding answers Ended |
| `fault-lifts` | after clear each call gives its plain answer |
| `content-at-the-expected-revision` | a Read gives content at the expected revision |
| `changed-carries-the-revision` | another expected revision answers Changed with the revision that now stands |
| `workspaces-apart` | another workspace's entries change no answer |
| `scope-of-its-own` | no request of one principal is served under a scope made for another |
| `read-not-behind-its-find` | a Read is never served behind the Find that named its key |
| `revision-of-its-own-key` | a revision of one key does not change with a write to another key |

On every answer, ahead of the step's expectation, the suite holds these rules, each under its own sentence: the
reply passes `accept` for its call and, at a Find and a Read, for the step's binding; a binding passes
`BindRequest::take` and has an id that no earlier binding of the play holds; a `Found` holds at most `limit` hits,
all distinct; a `Found` with no hit under whole covers states `more` false; every record hit is a candidate at the
version sent; every memory hit is of an asked source; no hit is of a source whose cover is `Denied` or
`Unavailable`; every asked source has one cover, and a cover of a source not asked is ignored by every rule but the
last; and no key, revision, view, source name of a cover or binding id holds a fixture token. The suite also refuses a set whose files state another `format` or
`contract` than 1.

## Versions

Until the two teams' joint test records a compatible pair under version 1, a difference between them is corrected in
place with an example row both sides can test. From then on, a change that a side of version 1 cannot ignore takes
version 2: a value added to a closed enum, a changed bound, a new written form of the two ids. The new version is
published first with an example row. A value of version 2 is first sent under a binding that exists only when both
sides hold that version, and either side can roll back, since Tod's consumer keeps no binding between calls. Two
contract versions held at one commit stand under two paths.

## What a second repository writes

A reader of the six files that judges `format` first and then `contract`, and a factory over its own provider that
implements `Factory`: `port` gives the provider, `now` gives the reader's clock, `stage` lays each stage word or
answers `Declined` for a fault it cannot lay, and `reset_after_decline` restores the shared provider for the next
case. The suite sets each call's deadline 1,000 milliseconds (`DEADLINE_MS`)
past the factory's clock reading at the call, and a `"deadline": "past"` step sets it one millisecond before that
reading; `Reply::accept` judges the deadline on the factory's clock. The cases of this repository show both: the loader in
`crates/tod-core/tests/support/retrieval_set.rs` and the factory over the scripted provider beside it.

## What the set does not hold

The set asserts no order of hits, pins and calls no real provider's build, holds no source whose content the host
may not keep, and offers the version 0 only as a version that every provider refuses. It holds no row for the Bind
refusal `Session`, which stays a value of the port that no control of the scripted provider makes, and no row for an
operation that a principal lost since Bind.

# The retrieval fixture set is six closed JSON files at format 1
Area: Ports

Ticket 403 lands the fixture set of the first retrieval contract under `fixtures/retrieval/v1/`: `records.json`,
five case files under `cases/` and `README.md`, the contract's document for another repository. This entry records
the set's form at version 1.

**Two numbers.** Each file is one JSON object whose first two keys are `format` (1) and `contract` (1). The directory
name `v1` names the contract version, and `format` counts the form of the files inside that version. The one loader,
`crates/tod-core/tests/support/retrieval_set.rs`, reads each file's `format` and `contract` first through a typed
header, which refuses a key stated twice, judges `format` and then `contract` before any other key, and refuses the
whole set where either is not 1, so a file of a later form is refused for its format and not for one of its keys.
Every file must hold 1 for both, so files whose numbers differ refuse the set too, and `conformance` itself refuses a
set whose files state other numbers. The case `conformance::retrieval::fixture_refuses_format` plants `format: 2` in
each of the six files and once beside an unknown key, `contract: 2` in one file, and a `format` stated twice, in
memory.

**Closed types.** The fixture types stand in the port's file, in `tod_core::ports::retrieval::fixture`, derive
`serde::Deserialize` and refuse an unknown key, and the core's `src/` reads no file: the loader in the test crate
reads the six files from the package's manifest directory and parses them with `serde_json`, the core's
dev-dependency (`62-serde-json-is-a-dev-dependency-of-tod-and-tod-destination-fi.md` names that reader for tests).
The eval rig's case reader of `228-the-eval-rig-s-home-and-its-serde-json-dependency.md` was weighed and left, since
an adapter crate of a later provider would then depend on the simulation rig. A derived reader takes a JSON array in
an object's place; that is a stated limit at `format: 1`, and no case plays it. While `format` stays 1 one kind of
change is read: a further element of a list, as a row that asserts only what contract version 1 states and changes no
standing row's expectation. A new, dropped or renamed key, a new word, a further file, a changed written form or a
changed meaning of a key or a word takes `format: 2`.

**Ids and places.** An id is 32 lowercase hex digits, chosen by hand so that no twelve places in a row are decimal
digits, and the suite builds each identity through `Identity::of_chain` from scope values made of those ids. Each
case stands in workspaces of its own: its place counts from 1 over the case files in the loader's order and the
cases in each file's order, and the case's scope id of a fixture id is the fixture id with its first four hex digits
replaced by the place. The suite stages every entry of `records.json` under the case's ids before the case, so no
case reaches another's state, one provider and one request log serve the whole set, and the provider keeps its nine
controls.

**Labels and tokens.** A revision in a file is a label, which the suite maps to the revision the provider made under
the same workspace, source and key; the newest revision of a label stands. Each text ends in a made token of eight
characters, seven lowercase letters and one digit, the texts one query must match end in that query's token, and
every other text ends in a token no other text holds, so a matcher by substring, by word or by meaning agrees on the
answer. No row asserts an order of hits. Paths start `/srv/`, and no file holds an address or twelve digits in a row.
A further case stands after the last case of the last file, so each standing case keeps its place and its ids.

**Rule words.** Each call step names one word of a closed list, and the suite panics with that word's sentence, the
file, the case and the step. The wrong adapters' cases compare that sentence, so a rule's sentence is a value of the
contract's version.

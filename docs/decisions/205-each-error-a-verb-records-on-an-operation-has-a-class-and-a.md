# Each error a verb records on an operation has a class and a code
Area: Kernel verbs

An outcome's commit that stores `Failed` or `Unknown` on an operation, or settles an attempt left open, puts a
`send` entry whose `outcome` is `Failed` with one of the ten fault classes and a stable code. One closed enum of
the kernel's private module `entries`, `Recorded`, holds one variant for each row, and one total function, `row`,
answers each variant's class, code and entry role, matched with no wildcard arm under
`clippy::wildcard_enum_match_arm` and `clippy::match_wildcard_for_single_variants`, so a new recorded error fails
the build until it has a row. The answer of an outcome's commit is a second closed enum, `Reply`: a receipt and
`NoValidAnswer` each carry whether the commit also settles an attempt left open, `RefusedNotFinal` always does and
`Refused` never does, so no reply names the row of an attempt left open and no reply pairs a refusal with the
wrong such entry. A second function, `failed`, builds the stored outcome and holds one `expect`,
since each code of the table is a valid code label; the unit case
`entries::tests::each_recorded_error_has_one_row_and_a_code_of_its_own` builds every variant's outcome. The
module's test macro `table!` uses each case of a table twice, as an arm of a match that holds no wildcard arm and
as the value it pairs with the expected answer, so a table of roles or of replies that leaves one out fails the
build. This is unit U1 and F5 of specification #196.

| Recorded error, by the commit that stores it | Class | Code | Role of its id |
|---|---|---|---|
| The destination refused a first send, and the call's own mark still holds the operation's version; the commit stores `Failed` | invalid input | `destination-refused` | `failed` |
| The destination refused a send while another admitted send of the id can still land; the commit stores `Unknown` | unknown outcome | `destination-refused-not-final` | `unknown` |
| The destination's answer established no outcome: an answer that is no receipt, no refusal and no "unavailable", a port kind the kernel does not name among them; the commit stores `Unknown` | unknown outcome | `destination-no-valid-answer` | `unknown` |
| An attempt left open; the commit stores any outcome | unknown outcome | `mark-without-outcome` | `left-open` |

**What the entry of an attempt left open says.** When this commit moved the operation out of `Dispatched`, a
dispatch mark had stood on it with no stored outcome, and the call that stored the outcome was not the first
sender acting under its own mark. It does not say that the marking call ended, that its worker died, that its
send failed or how many marks stood: a killed worker, an unreachable destination, a marking call that still runs
on another handle and a host's put on the row all leave the same stored row. An operation holds at most one such
entry, and none while it rests `Dispatched`.

**The first row's class.** The port's answer says only that the request was rejected for good, and "invalid
input" is the class whose recovery agrees with a `Failed` operation, since the same request is not sent again.
Its limit: it does not say that the request's content was at fault, and a refusal for a credential or a missing
target is recorded under it until an adapter reports a finer kind.

**What keeps a pair stable.** The commitment is the pair of class and code, and it binds from the first store that
outlives the run that made it; until then a decision entry of a later ticket may rename a code or move a row's
class, and says so. A code is compared whole and is unique over the table; it takes no vendor's or protocol's
word, is never renamed and never given to a second error, and a retired row keeps its code out of use; a landed
row never moves to another class; a finer kind from an adapter adds a row with a new code and its own class, and
the older row keeps its text for what remains. A later row is one variant, one arm with a new code, one row of the
table case and one decision entry that states the commit that writes it.

A call that stores no outcome (a denial, a lost lease, a destination that answers "unavailable") has no row and
no entry, and neither does a lookup that finds no write, which is an answer that leaves the row as stored; an
alert note takes no row. A failed read stored on a source's cursor and a wait settled by its deadline get their
rows with the first entry that has no task.

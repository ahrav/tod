# The suite's fixtures hold what a lossy store would change
Area: Ports

This entry adds to "The record store's contract after review". A planted-defect probe of the suite found that a
store could pass it while it changed a stored value the fixtures never held: a number above `i64::MAX` or above 32
bits, a list entry past the first, the order of a list, an entry that stands twice, a text with upper case or a
character outside ASCII, a text at its length bound, an enum variant neither fixture used, a schema version other
than the initial one. A persistent adapter stores numbers in signed columns, lists in child rows or sets, texts in
bounded columns and enums as codes, so each of these is a defect it can have, and the suite is what such an adapter
proves itself with. The fixture with its fields set now holds `u64::MAX` in each counter, cost, position and
deadline, and in a cursor's check time, which also exposes a time kept in whole seconds; lists that repeat an entry
out of sorted order; every text and label at its length bound, the 256-byte ones in ASCII so that they hold 256
characters, the longer ones and a short alias with upper case and `É`, each free text with a space at both ends and
a line break; all three evidence variants; a fetchable payload; one note source of every key kind; a scope of its
own and a compartment of a third scope. After the changed puts under `Version(1)`, which now also raise the schema
version, each task, wait, operation, claim and link is put once more in every state or origin that its two fixtures
leave out, and read back through get and scan, and a stale put conflicts in each; in each task state a fence on the
task's token passes and one on the token beside it is refused. The statement also holds a NUL character. By the
lead's ruling an adapter keeps a record's bytes whole: the bounded text types accept a NUL, so a record with one is
a valid record, and an adapter over a store that refuses NUL in a text column stores the text as bytes. The two
fixtures of a kind set its optional fields together, so a store that changes a field only in a combination they
leave out passes the suite.

The suite asserts every rule twice in one call, the second time with `store` and `other` exchanged, so a rule
that holds through one handle and fails through the other fails the suite; a caller's two handles need no
order. Each pass stores more than 1,000 subjects and reads them through one scan, so a scan that
stops at a page of 1,000 rows or fewer fails it. The count is a choice: it covers pages of 100 and of 1,000
rows, sizes that paged store interfaces often default to. A store with a larger page passes this check, and its
adapter's ticket raises the count. For every kind, on the row at version 2: a failing put and a failing check under `Version` 0, 1, 3 and
`u64::MAX` and under `Absent`, a passing check, two puts on the key and a check beside a put on it, each refused
as the rule says. A failing fence, a failing check and an invalid shape each stop a commit that puts a new record
of every kind. Two events of one delivery id keep their own rows: the store holds no uniqueness beyond the key. Nine records, one of each kind that an id keys, share their id
bits and land one by one, in key order and in reverse, each key read as empty until its own put. Further cases the
probe added: a failing check in a transaction of guards alone; a failing check, fence and put as the last entry of a
transaction at the bound; a put and a check under `Version(u64::MAX)` on an absent key; a failing put behind a passing check and a
passing fence; a wrong token refused on the first task a call stores; two checks on one key, and two fences on one task,
that disagree, in both orders; a failing guard or put of one form of expectation ahead of a failing one of the
other form; versions and tokens that differ only above 32 bits; a put of the record the key
already holds, which stores the next version; two puts on one key that are not adjacent; a check on a put key
ahead of another guard; a subject key read as empty beside a task of the same id bits, a subject put beside a
check on that task, and such a pair landed in one commit; cursor keys of different lengths and one that ends in
a space, and a key that opens the stored keys read as empty; an unfenced put that replaces the token, the
holder and the deadline of a live and of a lapsed lease; a fence and a check that commit without a put; exactly
the bound of guards alone. The suite's versions stay below 8, so it does not
show how wide a store keeps a version. The core's case adds: a handle made from an armed or a
killed handle starts unarmed at zero commits and takes a kill of its own; `advance` by 0 and `set` to the current
reading change nothing; the suite runs at a clock reading above 32 bits, so a store that keeps a time in 32 bits
fails; a failing check on a handle's first commit; reads past the limit kill nothing; a kill on the store's first
handle fires there and leaves its workers alone; a limit of seven, and limits past 32 bits; one row put 301 times reads version 301; `advance` on a worker handle, through a
killed handle and past 32 bits moves the one clock; a transaction
of one guard is not empty; a transaction's accessors keep list order for puts in descending key order and for
a fence between two checks; `Versioned::new` keeps version 0; the text of each commit error and of a handle's
`Debug`; a third call of the suite whose `run` differs from the first in a low bit.

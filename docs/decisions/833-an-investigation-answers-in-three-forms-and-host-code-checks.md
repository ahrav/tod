# An investigation answers in three forms, and host code checks the place, the quote and the known finding
Area: Triage

Ticket 833, an addition to the specification of issue 533. No caller uses these checks yet: the ticket that gives an
investigation its turn does.

**The forms.** `check` in `crates/tod/src/peer/document.rs` admits three acts more.

| Document | Bounds of its members |
|---|---|
| `{"act":"cause","file":..,"function":..,"cause":..,"quote":..}` | `file`: 1 to 256 bytes, components joined by `/`, none empty, `.` or `..`, none with a control character or a backslash. `function`: 1 to 128 bytes, an ASCII letter or `_`, then letters, digits and `_`. `cause`: 1 to 512 bytes. `quote`: 16 to 512 bytes. Neither text holds a control character |
| `{"act":"same","finding":..,"quote":..}` | `finding`: the 32 small hexadecimal digits that `SubjectId::from_str` reads. `quote`: as above |
| `{"act":"none"}` | no other member |

A missing member and a member of another act read `Parts`, one past its bound `Text`, and one that stands twice `Form`. A
landed act beside one of the four new members was refused as `Form` and is now refused as `Parts`. On the landed course
each new act ends the run with no step, as an unknown act does.

**The checks.** `cause` and `same` in `crates/tod/src/triage/cause.rs` take values, and the read of the source as a
function value. They end in `Ok` or in the first word that applies, in this order. `none-found` is the word of the act
`none`. The words are the enum `NoCause`, so none carries a byte of a document.

| Word | Where |
|---|---|
| `no-quote` | the quote is no run of bytes of the print as it was laid; nothing is folded or trimmed |
| `not-known` | for `same`: the id does not stand in the list under the name of this session's own tree |
| `no-place` | `place` or `source` in `crates/tod/src/triage/place.rs` gives no text, for any reason |
| `reporter` | the file holds the check that reported the failure |

`source` judges the path by the decoder's own function ahead of any join. It passes no link, opens the one file once and
takes at most 1,048,576 bytes of UTF-8. `place` also finds the function: `fn`, white space and the whole name.

**The function that reported the failure is no place for its cause.** The simulation prints a violation as
`  <function> <clause>: <state>`. The first line of the print that opens with two spaces decides alone. Where its first
word is an identifier and the file holds a line that begins with `pub fn <word>(`, the answer is `reporter`. For `same`
the file is the one of the list's entry: who says that this failure is that finding says that the fault is at that place.

**A gate of form.** By these checks a reader can check a cause. They prove none.

**The sentences that end.** `522-a-held-report-ends-its-finding-s-later-tasks-as-repeat.md` says "A session has no act for a
repeat." That ends for an investigation alone, which has `same`. `523-a-session-makes-at-most-32-provider-calls-and-can-ask-a-repl.md`
says of a `replay` "every other member reads `Form`", and entry 522 on the payload says so of a member other than `act`
and `cause`: the four new members now read `Parts`. Entry 522 on the prompt says that the goal file names "each act that
`check` admits at the same commit and no other act": it names each but the three of an investigation, whose goal comes later.

**The limits.**

- A cause that passes names a place that stands and quotes a line that was printed. Whether the fault is there, no check
  says. By themselves the checks do not show it: this does not keep "each diagnosis is supported by its evidence", which
  the readers of a report judge.
- On a print of another form the rule on the reporter is off, and a cause can name the check that reported the failure. A
  foreign print that opens a line in that form turns it on. It touches "The function that reported the failure is no
  place for its cause", whose own words hold the rule to a print with such a line and to a `pub fn` at a line's begin.
- A definition is found by its text. One inside a comment or a string passes, and one that a macro makes does not. It
  touches no promise.
- The rule on the reporter bars the whole file, so a cause at another function of it is refused too. It touches no promise.
- The checks hold the bytes that were read. That the tree is the one that was built, that its names keep their case and
  that nobody changes it until the report is written is the promise of whoever lays the tree. The ticket of the session's
  hands states it, and no cause is written ahead of that ticket. It touches no promise of this ticket.

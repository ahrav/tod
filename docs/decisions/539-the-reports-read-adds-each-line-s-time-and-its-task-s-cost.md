# The reports read adds each line's time and its task's cost
Area: Service

`GET /v1/reports` answers `{"v":1,"reports":[...],"facts":[...]}`. The list `reports` keeps its bytes: each complete
line of the sink verbatim, in file order. The list `facts` is new. It holds one entry a line, in the lines' order:
`{"key":<string or null>,"at_ms":<number or null>,"cost_billionths":<number or null>}`.

- **`key`** is the line's operation id, where the line opens as the file destination writes it: `{"key":"`, 64
  lowercase hex digits, `",`.
- **`at_ms`** is the `created_at` of the operation's row.
- **`cost_billionths`** is the sum of `cost` over the trace entries whose task is the operation's task: every run of
  that task, entries of the kind `fault` with a charge included, and no entry of another task. The sum stops at the
  largest unsigned 64-bit value.

The reason: a report line holds no time and no cost, and a run cannot know its own cost, so the cost of a report could
not be read from a service. The handler finds both figures in the record store at each request.

- **A line whose operation row the store does not hold** gives its key and `null` for both figures.
- **A complete line whose operation id does not read** gives an entry of three nulls in its place, so the list keeps one
  entry a line and the lines' order. The service writes no such line; another writer of the file can. A dropped entry
  would shift every later entry against its line, and an answer of 503 would let one foreign line end the read.
- **A failed read of the store** answers 503 with 0 bytes, and never a cost of 0. A sink with no complete line has no
  fact to find, so that answer reads no row and scans nothing.

## What a reader must know

- **The cost is the sum at the read.** A line can stand ahead of its operation's confirmation, and its task can be paid
  again behind the line. So the figure never falls and it can rise, and a reader that wants the last figure reads again.
- **The cost is the task's, and not the line's.** Two lines of one task each hold that task's whole cost, so a sum over
  the lines counts it twice, and the answer names no task, so a reader cannot tell from it which lines share one. The
  deployment's measure is such a sum, and the spend of the tasks with no line is its difference to the sum over every
  trace entry (sections 2.15 and 2.16 of the specification's companion). Both figures hold only where no task holds two
  counted lines. The triage flow keeps that for a finished task under one worker a store (V2 of #517), and the reports
  read checks nothing of it. The difference is exact only where no trace entry is added between the two readings.
- **An answer's facts are of no single state of the store.** The handler reads the sink, then the trace entries by one
  scan, then one operation row a line. No lock holds the three together.
- **A reader joins a fact to its report by `key`.** Position serves where the file destination wrote every line of the
  sink. A foreign line of the text `{},{}` puts two elements into `reports` and one entry into `facts`.
- **An answer with no `facts` is an earlier build's,** and says that the figures are unknown. `v` is 1 in both.
- **A figure above 2^53 - 1 needs a reader of unsigned 64-bit integers.** As a cost that is about nine million dollars.

## What the read costs the service

- **One read scans every trace entry of the store.** An entry's row holds a reference to its payload, so no payload blob
  is read. The scan decodes the stored record of every trace entry into one list under the handle's lock, and the handler
  then adds up one sum a task. Both grow with the store's count of trace entries, whatever the count of report lines. An
  index of trace entries by task waits for a deployment whose reports read passes a stated time. No time is stated yet:
  the deployment's stress stage reads it (limit L13).
- **The read uses the loop's record store handle.** A call of the loop waits for the scan, and a fault that the read
  meets on the handle ends the host as the loop's own fault does. Entry
  `219-the-four-endpoints-what-each-answer-promises-and-the-sender.md` says both of the operator's runner.
- **Up to eight reads at a time contend with the loop for the handle,** one for each worker of the listener, and the
  handle's lock keeps no order among them. While eight reads run, no other request is served. The listener's 40 s for an
  answer run from the accept and bound its write alone. A scan that passes them keeps the handle to its end.
- **The read wakes no loop.** A poll of the reports drives no pass. The loop finds a fault behind its wait of at most
  5,000 ms and then the handle's lock, and until then the health document keeps its last words. Damage in an old trace
  entry is such a fault: a start does not read it, and each reports read over a sink with a line does. A service that
  starts again over such damage ends again behind its next such read, until the row is repaired.
- **The read does not wait for the settled write of a start.** Over a sink with a line it reads the store while the
  health document still says `starting`. The start's own store calls ahead of its start line wait for that scan.
- **An answer whose buffers cannot be reserved gives 503,** and the service goes on. That covers the sink's bytes, the
  sums by task, the rendered facts and the final body. Each fact is written straight into the reserved list. The list
  that the scan returns, a row's decode and the listener's copy of the answer are plain allocations, and one that the
  allocator refuses ends the process. A case refuses the reservations of the facts, of the final body and of the sums,
  each by its place in the read. That of the sink's bytes is checked by reading the code. The refusals come from a
  global allocator in `crates/tod/tests/endpoints/facts.rs`, which is unsafe test code: it stands in every process of the
  test target `endpoints`, hands each call to the system's allocator, and refuses one request of the thread that a case
  arms. The service's binary holds none of it.

`v` stays 1. The same entry lets the service add a member under `v` 1, and a reader ignores a member it does not know.
The health document gains no member.

## The texts this narrows

Each quoted text keeps its bytes where it stands, in `219-the-four-endpoints-what-each-answer-promises-and-the-sender.md`.

- "`GET /v1/reports` answers 200 with `{"v":1,"reports":[...]}`: every complete line of the sink in file order, each the
  line's own JSON object put into the list byte for byte, a partial last line left out; a later answer has every earlier
  one as its prefix." From this change the answer holds `facts` too. The last clause holds for the list `reports`.
- "A sink that does not read so, a target whose flag values the package does not know, or a sink whose bytes or answer
  cannot be reserved answers 503 with 0 bytes." From this change a failed read of the record store does too.
- "The operator's runner shares the loop's record store and blob store handles, so a command waits behind a call of the
  loop on the same handle and the loop waits behind a command's call, one store call at a time, and a fault that a
  command meets on a handle ends the host as the loop's own fault does." The reports read shares the record store's
  handle in the same way.

## The landed cases this changes

Each keeps what it asserts of `reports`. None stands under a judged prefix.

- In `crates/tod/tests/endpoints.rs`: the helper `reports`, which asserts the answer's members, the helper `report`,
  which takes the same operation from the builder of the new cases, and the cases
  `the_list_holds_each_complete_line_verbatim_and_an_unreadable_sink_reads_503`,
  `ahead_of_the_settled_write_a_post_reads_503_and_behind_the_start_line_its_answer` and
  `a_marker_in_a_payload_a_refused_body_and_each_header_stands_in_no_answer_output_or_text_file`.
- In `crates/tod/src/serve/endpoints/reports.rs`: `the_list_holds_the_complete_lines_alone` and
  `the_body_reserves_the_complete_lines_and_its_frame_alone`, whose function takes the rendered facts.
- In `crates/tod/src/serve/endpoints/mod.rs`: the one call line of the handler, which hands it the record store.

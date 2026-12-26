# The reports read adds each line's time and its task's cost
Area: Service

`GET /v1/reports` answers `{"v":1,"reports":[...],"facts":[...]}`. The list `reports` keeps its bytes: each complete
line of the sink verbatim, in file order. The list `facts` is new. It holds one entry a line, in the lines' order:
`{"key":"<64 hex>","at_ms":<number>,"cost_billionths":<number>}`.

- **`key`** is the line's operation id, where the line opens as the file destination writes it: `{"key":"`, 64
  lowercase hex digits, `",`.
- **`at_ms`** is the `created_at` of the operation's row.
- **`cost_billionths`** is the sum of `cost` over the trace entries whose task is the operation's task: every run of
  that task, entries of the kind `fault` with a charge included, and no entry of another task. The sum stops at the
  largest 64-bit value.

The reason: a report line holds no time and no cost, and a run cannot know its own cost, so the cost of a report could
not be read from a service. The handler finds both figures in the record store at each request.

- **A line whose operation row the store does not hold** gives its key and `null` for both figures.
- **A complete line whose operation id does not read** gives an entry of three nulls in its place, so the list keeps one
  entry a line and the lines' order. The service writes no such line; another writer of the file can. A dropped entry
  would shift every later entry against its line, and an answer of 503 would let one foreign line end the read.
- **A failed read of the store** answers 503 with 0 bytes, as an unreadable sink does, and never a cost of 0.

## What a reader must know

- **The cost is the sum at the read.** A line can stand ahead of its operation's confirmation, and its task can be paid
  again behind the line. So the figure never falls and it can rise, and a reader that wants the last figure reads again.
- **An answer's facts are of no single state of the store.** The handler reads the sink, then one operation row a line,
  then the trace entries by one scan. No lock holds the three together.
- **One read scans every trace entry of the store.** An entry's row holds a reference to its bytes, so no body is read.
  An index of trace entries by task waits for a deployment whose reports read passes a stated time.
- **`v` stays 1.** Entry `219-the-four-endpoints-what-each-answer-promises-and-the-sender.md` lets the service add a
  member under `v` 1, and a reader ignores a member it does not know. The health document gains no member.

## The texts this narrows

Each quoted text keeps its bytes where it stands, in `219-the-four-endpoints-what-each-answer-promises-and-the-sender.md`.

- "`GET /v1/reports` answers 200 with `{"v":1,"reports":[...]}`: every complete line of the sink in file order, each the
  line's own JSON object put into the list byte for byte, a partial last line left out; a later answer has every earlier
  one as its prefix." From this change the answer holds `facts` too. The last clause holds for the list `reports`.
- "A sink that does not read so, a target whose flag values the package does not know, or a sink whose bytes or answer
  cannot be reserved answers 503 with 0 bytes." From this change a failed read of the record store does too.

## The landed cases this changes

Each keeps what it asserts of `reports`. None stands under a judged prefix.

- In `crates/tod/tests/endpoints.rs`: the helper `reports`, which asserts the answer's members, and the cases
  `the_list_holds_each_complete_line_verbatim_and_an_unreadable_sink_reads_503`,
  `ahead_of_the_settled_write_a_post_reads_503_and_behind_the_start_line_its_answer` and
  `a_marker_in_a_payload_a_refused_body_and_each_header_stands_in_no_answer_output_or_text_file`.
- In `crates/tod/src/serve/endpoints/reports.rs`: `the_list_holds_the_complete_lines_alone` and
  `the_body_reserves_the_complete_lines_and_its_frame_alone`, whose function takes the rendered facts.

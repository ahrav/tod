# A job's output reaches a run as a tool result
Area: Worker loop

**The rule.** The owner's addition on async tool calls reads: "Third-party text reaches the model only inside a
tool result, labeled with its source, with angle brackets escaped unless the text must be exact." On this head a
job's output reaches a run only inside a tool result that the host writes, labeled with the job and with its
angle brackets escaped; the typed row fields of the table below still cross without rendering, and the front
that turns a reply into text for a model owes them. This applies the rule to work package 5 (#158, under the
specification #72), with that addition's test W2. It adds to
`82-the-worker-is-a-value-its-caller-steps-and-its-relay-answers.md`, which gives the relay's arms, and to
`76-the-frame-s-body-bound-is-the-largest-stored-body-plus-a-rec.md`, which gives the frame's bound. It is the
addition that `81-run-tool-and-ask-person-have-bodies-and-jobs-and-job-log-joi.md` waits for under "A job's log
carries its source": `job_log` keeps returning the job's id beside the bytes as stored, and the relay makes the
label and the escape from those two values.

**The three pieces.** `tod_core::run::render_tool_result(job, stored)` returns, in this order:

- the header `<tool_result source="job <id>">` and a line feed, where `<id>` is the text of the job's
  correlation id, its 32 lowercase hexadecimal digits;
- the text: the stored bytes with each byte `<` replaced by the four bytes `&lt;` and each byte `>` by `&gt;`.
  Every other byte stands as stored, `&` among them, and so does a byte that is no UTF-8;
- the footer: a line feed, `</tool_result>` and a line feed.

The function reads a stored byte only to copy or replace it, so no decision of the host rests on a byte that a
tool wrote. The label is the id that the host minted for the call and returned to the run, which the host's
records name as the job's source. It holds no byte of the result and no name of the tool's command: the kernel
reads byte 0 of a tool's input and no later byte. No body writes a record that marks an approval or a check as
passed from a run's text or a tool's output (rule S15).

**The relay's arm.** For `RunRequest::JobRead { job, from, max }` the relay cuts `max` to
`run::MAX_RESULT_STORED_LEN`, calls `job_log(&lease, job, from, max)` once, and answers `RunReply::JobLog` whose
`bytes` are the tool result of the returned bytes under the returned id and whose `next` is the returned offset.
`from`, `max` and `next` count stored bytes, so a run reads on from `next` whatever the rendering added. An error
of `job_log` takes the relay's path for a verb's error, as every other arm's does. The arm is the one place of
`crates/tod-kernel/src` that builds a `RunReply::JobLog`. A later arm of the same request (#84) loads the job's
wait ahead of the one `job_log` call and answers a read whose `max` is 0 ahead of the rendering, and keeps the
rendering and this cut of `max`.

**The bound of one read.** `MAX_RESULT_STORED_LEN` is `(MAX_FRAME_BODY_LEN - 90) / 4`, 262,122 bytes. A stored
byte renders to at most four bytes, and 90 bytes cover the header (60 bytes), the footer (16) and the envelope of
a `JobLog` reply (14: one byte of the variant's number, three of the bytes' length and ten of `next`). So the
reply to any read fits one frame, whatever bytes the job stored. This cut stands in place of the cut that #84's
text proposes for a job read, the frame bound less 16 bytes.

**Every place where bytes of a tool, a person or an arrival reach a run,** on this head. Beside the task's id at
`submit`, the host hands a run nothing but the relay's replies.

| Place | What it holds of a third party | Through the function |
|---|---|---|
| The relay's answer to a job read | a job's output: any bytes a tool wrote, up to the bound of one read | yes |
| `job_log`, called by the host | the same bytes, with the job's id beside them | it answers the host; the relay's arm is its one caller that answers a run |
| The relay's answers to `Read` and to `WakeContext` | stored rows, each text a typed field with its bound: an event's delivery key (at most 256 bytes) and kind label, an operation's receipt (at most 1,024 bytes), a claim's statement (at most 4,096 bytes), a subject's aliases (at most 256 bytes each) and kind label, a link's checked commit (at most 256 bytes) and kind label, and a trace entry's locator (at most 2,048 bytes), which the host verb `record_trace` alone writes. Every kind label is at most 64 bytes of lowercase letters, digits, `_`, `-` and `.`, so it holds no angle bracket | no: `Read` carries a row as its kind code and stored body; `WakeContext` carries the task, its goal versions, operations and waits as typed fields, and its pending events as ids |
| An arrival's payload: a tool's result event, a person's answer, every other event | a blob of its source's compartment | it reaches no run: no request serves a blob's bytes (decision 10 of #72) |
| A source cursor's stored failure | the port error's text | it reaches no run: the relay empties the detail (decision 18 of #72) |
| The replies `Stepped`, `Wait`, `Effect`, `Correlation` and `Refused` | ids, states and unit tags | they hold no byte of a third party |
| The reply `Model` | a model's output | no arm of this head builds it; the relay answers a model call as the refusal invalid |

So the job read is the one place where free bytes of a third party reach a run, and it goes through the
function. The decision panel passed this reading of the rule for this increment (`ask:c16-row-fields`, three
seats of three).

**Named limits.** The label and the escape help a model read a result as data; they are no boundary. The
boundaries stay the task's exposure fact, which `run_tool` sets at the call, the gate at the dispatch mark and
rule S15. The escape leaves `&` as stored and is not reversible: where the stored text holds `&lt;` or `&gt;`, a
run cannot tell it from an escaped angle bracket. No way to a job's stored bytes stands for a run yet. A
successful read whose `max` is 0, or whose `from` is the log's end, is answered with a tool result of no text and
with `next` equal to `from`; a run tells new output by `next`. Such a read passes the same lease, owner, grant
and offset checks as any other, and a `from` past the log's end is refused. On this head a read whose `max` is 0
is no presence probe.

**What waits,** each with what brings it forward:

- Exact output, the rule's "unless the text must be exact": a call whose caller asks that its job's output reach
  a run with its bytes as stored. The decision panel ruled that it waits (`ask:c16-exact-leg`, three seats of
  three): the owner's addition changes no record format, and in the trial that built it no code but the case's
  own peer asked for it. The evidence that brings it forward is the first tool whose output a run must hold byte
  for byte, such as a patch or a file's bytes. It then takes the form that changes no stored record: the caller
  sets a bit on the tool request, and the call note of an exact call stands at a derived id of a third call code
  (18, beside 16 for a tool call and 17 for a question).
- The front that turns a reply into text for a model. The first ticket that adds a command that runs a worker,
  or that wires a real agent, owes the label and the escape of every text field of the table above that it
  hands to a model, inside a tool result that names its source.
- A request that serves a run a payload's bytes, a person's answer among them. It renders the bytes as a tool
  result that names their source; a person's answer stands under the header `question <id>`, the question's
  correlation id, and is never exact.
- A manifest entry that marks a part of a prompt as rendered from a stored result. A prompt part that holds a
  tool result stores the bytes the run received, so a rebuild needs no rendering; the first host code that builds
  a prompt part from a stored result brings the entry back.
- A case that carries a relayed tool result through a model call and rebuilds the recorded prompt, once a peer's
  appended bytes are stored as a prompt part.
- Async tool calls inside a session and the rule on late results, rule S15's own test, a registry of tools with a
  declared exactness, and escapes beyond angle brackets, control characters and bidirectional marks among them.

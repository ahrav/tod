# The link shapes a placed program's request and makes its stream from the whole answer
Area: Sessions

A placed agent program names its own model and output limit and asks a stream on every request. Given the policy's
output limit as one option, `tod link` rewrites each request body into the model service's form ahead of the call frame,
and for a request that asked a stream it answers the provider's event stream, made from the whole answer. The forms are
those of sections 2.7 and 2.8 of the companion of #533 (`docs/properties/triage-agent-deployment.md`), as #546 reads
them. `tod::link::shape` holds the shaping and `tod::link::stream` the stream's maker. The private module
`link::members` holds the one reader and writer of JSON members that both use, so a change to how it writes an object,
or to where it appends an absent member, changes the shaped request and the stream's `message_start` alike.

**The shaping,** over a body that passed the listener's checks of the head and the length:

| The body | What the link does |
|---|---|
| is not one JSON object in UTF-8, or holds `model`, `max_tokens`, `stream` or `anthropic_version` twice at its top level | answers 400 with the constant document and frames nothing |
| holds `model` or `stream` | removes the member; `"stream": true` is remembered for this request alone |
| holds `max_tokens` as a JSON integer from 1 to the limit | keeps it |
| holds any other `max_tokens` | sets the value to the limit, in its place |
| holds `anthropic_version` | sets the value to `bedrock-2023-05-31`, in its place |
| lacks `max_tokens` or `anthropic_version` | appends the member behind the last one, in this order, with no white space |
| is longer than `BODY_MAX` once shaped | answers 413 with the constant document and frames nothing |

A key is compared as a JSON reader decodes it, so `"mod\u0065l"` is `model`. Every other member keeps its bytes and its
place, a repeated one included. The white space around a member goes and stays with it, and white space outside the
object is dropped. A key that holds an unpaired surrogate escape reads as no JSON; a value that holds one is kept. The
values are skipped with no recursion, so nesting has no bound but the body's length.

**The model stands in no word and no body.** The service takes the model beside the body, in the command that sends it,
and its form lists neither `model` nor `stream`. What a body may ask beyond the four members is the model access
adapter's check, which stays the guard for every body: the link stands on the program's side of the trust line.

**The limit word** is the option `--output-limit <tokens>`, two words of the line. The tokens stand in decimal digits,
from 1 to 4,294,967,295, with no sign and no leading zero. The option stands ahead of the first pair:

`tod link <session directory> <working place> [--output-limit <tokens>] [<name>=<value>]... -- <absolute program path> [<word>]...`

This is the form that the ticket of the session's unit (#545) states for new words: an option `--<name>` and its value,
behind the two directories and ahead of the first pair. `--<name>` holds no `=`, so every such line was refused until
now, and no line that parsed before changes its meaning: `--output-limit=2000` in one word stays a pair. Beside that
ticket's words the option stands directly behind the place of the link's `--port`, and on a line of `tod peer` behind
the peer's own options, with no change of a word placed here. A limit out of its form, a second one, and one behind a
pair read the word's usage text. `tod peer` parses the words by the same reader and hands them to the link as given. The
launch that writes the option is a later ticket's. The two usage texts keep their bytes: host code alone writes the
option, and the case that compares `LINK_USAGE` whole changes by the one member `limit` of its literal.

**Without the word** the link shapes nothing and answers as before, so the cases of #512 and #513 keep their bytes.
`http::serve` keeps its four parameters for those cases and calls `serve_within`, which the word's run calls with the
limit. `serve_within` takes the accept as a function, since a landed case holds the count of lines in that file that
name the listener's type.

**The stream** is one body of a stated length under `Content-Type: text/event-stream`, with the other headers and the
status as before. Its events stand in the order of section 2.8's table. The maker copies each value from the answer's
text, so a number keeps its digits and a text its escapes. A line end between two tokens becomes a space, since a raw
one would end the event's `data` line. A tool call's input goes out as the JSON text that the answer holds.

- For each of `stop_reason` and `stop_sequence`, an absent field stays absent from both the `message_start` message and
  the `message_delta` delta. A present field starts as `null` and the delta carries its answered value. Thus an explicit
  `null` stays present in both events, and folding preserves the distinction between absence and `null`.
- A `text` block whose `text` is absent or no text, and a `tool_use` block with no `input`, go out whole with no delta,
  as a block of another type does.
- A `thinking` block that holds a text `thinking` and a text `signature` starts with both as empty texts. One
  `thinking_delta` with the text and one `signature_delta` with the signature follow in that order, an empty text
  included, ahead of the block's stop. This is the provider's public form, so a reader that takes the two from the
  deltas alone holds both. A `thinking` block that lacks one of the two texts goes out whole with no delta, and so does
  a `redacted_thinking` block.
- Two payloads that the public form sends in deltas stand whole in the start event: the `citations` of a `text` block
  and the `input` of a server tool's block.
- An answer goes out whole, in the form of a request that asked no stream, where it is no JSON object in UTF-8, its
  `content` is no list, or a block is no object with a text `type`. This ticket adds two rows. One: the answer holds no
  object `usage` with `output_tokens`, since no event could give that answer back. Two: a member that the maker reads
  stands twice, which is `content`, `stop_reason`, `stop_sequence` or `usage` in the answer, `output_tokens` in its
  `usage`, and `type`, `text`, `input`, `thinking` or `signature` in a block. Two readers could take different copies of
  it, and a rebuilt `usage` written into each copy could grow with the square of the answer's length. Any other repeated
  member keeps its bytes. The body of an answer that goes out whole holds no event.

**What it costs.** The program waits for the whole answer ahead of the first byte of its stream. A request that the link
refuses with 400 costs no provider call. A body that the adapter refuses costs a refused call, which ends the session.

The link lowers `max_tokens` and reads no `thinking` of a request. By the provider's public rule a fixed thinking budget
(`thinking.type` of `enabled`, outside interleaved thinking) stands below `max_tokens`, so a body whose `budget_tokens`
is at or above the limit can be valid as posted and is not valid as shaped. That call is refused and the session ends
under `call-invalid`, as for any other refused body; the request body in the trace tells the causes apart. So the placed
program's configuration asks no fixed budget at or above the limit. Adaptive thinking holds no `budget_tokens`.

**The sentences this decision ends or narrows.** Each file and each published text keeps its bytes.

Of #509, its companion (`docs/properties/wrapped-program-child-path.md` at `6e92a8f0`), and the decision files of #512:

| Where | The sentence | Now |
|---|---|---|
| #509, "Out of Scope" | "Nothing is built for a placed program's stream, for the sandbox unit, for the cancel notice or for resume." | #546 ends the stream clause alone; the unit belongs to its own ticket, and cancel and resume stay deferred |
| #509, "Out of Scope" | "The link answers one whole body." | ended for a request that asked a stream of a link that holds the limit word |
| the companion of #509, section 1.2, row 10 | "The link answers one whole body; no stream is made." | ended in the same case |
| the companion of #509, section 2.4 | "An answer is a status line, `content-type: application/json`, a `content-length` and `connection: close`, and every answer closes the connection." | a stream's answer holds `Content-Type: text/event-stream` |
| #509, KTD14 | "`POST /messages` with a length from 1 to `BODY_MAX` becomes one call frame; the same request with a longer stated length reads 413; every other request reads 400; an answer frame goes back as status 200." | with the word, a body that does not shape reads 400, and one that passes `BODY_MAX` by its shaping reads 413 |
| #509, "Invariants", T2 | "The peer and the link hand a body on whole and read no byte of one" | with the word, the link reads the body's JSON and changes the four members. T2 itself stands, since the kernel parses no byte a run supplied, and the peer still hands the body on whole and reads no byte of it |
| #509, R11 | "The link's listener admits `POST /messages` with a `content-length` from 1 to `BODY_MAX`. A `POST /messages` whose stated length is over that bound gets status 413 and no frame. Every other request gets status 400 and no frame." | with the option, an in-range body must also pass shaping (400) and fit after shaping (413); either refusal sends no frame |
| companion, section 2.1, the road of one provider call | "The peer reads `Model(bytes)` and writes an answer frame, and the link answers the program with status 200 and the bytes." | for a streamed message the link sends the events it makes from those bytes |
| companion, section 2.4, first request row | "`POST /messages` with a `content-length` from 1 to `BODY_MAX`"; "200, once the peer's answer frame arrives"; "the answer frame's bytes, whole"; "one call frame that equals the request's body" | the link frames the shaped body and can answer the frame with a stream |
| companion, section 2.4 | "So 413 answers a length that `framing` reads as a number over `BODY_MAX`, and no other request." "So a 413 means one thing: a `POST /messages` whose one fault is its length." | the shaped length can also exceed `BODY_MAX` |
| companion, sections 2.5 and 2.7 | "`tod link <session directory> <working place> [<name>=<value>]... -- <program> [<word>]...`." "Every other line reads the word's own usage text." "Its words are those of `tod link`: `tod peer <session directory> <working place> [<name>=<value>]... -- <program> [<word>]...`." | both accept the optional limit before the pairs |
| companion, LF-3 | "An admitted request becomes one call frame equal to its body, and no header byte is framed (R11; rulings 10, 11; KTD14; invariants T2, T4)." | with the option the frame equals the shaped body; headers stay out |
| companion, LF-4 | "An answer frame is status 200 with the whole bytes, then the close; the link's statuses are 200, 400 and 413 and no other (ruling 1; KTD14)." | for a streamed message the whole body holds events; the statuses and close stand |
| `512-the-link-s-listener-has-one-path-three-statuses-and-no-calle.md` | "every other, once its whole body has arrived"; "200, once the answer frame arrives"; "one call frame that equals the body" | with the word, the frame equals the shaped body |
| the same file | "`HTTP/1.1 200 OK`, `HTTP/1.1 400 Bad Request` or `HTTP/1.1 413 Content Too Large`, then `Content-Length`, `Content-Type: application/json` and `Connection: close`, in the order and letter case of the listener crate's own answer and on every answer, one of 0 bytes included." | a stream's answer holds `Content-Type: text/event-stream` |
| the same file | "A 200 carries the answer frame's bytes whole." | a stream's answer carries the events made from them |
| `512-the-link-and-its-parent-speak-three-kinds-of-frame-with-no-v.md` | the call frame's body is "the provider request's body" | with the word, that body as shaped |
| `512-the-peer-stands-outside-the-program-inside-and-no-session-ru.md` | "Each pair and each word behind the two directories is UTF-8 text, a name is not empty, and a line out of that form reads the word's own usage text, `LINK_USAGE`, as an error of `cli::line`." | ahead of the pairs stands the limit's option, which is no pair; a pair's name is still not empty |

Of #533 and its companion (`docs/properties/triage-agent-deployment.md` at `6619c4b3`), as #546 reads them:

| Where | The sentence | Now |
|---|---|---|
| #533, Outcome | "The program's model requests go through one loopback listener inside that unit to the host, which shapes each body to the policy's model and limit, reserves it against the configured cap, forwards it once and answers with an event stream made from the whole answer." | the model is selected beside the body; shaping removes the model member |
| DD8 | "The link shapes each body: the policy's model, an output limit from 1 to the policy's, no stream." | no model, an output limit from 1 to the policy's, no stream, and the form's version member |
| DD8 | "Every other member keeps its bytes and its place." | applies outside the four shaped members |
| DD8 | "The launch writes the model and the limit into the link's words from the worker's one policy value; without them the link shapes nothing." | the limit alone, as one option |
| DV10 | "The link shapes those three members and no other, and the model access adapter's check stays the guard for every body; its refusal of a body that has the model service act for it is a row of that adapter's ticket (OQ-B6)" | four members: the version member joins them |
| the acceptance line of B-PR7 | "A body that names another model, a limit above the policy's and a stream reaches the port with the policy's model, a limit from 1 to the policy's and no stream, every other member byte for byte in its place (cases 7.1, 7.2)." | it reaches the port with no model member and with the version member |
| section 1.2, ruling 7 | "The link shapes a program's request inside the unit and the host checks every body; the launch writes the policy's model and output limit into the link's words from the one policy value the worker holds" | the launch passes only the limit to the link |
| section 2.7 | "The launch writes both into the link's words from the one policy value that the worker holds." | the limit alone |
| section 2.7 | "That is a second copy of one value; where the two differ, the adapter refuses every call and the sessions end with no result under the word `call-invalid` (section 2.9)." | the link receives only the limit; it cannot send a competing model name |
| section 2.7 | "With neither word (the scripted sessions of #512's and #513's cases) the link shapes nothing and answers as #509 states, so those cases keep their bytes. One word without the other is refused with the link's usage line." | there is one option; without it the link shapes nothing |
| section 2.7, the row of a body that "names any `model`, or none" | "sets `model` to the policy's model" | the member is removed |
| section 2.7, refusal and preservation rows | "is not one JSON object in UTF-8, or holds a member `model`, `max_tokens` or `stream` twice at its top level"; "answers 400 with #509's constant document and frames nothing"; "every other member"; "keeps its bytes and its place" | a second version member also reads 400; one version member is set in place |
| section 2.7 | "The link reads no other member and judges no content: what a body may ask of the provider beyond these three members is the adapter's check." | beyond the four members |
| section 2.8, row 1 | "`{"type":"message_start","message":M}`, where `M` is the answer with `content` as `[]`, `stop_reason` and `stop_sequence` as `null`, and `usage` as answered but for `output_tokens`, which is 1" | only present stop fields start as `null` |
| section 2.8, row 2 | "for a `text` block, the block with `text` as `""`; for a `tool_use` block, the block with `input` as `{}`; for a block of any other type, the block whole" | text without a text value and tool use without input start whole; signed thinking starts with both texts empty |
| section 2.8, row 3 | "`content_block_delta`, one for a `text` or a `tool_use` block and none for another"; "`{"type":"text_delta","text":<the block's text>}`, or `{"type":"input_json_delta","partial_json":<the block's input as JSON text>}`, under `index` `i`" | no delta for text without a text value or tool use without input; for signed thinking, `thinking_delta` then `signature_delta` |
| section 2.8, row 5 | "`{"type":"message_delta","delta":{"stop_reason":<answered>,"stop_sequence":<answered>},"usage":{"output_tokens":<answered>}}`" | the delta carries each present stop field, including an explicit `null`; if both are absent, `delta` is `{}` |
| section 2.8 | "An answer that does not read as a message (no JSON object, no list `content`, a block that is no object with a text `type`) goes out whole in #509's form." | an answer with no object `usage` that holds `output_tokens` joins them, and so does one with a repeated member the maker reads |
| section 2.8 | "Nothing of the answer is dropped or added." | kept, including stop-field presence |
| section 2.10, measurement | "case 7.7 runs one loopback session (the scripted program of #512's cases, the link with the policy's two words, the peer, the worker and the model stand-in with scripted answers) and prints the figure in the form of the package's measured lines;" | the link takes the one limit option |
| section 2.12, policy | "The model and the limit also go into the link's words (section 2.7)." | the limit alone |
| section 2.13, launch | "The words of `tod peer` gain, beside #509's: the triage arm with the inputs' path; the unit's settings (the wrapper words and the paths a unit may see); the policy's model and output limit for the link." | the launch passes the limit option through the peer; no model word goes to the link |
| LK-1 | "A shaped body names the policy's model, an output limit from 1 to the policy's, and no stream, whatever spelling a JSON reader takes for the three keys" | no model and no stream member, an output limit from 1 to the policy's, and the version member, for the four keys |
| LK-2, LK-3 | "Every other member of a body keeps its bytes and its place"; "A body the link cannot shape is refused with 400 and nothing is framed" | kept; the version member twice is refused too |
| LK-4 | "Without the policy's two words the link shapes nothing, and with one alone it does not start" | without the option the link shapes nothing |
| LK-7 | "Folding the stream gives the answer: nothing is dropped, added or changed" | kept; the fold preserves absent and explicitly null stop fields |
| case 7.1 | "each row of section 2.7, with `max_tokens` of 0, -1, `1.0`, `1e2`, a number past 64 bits, a text and one above the limit each set to the limit, and 1 and the limit itself kept; a key of the three written with an escape is shaped as that member, and such a key beside its plain form reads 400; every other member keeps its bytes and its place, shown on a body with nested objects, odd spacing and a member named `model` inside a nested object; a member of the three twice reads 400 with nothing framed; with neither word nothing is shaped; with one of the two words alone the link writes its usage line and starts nothing" | four decoded keys, including `anthropic_version`, take the duplicate check; `model` is removed, the version is set, and the one limit option enables shaping |
| case 7.2 | "the call frame's body, and the body in the model stand-in's log, name the policy's model and limit and hold no `stream` member" | they hold the policy's limit, the version member and no `model` or `stream` member |
| case 7.7 | "one loopback session with scripted answers, the link holding the policy's two words and the program posting bodies that the shaping changes in length" | the link holds the one option |
| case 6.15, unit's word list | "the function's whole argument vector equals a literal of the case, and no word of it is a shell; the client's argument vector equals a literal of the case, with the session directory bound read-only, the capped place as the working place and the link's model, limit and port words in it, and equals the adapter's function's for that description; its standard error is the null device and its environment the runtime directory alone" | the port and limit have separate options; there is no model word |
| case 9.7, launch | "a task whose scope publishes to another id, or to the owner's destination, fails the launch; `prompt.md` is the goal file's bytes and the one line; `bundle.json` holds exactly the members `build`, `seed` and `invariant` in the canonical form, for a stored payload with locators, unknown members and odd spacing; a task of an empty delivery gets neither the file nor the line; the inputs file has mode 0600 and stands within its bound; the work directory is empty; the returned words and environment equal literals of the case, the two policy words and the unit's settings among them" | the returned words carry one policy setting, the limit |
| SW-19, wrong build | "the inputs passed as words of the peer; a read with no bound; the two policy words dropped from the returned words" | the last fault drops the limit option |
| EX-C3 | "`always`: the call frame equals the request's body, byte for byte." | with the word, it equals the shaped body |
| companion's change to EX-C3 | "for a link that holds the policy's two words, the call frame holds the shaped body" | the limit option alone enables the change |
| EX-C5 | "Every answer is status 200, 400 or 413 with three fixed headers and one whole body, and then the close." | a stream's answer holds the stream's content type, and its body is the events made from the answer frame |
| EX-C5, check | "`always`: the status is one of the three; the headers are exactly `connection: close`, `content-length`, `content-type: application/json`; a 200's body equals the answer frame's bytes." | the content type and body change together for a streamed message |

**The measurement.** `consecutive` in `crates/tod/tests/start/bodies.rs` gives, for each consecutive pair of the bodies
that one session handed to the port, the two lengths and the length of the shared prefix. An absent member is appended
last, so a body's leading members stay the program's and the prefix that two bodies share is theirs.

**The cases of the drafts that change here,** each by the one member `limit: None` of its literal:
`the_word_link_takes_two_directories_the_pairs_and_the_programs_words` in `crates/tod/src/cli.rs` and
`the_test_variable_is_judged_ahead_of_every_act_that_takes_a_descriptor` in `crates/tod/tests/link_unstarted.rs`.

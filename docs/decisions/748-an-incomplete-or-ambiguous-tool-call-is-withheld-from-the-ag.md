# An incomplete or ambiguous tool call is withheld from the agent program
Area: Sessions

The agent program runs its own tools, so Tod's last place to stop a tool call is the link. This entry adds to
`546-the-link-shapes-a-placed-program-s-request-and-makes-its-str.md` and ends the sentences of it that stand below. In
a run with the limit word, `exchange` of `crates/tod/src/link/http.rs` has `withheld` of `crates/tod/src/link/stream.rs`
judge each whole answer once, ahead of the stream and of the whole form. An answer is withheld under the first of these:

1. *Incomplete:* a `tool_use` block has no `id`, no `name` or no `input`, or an `id` or a `name` that is no text or an
   empty one, or an `input` that is no object.
2. *Repeated:* two `tool_use` blocks have one `id`, or one such block holds `type`, `id`, `name` or `input` twice.
3. *Cut:* the `stop_reason` is `max_tokens` or `model_context_window_exceeded`, and the last element of `content` is a
   `tool_use` block.

Keys and texts are compared as a JSON reader decodes them. Each element of `content` is judged for itself, so an
element that is no object hides no call beside it. Of a repeated member every copy is judged, since two readers can take
different ones. Where `content` stands twice, each list is judged for itself, and the first rule that holds for any list
gives the reason. A text with an unpaired surrogate reads as no text. A key with one equals no field's name, so the
judgment passes over that member, of the answer or of a block, and reads the rest: a text block with such a key goes on,
and a call is judged by its own fields. An answer that is no JSON object in UTF-8 goes on unjudged.

**An error is no message.** An answer that names itself an `error` in each `type` it holds goes out whole with status
200, for a stream request too, and `events` makes no stream of it. The issue says "An answer that is no message stays
as it is today." This does not keep one state: an error with a `usage` and a `content` that `events` can read was a
stream for a program that asked for one, and is the whole document now. No such answer was seen from a provider.

**Withheld on purpose:** a complete last call behind an output limit. The link cannot tell it from a cut one.

**What the program gets** is status 422, `Unprocessable Entity`, for a stream and for a whole answer alike, with an error
document of the class `api_error` and one of three fixed messages: a call is incomplete, a call is repeated, or the
answer ended at its output limit and its last block is a tool call. A request that the link refuses ahead of a call
keeps its status and its class: 413 and `request_too_large` where the stated or the shaped length of a `POST /messages`
is over `BODY_MAX`, and else 400 and `invalid_request_error`. So by the status and by the class a program tells an
answer that is withheld behind a provider call from a request that it has to correct. The message holds nothing of the
answer, and it says the limit in words in place of the stop word: by its source, one agent program reads the second stop
word in a 400 as a context that is too long, which can start a new request.

**The form and its plays.** The issue names two forms, the first two rows, and a stop where both make the program ask
again more than once. By the word of the lead of the ticket lanes the last row takes the place of both and of that stop.
The placed program got one form for its second request and for each later one, twice a form, and twice a message in the
last two rows:

| Form | Asked again | How soon | The end of its turn |
|---|---|---|---|
| status 500 with the JSON error document | 10 times | first after 2 s, then at gaps of 3 to 12 s, over 86 s | an error, with the last answer |
| status 200, a stream whose one event is `error` | 10 times | the same, over 85 to 89 s | the same |
| either of the two with a header that forbids a repeat | never | | an error, 8 to 10 ms behind the answer |
| status 400 with `invalid_request_error`, the document of a refused request | never | | an error, 8 ms behind the answer |
| the same with each of the three messages | never | | an error, 7 to 8 ms behind the answer |
| status 422 with `api_error` and each of the three messages, as the link sends them | never | | an error, 7 to 9 ms behind the answer |

The last form is taken: a 400 does not tell the two errors apart, and a 500 needs a header that one release honors.

**What stays.** The kernel stores the answer as it came and charges its call once. A 422 says that a provider call was
made, and not that its spend is settled: where the kernel's read of the spend row fails, or another write of the row
meets it at each attempt, it commits the output alone, gives the answer back and leaves the hold. Withholding ends no
run: while the run is open, a request behind it is a new call inside the cap. The `stop_reason` `refusal` ends the run
behind its answer, with a bad call in it or without: as `ModelRefused` where the runner took the kernel's reply, and as
`AnswerFailed` where it did not. In both the 422 can fail to reach the program. Every other answer goes on byte for byte.
A block of another type is not judged, and neither is a name or an input that is wrong for its tool. A member that
stands twice inside a call's own `input` is a limit: two readers can get two different arguments, no rule here sees it,
and no check of inputs is added for it.

**The sentences that end,** each in a run with the limit word, are of 546, and where the row says so of
`512-the-link-s-listener-has-one-path-three-statuses-and-no-calle.md`. The maker `events` changes for the error above
alone. Each row below that withholds an answer leaves that error out: it goes out whole.

| The sentence | Now |
|---|---|
| "A `text` block whose `text` is absent or no text, and a `tool_use` block with no `input`, go out whole with no delta, as a block of another type does." | the `tool_use` block goes out in no form |
| "An answer goes out whole, in the form of a request that asked no stream, where it is no JSON object in UTF-8, its `content` is no list, or a block is no object with a text `type`." | withheld where a call beside that block falls under a rule |
| "One: the answer holds no object `usage` with `output_tokens`, since no event could give that answer back." | withheld where a call of it falls under a rule |
| "Two: a member that the maker reads stands twice, which is `content`, `stop_reason`, `stop_sequence` or `usage` in the answer, `output_tokens` in its `usage`, and `type`, `text`, `input`, `thinking` or `signature` in a block." | withheld where a call falls under a rule in any copy; `type` or `input` twice in a `tool_use` block is itself *repeated* |
| "Any other repeated member keeps its bytes." | withheld for `id` or `name` of a `tool_use` block |
| of LF-4: "the link's statuses are 200, 400 and 413 and no other", and "for a streamed message the whole body holds events; the statuses and close stand"; of 512, its title's "three statuses" and "200, once the answer frame arrives" | four: an answer frame can also give status 422 |
| of EX-C5: "Every answer is status 200, 400 or 413 with three fixed headers and one whole body, and then the close.", and of its check: "`always`: the status is one of the three" | a withheld answer frame gives status 422; its three headers, its one whole body and the close stand |
| of 512: "`HTTP/1.1 200 OK`, `HTTP/1.1 400 Bad Request` or `HTTP/1.1 413 Content Too Large`" | or `HTTP/1.1 422 Unprocessable Entity`, with one of three constant documents that hold no byte of the answer |

# An incomplete or ambiguous tool call is withheld from the agent program
Area: Sessions

The agent program runs its own tools, so Tod's last place to stop a tool call is the link. This entry adds to
`546-the-link-shapes-a-placed-program-s-request-and-makes-its-str.md` and ends the sentences of it that stand below. In
a run with the limit word, `exchange` of `crates/tod/src/link/http.rs` has `withheld` of `crates/tod/src/link/stream.rs`
judge each whole answer once, ahead of the stream and of the whole form. An answer is withheld under the first of these:

1. *Incomplete:* a `tool_use` block has no `id`, no `name` or no `input`, or an `id` or a `name` that is no text or an
   empty one, or an `input` that is no object.
2. *Repeated:* two `tool_use` blocks have one `id`, or one such block holds `type`, `id`, `name` or `input` twice.
3. *Cut:* the `stop_reason` is `max_tokens` or `model_context_window_exceeded`, and the last block is a `tool_use` block.

Keys and texts are compared as a JSON reader decodes them. Each element of `content` is judged for itself, so an
element that is no object hides no call beside it. Of a repeated member every copy is judged, since two readers can take
different ones. A text with an unpaired surrogate reads as no text, and a block with one in a key counts as incomplete,
since the link cannot read its type. The price: a text block with such a key, which went on whole until now, is withheld
too.

**Withheld on purpose:** a complete last call behind an output limit. The link cannot tell it from a cut one.

**What the program gets** is status 400 by the path of a refused body, for a stream and for a whole answer alike, with
`invalid_request_error` and one of three fixed messages: a call is incomplete, a call is repeated, or the answer was cut
inside a call. The message holds nothing of the answer, its stop reason included: by its source, one agent program reads
the second stop word in a 400 as a context that is too long, which can start a new request.

**The play.** The placed program got one form of an error for its second request and for each later one, twice a form:

| Form | Asked again | How soon | The end of its turn |
|---|---|---|---|
| status 500 with the JSON error document | 10 times | first after 2 s, then at gaps of 3 to 12 s, over 86 s | an error, with the last answer |
| status 200, a stream whose one event is `error` | 10 times | the same, over 85 to 89 s | the same |
| either of the two with a header that forbids a repeat | never | | an error, 8 to 10 ms behind the answer |
| status 400 with `invalid_request_error` | never | | an error, 8 ms behind the answer |

The last form was taken: it needs the least code and rests on no header that one release reads. The program makes no
second try, so one withheld answer ends its turn.

**What stays.** The kernel stores the answer as it came and charges it once, and a request behind it is a new call inside
the cap. Every other answer goes on byte for byte. A block of another type is not judged, and neither is a name or an
input that is wrong for its tool. A member that stands twice inside a call's own `input` is a limit: two readers can get
two different arguments, no rule here sees it, and no check of inputs is added for it.

**The sentences of 546 that end,** each in a run with the limit word. The maker `events` itself is as it was.

| The sentence | Now |
|---|---|
| "A `text` block whose `text` is absent or no text, and a `tool_use` block with no `input`, go out whole with no delta, as a block of another type does." | the `tool_use` block goes out in no form |
| "An answer goes out whole, in the form of a request that asked no stream, where it is no JSON object in UTF-8, its `content` is no list, or a block is no object with a text `type`." | withheld where a call beside that block falls under a rule |
| "Two: a member that the maker reads stands twice, which is `content`, `stop_reason`, `stop_sequence` or `usage` in the answer, `output_tokens` in its `usage`, and `type`, `text`, `input`, `thinking` or `signature` in a block." | withheld for `type` or `input` of a `tool_use` block |
| "Any other repeated member keeps its bytes." | withheld for `id` or `name` of a `tool_use` block |
| "A request that the link refuses with 400 costs no provider call." | a 400 for a withheld answer stands behind a call that is stored and charged |
| of LF-4: "for a streamed message the whole body holds events; the statuses and close stand" | an answer frame can also give status 400 |

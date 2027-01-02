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

**What the program gets** is status 400 by the path of a refused body, for a stream and for a whole answer alike, with
`invalid_request_error` and one of three fixed messages: a call is incomplete, a call is repeated, or the answer ended
at its output limit and its last block is a tool call. The message holds nothing of the answer, and it says the limit in
words in place of the stop word: by its source, one agent program reads the second stop word in a 400 as a context that
is too long, which can start a new request.

**The play.** The placed program got one form of an error for its second request and for each later one, twice a form:

| Form | Asked again | How soon | The end of its turn |
|---|---|---|---|
| status 500 with the JSON error document | 10 times | first after 2 s, then at gaps of 3 to 12 s, over 86 s | an error, with the last answer |
| status 200, a stream whose one event is `error` | 10 times | the same, over 85 to 89 s | the same |
| either of the two with a header that forbids a repeat | never | | an error, 8 to 10 ms behind the answer |
| status 400 with `invalid_request_error` and the message "The request is refused." | never | | an error, 8 ms behind the answer |

The last form was taken: it needs the least code and rests on no header that one release reads. The document played is
that of a refused request. The three messages of a withheld answer were not played: that the program takes each as it
took that one, and asks nothing again, is a reading of its source.

**What stays.** The kernel stores the answer as it came and charges it once. Withholding ends no run: while the run is
open, a request behind it is a new call inside the cap. The `stop_reason` `refusal` ends the run as `ModelRefused`, with
a bad call in the answer or without, and the 400 can then fail to reach the program. Every other answer goes on byte for
byte. A block of another type is not judged, and neither is a name or an input that is wrong for its tool. A member that
stands twice inside a call's own `input` is a limit: two readers can get two different arguments, no rule here sees it,
and no check of inputs is added for it.

**The sentences that end,** each in a run with the limit word, are of 546, and where the row says so of
`512-the-link-s-listener-has-one-path-three-statuses-and-no-calle.md`. The maker `events` changes for that error alone.

| The sentence | Now |
|---|---|
| "A `text` block whose `text` is absent or no text, and a `tool_use` block with no `input`, go out whole with no delta, as a block of another type does." | the `tool_use` block goes out in no form, unless it stands in the error above |
| "An answer goes out whole, in the form of a request that asked no stream, where it is no JSON object in UTF-8, its `content` is no list, or a block is no object with a text `type`." | withheld where a call beside that block falls under a rule |
| "One: the answer holds no object `usage` with `output_tokens`, since no event could give that answer back." | withheld where a call of it falls under a rule, unless it is the error above |
| "Two: a member that the maker reads stands twice, which is `content`, `stop_reason`, `stop_sequence` or `usage` in the answer, `output_tokens` in its `usage`, and `type`, `text`, `input`, `thinking` or `signature` in a block." | withheld where a call falls under a rule in any copy; `type` or `input` twice in a `tool_use` block is itself *repeated* |
| "Any other repeated member keeps its bytes." | withheld for `id` or `name` of a `tool_use` block |
| "A request that the link refuses with 400 costs no provider call." | a 400 for a withheld answer stands behind a call that is stored and charged |
| of 512: "A 400 and a 413 each carry one constant document in the provider's error form, which holds no byte of the request." | a 400 carries that document for a refused request and one of three for a withheld answer, with no byte of either |
| of LF-4: "for a streamed message the whole body holds events; the statuses and close stand"; of 512: "200, once the answer frame arrives" | an answer frame can also give status 400 |

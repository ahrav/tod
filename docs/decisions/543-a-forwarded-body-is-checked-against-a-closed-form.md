# A forwarded body is checked against a closed form
Area: Model access adapter

Ticket 543 adds `crates/tod-model-cli`, the first real adapter of the port `ModelAccess`. This entry holds the check
that its `forward` makes ahead of the one exchange, in `crates/tod-model-cli/src/form.rs`. "The form" is the
platform's public form of a message request.

**What this ends.** `241-forward-sends-a-provider-request-body-once-as-received.md` says: "The stand-in checks no
form, and no real adapter implements `forward`. So the second sentence is unobserved here." The adapter's cases under
`conformance::model_access::` now observe that sentence of `forward` and the three bindings that entry 241 gives it.
The stand-in still checks no form.

**The order of `forward`.**

1. The correlation id is spent in the one set that `call` shares. A spent id is `Invalid`.
2. The body is checked. A refused body is `Invalid`, nothing is sent, and its id stays spent.
3. One exchange goes to the first of the given regions with the request's `model` and the body's bytes as received.
   With no region given the answer is `Invalid`, nothing is sent, and the id stays spent.

**The closed form.** A body passes where it is one JSON object in UTF-8 with JSON whitespace alone around it, and
every member at a place the check reads stands in this table. Needed members are marked `*`. Keys are compared as a
JSON reader decodes them, so a key written with an escape is the key it decodes to. At most 127 checked objects and
lists may be open at once; containers within free parts do not count toward this bound.

| Place | Members | Rule |
|---|---|---|
| the body | `anthropic_version`*, `max_tokens`*, `messages`*, `system`, `tools`; as free parts `tool_choice`, `stop_sequences`, `temperature`, `top_p`, `top_k`, `thinking` | `anthropic_version` is the text `bedrock-2023-05-31`. `max_tokens` is an integer written in digits alone, from 1 to the request's `max_output` |
| a turn of `messages` | `role`*, `content`* | `role` is a free part |
| `content`, `system`, a tool result's `content` | a text, or a list of blocks | |
| a block, by its `type`* | `text`: `text`*, `cache_control`, `citations`. `tool_use`: `id`*, `name`*, `input`*, `cache_control`. `tool_result`: `tool_use_id`*, `content`, `is_error`, `cache_control`. `thinking`: `thinking`*, `signature`*. `redacted_thinking`: `data`* | every value but `type` and a tool result's `content` is a free part |
| an entry of `tools` | `name`*, `input_schema`*, `description`, `cache_control`, `type` | `type` is absent or the text `custom`; the rest are free parts |

A free part is any one JSON value. No rule reads it, so a key that stands twice inside one is sent as received, and
nothing inside one is judged: an address inside an `input_schema` is one such value.

**Three sentences beyond the build plan's.** The decision panel reads each as built.

1. A body that asks more than a model's answer is refused. To run a tool of the service's own, a body holds a tool
   entry of another `type` than `custom`, or an entry with no `type` and no `input_schema`, or a block
   `tool_addition`, which the page on tool use shows. To fetch from an address, it holds a block `image` or `document`
   whose `source` is of the type `url`. To read what is stored under the host's account, it holds a `source` of the
   type `file`. None of these stands in the table.
2. The table is a closed list. A list of what to refuse misses each member that the form gains later. The cost of the
   closed list is a body that the service would take and the adapter refuses. The list grows by a decision file on a
   measured body. A listed member is a free part only where an arm of `Place::visit_map` names it, and a key with no arm
   is refused where it is read. A block's `type` can stand behind its other members, so a block's key is read against
   the five kinds together, and the row of its own kind is checked where the block closes.
3. A key that stands twice is refused in each object the check reads (the body, a turn, a block, a tool entry),
   whatever its values, and is unread inside a free part.

**The table's ground** is the platform's public pages, read on 26 December 2026.

- The page of the message request and response lists `anthropic_version`, required with the one value
  `bedrock-2023-05-31`, `max_tokens` and `messages`, required, and the optional members `system`, `tools`,
  `tool_choice`, `stop_sequences`, `temperature`, `top_p` and `top_k`. Its request lists no `model` and no `stream`:
  the operation carries the model beside the body, and a stream is asked by another operation.
- The page on tool use gives the blocks `tool_use` and `tool_result`. The page on extended thinking gives the member
  `thinking` and the block `thinking`, the page on thinking encryption the block `redacted_thinking`, and the page on
  prompt caching `cache_control`, for `system`, `messages` and `tools`.
- `citations` on a text block and `is_error` on a tool result stand in the provider's own form and on none of the
  pages that were read. The ticket's table admits both.
- The request page gives an image's `source` the type `base64` alone. No page that was read lists a `source` of the
  type `url` or `file` or a block `document`, and the table refuses each all the same.
- The page on tool use also gives a tool of the caller's own the members `defer_loading`, `input_examples` and
  `eager_input_streaming`, and shows one tool that the service runs itself, the tool search, under a `type` of its
  own. The table leaves out the three members, and the rule on a tool's `type` refuses the tool search.
- The request page also lists `anthropic_beta`, `output_config` and the block `image`. The ticket counts the three
  among the members priced otherwise than by the body's length and the output limit, and the table leaves them out.
  The page gives `output_config` as a level of effort and names no price for it.
- The request page calls the `type` of two of the service's own tools optional. Such an entry with no `type` and no
  `input_schema` lacks a needed member and is refused.
- `metadata` stands in the provider's own form and on none of the platform's pages that were read. The table leaves it
  out until a measured body.
- The page on prompt caching also shows one `cache_control` at the body's own level. The table leaves it out, so a
  body marks its cache breakpoints on blocks and tool entries.

**Priced members.** The quote reads the body's length and the output limit alone, so the table admits what those two
bound under the assumptions below. It leaves out the members that the ticket counts as priced otherwise: a block
`image`, `service_tier`, `anthropic_beta` and `output_config`.

**Assumptions,** none of which a case can observe:

- A text token covers at least one byte of the body, and `framing` holds what the service counts beyond. Public
  evidence stands against the first half for a body written to be dear. The public repository `sanderland/ctok`
  records token counts that the provider's own counting call gave. One reading there is a text of 10 bytes that counts
  13 tokens beyond the message's own frame. Its reconstruction puts the text through Unicode's form NFC ahead of the
  count, and Unicode's own figures put the growth of UTF-8 under that form at up to three times, for U+1D160.
  `framing` is a fixed addend and covers no ratio. So a program that writes such a body can have the service bill more
  than the quote. The cost is held to the quote, the scope's settled spend stays at or under its cap, and the
  service's bill can pass both. No line of this crate has to change to cover it: `price_in` can be given as the rate
  times the greatest count of tokens a byte. A host run reads that count for the texts it tries, so it gives a lower
  bound of it. Such a price also raises the cost of each plain body.
- Thinking counts inside `max_tokens`. The page on extended thinking calls `max_tokens` a strict limit that includes
  the thinking budget. It lets the budget pass `max_tokens` under interleaved thinking alone, whose beta header is a
  member outside the table. The page on adaptive thinking says that adaptive thinking turns interleaved thinking on by
  itself, and it calls `max_tokens` a hard limit on thinking and response together.
- A cache write is billed at or under the given input price, which is a ceiling over every input rate.
- `citations` and `is_error` have no price beside their tokens.

**Limits.**

- The check is a guard and no validator: the service can refuse a body that the check admits. An empty list of
  `messages` and a tool result that holds a tool result both pass.
- What the service answers to a member outside its form is read by a host run.
- The adapter never rewrites a body (entry 241), so a body's shape is the duty of the link that builds it.
- The reader stops at 127 open objects and lists on the places it reads, so a body whose tool results nest deeper is
  refused. A free part has no such bound.
- No case observes the time or the memory of the check. It reads a body twice, once for UTF-8 and once for the form,
  and keeps the keys of the objects open at that point. For one open object it keeps at most the names that its place
  lists, 13 for a block.

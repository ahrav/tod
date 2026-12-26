# A forwarded body is checked against a closed form
Area: Model access adapter

Ticket 543 adds `crates/tod-model-cli`, the first real adapter of the port `ModelAccess`. This entry holds the check
that its `forward` makes ahead of the one exchange, in `crates/tod-model-cli/src/form.rs`. "The form" is the
platform's public form of a message request.

**What this ends.** `241-forward-sends-a-provider-request-body-once-as-received.md` says: "The stand-in checks no form,
and no real adapter implements `forward`. So the second sentence is unobserved here." The adapter's cases under
`conformance::model_access::` now observe that sentence of `forward` and the three bindings that entry 241 gives it. The
stand-in still checks no form.

**The order of `forward`.**

1. The correlation id is spent in the one set that `call` shares. A spent id is `Invalid`.
2. The body is checked. A refused body is `Invalid`, nothing is sent, and its id stays spent.
3. One exchange goes to the first of the given regions with the request's `model` and the body's bytes as received.
   With no region given the answer is `Invalid`, nothing is sent, and the id stays spent.

**The closed form.** A body passes where it is one JSON object in UTF-8 with JSON whitespace alone around it, and every
member at a place the check reads stands in this table. Needed members are marked `*`. Keys are compared as a JSON
reader decodes them, so a key written with an escape is the key it decodes to.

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

1. A body that asks more than a model's answer is refused. To run a tool of the service's own, a body holds a tool entry
   of another `type` than `custom`. To fetch from an address, it holds a block `image` or `document` whose `source` is of
   the type `url`. To read what is stored under the host's account, it holds a `source` of the type `file`. None of the
   three stands in the table.
2. The form is a closed list. A list of what to refuse misses each member that the form gains later. The cost of the
   closed list is a body that the service would take and the adapter refuses. The list grows by a decision file on a
   measured body.
3. A key that stands twice is refused in each object the check reads (the body, a turn, a block, a tool entry), whatever
   its values, and is unread inside a free part.

**The table's ground** is the platform's public pages, read on 26 December 2026.

- The page of the message request and response lists `anthropic_version`, required with the one value
  `bedrock-2023-05-31`, `max_tokens` and `messages`, required, and the optional members `system`, `tools`,
  `tool_choice`, `stop_sequences`, `temperature`, `top_p` and `top_k`. It lists no `model` and no `stream`: the
  operation carries the model beside the body, and a stream is asked by another operation.
- The page on extended thinking gives the member `thinking` and the block `thinking`, the page on thinking encryption the
  block `redacted_thinking`, and the page on prompt caching `cache_control`, for `system`, `messages` and `tools`.
- `citations` on a text block and `is_error` on a tool result stand in the provider's own form and on none of the pages
  that were read. The ticket's table admits both. Neither is priced beside the tokens.
- The page on tool use shows one tool that the service runs itself, the tool search, under a `type` of its own. The rule
  on a tool's `type` refuses it.
- The first page also lists `anthropic_beta`, `output_config` and the block `image`. The table leaves out all three, as
  members priced otherwise than by the body's length and the output limit.
- The first page calls the `type` of two of the service's own tools optional. Such an entry with no `type` and no
  `input_schema` lacks a needed member and is refused.
- `metadata` stands in the provider's own form and on none of the platform's pages that were read. The table leaves it
  out until a measured body.
- The page on prompt caching also shows one `cache_control` at the body's own level. The table leaves it out, so a body
  marks its cache breakpoints on blocks and tool entries.

**Priced members.** The quote reads the body's length and the output limit alone, so the table admits what those two
bound. It leaves out a member that is priced otherwise: a block `image`, `service_tier`, `anthropic_beta` and
`output_config`.

**Assumptions,** none of which a case can observe:

- A text token covers at least one byte of the body. The given value `framing` holds what the service counts beyond.
- Thinking counts inside `max_tokens`. The page on extended thinking calls `max_tokens` a strict limit that includes the
  thinking budget. It lets the budget pass `max_tokens` under interleaved thinking alone, whose beta header is a member
  outside the table. The page on adaptive thinking says that adaptive thinking turns interleaved thinking on by itself,
  and it calls `max_tokens` a hard limit on thinking and response together.
- A cache write is billed at or under the given input price, which is a ceiling over every input rate.

**Limits.**

- The check is a guard and no validator: the service can refuse a body that the check admits. An empty list of `messages`
  and a tool result that holds a tool result both pass.
- What the service answers to a member outside its form is read by a host run.
- The adapter never rewrites a body (entry 241), so a body's shape is the duty of the link that builds it.
- The reader stops at 127 open objects and lists on the places it reads, so a body whose tool results nest deeper is
  refused. A free part has no such bound.
- No case observes the time or the memory of the check. It reads a body once and keeps the keys of the objects open at
  that point.

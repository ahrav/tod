# A provider call is a run's last request and holds the body alone
Area: Ports

Decision D2 of the specification in issue 239. `RunRequest::ProviderCall(Vec<u8>)` stands last in the enum, as number 10
behind `RowKeys`. This adds to `84-a-run-s-values-gain-presence-and-recover-and-two-derive-line.md`, whose numbers all
stay: the wire form writes a variant as its number in declaration order, so a new one stands at the end. `RequestKind`
gains `ProviderCall`, the kind that a relayed turn names.

- **The variant holds the body's bytes and no other member.** The host's `ProviderPolicy` supplies the model and the
  output limit, and the caller is the task of the lease, because the request came on that run's own pipe. A run that
  names a model does so inside the body, where sentence 2 of
  `241-forward-sends-a-provider-request-body-once-as-received.md` binds each real adapter to refuse another model than
  the policy's.
- **The reply is one the enum had.** An answer crosses as `RunReply::Model`, which here holds the provider's answer body
  as the port returned it, and a refusal as one of the eight tags. No reply and no refusal is added, and the rustdoc of
  `RunRefusal` keeps its text: where it says "the model call" under `Recover` and `Quiet`, a provider call takes the same
  tags for the same reasons.
- **The frame bounds the body.** The greatest body is 1,048,577 bytes: a frame's body is at most 1,048,581 bytes, and the
  variant's number and the length take four. The runner's encoder refuses a longer request with nothing written, so the
  host never reads one. `Kernel::provider_call` sets no bound of the wire's on a body. A bound in the verb comes back
  with a second runner adapter, or with a host caller of the verb beside the relay.

Two landed assertions of `run.rs` move with the variant. `every_request_reply_and_refusal_round_trips` and
`row_keys_decode_to_themselves_and_stand_last` count 11 requests in place of 10. The second case's message on the
requests now names `ProviderCall` as the last one. Its name stays, since it is still true of the replies.

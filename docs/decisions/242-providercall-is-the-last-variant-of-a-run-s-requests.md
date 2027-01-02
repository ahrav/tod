# ProviderCall is the last variant of a run's requests
Area: Ports

Decision D2 of the specification in issue 239. `RunRequest::ProviderCall(Vec<u8>)` stands last in the enum, as number 10
behind `RowKeys`. This adds to `84-a-run-s-values-gain-presence-and-recover-and-two-derive-line.md`, whose numbers all
stay: the wire form writes a variant as its number in declaration order, so a new one stands at the end. `RequestKind`
gains `ProviderCall`, the kind that a relayed turn names.

- **The variant holds the body's bytes and no other member.** The host's `ProviderPolicy` fixes the model and the
  greatest output limit, which the kernel hands to the port beside the body and writes into no body. The caller is the
  task of the lease, because the request came on that run's own pipe. A program can still name a model inside the body,
  and it states its own output limit there, at or below the policy's. Sentence 2 of
  `241-forward-sends-a-provider-request-body-once-as-received.md` binds each real adapter to refuse a body that names
  another model than the policy's, a body whose output limit is absent or above the policy's, and a body that asks for a
  stream. The kernel reads no member of a body, and the in-memory stand-in checks none.
- **The reply is one the enum had.** An answer crosses as `RunReply::Model`, which here holds the provider's answer body
  as the port returned it, and a refusal as one of the tags of `RunRefusal`. No reply and no refusal is added, and the
  rustdoc of `RunRefusal` keeps its text. Where `Recover` and `Quiet` speak of the model call, a provider call takes the
  same tag for the same reason.
- **The frame bounds the body.** The greatest body is 1,048,577 bytes: a frame's body is at most 1,048,581 bytes, and the
  variant's number and the length take four. The runner's encoder refuses a longer request, and the host's reader refuses
  a frame whose stated length passes the bound before it reads the body. `Kernel::provider_call` sets no bound of the
  wire's on a body. A bound in the verb comes back with a second runner adapter, or with a host caller of the verb beside
  the relay.

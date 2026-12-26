# A frame's bodies cross as byte strings
Area: Ports

`RunRequest::ModelCall`, `RunRequest::ProviderCall`, `RunReply::Model`, the `bytes` of `RunReply::JobLog` and the
stored body inside `RunReply::Record` hand their bytes to `postcard` in one write, through the private module `body_form`
of `crates/tod-core/src/run.rs`. The first four take them back in one copy through the same module. The stored body of a
`Record` is decoded from the frame's own bytes with no copy of its own. The derived form of `Vec<u8>` made one encoder
call and one decoder call a byte, and a body reaches 1,048,577 bytes.

- **The wire bytes stay.** `postcard` writes a sequence of `u8` and a byte string alike: the length as a varint, then
  the bytes. `a_body_crosses_as_its_length_and_its_bytes` holds the bytes at both sides of each width of the varint
  and at the frame's bound, in both directions. It passed on the derived form before this change.
- **A body past the bound is refused ahead of its copy.** For these five bodies the encoder sees the whole length in one
  write, so a frame refuses at once a body longer than the room that is left when it is offered. The derived form filled
  the frame up to the bound first. A length that passes the frame's end is refused on decode ahead of any buffer.
- **Two fields keep the derived form.** `ToolRequest::input` and `EffectRequest::payload`, which a `Step` also carries,
  cross byte by byte as before. They are fields of public types of the verbs, and this form would take from those types
  every decoder that lends no bytes. A change of the two is for a reading that shows their cost.
- **What the decoder must give.** These five bodies decode from a deserializer that lends its bytes, which `postcard` does
  over a body held in memory. The child-process runner reads a frame's body whole before it decodes it. A deserializer
  that lends none is refused at its first body.

# A frame's bodies cross as byte strings
Area: Ports

`RunRequest::ModelCall`, `RunRequest::ProviderCall`, `RunReply::Model`, the `bytes` of `RunReply::JobLog` and the
stored body inside `RunReply::Record` hand their bytes to `postcard` in one write and take them back in one copy,
through the private module `body_form` of `crates/tod-core/src/run.rs`. The derived form of `Vec<u8>` made one
encoder call and one decoder call a byte, and a body reaches 1,048,577 bytes.

- **The wire bytes stay.** `postcard` writes a sequence of `u8` and a byte string alike: the length as a varint, then
  the bytes. `a_body_crosses_as_its_length_and_its_bytes` holds the bytes at both sides of each width of the varint
  and at the frame's bound, in both directions. It passed on the derived form before this change.
- **A body past the bound is refused ahead of its copy.** The encoder sees the whole length in one write, so a frame's
  room refuses it at once. The derived form filled the frame up to the bound first. A length that passes the frame's
  end is refused on decode ahead of any buffer.
- **What the decoder must give.** `body_form` reads a borrowed slice, which `postcard` gives over a body held in
  memory. The child-process runner reads a frame's body whole before it decodes it.

# A provider body is stored as parts of 8,192 bytes
Area: Kernel verbs

Decision D6 of the specification in issue 239, with its open question OQ7. This adds to
`39-a-model-request-is-a-trace-entry-whose-payload-is-a-manifest.md`. `Kernel::provider_call` cuts a body at every
8,192nd byte and puts each part as a blob. The `request` entry's payload is a manifest that lists the parts in order,
with the body's length and hash and no breakpoint. `rebuild_prompt` returns the body byte for byte, and no stored form
changes.

- **Whose hashes.** Each part's reference is the kernel's own hash of that part's handed bytes. The manifest's hash is
  the kernel's hash of the whole handed body, and the entry's payload is the kernel's hash of the manifest's bytes. The
  verb sends the handed bytes and rebuilds nothing ahead of the send.
- **The manifest goes through `request_blob`,** which reads each part back, checks it against its hash and compares the
  summed length. A form with no read-back of parts that the same call just put saves one read a part. It waits for a
  reading in which those reads show.
- **What the form keeps of the plan, and what it leaves.** The project's plan records a model request as a list of event
  references and cache breakpoints, never as a copy of the prompt. A wrapped program hands over one whole body, and the
  kernel reads no byte of it for its meaning, so it cannot name events inside it. The form holds a shared leading part
  once, since the blob store keeps equal blobs once in a compartment. It holds no reference to an event.
- **The arithmetic.** Take a session of 200 turns of about 4,000 bytes a turn in which each body begins with the one
  before. Stored bytes by form: 80.4 MB by whole copies, 1.90 MB by parts of 4,096 bytes, 1.98 MB by parts of 8,192,
  2.63 MB at 16,384, 7.32 MB at 65,536, and 0.8 MB by references to events. 8,192 stands within a twentieth of the least
  form by parts and makes half its store calls. One call makes 2n + 2 blob calls for n parts.
- **What decides the rest.** 8,192 is a working figure. It is replaced on a measurement: the bytes of consecutive
  request bodies of the placed agent program, as handed to the port, and the length of the prefix they share, from a
  scripted loopback session. The latest point is ahead of the first deployment of such a program.
- **What is bounded.** Stored bytes are bounded for one run: its turn cap times one body of 1,048,577 bytes with a
  manifest of at most 4,546, and as much again for the answers, about 401 MiB at a turn cap of 200. A faulted call keeps
  its body, so the spend cap bounds no stored byte, and no rule removes a blob. The verb sets no bound on a body: the
  runner's frame does, at 1,048,577 bytes. The manifest's own bound of 1 MiB refuses a far longer body behind its
  parts' puts.

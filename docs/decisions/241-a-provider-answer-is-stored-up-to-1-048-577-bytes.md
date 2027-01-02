# A provider answer is stored up to 1,048,577 bytes
Area: Kernel verbs

Decision D6 of the specification in issue 239. `Kernel::provider_call` stores and returns an answer whose output is at
most 1,048,577 bytes. A longer one becomes a fault of class `Unknown`: the verb writes a `fault` entry with that class's
name, charges the hold and returns the fault. None of the answer's bytes is stored.

- **The figure is the wire's.** It is `MAX_FRAME_BODY_LEN` less 4, the tag byte and the three length bytes that a
  `RunReply::Model` takes at the frame's limit. So every answer that the verb returns fits a reply frame.
- **It stands in the verb and in no sentence of the port.** An adapter returns the provider's answer body as received,
  and the port knows no frame.
- **One named constant.** `MAX_ANSWER_LEN` of `crates/tod-kernel/src/model/mod.rs` is visible in the crate, so the relay's
  model arm can take its own figure from it when it gains the provider's arm.
- **The charge is the hold.** The provider served and billed the answer, at a cost the adapter reports as at most the
  quote. The class `Unknown` charges the whole hold, which bounds that bill.
- **What a reader cannot tell.** Such an entry reads the same as a lost reply: both are a `fault` named `unknown`,
  charged the hold.
- **What the caller receives.** The verb returns `Faulted` with the recovery `Retry` and the hold as the charge, which
  can stand above the provider's bill. `Retry` permits a new call that the host admits on its own, at a new position and
  under a new hold. That call can be answered over the bound again and charged its hold again. The scope's cap bounds
  total spend. A zero quote consumes no budget, so the cap cannot limit the number of zero-cost retries. The worker's
  turn cap limits the number of retries in a run that comes through the worker.

# A refused model answer longer than one frame is answered Invalid and ends the run as AnswerFailed
Area: Worker loop

This qualifies one sentence of `82-the-worker-is-a-value-its-caller-steps-and-its-relay-answers.md`: "A failed `answer` ends the run as `AnswerFailed`: the verb's commit stands, no verb runs again and no reply is kept." `AnswerFailed` has a second case. A model answer is carried to the run as `RunReply::Model`, whose frame holds at most `MAX_FRAME_BODY_LEN - 4` bytes of output. An answer of more bytes is answered `Refused(Invalid)` in its place. Where the model's stop reason is `Refused`, the run ends behind that reply. An output that fits the frame ends it as `ModelRefused` once the runner's `answer` call returns `Ok`. A longer output ends it as `AnswerFailed`, whether that call returns `Ok` or an error. An answer with another stop reason that is longer than the frame is answered `Invalid` and the run goes on.

In each case the model call, its stored output entry and its charge stand: the kernel wrote the output and settled the hold before the relay judged the length, and no verb runs again.

The reason: `AnswerFailed` names an end at which the reply the host meant for the run did not reach it. A refused answer that no frame carries is that end, since the run got `Invalid` in the answer's place, so the end takes the same cause and `EndCause` gains no variant. The bytes of such an answer stand in the run's stored output entry.

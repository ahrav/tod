# The trace keeps a request in parts of 8,192 bytes
Area: Kernel verbs

`Kernel::provider_call` still cuts a request's body at every 8,192nd byte and puts each part as a blob.
`241-a-provider-body-is-stored-as-parts-of-8-192-bytes.md` set that form, with the constant `PART_LEN` in
`crates/tod-kernel/src/model/provider.rs`. It calls 8,192 a working figure and asks for a measurement: the lengths of the
placed program's consecutive request bodies, and of the prefix that they share. Ticket 553 read both, and the figure
stays. No constant and no stored form changes.

That file asks for the measurement from a scripted session, ahead of the first deployment. No case of the repository
starts the placed program, so the specification of issue 533 moved the reading to ticket 553's deployment.

**What was read.** One session of the placed program on the first region's deployment, on 30 December 2026. It made three
requests, and the figures come from the bodies that its trace holds. They rest on that one session; fifteen sessions, this
one among them, were read later, and the last section gives their calls and the lengths of their bodies.

| Request | Its body | The prefix that it shares with the body before |
|---|---|---|
| first | 4,801 bytes | |
| second | 5,402 bytes | 3,186 bytes |
| third | 7,124 bytes | 3,787 bytes |

**What was worked out from them, and is no reading.** Each body is shorter than one part, so the session shares no part
and the trace keeps three whole bodies. In both pairs the shared prefix ends 1,615 bytes ahead of the end of the earlier
body. The rows for five and ten requests take that distance as fixed. Each later body grows by 601 to 1,722 bytes, the two
growths read, and the growths within one session can differ. A range gives the least and the greatest sum over every such
mix. The greatest growth does not always give the greatest sum, nor the least growth the least, since a part is shared
only where the prefix holds it whole: in parts of 8,192 bytes, ten requests keep 67,639 bytes where each body grows by
601, and 59,487 where each grows by 895. All figures are sums of body bytes with no manifest, and no disk was read for
them.

| Requests | Parts of 8,192 bytes | The shared prefix kept once | Parts of 1,024 bytes |
|---|---|---|---|
| 3 | 17,327 | 10,354 | 11,183 |
| 5 | 33,378 to 36,741 | 14,786 to 17,028 | 16,038 to 19,205 |
| 10 | 52,309 to 78,071 | 25,866 to 33,713 | 28,921 to 39,283 |

**What the two other forms would keep.**

- *The shared prefix once.* The trace would keep the shared bytes one time and the rest of each body: 10,354 bytes for the
  session read, 40 percent less. At any growth of the bodies it saves less than one part of 8,192 bytes a request behind
  the first, so at most 253,921 bytes in a session at its cap of 32 calls. It needs a new rule for where `record_body`
  cuts and what `KeptRun` holds.
- *Parts of 1,024 bytes.* The constant alone would change, and the trace would keep 11,183 bytes. A body at the frame's
  bound of 1,048,577 bytes then has 1,025 parts in place of 129, and each part is put, listed in the manifest and read
  back ahead of the send.

**Why the parts stay.** The share saved is large and the bytes are few: 6,973 bytes for the session read, and at most
46,804 for ten requests under the rule of the table. A worker that ran such sessions as the one read, one behind the other
for a year, at the 11,454 ms that this one took, would save about 19 GB. That is too little to pay for a new cut rule, or
for more parts to put and read back ahead of each send. The saving also rests on one session. No rule removes a blob, so
what is stored stays, and the figure is read again.

**What would turn it.** Either of these, read in the trace of a deployed region, at the next copy of its stores:

- a median above ten requests a session;
- request bodies as the largest share of a store's growth.

The stress stage of ticket 553 is no source for them, since each of its loads ran in a directory of its own and its prints
hold no figure of a load. The first condition has one reading: the first region's trace, as read at 20:36 UTC on
30 December 2026, holds fifteen sessions of three requests each, so none is near ten. Their 45 request bodies have a
median length of 5,414 bytes, and the longest has 7,216. The second condition has no reading.

A new form is then a ticket of its own, with a decision file that replaces this one.

# A dead run's hold is left standing
Area: Kernel verbs

Decision D11 of the specification in issue 239. This adds to
`79-reserve-spend-and-settle-spend-hold-a-request-s-spend-and-se.md`. Three things leave the hold of a
`Kernel::provider_call` on the scope's row: a kill between the hold and the settle, a commit of the hold that applied
and whose reply was lost, and a settle that did not apply, through a store failure or eight version conflicts. The hold
counts against the cap, so the scope can spend less than its cap and never more. A successor asks again under a new run
id and a new reservation, and is answered where the cap holds the dead hold and the new quote.

What a kill ahead of each commit of an answered call leaves:

| Kill ahead of | The spend row | The trace | Sent |
|---|---|---|---|
| the hold | no hold | nothing | no |
| the `request` entry | the hold | nothing; the parts and the manifest can stand as blobs that no entry names | no |
| the terminal entry | the hold | the `request` entry | yes |
| the settle | the hold | the `request` and the `output` entry | yes |
| the release guard | the charge | the `request` and the `output` entry | yes, and the run read no answer |

**No stored record pairs a hold with its call.** A hold holds a correlation id, an amount and a time, and a trace entry
holds no correlation id. So a reader classes a dead call from the trace alone: a `request` entry with no terminal entry
may have been sent and billed, by at most its quote. When settled spend plus holds equals the cap, a positive quote
is denied and a zero quote still fits. The rule that clears such a hold is a later ticket's, due ahead of the first real
provider. It must tell a hold whose call was never sent from one whose call may have been billed.

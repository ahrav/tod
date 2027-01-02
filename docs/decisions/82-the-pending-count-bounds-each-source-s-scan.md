# The pending count bounds each source's scan
Area: Worker loop

This replaces the timestamp rule in `82-a-page-of-new-events-ends-the-scan.md`: a full page can contain arrivals with the same store
time as the first page, so timestamps cannot bound a scan. The worker reads the pending count and rounds it up
to pages. Each full page consumes one page of that budget. A short page or the last budgeted page ends the scan;
the next take-in starts at the first key. The worker keeps the last key and remaining page budget per source.
If arrivals minted with lagging clocks keep sorting ahead of an event, repeated scans need not reach it until
those clocks catch up. A bound by greatest initial key would require another record-store read interface.

With a failed `pending_event_summary`, waiting only for a short page would again let continuous arrivals prevent
wraparound. A missing count must be retried while paging, so the first successful count restores a finite scan.
A failed page read consumes neither a key nor a budgeted page. Each take-in visits each distinct source ID once,
in first-occurrence order, so duplicate configuration entries cannot spend multiple pages on the same source.
The worker still reads the pending page after an intake error and checks due waits after visiting the sources.

`TakeIn` counts the changes this call commits. `stored` includes each newly stored event even if a later chunk or
acknowledgement fails. `bound` includes each event this call first assigns to a task, whether through `bind` or
completion settlement, including a due completion outside the page. A binding already made by another worker
contributes zero. Counting only successful intake returns loses committed chunks; counting bindings from a page
read followed by a successful lookup credits both workers for one commit. `offered` counts calls with a completion,
`settled` counts `Settled` answers (including timeouts), and `retired` counts committed retirements.

The worker binds a completion and offers it to its wait. A transient failure to process a known completion leaves
it eligible for retry and cannot justify a timeout, even if a later due-work lookup lists a timeout for that wait.
A completion offer that establishes the event is absent, uncorrelated or belongs to another task still permits the
timeout fallback. All other event handling and the host-only retirement rule in the original decision stand.

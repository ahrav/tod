# One source, intake, and the event's envelope stored whole
Area: Service

In the service's first form every feed's events stand under the one source `intake`, in one scope and one
compartment, which answers OQ10 of issue #209 for this form. A job that needs a worker of its own adds a source of
its own, in a record store of its own while the service's start requires `intake` to be its store's one registered
source (`216-the-limits-of-the-service-and-its-loop.md`). The delivery key is the event's `id`, one namespace
across that source's feeds; the kind is `feed.` followed by the event's `feed`; the payload is the request's
body byte for byte, the sender's envelope
`{"v":1,"feed","port","source","id","at","body"}` stored whole, with no subject, task or correlation id. The
service's worker takes in the source `intake` alone. The intake's handler, which makes that arrival from a request,
lands with PR5 of issue #209; at this head a case appends arrivals of that form to the spool through a handle of
its own.

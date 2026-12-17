# A start reads its three references between the open of data and the bind
Area: Service

The order of a start: `starting`; the set-up and the open of `data`; the three reads, the key, the chain and the
trust anchor in that order; the bind; `healthy`. So a start whose `data` does not open makes no read, no call
leaves the host before the local state is known good, and a start whose read fails leaves `data` built. Ahead of
`healthy` a start makes the three reads and no other call over the network (R5), each inside the reader's
deadline.

The entry takes the three references, `tod::serve::References`, and the client's path in the place of
`tod::serve::Tls`, and the reader's deadline and wait as the fields `read_deadline` and `read_wait` of
`tod::serve::Host`. `tod::serve::entry`, `tod::serve::References`, `tod::serve::Reads`,
`tod::serve::wire::Wired` and `tod::serve::wire::wire` stand behind `host-os`, `listener-https` and the new default
feature `reference-reader`. The wired value holds the reader as the field `reader`.

The rows of a start, each at status 1 unless it says otherwise:

- A key or certificate reference that is absent, unresolved, late, a key held in clear, or a key and chain that
  the TLS library refuses: `unhealthy` with the reason `listener`.
- A trust-anchor reference that is set and not resolved or late, or resolved to a value that holds no
  certificate or that the TLS library refuses: `unhealthy` with the reason `gate`. An anchor that cannot be used
  settles as the unresolved one does.
- A key and a certificate in memory with no trust-anchor reference: the unwired gate of
  `217-the-service-s-entry-takes-the-listener-s-key-and-settles-on.md`, `unhealthy` with `gate`, bound to
  `127.0.0.1`, and the process stays up.
- All three in memory: `healthy`, bound as asked, and the process stays up.

The layout gains `var/tod/client/`, mode 0700, the home of the platform's client, which `Layout::make` makes
behind `var/tod`. This entry ends three sentences of
`216-the-layout-under-var-tod-and-a-set-up-that-one-rename-comple.md` on the point each names, and the rest of
that file stands: "Every path the service writes stands under `var/tod` of the root: `var/tod/health.json`, ...,
and `var/tod/data/`" gains `var/tod/client/`, under which the reader's child alone writes; "`Layout::make` makes
`var` and then `var/tod` one at a time" gains `var/tod/client` behind them; and "A leftover is an entry of
`var/tod` other than `data`, `health.json` and `health.json.new`" gains `client` among the names that are no
leftover. The command `load concurrent` removes the client's home with the rest of its run's layout.

This entry ends two sentences of `217-the-service-s-entry-takes-the-listener-s-key-and-settles-on.md`, and the
rest of that file stands: "From this change `tod::serve::entry`, `tod::serve::Tls`, `tod::serve::wire::Wired` and
`tod::serve::wire::wire` stand behind both `host-os` and the new default feature `listener-https`", which the
second paragraph above replaces, and "From this change the entry also takes the listener's key and its certificate
chain as PEM text, `tod::serve::Tls`, from its caller", since the entry reads them through the reader. Its last
paragraph's word holds from this change: a wired start settles `healthy`, and the three limits of
`216-the-limits-of-the-service-and-its-loop.md` read as written again.

A wired start publishes `healthy` only behind the start of every thread. The entry starts the listener's eight
workers and then the thread that writes the start line, which it holds until the settled write succeeds; it then
writes the settled state, releases the writer and waits for it to take standard output before the loop's first
step. A refused thread ends the start `unhealthy` with the reason `listener` at status 1, and no version of the
health file reads `healthy`; the unwired start takes the same order. This entry ends, quoted, two sentences of
`217-the-service-s-entry-takes-the-listener-s-key-and-settles-on.md`: "From this change the entry spawns that thread
behind the settled write and the start of the listener's workers, and a refused thread ends the start `unhealthy`
with the reason `listener` at status 1 before the loop runs, so the loop runs only beside a writer thread that the
system started" and "A wired start publishes `healthy` ahead of the spawn, and a refused spawn then replaces it
with `unhealthy` and `listener`; no head builds a wired gate before PR4". The three sentences of
`216-a-clean-service-exit-confirms-the-start-line.md` that the first of them ended read as written again: "The
service starts the output thread before publishing `healthy`", "A thread creation error therefore cannot leave a
healthy service with no writer" and "Only a successful health-file write releases the output thread". The rest of
that paragraph of the listener's entry stands.

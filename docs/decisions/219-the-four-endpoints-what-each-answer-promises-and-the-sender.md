# The four endpoints, what each answer promises and the sender's rule
Area: Service

The entry hands the listener one handler that answers each admitted request by its action. Two layers answer a
caller: the host answers 202, 200, 400, 503 and the gate's refusal, and the front's own refusals and errors are
the platform's. A caller reads a body on 200 and 202 alone, and such an answer carries
`Content-Type: application/json`; every answer carries `Content-Length` and `Connection: close`. Under `v` 1 the
service may add a member to any answer and a value to `status`, `reason` and a source's `state`, and a reader
ignores a member it does not know. Each handler reads an admitted body to the length its head declares before it
selects its answer, so a client that is still sending ahead of the body's deadline is not cut off by an unread
body; the gate bounds that length by the action's bound. The statuses below are the answers the handlers select.
From the start of the listener's workers until the settled write of the health file succeeds, each of the two
posts is read to its declared length and answered 503 with 0 bytes, with no append and no command run, while the
two reads answer in that time too, `GET /v1/health` with the document of the status `starting` and
`GET /v1/reports` with the sink's lines.
The listener writes the selected answer within its answer deadline: a body still unread at the body's deadline,
an answer that misses its deadline or a connection that ends closes with no answer, which the sender's rule reads
as a closed connection. A missing answer says nothing on whether the append or the command ran.

- `POST /v1/intake` takes one event in the sender's form `{"v":1,"feed","port","source","id","at","body"}`. The
  handler judges the whole body as one JSON object in UTF-8 before it judges a member, and reads three members:
  `v`, the integer 1; `feed`, 1 to 59 bytes of the core's label alphabet (lowercase ASCII letters, digits, `_`,
  `-` and `.`), since the kind `feed.<feed>` holds at most 64 bytes; and `id`, 1 to 256 bytes decoded. A
  repeat of one of the three reads 400; every other member may hold any JSON value, repeat or be absent. The
  handler builds the arrival under the source `intake`, keyed by the decoded `id`, kinded `feed.<feed>`, with
  the body byte for byte as its payload and no subject, task or correlation id, calls the spool's `append` once
  on the producer handle, signals the loop's wake after the append returned, and answers 202 with `{"v":1}`. An
  append that fails signals the wake too, so the loop's fault check reads a dead producer handle behind it.
- 202 says that the delivery is durable in the spool and will be handed to the kernel; it does not say that
  the event is new, bound or run. 400 with 0 bytes says that this body will never be taken and nothing was
  appended; an empty body reads 400. 503 with 0 bytes is one class, total over the spool's error kinds, a kind
  that the core adds later among them: nothing was stored, or the append's outcome is unknown and the delivery
  may stand. A body that ends before its declared length, ahead of the body's deadline, reads 503 with 0 bytes
  and nothing appended, so the sender keeps the event and sends it again. The handler never appends a second
  time itself.
- `POST /v1/operator` takes a closed request: `{"v":1,"command":"status"|"pause"|"resume"}` or
  `{"v":1,"command":"cancel","task":"<32 hex>"}`, where `command` is a JSON string. Any other member, a repeated
  member, another `v`, a `command` of another JSON type, `task` beside another command or `task` absent beside
  `cancel` reads 400 with 0 bytes and makes no store call, and a body that ends before its declared length reads
  503 with 0 bytes and runs no command. The
  handler holds the command in a type with exactly the four operator commands and hands the binary's parser
  the words of that value with the root, so a form that the parser answers usage for reads 400, and a word that
  a later pull request adds to the parser is no route. The runner runs on the service's record store and blob
  store, whose clock is the store's clock, through the service's own ports, the loop's handles that the shadow
  case's closed set holds. The answer is 200 with `{"v":1,"exit":N,"out":[...],"err":[...]}`,
  written after the runner returned: 200 says that the command ran, `exit` (0 or 1) whether it succeeded, and
  the lines are the binary's lines for the same command on the same stores.
- `GET /v1/health` answers 200 with the document that the loop built last, as
  `219-the-health-document-is-built-by-the-loop-from-its-last-pass.md` states.
- `GET /v1/reports` answers 200 with `{"v":1,"reports":[...]}`: every complete line of the sink in file order,
  each the line's own JSON object put into the list byte for byte, a partial last line left out; a later answer
  has every earlier one as its prefix. The entry records the device and inode of the private regular file at
  the sink's path once the start has admitted it. The handler looks the path up at each request and opens it
  with the flags that make an open of a named pipe return at once and refuse a link as the last component,
  on Linux on aarch64, arm, x86, x86_64 and riscv64, whose flag values the package knows; it reads the file
  where the path and the opened descriptor both name that recorded file, private to the run's user with one
  link. A sink that does not read so, a target whose flag values the package does not know, or a sink whose
  bytes or answer cannot be reserved answers 503 with 0 bytes. In the service's first form a line
  is the file destination's line,
  with the keys `key`, `destination`, `payload`, `payload_hash` and `receipt`, and a reader ignores a key it
  does not know. No run of this increment requests an effect, so a deployed service's list is empty.

## The sender's rule

The repository's side assumes the sender's rule: only 202 retires an event at its sender, and 400 retires it as
refused. Every other outcome (503, 403, an answer of the front's own, a timeout, a closed connection) leaves the
event with the sender, which sends it again under the same `id` to the same deployment.

## A repeat and the event's task

A repeat of an `id` is accepted again with 202 and dropped by the kernel without notice, also where its bytes or
its `feed` differ: the store holds one event and one task for the key, and the first stored body and kind stand.
The key is one namespace across every feed of the source, and no fingerprint is kept, so the sender's `id` must
cover every byte that matters to it. The endpoint sets neither a task nor a correlation id on an arrival, which
answers #53's open question on who may name a task for this increment: no caller of the intake names one.

## The limits

- A sender keeps its own record of 202s: each accepted request, a repeat included, takes one of the source's
  positions in a spool, 1,048,576 in a spool, 1,048,575 in a spool created in the last millisecond under 2^43,
  after which the intake reads 503 until the spool is replaced under the conditions of
  `162-replace-a-spool-through-one-checked-call-on-its-handle.md`.
- A 202's durability holds across a kill of the service's process while the host's operating system and file
  system keep running, and a restart on the same root takes the delivery in. The increment claims nothing for
  a power cut, as `216-the-limits-of-the-service-and-its-loop.md` states.
- A `resume` that commits behind a newer `pause` lifts it, and a `pause` sent again after a lost answer that
  commits behind a newer `resume` pauses the store again and records a further pause alert, since the host keeps
  no replay state; a caller that needs a pause or a resume to hold confirms it by the operator's `status`
  command, through `/v1/operator` or the binary, whose header line's `paused` names the store's pause at the
  moment of its read, and which can record alerts. `/v1/health` answers the loop's last pass and can lag a committed pause or resume.
- A sender sends no body over the bound: the host refuses one unread, and that refusal can reach the front as a
  reset.
- The operator's runner shares the loop's record store and blob store handles, so a command waits behind a call
  of the loop on the same handle and the loop waits behind a command's call, one store call at a time, and a
  fault that a command meets on a handle ends the host as the loop's own fault does.

## The texts this ends

Each quoted text keeps its bytes where it stands.

- `217-the-seam-between-the-listener-and-the-package-tod.md` and
  `218-the-listener-s-seam-gains-the-trust-anchor-and-the-principal.md`: "starts the workers with one handler
  that answers 503 with 0 bytes". From this change the workers start with the handler of the four endpoints.
- `217-the-seam-between-the-listener-and-the-package-tod.md`: "No request reaches the handler at this head."
  From this change every admitted request reaches the handler of its action.
- `218-the-declared-length-and-a-request-with-no-content-length.md`: "No endpoint exists at this change's head.
  The one handler that the entry gives the listener answers every admitted request with status 503 and 0 bytes,
  one of the host's five answers, and PR5 puts the four handlers in its place." The four handlers stand in its
  place from this change; `Content-Length: 0` on a post reads 400 at the handler, as an empty body.
- `218-the-listener-s-seam-gains-the-trust-anchor-and-the-principal.md`: "The entry's one handler reads the
  admitted request's declared body to a sink, through the reader it is given and so inside the declared length
  and the body's deadline, and then answers 503 with 0 bytes." From this change the intake and the operator read
  the declared body to its length before they answer, and the two reads have no body; the rest of that paragraph
  holds for the four handlers.

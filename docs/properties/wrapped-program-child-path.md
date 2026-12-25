# The child path of a wrapped agent program: forms and property catalog

This file belongs to one specification: "the child path of a wrapped agent program", which names this file at one commit. It is a dated document (25 December 2026) on a branch of its own. The specification's two tickets and their reviewers cite its sections and records, so that all of them read one set of sentences, forms and checks. The specification states each rule once; this file holds the tables, the cases and the records behind the rules.

**What it holds.** Section 1 quotes the build plan's sentences that the increment answers and states the criteria. Section 2 holds the forms: the messages, the frames, the tables of the two processes, the bounds, the files, the decision files each ticket owes, what later increments take, and the limits of the increment. Section 3 holds the implemented claims: what the code at the default branch's commit `7ca134c7b9d6079f23127dd00800f5f3f8bccbe8` already does and the increment relies on, must keep or changes by name, and what it takes from issues that are still open. Section 4 holds the cases of each unit and the proposed obligations they check. Section 5 holds the maps: each requirement to its records, each fault to its case, the cases that are not written, the candidates that were named and not added, and the result of a fresh evaluation of the catalog.

**Two kinds of record.** An implemented claim (`EX`) was read in the code at that commit. No test was run and no wrong build was tried while the catalog was written, so each existing check is unaudited and each claim is a claim under test. A proposed obligation (`FR`, `LF`, `LP`, `SD`, `RD`, `PL`, `WP`) is a design statement for code that does not exist yet. It is no proof. Its check is a case that a ticket writes, and its falsifier is the wrong build that must turn that case red.

**Ids.** `T1` and `T2` are the two tickets; an invariant is always written with the word, as in "invariant T4". `U5` to `U11` are the units. `R` is a requirement, `KTD` a key decision, `A` a criterion, `OQ` an open question. A case is named by its unit and number, as in "case 7.1"; numbers that are unused (6.4, 8.1 to 8.3, 8.8, 8.9, 10.6) belonged to cases that were cut and are named in section 5.4. `W1` to `W9` are sentences of the build plan. "Ruling n" is one of the eleven rulings of section 1.2. None of these is an issue number.

**Words.** The *program* is the wrapped agent program: a process that speaks the Agent Client Protocol on its standard streams and sends its model provider one whole request a turn. The *link* is the process `tod link`, which stands beside the program. The *front* is the link's side of the Agent Client Protocol, which runs one prompt with the program. The *peer* is the process `tod peer`, which stands on the host's side and is the child of the child-process runner. A *session* is one run of the three for one task. The *host* is the worker with its relay and the kernel. The *forced model path* is the path of issues #239 and #241 to #243, on which a run's provider request is reserved against the scope's cap, stored in the task's trace, sent once and settled. A *placed program* is a real agent program installed on a host; this increment's cases use a *scripted program*, a test binary that plays the program's part. The *test variable* is `TOD_SESSION_TEST_NO_UNIT`.

## 1. The source's sentences and the criteria

### 1.1 The build plan's sentences

The increment answers these sentences of the project's build plan and of its additions. Each is quoted whole. The build plan stays outside the repository.

| # | Where | Sentence |
|---|---|---|
| W1 | the build plan, on runners | "The wrapped runner, when the first runner is an existing agent. It runs as a separate process over the Agent Client Protocol, which has an official Rust crate. opencode and the Kiro CLI both speak it." |
| W2 | the addition on asynchronous tool calls | "The first runner is a wrapped agent, and Tod does not control its tool loop. This mode therefore belongs to the native runner or a hosted one, and it opens as package 19. A wrapped runner keeps using the verb that registers a wait, which returns at once." |
| W3 | the addition on observability and connectors, decision 17 | "A connector has a manifest and up to four capabilities. The host mediates events, tools, channel messages and agent work. Use MCP for external tool servers, ACP for local agents and A2A for remote agents." |
| W4 | the same addition, its row on ACP | "Use Agent Client Protocol for a sandboxed local runner. Route tools and model calls through Tod. Exercise streamed updates, permission requests, cancellation and capability-checked resume. Account for unobserved time inside the runner." |
| W5 | the same addition, package 21 | "A job requires delegation to an agent outside Tod’s own execution loop." and "Reuse the planned ACP runner for local agents. Add A2A for remote work. X13." |
| W6 | the same addition, test X13 | "Kill the delegating worker, recover the remote task, race completion and cancellation, and settle once. A planted instruction in the reply changes no authority. Test local ACP permission and resume behavior separately." |
| W7 | the addition on security and integrity, rule S5 | "Secrets never enter the sandbox or a prompt. The host uses them on a run's behalf, scoped to the task and short-lived." Its test: "Seed a canary secret. It appears in no prompt, trace payload or sandbox environment." |
| W8 | the same addition, rule S12 | "Code that a run writes or fetches executes only in its sandbox. The sandbox holds no host credentials and has one link out, to the gateway." Its test: "From the sandbox, try to reach the record store, another run's sandbox and the host's metadata endpoint. All fail." |
| W9 | the build plan, package 7 | The triage agent needs packages 2 to 6 and is done when "Preset thresholds are met on labeled historical failures and sampled suppressions." |

**What this increment takes of them.** W1 and W3: the host reaches the program over the Agent Client Protocol, as a separate process (criterion A9). W4, "Route tools and model calls through Tod": model calls are routed (invariant T4); a wrapped program's own tools run inside the program and are routed by no part of this increment. W4, "Exercise streamed updates, permission requests, cancellation and capability-checked resume": of the four, two are exercised against a scripted program, updates (read to their envelope and dropped) and permission requests (rejected); cancellation and resume wait for a placed program. W4, "Account for unobserved time inside the runner": the run's deadline bounds a session; nothing more is accounted here. W7: the host hands the program no credential (criterion A5). W8: the sandbox and its one link out are a later increment's; until they land no session runs outside a test (R20). W2, W5, W6 and W9 name what stands behind this increment: the triage agent is the first such program, and its increment follows.

### 1.2 The eleven rulings of the increment's source

The increment's source applies eleven rulings to an earlier, unpublished draft of this design. Each stands in this text at the place named.

| Ruling | What it rules | Where it stands |
|---|---|---|
| 1 | The link's statuses are 200, 400 and 413. A request over the body's bound reads 413 and makes no frame. The peer repeats a call once on contention with no word to the program. The approval narrows one sentence: a host refusal writes nothing to the program | R11, R13, R17; KTD10, KTD14; sections 2.4, 2.7 |
| 2 | The launch by task, with the session directory, lands with the peer's ticket | R15; KTD15; section 2.9 |
| 3 | The process cases stand outside every `acceptance::pN::` family | section 4; the specification's Verification Strategy |
| 4 | No live launch: `tod peer` hosts a session's child only under a test variable named for its purpose | R20; KTD13; section 2.6 |
| 5 | No stored back-off wait: a session that meets a back-off, a retry or a cap refusal ends with no step | R17; KTD10; section 2.7 |
| 6 | The link rejects a permission request, drops updates and refuses file and terminal requests. The cancel notice and resume wait for a placed program | R12; KTD12; section 2.2 |
| 7 | The result document admits the act `quiet` alone and counts behind the stop reason `end_turn` alone | R18; KTD16; section 2.8 |
| 8 | The figures are named constants, and a published text names each by its constant | section 2.10 |
| 9 | The end frame carries the turn's end as one byte. A session holds no call budget. The wired path is part of the peer's ticket, and that ticket adds one constructor to the runner's wired test world; the constructor is read as a condition that the ticket settles at its base | sections 2.3, 2.7, 4.7 |
| 10 | The link answers one whole body; no stream is made. The listener's one path is `/messages` | R11; KTD14; section 2.4 |
| 11 | The listener binds the loopback alone, with no setting that widens it. The program's environment holds the configured pairs alone and no credential. The link drops every header | R10, R11; KTD14; sections 2.4, 2.5 |

### 1.3 The criteria

| # | Criterion | Observed by |
|---|---|---|
| A4 | A task ends only from a result document that the host's checks pass | cases 9.1 to 9.4; 10.1, 10.2 (the `Denied` row), 10.3, 10.5, 10.7; 11.1 |
| A5 | The program's environment holds the configured pairs alone, and no live launch runs | cases 7.1, 7.6, 8.4, 10.8, 11.1 |
| A6 | One refusal ends the session, and the peer decides it | cases 10.2, 10.4 |
| A7, its session half | A kill of the peer or of the link inside a call of a session, and of the peer between the end frame and its step, ends after a restart in a finished task | cases 11.2, 11.3 |
| A9 | The host reaches the program over the Agent Client Protocol | cases 5.1, 7.1, 11.1 |
| A15 | With the child-process runner, a turn of a held run waits out no idle period of the loop that steps the worker | no case of this increment; the ticket that wires the service builds the form of KTD22 and reads the criterion through the service's entry |

## 2. The forms

### 2.1 The processes, the trust line and the road of one provider call

```text
worker and relay (host) <--the run's pipe: the runner's wire--> tod peer <--two pipes: the link's frames--> tod link <--stdio: protocol lines--> program
                                                                                         tod link <--127.0.0.1: POST /messages-- program
```

The worker supervises the run's pipe, and a request on it is answered as the lease's task (#239). `tod peer` is host code; it holds no credential and no lease. `tod link` and the program stand on the far side of the trust line: everything that arrives from the link is the program's word. The link therefore holds no guard. Every guard is the kernel's or the peer's.

**The road of one provider call.** The program posts a body to the link's address. The link writes one call frame. The peer sends `ProviderCall(body)` on the run's pipe. The worker's relay serves it through the kernel's provider call (#242): the hold, the request entry, the send through the port's `forward`, the terminal entry, the settle, then the guard that releases the answer. The peer reads `Model(bytes)` and writes an answer frame, and the link answers the program with status 200 and the bytes. Where the peer reads a refusal that ends the session, it ends the session's child and writes nothing (section 2.7).

### 2.2 The front: one prompt of the Agent Client Protocol

The front is the host's side of the protocol inside `tod link`. One session is one prompt. The front writes three requests, under the ids 0, 1 and 2, and holds one open at a time: `initialize`, then `session/new`, then `session/prompt`. It is a machine with no thread and no clock: `start` writes `initialize`, and each step takes one line of the program's output and returns nothing, an end, or failed. The turn is a blocking loop on the caller's thread that reads a line and steps the machine.

**The messages the front writes.** Each is one line, written whole with its line feed and then flushed. The text is fixed, in the member order below, which is the order the protocol's schema crate (`agent-client-protocol-schema`, version 1.26.1) writes; each variable text is escaped as `serde_json` escapes a string. The specification's Implementation Decisions print the eight literal lines that case 5.1 compares.

| Message | Form |
|---|---|
| a request | `{"jsonrpc":"2.0","id":<0, 1 or 2>,"method":"<method>","params":<params>}` |
| params of `initialize` | `{"protocolVersion":1,"clientCapabilities":{"fs":{"readTextFile":false,"writeTextFile":false},"terminal":false,"auth":{"terminal":false}},"clientInfo":{"name":"tod","version":"<the package's version>"}}` |
| params of `session/new` | `{"cwd":<the working place, as a string>,"mcpServers":[]}` |
| params of `session/prompt` | `{"sessionId":<the session id the program gave, as a string>,"prompt":[{"type":"text","text":<the prompt, as a string>}]}` |
| an answer to a request of the program | `{"jsonrpc":"2.0","id":<the request's id, in its own JSON type>,<answer>}` |
| answer: a rejecting option | `"result":{"outcome":{"outcome":"selected","optionId":<the option's id, as a string>}}` |
| answer: no rejecting option | `"result":{"outcome":{"outcome":"cancelled"}}` |
| answer: a permission request out of its form | `"error":{"code":-32602,"message":"Invalid params"}` |
| answer: every other request | `"error":{"code":-32601,"message":"Method not found"}` |

The member `version` of `clientInfo` is the package's version, so a version change turns no case red; every other byte of the `initialize` line is the schema crate's literal. The front sends `session/new` whatever capabilities a program advertises, names no MCP server, and writes no cancel notice.

**How a line of the program is read.** The front parses the line as one JSON value and reads it by its members `id`, `method`, `params`, `result` and `error`. A member `id` whose value is `null` reads as absent.

| The line | What it is | What the front does |
|---|---|---|
| `method` is a text, and `id` is a whole number in the range of a signed 64-bit integer or a text | a request of the program | answers it under its own id (below) |
| `method` is a text, and no `id` | a notification | drops it, whatever its method, in every phase; its params are not read |
| no `method`, and `id` equals the id of the open request | the response to the open request | reads it (below) |
| no `method`, and any other `id` | a response that is not awaited | drops it |
| anything else: no JSON (a blank line among them), a value that is no object, an object with neither `method` nor `id`, a `method` that is no text, a request whose id is any other value | no message of the protocol | fails the turn |

**The response to the open request.** A response with a member `error`, or with no member `result`, fails the turn. Members that the front does not name are passed over, so a result of a later release of the protocol is taken.

| Open request | The front reads | Then |
|---|---|---|
| `initialize` (id 0) | `result.protocolVersion`, which must be the whole number 1 | writes `session/new`; any other version fails the turn |
| `session/new` (id 1) | `result.sessionId`, which must be a text | writes `session/prompt`; otherwise the turn fails |
| `session/prompt` (id 2) | `result.stopReason`, one of `end_turn`, `max_tokens`, `max_turn_requests`, `refusal`, `cancelled` | the turn ends with that reason; any other word, or none, fails the turn |

**A request of the program.** `session/request_permission` is in its form where `params.options` is a list and every entry holds a text `optionId` and a text `kind`; no other member is read. In its form, the front answers with the first option of kind `reject_once`, else the first of kind `reject_always`, else the outcome `cancelled`. Out of its form, it answers the error `-32602`. Every other request gets the error `-32601`. In each case the answer goes out under the request's own id in the same JSON type, and the turn goes on.

**The turn's end** is one type with six values: `failed`, or one of the protocol's five stop reasons. The turn fails on: a line over `LINE_MAX`; a line that is no message of the protocol; an error response to the open request; another protocol version; a result with a required member absent or of another type; the stream's end, a cut last line among them; a failed write of one of the front's own lines; and a working place that is no UTF-8 (which `session::launch` refuses ahead of any session, section 2.9). A failed write of one of the front's own lines fails the turn at once.

**Rules of the built form that decide what a program observes.** A line that ends in a carriage return is taken, since JSON reads the byte as white space; a line of white space alone is no JSON and fails. A repeated member reads as its last value. The member `jsonrpc` is not read. A whole number is a number written with no fraction and no exponent, so a request under the id `9.0` fails the turn. A request is answered in every phase, ahead of the answer to `initialize` too. A read that fails, other than an interrupted one, reads as the stream's end. The closing paragraph of section 5.4 names which of these rules no case reads.

**Why every notification is dropped in every phase.** The protocol's pages (https://agentclientprotocol.com/protocol/v1/) let an update arrive as soon as `session/new` is sent and an `auth/status_update` at any time after `initialize`, so the front can refuse none by its phase.

**The line reader.** `LINE_MAX` is 1,048,576 bytes, the line feed excluded. The reader takes at most `LINE_MAX` + 1 bytes of a line from the buffered reader it is given and hands the line out only where its last byte is the line feed. So a line of `LINE_MAX` bytes ahead of its line feed is taken, and a longer one is refused with the bound and one byte held for a moment. `serde_json` refuses a value nested deeper than 128, and the manifest leaves `unbounded_depth` off.

**What the shapes give up against the schema crate's types.** A permission request is judged by its options list alone. An update is dropped unread, so no update's shape is exercised. A working place that is no UTF-8 fails the turn. The first case of U5 is the record of the protocol's forms: it compares the three requests and the five answers byte for byte with what the schema crate at 1.26.1 writes for the same values. Those bytes were taken once, outside the repository, from a build of the front on the crate's types. The protocol's pages print their examples over several lines, so they give member names and no bytes.

### 2.3 The link's frames

The frames are private to the package `tod`: no other package speaks them. The peer starts the link from its own image, so one build writes and reads them. The writer and the bounded reader of each direction, the two bounds and the turn's end are public items of `tod::link`, since the cases of both tickets write and read frames through them: T1's cases play the peer, and T2's cases and the role of case 11.3 play the link. A frame is one kind byte and four length bytes, least significant first, ahead of the body. A reader takes the kinds it may read and judges the stated length against its kind's bound before it makes a buffer.

| Direction | Kind | Body | Length, bytes |
|---|---|---|---|
| link to peer | call | the request's body | 1 to `BODY_MAX` |
| link to peer | end | one byte for the turn's end (failed, or one of the five stop reasons), then the document's bytes or none | 1 to `DOCUMENT_MAX` + 1 |
| peer to link | answer | the provider's answer body | 0 to `BODY_MAX` |

The peer writes answer frames alone. A reader refuses: an unknown kind byte; a kind that its direction does not carry; a stated length outside its kind's bound, which is refused as out of its bound with no body byte read; a cut header; a cut body; and, in an end frame, a first byte that is none of the six ends. The values of the kind bytes and of the six end bytes are the ticket's to fix: one build writes and reads them, and every case writes frames through the codec.

### 2.4 The link's listener

The link binds `127.0.0.1` at a port the system chooses. No setting widens the bind. The listener serves one connection at a time and one request a connection. It reads the request's head with the listener crate's public reader, `tod_listener_https::read_head` (at most `HEAD_BYTES` bytes and `HEADERS` header lines), and judges the body's framing with that crate's `framing`. It keeps the method, the target and the stated length and drops every header, so a key word that a program sends is never framed, stored or logged.

| The request | Status | Body of the answer | Frame |
|---|---|---|---|
| `POST /messages` with a `content-length` from 1 to `BODY_MAX` | 200, once the peer's answer frame arrives | the answer frame's bytes, whole | one call frame that equals the request's body |
| `POST /messages` with a stated length over `BODY_MAX` | 413 | the `request_too_large` document | none; no byte of the body is kept |
| every other request: another method or target, a head the reader refuses, a transfer coding, a repeated, malformed, absent or zero length | 400 | the `invalid_request_error` document | none |

The method and the target are compared as exact bytes, so another letter case, a query or a trailing slash is another method or target. A stated length that does not fit 64 bits is a malformed length to `framing` and reads 400, and an absent length and a length of 0 are one answer of `framing`, 0, and one arm of the link. So 413 answers a length that `framing` reads as a number over `BODY_MAX`, and no other request.

The link answers with no other status. **The order of the checks** is the order of the reused functions: the head (`read_head`), then the method and the target, then the framing (`framing`), then a length of 0, each of which reads 400; then a length over `BODY_MAX`, which reads 413. So a 413 means one thing: a `POST /messages` whose one fault is its length. The stated length is compared with `BODY_MAX` as the `u64` that `framing` returns, ahead of any narrowing, and no buffer is made ahead of that judgment.

An answer is a status line, `content-type: application/json`, a `content-length` and `connection: close`, and every answer closes the connection. The status line's reason phrase and the order and letter case of the three headers are the ticket's: a case reads the status code, each header by its name and value, and the body whole. Where an answer goes out with a body unread, the link closes its write side, reads and drops what the program still sends up to the stated length or the program's close, and then closes, so the program reads the status and no reset (RFC 9112, section 9.6). Behind a head that parsed, the link reads the length with `framing` for that drop, whatever refused the request, and an absent length drops nothing; a head the reader refuses, a target that `framing` refuses, a transfer coding and a repeated or malformed length state no usable length, and there the drop ends at the program's close alone. The drop reads through one fixed buffer and keeps no byte. A client that closes ahead of its answer loses it: the failed write is ignored, the connection is closed, and the late answer is never written to a later connection.

The link owns no timer. One connection is served at a time, and the next waits in the system's accept queue. A held connection holds the listener until the turn's end or the end from outside; it costs the program's own session alone, and an answer's time is the provider call's.

**The provider's form** is two constants beside the listener, each a document with its status, in the error form of the provider's published interface (an object with the member `type` at the value `error` and a member `error` that holds a `type` and a `message`):

```text
400  {"type":"error","error":{"type":"invalid_request_error","message":"The request is refused."}}
413  {"type":"error","error":{"type":"request_too_large","message":"The request is too large."}}
```

Neither document holds a byte of the request. A host refusal of a call has no document: the peer ends the session's child, and the program's connection closes with no answer (section 2.7).

**Features.** The listener crate is an optional dependency of `tod` under the default feature `listener-https`, and the home of the open flags that the result file's read uses (section 2.5) stands under the features `intake-spool` and `destination-file`. So the word's run, with the listener and the result file's read, compiles under the `cfg` of the binary's four features (`intake-spool`, `host-os`, `destination-file`, `listener-https`), as the landed module `forward` does. The front, the turn's end and the frames compile under no feature, so the peer's loop reads the frames in every build.

### 2.5 The link's run

**The word.** `tod link <session directory> <working place> [<name>=<value>]... -- <program> [<word>]...`. The program is an absolute path, so no name is searched on a path. Every other line reads the word's own usage text.

**The start.** The arm of `main` hands the link whether the test variable holds `1` (section 2.6). `main` holds the locks of both standard streams from its first line, so the arm drops its lock of the standard output ahead of the link's first write there, as the landed arm of `drill-holder` does; the arm of `peer` does the same. Without the variable the link writes one fixed line to its standard error and exits with the failed status; it binds nothing and starts nothing. With it the link reads `prompt.md` of the session directory as UTF-8 text, binds the listener, puts the port, as decimal digits, into each configured value and each program word that holds `{port}` (a pair's name stays as written), and starts the program's words as given, with:

- a cleared environment that holds the configured pairs alone;
- the working place as its working directory;
- a fresh pipe for its standard input and a fresh pipe for its standard output, which carry the protocol's lines;
- its standard error dropped.

The link's own standard input and output carry the frames, and no descriptor of the link beyond those three streams reaches the program: not the listener's socket and not a frame pipe. The program's protocol mode is a matter of its configured words. A failure ahead of the turn ends the link with the failed status and no frame; the peer then reads the output's end and ends the session with no step. At its two ends below the link's exit status decides nothing: the peer waits for the exit and reads no status, and the runner reads none of the peer's. The ticket sets each word's status at those ends in the binary's standing form.

**The one bind.** The bind is one call of `TcpListener::bind` on `Ipv4Addr::LOCALHOST` at port 0, in `link/http.rs`, and that file alone under `crates/tod/src` names a type that binds; the link's start and the cases of the listener call its one function. A landed case of the listener crate's tests, `ls_1_one_bind_site::one_bind_call_stands_in_the_workspaces_sources`, compares whole the list of source files of the workspace that hold a bind call and the list of those that name a binding type. T1 changes its two expected lists, each an exact equality, and the case keeps its name:

```text
the bind calls     old  [("tod-listener-https/src/server.rs", "TcpListener::bind")]
                   new  [("tod-listener-https/src/server.rs", "TcpListener::bind"), ("tod/src/link/http.rs", "TcpListener::bind")]
the binding types  old  [("tod-listener-https/src/server.rs", "TcpListener")]
                   new  [("tod-listener-https/src/server.rs", "TcpListener"), ("tod/src/link/http.rs", "TcpListener")]
```

Each new list stands in sorted order, which keeps the server's row first, where the case's later assertions read it. The found lists come in the order of a directory's listing, so T1 adds one line that sorts a found list ahead of its comparison, and one line that counts `TcpListener::bind` at 1 in the text of `tod/src/link/http.rs`, as the case counts it in the server's file. The case's other assertions keep their lines. No new file holds `TcpSocket`, `listen(`, `UdpSocket`, `UnixListener`, `UnixDatagram` or a spelling of the wildcard address, in code or in a comment, which the landed cases of that file read.

**Three threads.** F runs the front's turn on the program's lines and reads no line behind the first end. A serves the listener, one connection at a time, in every phase of F. S reads the link's input; the program is started and its handle stored ahead of S's first read. One lock covers the link's output for a whole frame: a frame is written whole and flushed ahead of the lock's release, and A marks its call outstanding under the lock ahead of the frame's first byte. The program's handle stands behind a lock of its own, which is held across its kill and across its wait alone. Both ends end the program through that handle, and no end signals a stored process id. Each end ends the process and joins no thread, so a blocked thread delays neither.

| Part | Event | What the link does |
|---|---|---|
| F | the prompt's response with a stop reason, or any failure of section 2.2 | ends by the turn, with that reason or as failed |
| A | a request that passes the head's checks | takes the output's lock, marks a call outstanding, writes the call frame, releases the lock, waits for S's hand-over |
| A | any other request | status 400 or 413, no frame |
| A | S hands over an answer frame | status 200 with the bytes; a failed write to the program is ignored and the connection closed |
| S | an answer frame while a call is outstanding | clears the mark and hands the frame to A through a place for one frame, so S never blocks |
| S | any other frame, a frame out of its bound, a cut frame, the input's end | ends from outside |

A failure of the link's own read or write that no row above and no rule of section 2.4 names (a failed accept, a failed write of a call frame, a body that ends short of its stated length) ends the link as a failed turn does.

**The end by the turn (F).** Take the output's lock and hold it to the exit. Close the program's input. Kill the program. Wait for it. Read `result.json` behind a stop reason alone; behind a failed turn read nothing. Write the end frame. Exit. Once F holds the lock, A frames nothing more, so no call frame follows the end frame. A call in flight at the turn's end keeps its course: its answer is paid and read by nobody, and the end frame behind it decides.

**The end from outside (S).** Kill the program and exit, with no wait for the program's exit. S writes no frame, takes no lock of the output and waits for nothing but the handle's lock, so a blocked write of F or A cannot hold it.

**The result file.** The program writes `result.json` into its working place. The link reads it because it has the program's authority; the peer opens no path under the working place. The link opens the file read-only with the package's no-follow and no-block open flags (`SINK_FLAGS` of the service's set-up module, made visible to the crate), judges the opened file as a regular file of 1 to `DOCUMENT_MAX` bytes, and reads through `DOCUMENT_MAX` and one byte more. A count read outside 1 to `DOCUMENT_MAX` hands no document, so a file that grew behind the judgment is refused and never cut; in this the read differs from the landed `last_word`, which is the pattern for the open and the judgment alone. A symbolic link, a directory, a FIFO and an absent file hand no document either. The end frame holds the turn's end and the document's bytes or none. The link's judgment is no guard, since the link's word is the program's: the peer's frame reader is the guard of the document's bound (section 2.8).

### 2.6 The test variable

`TOD_SESSION_TEST_NO_UNIT` is a switch that is on for the value `1` and off for every other value and where it is absent. `main` reads it once, on one line, for the arms of both words, as the landed closed list of environment reads asks; no other source file reads the environment. The landed check counts the read and not the name: `peer/mod.rs`, which holds the real hosting, names the variable a second time, where it hands it to the link.

| Word | The variable holds `1` | Otherwise |
|---|---|---|
| `tod peer` | hosts the session's child, `tod link`, as a direct child, with the variable as the one pair of the link's environment | asks the wake context, writes one fixed line to its standard error, hosts nothing and exits with no step and the failed status |
| `tod link` | binds the listener and starts the program | writes one fixed line to its standard error, binds nothing, starts no program and exits with the failed status |

The fixed lines are `tod peer: no session runs outside a test` and `tod link: no session runs outside a test`. A build without the feature `runner-child` answers the word `peer` with the fixed line `tod peer: this build holds no child-process runner` and the failed status (section 2.7).

**How the variable travels.** The runner starts the peer with a cleared environment and the launch's pairs alone, and `session::launch` returns no pair, so the variable reaches a peer only where a test's own launch names it. The peer hands it to the link. The link hands the program the configured pairs alone, so the variable does not reach the program.

**Why a variable.** The listener has no caller check of its own. The check that fits it is the network namespace of the session's sandbox unit, a mechanism of the platform, which a later increment builds. Until then the listener stands under the test bypass of the project's security policy at both processes. The decision file of ticket T1 on the listener quotes the policy's five sentences: "A listener binds to 127.0.0.1, or to the private network of the deployment where other hosts of the deployment reach it."; "Every endpoint of Tod authenticates its caller."; "A gate verifies a credential. A gate whose verifier is unwired rejects every request, and a test bypass stays off unless a variable named for its purpose, such as `TOD_AUTH_TEST_BYPASS`, turns it on in a test (`gate-fail-closed`)."; "A fail-closed gate binds to 127.0.0.1 until its verifier is wired."; and "Tod's code mints no secret of its own and implements no authentication protocol of its own: it uses the platform's mechanisms and open-source libraries that implement them." The first is the ground of the loopback bind, and the last is why the owed check is a network namespace, a mechanism of the platform. The variable is a switch and no credential: it authenticates no caller and is no secret, a process that can start `tod link` can set it, and the caller check that is owed stays owed. Under the variable a process on the same host that learns the port can post a body, which becomes one provider call of the task against the in-memory model stand-in: the cost is a red case, with no credential, no provider and no spend. That sentence holds while no code path joins a child-process runner to a real provider, which the landed source check on the runner's names and the in-memory stand-ins of the service's ports hold today.

**Every error line and every error document is a constant chosen by a variant.** None holds a byte of a frame, a line, a header, a body, a document or a path. A request's method, target and length are compared and dropped. The link frames no exit status of the program, and the peer judges none of the link's.

### 2.7 The peer's loop

`tod peer` is the child-process runner's child for one task. Its standard input and output are the run's pipe, on the runner's wire, so it writes frames alone on its standard output: one byte there that is no frame ends the run as broken. Under the runner its error stream is the null device, so its fixed lines are read only where a case is its host. Its words are those of `tod link`: `tod peer <session directory> <working place> [<name>=<value>]... -- <program> [<word>]...`.

**Three requests and no other.** The peer sends `WakeContext`, `ProviderCall` and `CommitStep(Step::new(the wake context's pending events, no wait, no effect, Finish))`. One request is outstanding at a time. A reply carries no id: the runner hands the next request over only once every reply is written whole, which pairs each reply with its request.

**The loop** is a function of the package's library over two parameters: its host side (a way to send a request and a way to read one reply) and a hosting. The host side sends any `RunRequest` and reads any `RunReply`, by the runner crate's wire functions; the child path's own loop sends three kinds. It is a closed enum of states with one blocking read a state. It starts no thread and owns no timer. It reads the link's output in Serving and EndTaken and the host's replies in AwaitContext, InCall and Finishing. It runs one event to its end and holds at most one frame of the link and one reply. The host side has three events, the three results of the runner's `read_reply`: a reply, the input's end (no byte at a frame's start), and a wire fault.

**The hosting** has two acts. Its start returns the child's two streams, which the loop owns: the loop closes the input and reads or drops the output itself. Its end is the wait for the child's exit. The real hosting starts the peer's own image (`/proc/self/exe`, in the form of the landed `drill::kill::image`) with the word `link`, the peer's own words, the test variable as the one pair of its environment, two fresh pipes and its error stream dropped. A case passes a scripted hosting and plays the link over pipes. The hosting's end runs exactly once in a session that started a child. The real hosting stands in `peer/mod.rs`, and `peer/host.rs` builds the host side from two streams on the runner's wire: where the test variable holds `1`, the arm of `main` passes the real hosting to the loop, and otherwise it passes none.

**"Ends the child" has two forms,** and in neither does the peer send the link a signal: the link ends the program at its input's end, and a link that its parent killed would end nothing.

- *Plain:* close the link's input, drop the reading end of the link's output, wait for the exit. The child ended once the link was reaped.
- *Behind an end frame:* close the link's input, read one byte of the link's output, wait for the exit. No byte is the output's end. A byte is a frame fault and closes the state by the rule below. The child ended once that read returned no byte and the link was reaped.

In both forms the output is read or dropped ahead of the wait, since a link that is blocked on a full pipe never exits.

| # | State | Event | What the peer does | Next |
|---|---|---|---|---|
| 1 | Start | entry | sends `WakeContext` | AwaitContext |
| 2 | AwaitContext | `WakeContext(context)`, a hosting given | keeps the pending events; starts the child | Serving |
| 3 | AwaitContext | `WakeContext(context)`, no hosting | writes the fixed line of a refused live launch | Exit, no step |
| 5 | Serving | call frame of 1 to `BODY_MAX` bytes | keeps the body; sends `ProviderCall(body)` | InCall |
| 6 | Serving | end frame with a known end byte | begins the end behind an end frame | EndTaken |
| 7 | InCall | `Model(bytes)` | drops the kept body; writes the answer frame, and a failed write changes nothing | Serving |
| 8 | InCall | `Refused(Busy)`, first for this call | sends the kept body again | InCall |
| 9 | InCall | a second `Busy`; any other `Refused` | ends the child, plain | Exit, no step |
| 10 | InCall | anything the link wrote | waits unread in the pipe, since the loop reads the host alone in a call; read behind row 7, dropped behind row 9 | InCall |
| 11 | EndTaken | the output's end | waits for the exit; checks the document (section 2.8). Pass: sends `CommitStep`. Refused (`Turn`, `Form`, `Act`): exits | Finishing, or Exit, no step |
| 12 | Finishing | `Stepped` | exits | Exit, step |
| 13 | Finishing | `Refused(Busy)`, first | sends the same `CommitStep` again | Finishing |

Row 4 is unused: a wake context is not repeated on contention. Every other event that a state reads closes that state by one rule:

- **Start and AwaitContext** (no child stands): exit, with no step. This holds a failed write, a failed start of the child, `Refused(Busy)` and every other reply but the wake context, a wire fault and the input's end.
- **Serving, InCall and EndTaken** (a child stands): end the child, plain; exit, with no step. Where the peer reads the link, this holds a frame fault (an unknown kind, a length outside its kind's bound, a cut frame, an unknown end byte), the output's end ahead of an end frame and any byte behind an end frame. Where it reads the host, this holds any other reply, a wire fault and the input's end. It also holds a failed write of a request.
- **Finishing** (the child ended): exit, with no repeat. Behind a second `Busy` or another refusal no step stands. Behind the input's end, `Refused(OutcomeUnknown)` or a wire fault the step is unknown to the peer, and the exit is safe: the step is fenced and needs the task running, so it applies once at most, and where it did not apply a fresh session runs whole.

What a rule holds at an event that no case constructs and these words leave open (a request that does not encode, a failed read of the link's output, a failed write of the `CommitStep`, what the wait for the child returns) is the ticket's wording, in T2's decision file on the reply table.

**Two units of code in the loop's file, as a rule of the built form.** The session's rows (one call frame, one `ProviderCall`, `Busy` repeated once, the child's end) are one unit. The rows that open and close the loop (a session starts behind the wake context; a checked document gives the finishing step; `Stepped` ends the loop) are a second unit, which the loop calls. Where a provider call is refused, the loop ends the child and hands the refusal's class to that second unit, which in this ticket answers with the exit. The table keeps its 13 rows, and every case of section 4.6 keeps its rows.

**Orders that the cases and the kills rest on.**

1. No child starts ahead of the wake context's reply (cases 10.1, 10.4, 10.8).
2. The finish is one chain: the end frame read whole; the link's input closed; one read of the link's output that returns no byte; the link reaped; the document checked; `CommitStep` written; `Stepped` read; exit. The child ends ahead of the step because the worker stops the run as soon as it has answered `Stepped`; a peer that still held a child then would end it inside the launch's grace or leave it with no parent (cases 10.1, 10.5, 10.7, 11.3).
3. Frames are served in the order the link wrote them, and the reply to a call decides whether the next frame is read. Behind `Model` the waiting frame is read next, whether or not the answer's write succeeded. Behind a refusal the waiting frame is dropped unread and no step is sent, also where it is an end frame with a valid document (cases 10.2, 10.7).
4. At every ending of its own the peer ends the child ahead of its exit, and it sends a `CommitStep` only behind the child's end.

Row 7 with a failed write is the case of a program that ends its turn while a call is in flight: the link has written its end frame and left, the answer meets a closed pipe, and the waiting end frame decides. A failed write is a value in both words, which keep the Rust runtime's disposition of `SIGPIPE`, as the runner asks of its host process.

**One refusal ends the session (KTD10).** `Refused(Busy)` is the one reply that leaves the session running: the peer repeats that call once with the same body and no word to the program, and a second `Busy` for that call is a refusal; each request counts its own `Busy`. `Busy` means that the call was not sent. Its ground is the core's sentence on the tag, "Contention stopped the call before it committed.", and #239's sentence "No path behind the send settles at nothing or answers `Contended`." So the two attempts of one call frame make at most one send and one charge. Behind `Refused(OutcomeUnknown)` ("The call may have committed.") the peer repeats nothing, since it holds no key to ask again under and a further call would be a new call, paid again. The peer repeats its finishing step once on `Busy` in the same way, so a finished session's calls are not paid a second time for one contended commit. A session holds no call budget; one that overruns ends by the run's turn cap (section 2.10).

**An ending that the host makes behind an answer.** By #242 the worker ends a run behind a provider answer whose stop reason is a refusal ("a refused answer is read as `Model` and the run then ends `ModelRefused`"), so such a session commits no step whatever the program does next; it is no refused call, and no case of this increment scripts it.

**What one loop gives up (KTD18).** The peer does not read the host in Serving and EndTaken, so it does not see its input's end while it waits on a silent link. A run that the host ends there (the run's deadline, a cancel, a lost lease at a renewal, an answer whose stop reason is a refusal) ends by the launch's grace and then signal 9 from the runner. Behind the signal the link reads its input's end and ends the program itself; for that moment the link and the program have no parent that waits for them. Four waits of the peer rest on the program's word and end only by the run's end from outside: a read of a link that stays silent (in Serving, and the one-byte read of EndTaken), a write to a link that does not read, a wait for a link that does not exit, and a read of a frame that was cut. Section 2.10 states what ends them, and section 2.14 the limit of a host's process that dies.

**The feature (KTD21).** The feature `runner-child` stays outside the default features. Under it compiles the peer's wire to its host, in one file, `peer/host.rs`, which speaks `tod_runner_child::wire::{request_frame, read_reply}` and builds the host side from two streams. That file holds the gated entry and its twin for a build without the feature; no other file holds a `cfg` of the feature or one of the five strings the landed source check reads (`tod_runner_child`, `ChildRunner`, `child_runner`, `runner-child`, `runner_child`). The loop takes its host side as a parameter and names no item of `host.rs`. Everything else compiles in every build with the default features: the front, the link with its word, the frames, the listener, the peer's loop, the document's check, the session directory and the words' parsing.

### 2.8 The result document's check

`check(end, bytes)` returns the checked act or a named refusal. The refusals are judged in this order:

| Refusal | When |
|---|---|
| `Turn` | the turn's end is not `end_turn` |
| `Form` | the bytes are not UTF-8, not one JSON object, not exactly the member `act`, hold a member twice, or hold an `act` that is no text. The check takes an object alone: it judges the first byte behind white space as `{` ahead of the derived reader, in the form of the landed strict reader `object` of the service's endpoints, since a derived reader alone would take a list by position. The reader is a derived reader that denies unknown members; a `serde_json` value is never used |
| `Act` | the act is another word than `quiet`, compared with regard to case |

The one document that passes is `{"act":"quiet"}`, with or without JSON white space around and inside it. The check holds no bound of its own: the peer judges the document's bound once, in its frame reader. A session with no valid document commits no step.

**What the check judges and what the act does.** The host's checks are checks of form: the turn's end, one JSON object, the one member `act`, the one value `quiet`. They judge nothing of whether ending the task was right; a later increment's sampled suppressions judge that. The act's whole authority is this: the task turns `Done`, and every pending event of the peer's wake context turns handled. It sends no effect, registers no wait, changes no scope and touches no other task. The document names no task, event or scope: the task is the lease's, by the run's pipe. The document is the word of whatever wrote `result.json`; until the sandbox unit stands, that can be any process of the host's user. A program that cannot judge has one form, no valid document: no step, a repeat at the restart bound's pace, and the bound's alert as the one signal. A member or an act that the peer does not know is refused, so a program and a host that differ on the form end with no step.

### 2.9 The launch by task and the session directory

```text
<sessions' root>/<32 hex of the task id>/   made by the launch, mode 0700; host code writes every file here
  prompt.md                                  the prompt; at most PROMPT_MAX bytes of UTF-8
<working root>/<32 hex of the task id>/     made empty by the launch, mode 0700; the program's working place
  result.json                                written by the program; read by the link at the turn's end
```

The 32 hex digits are the task id as its `Display` writes it: lower case, zero padded.

`session::launch(settings, task, prompt)` takes the settings (the sessions' root, the working root, the pairs and the program's words), a task's id and a prompt. In order:

1. It refuses a prompt over `PROMPT_MAX` or not UTF-8, and a working root that is no UTF-8, with nothing made. The working root is judged because the working place becomes the session's `cwd`, a JSON text; the sessions' root reaches no JSON and is not judged. The prompt is judged here alone, since the link reads a file that host code wrote.
2. It removes what stands at the task's two paths with `std::fs::remove_dir_all`, which removes a symbolic link as a link. The launch reads that function's answer for an absent path as removed; a regular file at a task's path is a failed removal.
3. It makes both directories with mode 0700, by a create that fails where the name stands.
4. It writes `prompt.md`.
5. It returns the words of `tod peer` (the word `peer`, the two paths, the configured pairs as words, `--` and the program's words) and no pair of the launch's environment.

A failed removal or create is the launch's error, with nothing started. The function names no item of the runner crate; its caller wraps the words in a `Launch` and sets the launch's grace. One directory stands for a task, so a second session reads no file of a first whose processes ended (section 2.14). In this increment the function's one caller is a case, which hands the launch to the runner with the landed `ChildRunner::set_launch` ahead of the pass that submits the run, as the landed wired cases do. No command of the binary calls it.

**A rule for the program.** The link ends the program at the prompt's response and reads the result file behind the program's exit. So a program writes `result.json` whole ahead of its answer to the prompt.

### 2.10 Bounds and limits

Each bound is a named constant, and a published text names a figure by its constant. `BODY_MAX` is written as the expression `tod_core::run::MAX_FRAME_BODY_LEN - 4` and never as the figure: the four bytes are one tag byte and three length bytes of a `ProviderCall` and of a `Model` on the runner's wire (#239 publishes the request; at the commit the figure holds for `ModelCall` and `Model`, EX-R11).

| What | Bound | Constant, module, ticket | Judged by | At a breach |
|---|---|---|---|---|
| A protocol line | 1,048,576 bytes, the line feed excluded | `LINE_MAX`, `link/acp/line.rs`, T1 | the front's line reader | the turn fails; the end frame says failed, and no step is committed |
| A request head | 16,384 bytes and 64 header lines | `HEAD_BYTES` and `HEADERS` of the listener crate, landed | the listener crate's reader | status 400; the session goes on |
| A request body, an answer | 1,048,577 bytes, the greatest byte payload of a `ProviderCall` or a `Model` on the runner's wire | `BODY_MAX`, `link/frame.rs`, T1 | the link's listener; the frame reader | a request reads status 413 and the session goes on; a frame over its kind's bound ends the session with no step |
| A document | 65,536 bytes | `DOCUMENT_MAX`, `link/frame.rs`, T1 | the peer's frame reader (the end frame holds one byte for the end and at most `DOCUMENT_MAX` bytes); the link's read of the file | a file outside 1 to `DOCUMENT_MAX` hands no document, which the check refuses |
| A prompt | 65,536 bytes | `PROMPT_MAX`, `session.rs`, T2 | `session::launch`, once, at the writer | the launch refuses with nothing made |
| The peer's memory for the link | one frame and one reply, a fixed multiple of `BODY_MAX` in bytes | | the loop's one read at a time | |
| The link's memory for the program | one line with its parsed value, one head, one request body, one answer frame, one document and the prompt | | one connection at a time; a place for one frame | |
| Provider calls of one session | at most the run's turn cap less one are relayed; a session finishes only where its calls and its `Busy` repeats together are at most the turn cap less two | | the worker; each call is reserved against the scope's cap | the run ends by its turn cap, with no step |
| Sessions at one time | one for each worker | | the worker holds one run | |
| A link that never ends, a held connection, refused requests, dropped lines, bytes dropped behind an answer | the run's deadline | | the worker at a pass, then the runner's grace and signal 9 | |
| Calls of one task across sessions | the scope's cap alone | | the restart bound rests a task and never ends it | |
| Stored bytes | one session: #239's bound for one run; one task across sessions: the scope's cap alone | | #239 | |
| The program's processes, and the bytes it writes into its working place | none in this increment | | the sandbox unit, later | |

The nesting of a line's JSON value is bounded by the parser's default depth, under which a value nested 128 deep is refused, and by no constant of the workspace. At ticket T1's head the link reads `prompt.md` whole with no bound of its own: the file is host code's, its bound is judged by its writer in T2, and the word runs only under the test variable.

**What the increment states and does not bound.**

- *The waits.* The four waits of the peer on the link (section 2.7) end only by the run's end from outside: the run's deadline by the store's clock, judged at a pass; the worker's `stop`; the launch's grace (2 s where the launch sets none, 8 s at the most) and then signal 9 by the runner, with up to 2 s more for the kill and the reap. The grace is the launch's, so the caller that wraps the words of `session::launch` in a `Launch` sets it. Inside a call the peer waits on the host alone, and no pass runs while the relay serves the call: the model access adapter of a later increment bounds a call's length, and the model stand-in answers inside the call. In the link, the front's read of a line and its write of a line to a program that does not read, and the listener's reads and writes, end by the turn's end or by the end from outside.
- *Repeats.* A session that ends with no step repeats at the restart bound's pace: after `RESTART_BOUND` grants with no step a claim answers `RestartBound` with one alert and grants again behind `rest_ms`. Each repeat pays its session's calls again, and the scope's cap is the one bound on that spend.

**What a case observes, and what the text only states.** A repository case observes: the program's environment and descriptors, the listener's bind, that no header is framed, the refused live launch at both words, each frame's bound, that a task ends only from a checked document, that one refusal ends the session, and the three kills of section 4.7. No case can observe, and the text only states: that the program holds no credential of the host by another road, that the listener's caller is the program, that a program and its descendants ended with the link, and that no pair holds a credential. Each of these four is the sandbox unit's or the deployment's to hold. A pair is public configuration: the words of `tod peer` and `tod link` are readable by every local user, so no pair names a key. Section 2.14 lists every limit with its later holder.

### 2.11 What a kill leaves, at the points no case holds

Section 4.7 holds the three kills that the cases make. This table states the other points. n is the session's call count. No row sends an effect, and no row sends one call frame's request twice.

| Kill point | Records left | The fresh session | Calls paid |
|---|---|---|---|
| the peer, in Serving with j calls answered | j `request` and `output` entries, settled; no hold; no step. The link reads its input's end and ends the program | new run id, remade directories, runs whole | j + n |
| the link, behind its whole end frame | the peer reads the end frame and the output's end and commits | none; the task is `Done` | n |
| the peer, behind a whole `CommitStep` | the runner holds the parked request until the worker takes it, so the step commits | none; the task is `Done` | n |
| the worker's process, inside a call | the call's hold stands (#239) | a new worker claims behind the expiry | as #239 states |

Two more points bound the word "whole" in these rows. The link killed inside its end frame leaves a cut frame: no step stands, and the fresh session runs whole. The peer killed inside the write of its `CommitStep` leaves a cut request, which the runner ends as a broken run: no step stands. And the row on a whole `CommitStep` holds where the worker ends the run by no cause of its own first (its deadline, a cancel, a lost lease or its turn cap) and the commit is not refused: behind `Busy` at that step nobody repeats it, no step stands, and a fresh session runs whole, with 2n calls paid.

### 2.12 The files

```text
crates/tod/src/
  link/mod.rs          the turn's end as one type; the word's run: the program's start, the three threads, the two ends (T1)
  link/acp/mod.rs      the front's turn, a blocking loop (T1)
  link/acp/line.rs     the bounded line reader and writer (T1)
  link/acp/front.rs    the machine of one prompt (T1)
  link/frame.rs        the three frame kinds, a writer, a bounded reader (T1)
  link/http.rs         one request, one answer, on the listener crate's head reader, under the cfg of the binary's four features; the provider's two documents (T1)
  peer/mod.rs          the loop, the endings, the hosting (T2)
  peer/host.rs         the runner's wire, under the feature runner-child (T2)
  peer/document.rs     the document's check (T2)
  session.rs           the launch by task and the session directory (T2)
  cli.rs, main.rs      the words link (T1) and peer (T2), each with its usage text, unit case and arm; the one read of the test variable (T1)
  lib.rs               the module lines of link (T1) and of peer and session (T2)
  serve/setup.rs       SINK_FLAGS visible to the crate (T1)
crates/tod/
  Cargo.toml           the test table of link (T1); two dev-dependencies and the features of the table of start (T2)
crates/tod/tests/
  link_acp.rs          U5's cases, in the default run (T1)
  link.rs              U6's listener cases and U7's cases with the built binary, in the default run; it mounts the service's test support for its child guard (T1)
  link/agent.rs        the scripted program, mounted by link.rs and by start.rs (T1; T2 adds two entries to its report)
  serve.rs, serve_parts.rs  the READS tables (T1); the source check's expected list in serve.rs (T2)
  session.rs           U8's directory cases, in the default run (T2)
  start.rs             a landed file; it gains a role and the mounts of the two files below, of the scripted program and of the runner's test support (T2)
  start/peer_loop.rs, start/wired.rs   U10's and U11's cases (T2)
crates/tod-runner-child/
  tests/support/world.rs             no line, or one constructor added, by the landed form of #242 (T2; section 4.7)
crates/tod-listener-https/
  tests/listener.rs                  the two expected lists of the landed case on the workspace's bind sites (T1)
Cargo.lock             two lines in the entry of tod, for its two dev-dependencies, and no package entry (T2)
AGENTS.md              the sentence on the gate's command for start (T2)
docs/decisions/        the decision files of section 2.13; README.md gains the area Sessions (T1)
```

This is the expected shape, and a builder may move a line where the code asks for it. `crates/tod/src/serve/peer.rs` is the service's fixed in-memory peer and is not this peer.

**Files that more than one lane changes.** Each word keeps its own usage text, its own unit case and its own arm, and the lane that lands second keeps both.

| File | Changed by | The region |
|---|---|---|
| `crates/tod/src/cli.rs`, `crates/tod/src/main.rs` | T1, T2, and the open draft that adds the word `serve` | `enum Line`, `line()`, the unit cases; one arm a word. `main.rs` holds the letters `parent` and `held(` a counted number of times by landed cases, counted with white space removed and comments included, so a new arm adds neither |
| `crates/tod/tests/serve.rs`, `crates/tod/tests/serve_parts.rs` | T1 and that open draft, in the `READS` table | T1 adds one row, which moves three literals in each file from four entries to five: the array's type, the expected counts `[1; 4]` and the planted control's expected counts `[2, 0, 0, 0]`; the lane that lands second sets the three to the rows that then stand |
| `crates/tod-listener-https/tests/listener.rs` | T1 | the two expected lists of `ls_1_one_bind_site::one_bind_call_stands_in_the_workspaces_sources` gain the row of `tod/src/link/http.rs`, each as an exact equality with its old and new value in section 2.5; one added line sorts a found list ahead of its comparison, and one counts the link's bind at 1. The case keeps its name |
| `Cargo.lock` | T2 | the entry of `tod` gains the lines `"libc",` and `"postcard",`; the count of package entries stays |
| `crates/tod/tests/serve.rs` | T2 | the expected list of `no_command_names_an_item_of_the_child_process_runner` moves, as an exact equality, from `["descriptors.rs"]` to `["descriptors.rs", "peer/host.rs"]` |
| `crates/tod/Cargo.toml` | T1, T2 | T1: one `[[test]]` table, `name = "link"`, `required-features = ["intake-spool", "host-os", "destination-file", "listener-https"]`. T2: `libc` and `postcard` among the dev-dependencies, in the form the runner crate's manifest holds them (default features off; `postcard` with `alloc`), since another form asks for a package the lock file does not hold; the binary's four features beside `runner-child` in the table of `start`; and, where `cargo machete` asks for it, one `ignored` entry for the two with its comment, which holds no letters `tod-runner-child` |
| `crates/tod/src/lib.rs` | T1, T2 | one module line in T1 and two in T2 |
| `crates/tod/tests/link/agent.rs` | T1, T2 | written by T1; T2 adds two entries to its report |
| `crates/tod-runner-child/tests/support/world.rs` | #241, #242, and T2 by the second arm of section 4.7 alone | where the landed form of #242 builds a case's runner and worker, T2 changes no line; where it does not, T2 adds one constructor and changes no existing line |
| `AGENTS.md` | T2, and that open draft in four other lines | the sentence on the gate's command for `start` (section 2.13) |

**Landed checks that read the sources as text.** A new file under `crates/tod/src` holds none of `.pass(`, `::pass`, `.take_in(`, `::take_in`, `.secret()`, `::secret`, `Hooked` and `TOD_SEED`, comments included. No file but `lib.rs` holds `descriptors::` or `mod descriptors`, a doc line included. No read of the environment stands outside `main.rs`: no new line holds `env::var`, `use std::env`, `env::temp_dir`, `env::home_dir`, `env::{` or `env as `, a comment included, and `Command::env` passes. No new file but `link/http.rs` names a type that binds, a comment included, and none holds `TcpSocket`, `listen(` or a spelling of the wildcard address (section 2.5). No new file holds one of the five strings of the runner (section 2.7) but `peer/host.rs`, in T1's files too. Five more landed checks read these trees, and no form of this text turns one red, though a comment or a helper's name can: `no_product_code_calls_enable` of the kernel's `retrieval` target (no source file outside a `tests` directory holds `.enable(` or `::enable(`) and `no_manifest_enables_the_feature_and_the_module_stands_behind_it` beside it (a manifest line that holds `tod-kernel` holds no `features`); the listener crate's case on certificate verifiers, which reads test files too (no `ClientCertVerifier`, `ServerCertVerifier`, `::danger` or `danger::`); `the_manifest_check_reads_both_quote_characters` of `lib.rs`; and `no_file_of_the_service_names_the_hooked_form`, which reads `serve/setup.rs`, where T1 changes one word. A new role of a test binary reads a variable other than `TOD_START_ROLE`, since the landed role of `start.rs` acts on any value of that one. T1's cases make a FIFO by the system's `mkfifo` program, as the landed cases do, since `libc` joins the dev-dependencies only in T2. `crates/tod/tests/features.rs` keeps every line: `start` stays the one test target whose required features reach the runner, and no line of the manifest of `tod` outside `[features]` gains the letters `tod-runner-child`, a comment included.

### 2.13 The decision files each ticket owes

Each decision is one file under `docs/decisions/`, named by its ticket's issue number, written in the commit that makes the decision. The new area "Sessions" joins the list of `docs/decisions/README.md` in the commit of T1's first file. Landed entries keep their bytes. Nine files are owed, five by T1 and four by T2. A decision that both tickets build has one file, in the ticket where it first holds, and the later ticket's description names that file.

**Ticket T1** owes files on:

1. The front with its shapes written in the workspace (KTD12). It quotes the sentence of the earlier ruling on the protocol that it changes, "it uses the schema's types alone, with the line loop written in the workspace under a stated bound, and no runtime enters" (a ruling of 15 December 2026 that stands in no landed file, so this file is its first record in the repository), and the sentence of the landed entry `83-the-protocol-crate-for-an-existing-agent-stays-deferred.md` that it stands inside, "A front for the crate arrives with a real agent, behind its own check of the crate at that time"; that entry keeps its sense, since this increment's program is scripted. It names where the bytes of case 5.1 were taken from. It states the three things the shapes give up against the schema crate's types (section 2.2), with what brings the crate back (KTD20). It carries three notes: the member `version` of the `initialize` line is the package's and the rest of the line is the crate's literal; the line reader holds the bound and one byte for a moment; and, since only the test targets `serve` and `features` ran over the new files when the front was built outside the repository, a landed source check of any other test target is first judged by the ticket's own checks. It states the session of one prompt, what this increment exercises of sentence W4, and how the rule on the binary's commands holds with the word `link` in every build: `tod link` starts the program named in its words with its caller's own authority, a session is started by `tod peer` alone, a default build refuses `peer`, and `tod link` itself binds nothing without the test variable.
2. The peer outside and the program inside behind `tod link`, and no session outside a test (KTD13), the whole decision in one file. Every frame of the link is the program's word, so the link holds no guard. The test variable is read once in `main` for both words, a switch and no credential; under it alone the peer hosts a link, and it hands the link the variable as the one pair of its environment (section 2.6). The file quotes whole and narrows the two sentences of `381-a-command-on-a-held-root-goes-through-the-named-front.md` that count the reads of the environment: the one that opens "`main` reads four names" and the one that opens "the closed list holds four reads in `src/main.rs`". Narrowed: five names and five reads, the fifth for the two words of a session. It carries the descriptor precondition of section 2.14. T2 builds the peer's half of this decision and adds no file for it.
3. The frames (section 2.3). They carry no version, since both ends are one build; a second build on either end brings a version byte.
4. The listener: its one path, its bounds and its three statuses, the answer with a body unread, the reuse of the listener crate's head reader under its feature, and the listener under the test bypass with no caller check, with the policy's five sentences quoted and the owed check named (KTD14; section 2.6). It quotes whole and narrows the landed sentences that name one bind site: "It is the one bind call of the workspace's sources." of `217-the-seam-between-the-listener-and-the-package-tod.md`; the two sentences of `217-the-repository-holds-a-listener.md` that open "From this change the repository holds one listener" and "The security policy's listener search now finds the one bind call"; and the clause "the binary opens no listener" of `71-the-binary-wires-four-in-memory-ports-beside-the-two-stores.md`, with the three later places that keep it: the sentence of `217-the-repository-holds-a-listener.md` that opens "The binary holds no word that starts the entry", and the two places of `220-the-sentences-of-decision-71-that-the-command-load-ends.md` that hold "the binary opens no listener". Each is quoted where it still stands at the ticket's base. Narrowed: the workspace's sources hold two bind calls, the listener crate's and the link's, and the link's binds `127.0.0.1` alone, at a port the system chooses, under the test variable alone. It states what the bypass costs while it is on, with the condition under which that holds (section 2.6).
5. The result file's open (KTD16).

**Ticket T2** owes files on:

1. The reply table of one loop that reads one frame at a time, the three endings as one chain of steps in their order, what one loop gives up and the limits the increment states, with the kill points of section 2.11 (KTD10, KTD18). It quotes the ground of the one repeat: the core's sentences on the tags `Busy` ("Contention stopped the call before it committed.") and `OutcomeUnknown` ("The call may have committed."), and #239's sentence "No path behind the send settles at nothing or answers `Contended`." It quotes #242's sentence on the ending behind an answer that carries a refusal (section 2.7), and it words what the closing rules hold at the events that section 2.7 leaves to it. It names the rows of section 2.16 on what #239 said of this increment. It says that both words keep the runtime's disposition of `SIGPIPE`, so a failed write is a value. It says in one sentence that `tod peer` is no scripted peer, so the clause "the one script under `crates/tod/src`" of `216-the-host-s-fixed-peer-is-a-peer-s-script-under-src.md` stands. It names the sentence of `216-how-each-part-of-72-s-blocking-condition-is-met.md` on the first peer that makes a model call, "the first peer that makes one returns to this question", as the question that returns with the ticket that wires the service.
2. The document's form and checks, with what the check judges and what the act does (KTD16; section 2.8).
3. The launch by task and the session directory, with the runner's hook left to the ticket that wires the service (KTD15).
4. The feature and the one more file that names the runner's wire (KTD21). It quotes whole the two places where the landed entry `220-load-concurrent-is-the-binary-s-first-command-that-steps-a-w.md` states the one-file rule: "No command of the binary calls `descriptors::child_runner` or builds a `ChildRunner`, which holds #72's rule S12 for the binary's commands (R11 of issue #209); the source names the runner in `src/descriptors.rs` alone." and "The case `no_command_names_an_item_of_the_child_process_runner` of `crates/tod/tests/serve.rs` is a literal source check over the whole text of every source file of `tod`, those on the path of `load` among them: no file but `src/descriptors.rs` holds the strings `tod_runner_child`, `ChildRunner`, `child_runner`, `runner-child` or `runner_child`, and no file but `src/lib.rs` holds `descriptors::` or `mod descriptors`." It says what stays true: no default build holds the runner, and no command of any build calls `descriptors::child_runner` or builds a `ChildRunner`. It says why the wire module is not moved to a place both crates share: the module's test files in the runner crate use it, and a second home would turn false the landed sentence "A frame of `tod-runner-child`'s `wire` is five header bytes and a body." It holds the sentence of `AGENTS.md` on the gate's command in both forms. Old: "`cargo nextest run -p tod --features runner-child --test start`, the case of the child-process runner's descriptor check, whose feature no default build of `tod` holds". New: "`cargo nextest run -p tod --features runner-child --test start`, the cases behind the feature `runner-child`, which no default build of `tod` holds: the child-process runner's descriptor check, the loop of `tod peer` and the wired cases of a session".

**No file for the kills.** How a kill is made (KTD23) is a test method and no design decision. It stands in the module doc of the wired cases' file and in T2's description.

### 2.14 What later increments take, and the limits they hold

The increment is deployed for no job and contains no real agent program (section 2.16). Each row gives, for one later increment, sentences that its plan can take as written and the limits of this increment that it holds, so that no reader takes this increment for the containment of a real agent.

| To | What it takes | The limits of this increment that it holds |
|---|---|---|
| The increment that builds the sandbox adapter | The session's sandbox unit with its controls and its start check. Four things hold only with a unit: the run's pipe is out of the program's reach; the session directory is read-only to the program; host code walks no tree that a placed program wrote; the program and its descendants end with the unit. The listener's caller check is the unit's network namespace. Whether that namespace is the caller's authentication in the security policy's sense is a decision of its own, recorded before any code path starts a session outside a test | No sandbox unit stands. The program runs as the host's user: it reads that user's files and reaches any network address and any provider. The listener checks no caller (section 2.6). A process of the same user can open the run's pipe; the cases observe that the pipe is handed to the peer alone. Nothing ends a descendant of the program, or a program whose link was killed. Such a process can write `result.json` of a fresh session by its path, so invariant T6 and "a second session reads no file of a first" hold for a session whose processes ended. The front's answers (both capabilities false, a permission rejected, an unknown method refused) are answers in the protocol. A program may pass them over, so they bound nothing it does. A body is the program's word. It is stored whole in the task's trace and handed whole to the model port (#239: "A body's bytes are the run's and an answer's the provider's: both are data, stored in the task's compartment and read under its grant, and no host code copies them into an alert note, an error's detail or a health document."). The host writes no credential into a record; that the program holds none to send is the unit's. What the program writes into its working place has no bound in bytes or files, and the program's processes have no bound |
| The ticket that wires the child-process runner into the service's entry | The runner's two hooks, each with its first caller in `crates/tod/src`. `ChildRunner::on_submit` (KTD15) takes a function from a task's id to a `Launch`; `submit` calls it behind its duplicate check and under the lock of the starts, at the place where it starts the stored launch today; with none set the stored launch starts. It comes with three cases: two tasks get two launches, a repeated submit runs nothing, and a failed function binds no id. Its caller hands a failed launch to the runner as a `PortError` of the kind `Unavailable`, which the worker reads as a run that did not start. `ChildRunner::on_ready` (KTD22) takes a function with no argument. The runner calls it, with no lock of its own held, behind each change that one of its own threads makes and that can change `poll`'s answer for a run: the reader's park of a request, the writer's count of a reply it wrote whole, an end that the reader or the writer records, and the reaper's collection of the child. The function must not block, and it may run while the runner is being dropped; with none set the runner calls nothing; a spare word costs its host one pass. A host hands it the wake of the loop that steps the worker; the loop still takes its wait and reads its stop at the top of each pass. This form costs nothing at rest and changes no sentence of the kernel or of the port; a short poll while a run is held and a bounded wait inside the worker's pass were weighed against it. It comes with its cases (a request made ready behind the reader's park and behind the writer's count; an end recorded by the reader, by the writer and at the reaper's collection) and with a drive of the wired world that waits on the runner's word. A word said at the park alone leaves such a drive blocked in a right build, since `poll` hands a parked request over only once every reply is written. The ticket hands a clone of the entry's wake to `on_ready` and reads criterion A15 through the service's entry. A15's measurable line: one goal arrives alone on a quiet service whose child answers each turn within 5 ms, in a session of 5 turns (the wake context, three provider calls, the finishing step); the task ends with 0 of the loop's waits run out to its period and, on a host, inside 1,000 ms at the service's period of 5,000 ms; a build whose runner says nothing waits one period a turn. In the ticket's case the wait takes no period and returns at a wake alone, under its hang guard, and the task ends with every wait ended by a wake; a host's measurement reads the line's figure in milliseconds. The ticket follows the landing of #223, whose wait and wake pair stores one wake. It changes the landed case `the_entry_takes_no_runner_and_no_peer` and ends sentences of landed decision entries of #216 and #220, by a file that quotes them. The roots of the session directory and of the working place come from its configuration and pass the judgment that `tod load concurrent` gives a directory it made. Removing the directory of a task that ended is its work too | No pair holds a credential: stated only, and this ticket's configuration holds the pairs. A working place stays on disk behind a task that ended. The peer and the link are two new places that start a child. Each opens no descriptor with close-on-exec clear, so the program holds its three standard streams and what the host's own process passed on. That the host passes on none is the precondition of the landed entry `84-the-child-process-runner-is-built-behind-a-descriptor-check.md` ("the host holds no descriptor above 2 with close-on-exec clear"), which this ticket holds through `descriptors::child_runner` |
| The deployment's increment | The bounds of section 2.10, from which it sets the scope's cap, the run's turn cap and the disk. A check that no unit file and no service environment holds a name that starts `TOD_SESSION_TEST` | Spend across sessions is bounded by the scope's cap alone, and the peer's four waits end by the run's end alone (section 2.10). An ending with no step leaves no record of its cause, and a host that dies leaves the session standing until the program's next frame |
| The triage agent's increment | `quiet` is the program's claim that nothing is to be done, and it carries the authority to end its task with no effect; that increment's sampled suppressions judge it. The finishing step handles the pending events of the peer's own wake context, which the peer reads behind the launch that wrote the prompt; that increment binds the prompt to the events the step handles. The stored back-off wait (ruling 5). That increment's course takes the place of the second unit of code in the loop's file (section 2.7). It adds acts to the result document, and the refused act of case 9.4 names none of them | Nobody judges whether a `quiet` was right (section 2.8). The prompt is judged by its size and as UTF-8 alone; that it holds no secret is its builder's |
| The increment of a placed program | The body's shaping, the maker of an event stream from a whole answer, the cancel notice, the peer's answer to a permission, resume. The error document for a host refusal, with an order that writes it ahead of the program's end. A wrapped program's own tools run inside the program: this increment routes model calls and no tool | A body that names another model, a higher output limit or a stream is not refused here: the stand-in checks no form, and case 11.1 observes that the policy's model and limit are handed to the port. A real model access adapter, and the shaping of a body in the row's first cell, hold it. The program is named by an absolute path, and nothing pins its image or its version |

One limit is test code's alone. The scripted program is the repository's own test code, and the kill's hook trusts its report: the identity check guards a reused process id and not a report that names another live process.

### 2.15 Weighed and not built

Each with what would bring it back. No ticket of this increment adds one.

| Form | Why it is not built | What brings it back |
|---|---|---|
| The protocol's schema crate, as an optional dependency behind the feature `runner-child` | It adds lock entries and a second feature set of the shared JSON parser, and every update is dropped unread | the first ticket that reads an update by its kind, or a second front |
| A refusal frame, and an error document for a host refusal | behind a host refusal the link ends the program in the same moment, so the document has no reader | a placed program seen to repeat a request whose connection closed with no answer |
| A second reader in the peer, which reads the host while the link is silent | about 35 lines, and no criterion reads the difference | a deployment whose sessions end at the run's deadline while silent and where the grace of each counts, or a sandbox unit whose teardown needs the peer alive |
| A wake context repeated once on contention | a contended wake costs one grant and no spend | a contended wake seen in a deployment's records |
| A blank line passed over by the front | no rule asks for it, and the built front fails it | a placed program seen to print one |
| A response under an id that is not outstanding fails the turn | the front drops it | a program seen to answer twice |
| A session's call budget | the run's turn cap ends an overrun | a deployment's turn cap |
| A reader of a request head of the link's own, or a parser crate | the listener crate's reader is public, bounded and landed | a head form that reader refuses and a placed program sends |
| The runner's wire module in a place both crates share | test files of the runner crate use it, and a landed sentence on the frame would turn false | a second caller of the wire outside the runner crate and `peer/host.rs` |
| A fuzz target over the line reader, the frame reader and the document's check | no criterion asks for it | a defect found in one of the three readers of a program's bytes |
| The link refuses to run where its standard input or output is no pipe | no criterion reads it | a frame found on a terminal or in a file |
| A bound on the bytes the link drops behind a 413 | the run's deadline bounds it | a program seen to hold the listener with a body it never ends |
| The wired cases under an `acceptance::pN::` family, at that family's seeds | the process cases stand outside every `acceptance::pN::` family (ruling 3) | the triage agent's cases under `acceptance::p7::`, which cross the path |
| A time limit in the repository's nextest configuration | each case stands under a guard of its own | a case that blocks and names nothing |

### 2.16 What the increment is not, and what was published about it

The increment is deployed for no job and contains no real agent program. Section 2.14 lists each of its limits with the later increment that holds it.

**No real agent.** The program of every case is scripted, and the model port is the in-memory stand-in. So no run of this increment is a real agent in the sense of #72's blocking condition ("A real agent here is every run whose requests a model's output chooses, a native runner loop among them, wherever its worker is stepped."), and the increment meets no part of that condition for one. The first ticket that starts a session whose requests a model's output chooses stands under it; that is the ticket that wires the runner into the service.

**What #239 said this increment holds, and what reads otherwise here.** #239, under Out of Scope, opens a paragraph "The next increment: the child path of a wrapped agent program." and lists what it holds. Each item that reads otherwise here, with what this text does:

| #239's words | Here |
|---|---|
| "the front for the Agent Client Protocol on the schema crate's types" | the front is built, on shapes written in the workspace (KTD12) |
| "the program `tod link`, which stands inside the sandbox beside the agent program with one listener of one path, the status 413 for a body over the frame's bound and the provider's error documents" | built, with no sandbox: the link stands beside the program under the test variable |
| "a launch by task behind the child-process runner's duplicate check" | the launch function is built with a case as its caller; the runner's hook at a submit is the wiring ticket's |
| "the refused live launch, with the sandbox unit's properties and a start check of four namespace names" | the refused live launch is built at both words; the unit's properties and the start check are the sandbox adapter's increment's |
| "the rule that one refused call ends a session, with its two exceptions" | built with one exception, contention (KTD10) |
| "the shaping of a program's body and the maker of that stream" | the placed program's increment's |
| "That an agent program has no other way to a provider is the next increment's sandbox's." | the sandbox adapter's increment's (section 2.14) |

The decision file of T2 on the reply table names these rows, so a reader of #239 finds what moved.

## 3. What the code holds today (`EX`)

Each record is an implemented claim: a guarantee the code keeps at the commit named in the head, which this increment relies on, must not break or changes. Each names its function, the existing test that reads it and how the increment stands to it. Nothing was built and no test was run for this catalog, so every existing check is unaudited: a case is matched to its claim by its name and by the text of its assertions. "None found" is stated where no test reads a claim. Each claim is an `always` over the path it names; the faults and states it needs are those its named check constructs; its confidence is that of a reading with no run. `EX-R` is the child-process runner with its test support, `EX-K` the kernel's worker and leases with the core's run values, `EX-B` the package `tod`, `EX-L` the listener crate, `EX-D` the repository's documents and seals. Section 3.6 lists what the increment takes from #239, #241 and #242, which are open: those rows are published obligations and no implemented claim.

### 3.1 The child-process runner (`crates/tod-runner-child`)

**EX-R1. A launch runs its program with no shell, in a cleared environment with the launch's pairs alone** (`Launch::start`: the arguments, `env_clear`, the pairs; a name that is empty or holds `=` fails the start). *Existing check:* `a_launch_runs_its_program_with_no_shell`; `acceptance::p5::child_gets_the_allowlist_alone`. *The increment* relies on it: the test variable reaches a peer only where a case's launch names it. A bare program name is searched on a path, so a case names the built binary by its absolute path.

**EX-R2. A child gets two pipes, the null device as its error stream and no descriptor that the standard library opened;** a host descriptor that stands open with close-on-exec clear at a submit does reach it. *Existing check:* `acceptance::p5::child_gets_the_allowlist_alone`. *The increment* relies on it: under the runner the peer's error stream is discarded, so the peer's fixed line is read only where a case is the peer's host.

**EX-R3. `set_launch` changes the launch of later starts alone,** and a run that lives keeps its child (`ChildRunner::set_launch`, under the lock of the starts). *Existing check:* `acceptance::p5::fresh_session_finishes_after_a_peer_kill_at_every_site`; `conformance::runner::child_process`. *The increment* relies on it: the wired cases hand each launch to the runner this way.

**EX-R4. `submit` checks the id, starts the child and records the run in one critical section:** a free id starts one child, a repeat for its own task starts nothing, a repeat for another task is refused, and a failed start leaves the id free. *Existing check:* `a_repeated_submit_attempts_no_start`, `a_failed_start_binds_its_id_to_no_task`, `a_failed_start_leaves_the_id_free`. *The increment* must not break it: no line under the crate's `src` changes.

**EX-R5. `poll` returns at once, and hands a request over only when every accepted reply is written whole** (`Run::poll`). *Existing check:* `conformance::runner::child_process`; `acceptance::p5::peer_ignoring_stop_is_killed_and_reaped`. *The increment* relies on it: this pairs each reply with its request, so the peer's frames carry no id.

**EX-R6. The reader parks one whole request and reads no byte behind it until a poll takes it,** so a request that the child wrote whole is handed over even where the child died behind it; a `stop` drops a parked request (`Run::read`, `Run::record`). *Existing check:* the directed leg of `acceptance::p5::fresh_session_finishes_after_a_peer_kill_at_every_site`, where the child exits; no landed case kills at this point. *The increment* relies on it in the kill table's row on a whole `CommitStep` (section 2.11), which no case of this increment constructs.

**EX-R7. A run ends as one of three values, and the first stays:** the output's end between frames and a failed write of a reply as exited, a wire fault and a reply that does not encode as broken, `stop` as stopped. The output's end needs every holder of the pipe's writing end gone. *Existing check:* `acceptance::p5::truncated_frame_ends_the_run`, `acceptance::p5::frame_header_is_judged_before_the_body`. *The increment* relies on it: a peer that exits with no step ends its run, and case 11.1's judgment of the program's descriptors shows that the program holds no end of the run's pipe.

**EX-R8. The end sequence closes the child's input, waits the launch's grace, sends signal 9 and reaps the direct child alone.** The grace is 2 s where the launch sets none and 8,000 ms at most; the kill and the reap take up to 2,000 ms more; one attempt returns within 10,000 ms, on the thread of the port call that first observes the end (`Run::end`, `Run::finish`; `DEFAULT_GRACE`, `MAX_GRACE`, `REAP_BOUND`, `END_BOUND`). *Existing check:* `acceptance::p5::peer_ignoring_stop_is_killed_and_reaped`; the leg `stop_holds_the_whole_grace` of the case `a_failed_start_leaves_the_id_free`; `drop_honors_each_runs_grace`. *The increment* relies on it for requirement R19. The link and the program are the peer's descendants, so the runner signals neither.

**EX-R9. A reply accepted ahead of a `stop` is written first, and every other end drops a queued reply;** `answer` on an ended run is refused (`Run::answer`, `Run::write`). *Existing check:* `a_reply_the_writer_has_yet_to_take_reaches_the_child_behind_a_stop_alone`; `acceptance::p5::truncated_frame_ends_the_run`. *The increment* relies on it: the peer's state Finishing reads `Stepped` or its input's end and exits safely on both.

**EX-R10. A frame is five header bytes and a body, and the reader judges the header before it makes a buffer** (`wire::read_body`; a wrong kind and a length over the bound are refused from the header; no byte ahead of a frame is the input's end; `request_frame` and `read_reply` are public). *Existing check:* `the_bound_is_legal_and_one_over_it_is_refused`, `a_model_call_frame_has_its_pinned_bytes`, `acceptance::p5::frame_header_is_judged_before_the_body`. *The increment* relies on it: `peer/host.rs` speaks these two functions, and the link's frame reader follows the form of `read_body`.

**EX-R11. The greatest byte payload of a model request or answer on the wire is the frame bound less 4:** `MAX_FRAME_BODY_LEN` is 1,048,581, and a payload of 1,048,577 bytes encodes to a body at the bound. *Existing check:* `the_bound_is_legal_and_one_over_it_is_refused`; `acceptance::p5::model_authority_reply_fits_encoded_frame`. *The increment* relies on it for `BODY_MAX`.

**EX-R12. `Wired` is built by two constructors, and its method `renew` replaces the runner and the worker; each builds its own** (`Wired::new`, `over`, `renew`; the token map is private). *Existing check:* every landed wired case builds through them. *The increment* relies on it. It changes it only by the second arm of section 4.7: where the landed form of #242 does not build a case's runner and worker, T2 adds one constructor and changes no existing line.

**EX-R13. `Wired::pass` counts starts and names the claimed task, and `Wired::drive` paces by 1 ms under a progress guard of 20 s.** The guard is one assertion between passes; a step that parks or finishes is counted under the tally's `commit_step` and is no relayed pass. *Existing check:* none found for the guard itself; `acceptance::p5::unarmed_comparison_fails_at_a_lost_peer` holds that a drive names an end it did not expect. *The increment* relies on it: the wired cases step the worker with the landed drive.

**EX-R14. `World::expire` moves the store's clock to one millisecond past a task's lease expiry, and nothing moves it by wall time,** so no lease, rest or deadline passes by itself. Of the world's functions `expire` and `deliver` move the clock, and the cases of this increment call `expire` alone. *Existing check:* the landed sweep's `expire` behind each armed end; `acceptance::p5::unarmed_comparison_fails_at_a_lost_peer`. *The increment* relies on it in cases 11.2 and 11.3.

**EX-R15. `World::outcome()` keys a task's state and its goal event by the task's label,** beside entry ids and trace counts that differ between two worlds with a different count of runs. *Existing check:* `acceptance::p5::wrapped_peer_matches_bare_peer`. *The increment* relies on it: the kills compare the two keys and not the whole outcome.

**EX-R16. `Identity` names a process by its id and start time, and `kill9_self` is the one landed kill;** no landed function sends a signal to an `Identity`. *Existing check:* two unit cases of the runner's `child.rs`; the landed sweep for `kill9_self`. *The increment* relies on both; the signal by identity is new test code of T2, a read of `gone()` and then a kill by id.

**EX-R17. `launch_line`, `play` and `guarded` start a test binary as a peer under a role and bound a blocking call by 20 s.** The line that the landed `peer::launch` hands to `launch_line` keeps the shell's process id, gives the peer the run's pipe as descriptor 3 and sends the harness's text to the error stream; `launch_line` sets the support's two pairs, the seed and the role. *Existing check:* `acceptance::p5::child_gets_the_allowlist_alone`. *The increment* relies on it for the scripted program, the role of case 11.3 and the hang guard of the target `start`.

### 3.2 The kernel's worker, the leases and the core's run values

**EX-K1. A pass over a held run is quiet for an idle poll, relayed for a request and ended for an end** (`Worker::run`; `PassKind`). A poll that fails as unavailable keeps the run. *Existing check:* `acceptance::p5::lease_is_renewed_by_the_stores_clock`, `acceptance::p5::poll_and_claim_faults_keep_or_end_the_work`. *The increment* relies on it and must not break it: the quiet pass is the cause that criterion A15 reads, and this increment builds nothing for it.

**EX-K2. The relay answers a wake context and a step for the lease's task, and a refused step leaves the run going;** contention ahead of a dispatch reads `Busy` (`relay`, `commit`, `context`, `map`, which has no wildcard arm). *Existing check:* `acceptance::p5::relay_answers_a_refused_step_and_goes_on`, `acceptance::p5::wake_context_over_the_frame_bound_is_too_large`, `acceptance::p5::model_conflict_behind_the_input_commit_is_an_unknown_outcome`. No landed case answers a `CommitStep` with `Busy`. *The increment* relies on it for two of the peer's three requests and for case 10.4.

**EX-K3. A finishing step commits once under the lease's fence, and the worker ends the run as finished whatever `answer` returns:** the task `Done`, each event handled and `grants_since_step` at 0 in one commit that needs the task running (`plan_leased`; `Worker::run`). *Existing check:* `acceptance::p5::worker_walks_the_wake_path`, `acceptance::p5::settled_end_stands_when_its_answer_fails`; the sealed `invariant::i6::stale_fence_refused` and `invariant::i1::handled_mark_shares_transaction`. *The increment* relies on it: the peer's one step applies once at most.

**EX-K4. A run that ends with no step commits nothing and keeps its lease;** the pass calls the runner's `stop` once, and every end of a run reads as a lost peer but one: an `answer` that fails behind a relayed request reads as a failed answer (`Worker::pass`, `advance`). *Existing check:* `acceptance::p5::worker_walks_the_wake_path`; `acceptance::p5::unarmed_comparison_fails_at_a_lost_peer`. No landed case kills a child inside a relayed request. *The increment* relies on it in the table of the armed run's end (section 4.7).

**EX-K5. A lease runs out by the store's clock, and a fresh wake has a new submit id and a new run id** (`claim`; the term is 30,000 ms; a running task is claimable from its expiry plus 1 ms). *Existing check:* the sealed `invariant::i6::expiry_judged_by_store_clock` and `invariant::i6::two_workers_kill_one_other_finishes`. *The increment* relies on it for invariant T6 and for cases 11.2 and 11.3.

**EX-K6. A task at the restart bound rests and is never ended:** each grant raises `grants_since_step`, each committed step sets it to 0, and a claim at a count of 8 or above is refused through a rest that doubles from 300,000 ms to a ceiling (`resting`, `claim`, `rest_ms`). *Existing check:* the cases of `acceptance::claim_bound::`; `acceptance::p5::a_task_parked_by_eight_failed_wakes_runs_to_its_end_behind_the_rest`. *The increment* relies on it: a session that ends with no step repeats, the first eight times at the pace of the lease's expiry and then at the rest's pace.

**EX-K7. The turn cap and the deadline end a run from the worker's side:** a request numbered above the cap is not relayed, a refused one counts, and the deadline is judged at a pass's start by the store's clock (`Worker::run`, `advance`, `RunLimits`). *Existing check:* `acceptance::p5::turn_cap_ends_a_looping_run`, `acceptance::p5::deadline_ends_a_run_by_the_stores_clock`. *The increment* relies on it: a session that overruns ends by the cap, and the peer's four waits end by the deadline, which judges nothing while a pass is inside a relayed call.

**EX-K8. A run's request holds ten variants with `RowKeys` last, and the wire number is the declaration order;** a refusal holds no text, and no `ProviderCall` stands (`RunRequest`, `RunReply`, `RunRefusal`). *Existing check:* `row_keys_decode_to_themselves_and_stand_last`, `the_wire_bytes_stay_pinned`. *The increment* relies on it and changes no line of the core; #239 adds the eleventh variant.

**EX-K9. `InMemoryRunner::on_submit` runs its factory once for each new id, behind the duplicate check, with the lock released and with the submitted task.** *Existing check:* `a_stop_during_a_move_drops_the_move`. *The increment* must not break it: no file under a ports directory changes. The runner's hook of that name, which a later ticket builds (section 2.14), takes the submitted task as this one does, returns a launch, and differs in its lock and in what a failure leaves.

**EX-K10. The model stand-in's hook runs inside a sent call, on the caller's thread, with the stand-in's lock released,** behind the call's log entry and ahead of its answer (`InMemoryModelAccess::on_call`). *Existing check:* `acceptance::p5::model_authority_changes_during_call`. No landed hook kills a process. *The increment* relies on it for the kill inside a call. The hook runs on the worker's thread, where the runner also reaps, so a hook that waited for the killed peer's collection would wait for ever.

### 3.3 The package `tod`

**EX-B1. A command line is routed by its first word, and each word but `drill-holder` has its own usage text** (`cli::line`, `enum Line`). *Existing check:* the unit cases of `cli.rs`, `the_word_replace_spool_takes_one_root` among them. *The increment* changes it: one variant, one usage constant, one branch and one unit case for `link` (T1) and for `peer` (T2), each ahead of the fall-through.

**EX-B2. `main` has one arm for each variant and four exit statuses:** 0 ran, 1 failed, 2 usage, 3 held; the `match` has no wildcard arm. *Existing check:* cases that read a status from the built binary. *The increment* changes it by one arm a word; "the failed status" is 1.

**EX-B3. `main` holds the locks of both standard streams from its first line,** and the arm of `drill-holder` drops the output's lock before its callee writes there. *Existing check:* none found. *The increment* relies on it: each new arm drops its lock of the standard output ahead of the word's first write there, and each frame is flushed (section 2.5).

**EX-B4. The environment is read by a closed list of four reads in `main.rs`,** each counted once on one line (`READS`, `judged`, `the_sources_read_the_environment_by_the_closed_list_alone`, in `serve.rs` and in `serve_parts.rs`). *The increment* changes it: T1 adds the fifth row and moves three literals a file (section 2.12).

**EX-B5. No other line of the sources names a read of the environment;** `Command::env` and `env_clear` pass. *Existing check:* the case of EX-B4; `the_guard_reports_each_form_of_a_read_and_passes_the_rest`. *The increment* must not break it.

**EX-B6. `main.rs` is pinned as text at five places:** the letters `parent` four times, `held(` three times, `drill::seed(),` once, and two reads inside `fn leased(`. *Existing check:* four cases of `serve.rs` and one of `drill.rs`. *The increment* must not break it: a new arm, with its comments, holds none of the pinned texts.

**EX-B7. Five strings of the runner stand in one source file,** `descriptors.rs`, and `descriptors::` and `mod descriptors` in `lib.rs` alone (`no_command_names_an_item_of_the_child_process_runner`). *The increment* changes the first list to `["descriptors.rs", "peer/host.rs"]` in T2 and keeps the second.

**EX-B8. One call site of the worker's pass and of its take-in, and no read of the secret,** over the whole text of the sources. *Existing check:* `one_call_site_of_the_pass_and_one_of_the_take_in_stand_under_tod_src`, `the_sources_read_the_secret_nowhere`. *The increment* must not break it.

**EX-B9. `Hooked` stands in two files of the drill, and no source file holds `TOD_SEED`.** *Existing check:* `no_file_of_the_service_names_the_hooked_form`, `no_source_file_of_the_binary_reads_tod_seed`. *The increment* must not break it; the name of the test variable does not hold those letters.

**EX-B10. The service's entry takes no runner and no peer, and its fixed peer finishes a task by one step** of the form that the peer's finishing step has. *Existing check:* `the_entry_takes_no_runner_and_no_peer`, `the_fixed_peer_asks_for_the_context_then_commits_one_finishing_step`. *The increment* must not break it: no unit changes the entry.

**EX-B11. Module lines and the features they stand under:** `forward` under the binary's four features, `serve` under two, `drill::kill` (the home of `image`) under three; the one `cfg` of `runner-child` stands on `descriptors::child_runner`. *Existing check:* none found for the module lines. *The increment* changes it: three module lines with no `cfg`, and one more `cfg` of `runner-child`, in `peer/host.rs`.

**EX-B12. The manifest of `tod`:** seven default features without `runner-child`; ten test tables, of which `start` requires `runner-child` alone; `serde` and `serde_json` with default features off; dev-dependencies without `libc` and `postcard`. *Existing check:* the cases of EX-B13 and EX-B14. *The increment* changes it as section 2.12 states.

**EX-B13. No default build and no kept table reaches the runner, and `start` alone requires it;** one manifest line outside `[features]` holds the letters `tod-runner-child` (the four cases of `features.rs`). *The increment* must not break it.

**EX-B14. Other readers of the manifest, and the measure:** no backslash and no multi-line string in the manifest; the bench tables equal the six measures; the bench `cost_per_accepted_report` prints the budget of `lib.rs`. *Existing check:* `each_measure_has_a_bench_target`, `the_manifest_check_reads_both_quote_characters` and `budget_lines_match_decision_12` of `lib.rs`. *The increment* must not break it.

**EX-B15. The lock file lists a package's dev-dependencies in its entry** and holds `libc` and `postcard` as packages. *Existing check:* every build of the gate uses `--locked`. *The increment* changes two lines in T2 and no byte in T1.

**EX-B16. `start.rs` and the gate's second command:** a landed file of 67 lines that compiles on Linux alone, mounts no module and holds two cases; its role acts on any value of `TOD_START_ROLE`. *Existing check:* `a_descriptor_open_across_exec_refuses_the_runner`. *The increment* changes it in T2: module lines, a role under another variable, the table's features and the guide's sentence (sections 2.12, 2.13); the two landed cases keep their lines.

**EX-B17. `SINK_FLAGS` holds the no-follow and no-block flags for Linux on five architectures and nothing on every other target,** visible inside the module `serve` alone. *Existing check:* none found for the value; the case of EX-B18 reads its effect. *The increment* changes its visibility to the crate in T1 and keeps its value.

**EX-B18. `last_word` opens with the flags, judges the opened file and reads through a bound;** a link, a directory and a FIFO give nothing and do not block. *Existing check:* `the_status_reads_the_health_file_beside_its_data_directory`. *The increment* relies on it as the pattern of the result file's open and judgment (section 2.5).

**EX-B19. `drill::kill::image` names the running image,** `/proc/self/exe` on Linux, in a module under three features. *Existing check:* `the_holder_is_the_running_image_whatever_stands_at_the_binarys_path`. *The increment* relies on it: the peer starts the link from this image, by this function under a `cfg` that holds its features or by a copy of its form.

**EX-B20. `load::made` makes one private directory of mode 0700 by a create that fails where the name stands, and judges it.** It is a private function under features. *Existing check:* two cases of `crates/tod/tests/load.rs`. *The increment* relies on it as a pattern alone: `session::launch` holds its own create of that form.

**EX-B21. `render` builds fixed lines and escapes foreign text.** *Existing check:* its unit cases. *The increment* relies on it as the pattern for fixed text; the link and the peer write no foreign text and need no escape.

**EX-B22. The guard of a child process in the cases of `tod`** ends a child that runs past 60 s or whose pipe passes 64 KiB (`Child` of the service's test support). *Existing check:* none found that plants a hang. *The increment* relies on it in cases 7.1, 7.3, 7.4 and 7.6; a case that reads frames holds its pipe itself, and the cases of the target `start` stand under the runner's `guarded`.

**EX-B23. `serde` and `serde_json` as `tod` builds them:** no feature beyond `derive` and `alloc`, the parser's default depth, and a landed strict reader that refuses an unknown member, a repeated member and a body that is no single object. *Existing check:* the rows of refused bodies in `crates/tod/tests/endpoints.rs`; none found for the depth. *The increment* relies on it for the front's lines and for the document's derived reader, and adds no feature.

### 3.4 The listener crate (`crates/tod-listener-https`)

**EX-L1. `read_head` holds two bounds and leaves the body in the reader:** 16,384 bytes and 64 header lines; a head past either, a head that does not parse and a stream that ends inside it each read a named refusal that holds no byte. *Existing check:* cases of `ls_3_head_bounds_and_framing`, `a_head_of_16_kib_parses_and_one_byte_more_is_long` and `sixty_four_headers_parse_and_sixty_five_are_many` among them. *The increment* relies on it, and writes no case of its own for the head's bounds.

**EX-L2. `framing` judges the target and the length, and reads an absent length as 0:** a transfer coding, a repeated length and a length of another form or over 64 bits each read a named refusal; it does not judge the method. *Existing check:* `each_framing_fault_reads_its_fault_and_a_framed_head_its_length`. *The increment* relies on it: it sets the border between the link's 400 and 413 (section 2.4).

**EX-L3. The listener crate's own cases pin its sources:** four files, no read of the environment, no `cfg`, and a head's headers read by three names alone. *Existing check:* `the_listeners_sources_read_no_environment_branch_on_no_feature_or_test_and_print_nothing`, `the_sources_read_a_heads_headers_by_three_names_alone`. *The increment* must not break it: T1 reuses public items and changes no byte under that crate's `src`.

**EX-L4. One bind call, and one file that names a binding type, in the workspace's sources** (`ls_1_one_bind_site::one_bind_call_stands_in_the_workspaces_sources`, two whole-list equalities in a directory's listing order). *The increment* changes both lists in T1 (sections 2.5, 2.12), with a decision file that quotes the four landed sentences on one bind site and the three later places that keep the last of them (section 2.13).

**EX-L5. No wildcard address and no certificate verifier in the workspace's sources,** by 13 spellings and four names. *Existing check:* `no_wildcard_address_stands_in_the_workspaces_sources_outside_the_model_lanes_refusal`, `the_workspace_implements_no_certificate_verifier_and_names_no_danger_item`; the second reads test files too. *The increment* must not break it: the link's bind names the loopback address, and no new file, a test file among them, holds one of the texts.

### 3.5 The repository's documents and seals

**EX-D1. The form of a decision file, and the list of areas:** a name of a ticket number and a slug, three fixed first lines, an area that the list of `docs/decisions/README.md` holds; `Sessions` is none of the 22 areas. *Existing check:* `decision_files_keep_their_form` and the other cases of `crates/tod/tests/decisions.rs`. *The increment* changes the list by one line, in the commit of T1's first file of that area. The walk reads `docs/decisions` alone, so it does not read this file.

**EX-D2. The sealed files and the sealed cases** stand at the digests of the specification's Verification Strategy and under the names of section 5.1. *Existing check:* none in the repository; the digests are compared outside it. *The increment* must not break them: no ticket changes a file of `tod-core`.

**EX-D3. The landed sentences that this text quotes stand at the commit named in the head,** word for word, with each line end read as one space: the two sentences of the entries numbered 83, the passages of the two entries numbered 220, the sentences of the entries 217, 71, 381, 216 and 84 that sections 2.13 and 2.14 name. *Existing check:* none; a reading of documents. *The increment* relies on them, and landed files keep their bytes.

**EX-D4. Languages, and the rule on Python:** no file of the tree is a Python file, and `languages.toml` names six kinds and no entry. *Existing check:* `the_tree_holds_no_python_file`. *The increment* must not break it: every new file ends in `.rs` or `.md`, and the scripted program's shell line stands inside a Rust text.

### 3.6 What the increment takes from #239, #241 and #242, which are open

No row is an implemented claim, and none was read in code. At the commit named in the head the code holds what the last column says.

| What this text uses | The published sentence | At the commit |
|---|---|---|
| The peer sends `ProviderCall` | #239: "`RunRequest::ProviderCall(Vec<u8>)` stands last in the enum, as variant 10 behind #84's `RowKeys`, with `RequestKind::ProviderCall`." | ten variants (EX-K8) |
| `Busy` at a provider call means that the call was not sent | #239: "`Contended` reads `Refused(Busy)`" and "No path behind the send settles at nothing or answers `Contended`." | `map` reads contention ahead of a dispatch as `Busy` for the landed verbs (EX-K2); no provider arm |
| The wired cases build the worker with `with_provider` | #242: "`Worker::with_provider` stands beside `Worker::with_model`" | `Worker::with_model` alone |
| The stand-in's `forwards()` holds the bodies, and its hook runs inside a provider call | #241: "the stand-in gains a second log, `forwards()`"; #239: "its landed controls serve both methods" | `calls()` and the hook for `call` alone (EX-K10) |
| `BODY_MAX` is the greatest payload of a `ProviderCall` | #239: "The greatest body is the frame's bound less 4, which is 1,048,577 bytes" | the same figure for `ModelCall` and `Model` (EX-R11) |
| The kill table's row on the worker's process inside a call | #239's criterion A7, on a kill ahead of each commit of a call | the lease's expiry and the fresh ids (EX-K5) |
| The runner's test world is changed by #241 and #242 ahead of T2, and a provider policy reaches its worker | #241: "every implementor of the port defines `forward`, which has no default body"; #242 names the world's file among its files and says "The wired world implements `Drop`, so a provider policy reaches it through `Wired::over` and `Wired::renew`, which set the model policy today." | the world's helpers match ten request kinds with no wildcard arm |

## 4. The cases of each unit and the proposed obligations

**Rules for every case.** "Wrong build" names a build that turns the case red; the probe of a ticket plants one of each row, of its own choice, and every one of cases 7.1, 7.6, 8.4 and 10.8, and reports the case each turns red; a planted build that turns no case red is a finding, and the ticket's own mutation stage draws on the rest. "Waits" names how the case waits; "no wait" means the case calls a function and reads its return. A case waits on an event (a frame, a pipe's end, a child's end, a file) and on no sleep that a verdict rests on; the pace of the landed drive (section 4.7) decides none. No case reads a wall clock, none asserts a time, and none passes by a sleep's length. The repository's nextest configuration sets no time limit, so every read of a pipe or a socket and every child stands under a hang guard: `Child` of the service's test support (60 s) for a child process, `guarded` of the runner's test support (20 s) in the test target `start`, and in the default run a guard of the case file's own (a helper thread and a bounded receive). A case writes at most 4,096 bytes ahead of its reader, since a new pipe may hold one page; a larger write runs on a helper thread. No case stands under an `acceptance::pN::` path (ruling 3).

### 4.1 U5, the protocol's front (ticket T1)

One module runs one prompt of the Agent Client Protocol over two streams and yields the turn's end as one of six values. Requirements: R12. Decisions: KTD12, KTD20, KTD21. Criterion: A9. The unit changes no manifest and no lock file. The cases run in process, over the machine or the turn, with byte slices and a `Vec<u8>` writer, in `crates/tod/tests/link_acp.rs` and as unit cases of the line reader, in the default run.

| # | Case | Wrong build | Waits |
|---|---|---|---|
| 5.1 | One turn with each answer. The program writes eight lines: the results of `initialize` (protocol version 1) and `session/new` (session id `s1`); a `session/request_permission` under id 7 with the options `once` (`allow_once`), `always` (`allow_always`) and `reject` (`reject_once`); one under id 8 with `once` and `always` alone; `fs/read_text_file` under the number id 9; `terminal/create` under the text id `t1`; a `session/request_permission` under id 10 whose params hold a session id and no options; and the prompt's result `end_turn`. The working place is `/work` and the prompt is `Read the bundle and say what failed.`. The eight lines the front wrote equal, byte for byte, the eight lines that the specification prints; the expected `initialize` line is built from `CARGO_PKG_VERSION`. The end is `end_turn` | `initialize` advertises the terminal capability; the prompt is split in two blocks or loses a byte; an answer's members stand in another order or its id changes its type | no wait |
| 5.2 | The prompt's response carries each stop reason, 5 of 5: the end is that reason. A sixth word: failed | a reason, or an unknown one, reads as `end_turn` | no wait |
| 5.3 | Lines the front drops, 4 of 4, each ahead of the real response, with exactly three lines written and the end `end_turn`: a `session/update` inside the prompt; one between `session/new` and its response; an `auth/status_update` behind `initialize`; a response under id 99 that says `max_tokens` | an update outside a prompt fails the turn; an unknown notification fails the turn; a response under any id is taken | no wait |
| 5.4 | A permission request, 4 rows, answered under the request's id: with a `reject_once` option, that option's id; with `reject_always` as the one rejecting kind, that id; with allowing options alone, the outcome `cancelled`; out of its form (one request: no options list, or an option whose `optionId` is no text, such as a number), the error `-32602`, and the turn goes on | the first option is selected; an allowing option is taken; a request out of its form is answered with a selection | no wait |
| 5.5 | `fs/read_text_file` under a number id and `terminal/create` under a text id each get the error `-32601` under the same id in the same JSON type, and the turn goes on | the request is left unanswered; the id changes its type | no wait |
| 5.6 | The line reader, 4 rows, each over a finite source through a reader that counts the bytes it handed out: a line of `LINE_MAX` bytes is taken; one of `LINE_MAX` + 1 fails; a source of twice the bound with no line feed fails with at most `LINE_MAX` + 1 bytes taken from its buffered reader; a last line with no line feed at the source's end fails | the bound is compared with `>=` or never; the reader buffers to the line feed first; a cut last line is handed over | no wait |
| 5.7 | Turns that fail, 11 of 11. Each failing line stands ahead of the real response to the open request, and no further line is written: a line of plain text; a blank line; an array; an object with no `method` and no `id`; an error response to each of the three requests; protocol version 2; a `session/new` result with no session id; a prompt result with no stop reason; the stream's end inside the prompt. One row passes: a result with members of a later release | a line that is no JSON is dropped; a response with no `result` moves the front on; the version is not judged; an absent stop reason reads as `end_turn`; an unknown member is refused; the stream's end is passed over | no wait |

Checks of the unit: `cargo nextest run --workspace` passes with the new cases; `cmp` shows `Cargo.lock` unchanged against the base; the landed source checks of `crates/tod/tests/serve.rs` pass unchanged; `cargo machete` and the layer check pass.

### 4.2 U6, the link's frames and listener (ticket T1)

One bounded provider request of the program becomes one frame, and one frame from the peer becomes the program's answer in the provider's form. Requirements: R11, R13. Decision: KTD14. Cases 6.1 and 6.2 are unit cases of the codec over byte slices. Cases 6.3 and 6.5 to 6.7 run the listener function in process over `127.0.0.1:0` and two pipes that the case holds, under the case file's own guard, in `crates/tod/tests/link.rs`. That function is the listener's accept loop together with the reader of answer frames and the place for one answer; what the reader does at its input's end is given to it, and a case gives it a return. Every case reads from a loopback port the system chose, reads an answer's status code and each header by its name and value, and compares an answer's body whole.

| # | Case | Wrong build | Waits |
|---|---|---|---|
| 6.1 | Frame bounds by kind, 15 rows. Read: call 1 and `BODY_MAX` bytes; end 1 and `DOCUMENT_MAX` + 1; answer 0 and `BODY_MAX`. Refused: call 0 and `BODY_MAX` + 1; end 0 and `DOCUMENT_MAX` + 2; answer `BODY_MAX` + 1; an unknown kind byte; a cut header; a cut body; kind `answer` on the reader of the link's output. Each refused length stands in a header with no body byte behind it and reads as out of its bound, not as cut | the body is read ahead of the bound's check; one bound serves every kind; off by one | no wait |
| 6.2 | The end frame's first byte, 7 rows: each of the six ends writes and reads as itself; a seventh value is refused | a stop reason shares its byte with `end_turn` | no wait |
| 6.3 | `POST /messages` with 100 body bytes and an `x-api-key` header: the one call frame equals the body. The answer frame of 32 bytes reads as status 200, `content-type: application/json`, `content-length: 32`, `connection: close`, those bytes, then the connection's end | a header is framed; a body byte is lost; the length is wrong; the connection stays open | a frame; a socket's end |
| 6.5 | No frame and status 400 with the `invalid_request_error` document, byte for byte, 5 of 5: `GET /messages`; `POST /other`; no `content-length`; `transfer-encoding: chunked`; a head that does not parse. Behind each row a good request's frame is the first frame the case reads | any path or method is admitted; a request with no length makes a frame; a refusal of the reused reader ends the link; the document is built from a supplied byte | a frame |
| 6.6 | The body's bound, 2 rows. A stated length of `BODY_MAX` gives one frame of that length. A stated length of `BODY_MAX` + 1, head alone: status 413 with the `request_too_large` document and the end of the link's write side; a helper thread then writes all the stated bytes and every write succeeds; the next good request's frame is the next frame | off by one; the bound is judged behind the body's read, so a frame is made; the link closes at once behind the 413, so the body's write fails | a socket's end; a frame |
| 6.7 | A client closes ahead of its answer. The case writes the answer "one", a second client posts, the case reads its frame and writes "two": the second client reads "two" | a late answer is written to the next connection | a frame; a socket's end |

Row 6.6 reads the answer first and writes the body second: in that order the wrong build is red every time. Two rules of this unit are review lines, since no row can see an allocation: no reader makes a buffer of a stated length ahead of its judgment (the frame reader at each end, the body's read), and the stated length is judged on the wide type.

### 4.3 U7, the link's program (ticket T1)

`tod link` starts the program with nothing of the host's, runs one prompt with it, serves it one address, and hands over one result at the turn's end. Requirements: R10, R12, R14, R19, R20. Decisions: KTD12, KTD13, KTD14, KTD16. Criteria: A5, A9. Cases 7.1, 7.3, 7.4 and 7.6 run `tod link` as the built binary, under the child guard of the service's test support, which `tests/link.rs` mounts, and the case holds its two pipes; in 7.1, 7.3 and 7.4 the case sets the test variable to `1` on the link. Case 7.2 calls the function that reads the result file, in `tests/link.rs`; case 7.5 is the word's unit case in `cli.rs`.

**The scripted program** (`crates/tod/tests/link/agent.rs`, mounted by `tests/link.rs` and again by T2's `tests/start.rs`) is the test binary run again by role. Its words are `/bin/sh -c` with a line that moves the protocol's stream to a high descriptor, sends the test harness's own text to the error stream and execs the test binary, in the form of the line that the landed `peer::launch` of the runner's test support hands to `launch_line` (`exec "$0" "$@" 3>&1 1>&2`); the role writes its protocol lines to descriptor 3. So the role finds descriptor 0 and descriptor 3 as the two fresh pipes that the link made for the program (section 2.5) and descriptors 1 and 2 as the null device, and its environment holds, beside the configured pairs, up to four names that the shell adds (`PWD`, `OLDPWD`, `SHLVL`, `_`), as the landed case `acceptance::p5::child_gets_the_allowlist_alone` admits them. The role's name is one of the configured pairs. The script (the bodies, the expected answer to each, the document and the turn's end) is given by the program's words. Where one of its words names a FIFO, it opens the FIFO for writing as its first act and holds it, so the case reads that FIFO's end when the program is gone; the case opens the reading end with a blocking open on a guarded helper thread and reads the end only behind that open's return. Before its first post the program writes a file `report` into its working place: its environment, its arguments, its working directory, the `cwd` and the prompt's text it was sent, and the descriptors it found open at its start with each one's target. T2 adds two entries, the process id and start time of the program's parent and of that parent's parent, which case 11.2 reads; the program reads them from `/proc/<pid>/stat` by a few lines of its own, since `tests/link.rs` mounts no file of the runner's support. The program checks each answer against its script and exits at an answer that differs, as at a failed post; it writes its result file ahead of its answer to the prompt, exits at its input's end, and writes no other file but a byte to its FIFO where a row says so. The report's reader and the judgment of its descriptors stand in `link/agent.rs`, so the cases of both tickets use them.

| # | Case | Wrong build | Waits |
|---|---|---|---|
| 7.1 | A program that posts three bodies, writes `{"act":"quiet"}` and ends `end_turn`. The frames are three call frames equal to the three bodies, then one end frame with `end_turn` and the document's bytes. `report` shows: the environment's names are those of the configured pairs and a subset of the shell's four, and each configured pair holds its value, with the port in the one value; the test variable and a second variable that the case set on the link are absent; a word holds the port; the working directory and the `cwd` are the working place; the prompt's text equals `prompt.md`; descriptors 0 and 3 are pipes (the two fresh pipes that the link made for the program) and descriptors 1 and 2 are the null device (the link's dropped error stream), and every other descriptor is one the case's own process held open across exec before the start, the FIFO, or the one that the listing of the program's descriptors opens, so none is a socket and no further pipe stands. While the case holds the answer to call frame 1, a connection to `127.0.0.2` at that port is refused | the environment is not cleared; `{port}` is not replaced, or is replaced by another number; the prompt is cut; a protocol line reaches a frame; an answer's byte changes; the link binds every address; the listener's socket or a frame pipe of the link reaches the program | a frame; a pipe's end |
| 7.2 | The result file by the function that reads it, 5 rows over a scratch directory, under the guard: `DOCUMENT_MAX` bytes are taken; `DOCUMENT_MAX` + 1 bytes, a symbolic link to a valid file, a directory and a FIFO with no writer give no document | no bound or off by one; a link is followed; a directory's read ends the link; the open blocks on a FIFO | the guard |
| 7.3 | A program that writes a valid document, then a line of plain text, then hangs and reads neither its input nor a socket, so that a kill alone ends it: the end frame is one byte, failed; the program's FIFO reads its end; the link exits | the result is read behind a failure; the link leaves the program behind a failed turn | a frame; the FIFO's end; the child's end |
| 7.4 | The end from outside, 2 of 2. The program posted and waits for its answer, and the case read the call frame. The program opened a connection, stated a length, sent no body and wrote one byte to its FIFO. In each row the case closes the link's input: the FIFO reads its end and the link exits | the link ignores its input's end while it waits for a frame; the input's end waits behind a blocked read on the program's socket | the FIFO's end; the child's end |
| 7.5 | The word `link`, by `cli::line`: the good line parses into the session directory, the working place, the pairs and the program's words; a line with no `--`, with no program, with a program that is no absolute path, or with a pair that holds no `=` reads the word's own usage text | a word behind `--` is read as a pair; a bare program name is searched on a path | no wait |
| 7.6 | `tod link` with no test variable, 2 of 2: the variable absent; the variable set to `0`. The words name a scripted program and a good session directory. The link's output ends with no frame, its standard error holds the fixed line, its exit status is the failed one, and the working place holds no `report` | the link binds and starts the program with no variable; a variable at another value turns the bypass on | a pipe's end; the child's end |

Row 7.1's probe of `127.0.0.2` needs a loopback that holds `127.0.0.0/8`, which Linux gives by default. Case 7.2 observes the bound and not the bounded read, so the read through `DOCUMENT_MAX` and one byte more is a review line.

### 4.3.1 The proposed obligations of ticket T1

Each record is a proposed obligation: its authority, its check (the cases above, with the semantics of the check), its smallest falsifier (the wrong build that turns the named case red), what the case must construct where it needs a fault or a state, and what no case observes. The case's row is the record's witness. "Always" means over every run the named rows construct. The records `FR`, `LF` and `LP` go to ticket T1 and the rest to T2; those under criterion A5 and invariant T4 are probed first.

**The front and its line reader (`FR`, U5)**

**FR-1. Three requests, in order, byte for byte.** In one turn the front writes exactly three requests, under the ids 0, 1 and 2, each one line in the member order `jsonrpc`, `id`, `method`, `params`, with every byte fixed but three escaped values (R12; KTD12; A9). *Check:* case 5.1, lines 1 to 3; always. *Falsifier:* `initialize` advertises the terminal capability. *Not observed:* the escaping of a quote, a backslash or a control character in the three values, since the case's values need none.

**FR-2. A line is sorted by its members alone.** Each line is exactly one of: a request, a notification, the awaited response, a response that is not awaited, or no message, which fails the turn (KTD12; section 2.2). *Check:* cases 5.3, 5.5 and 5.7 (an array; an object with no `method` and no `id`); always. *Falsifier:* an object with no `method` and no `id` is dropped. *Not observed:* a request under an id of another JSON type, an `id` of `null`, and a `method` that is no text; that a line is parsed once.

**FR-3. One request is open, and a response under another id is dropped** (KTD12). *Check:* case 5.3, the response under id 99 that says `max_tokens`; always. *Falsifier:* a response under any id is taken. *Needs:* a response under an id that is not open, while a request is open. *Not observed:* an error response under another id; a second response under an id already answered.

**FR-4. Every notification is dropped in every phase,** with no line written (R12; ruling 6; KTD12). *Check:* case 5.3, its three notifications; always. *Falsifier:* an update outside a prompt fails the turn. *Needs:* a notification in each of the three phases. *Not observed:* any update's shape; that its params are unread.

**FR-5. A permission request in its form is answered with a rejecting option or `cancelled`,** under the request's own id: the first option of kind `reject_once`, else the first of kind `reject_always`, else `cancelled` (R12; rulings 6, 9; KTD12). *Check:* case 5.4, rows 1 to 3, and lines 4 and 5 of case 5.1; always. *Falsifier:* the first option is selected. *Not observed:* `reject_once` chosen over an earlier `reject_always`; an empty list.

**FR-6. A permission request out of its form gets the error `-32602`,** and the turn goes on (KTD12). *Check:* case 5.4, row 4, and line 8 of case 5.1; always. *Falsifier:* a request out of its form is answered with a selection. *Not observed:* params that are a list, `null` or absent.

**FR-7. Every other request gets the error `-32601` under its own id, in the id's own JSON type** (R12; ruling 6; KTD12). *Check:* case 5.5, and lines 6 and 7 of case 5.1; always. *Falsifier:* the id changes its type.

**FR-8. The turn's end is one of six values** (R12; ruling 9; KTD12). *Check:* case 5.2; always. *Falsifier:* an unknown reason reads as `end_turn`. *Not observed:* each stop reason through the built binary; the end is one type from the front to the frame, and cases 5.2 and 6.2 hold its six values.

**FR-9. A line that is no message, and the stream's end, fail the turn with no further line written** (KTD12). *Check:* case 5.7, its rows of plain text, a blank line, an array, an object with neither member, and the stream's end; always. *Falsifier:* a line that is no JSON is dropped. *Needs:* the stream's end inside the prompt. *Not observed:* a value nested deeper than the parser's limit; a failed write, which no case can tell from the stream's end.

**FR-10. The awaited response must be a result with its member:** `protocolVersion` equal to 1, a `sessionId`, a `stopReason`. An error response, another version or an absent member fails the turn; unknown members are passed over (KTD12). *Check:* case 5.7, its six failing rows of this kind and its passing row; always. *Falsifier:* the version is not judged. *Not observed:* a required member of another JSON type; a response that holds `result` and `error` both, so the judgment of the member `error` is a review line.

**FR-11. The line reader stops at the bound:** at most `LINE_MAX` + 1 bytes of one line are taken from the buffered reader it is given, and a line is handed out only where its last byte is the line feed (ruling 8; KTD12). *Check:* case 5.6; always. *Falsifier:* the bound is compared with `>=`. *Needs:* a source with no line feed; a source that ends inside a line. *Not observed:* the bytes read from the pipe under the buffered reader, which may be one buffer more.

**The link's frames and listener (`LF`, U6)**

**LF-1. A frame is five header bytes and a body inside its kind's bound,** judged before a buffer is made; there are three kinds and a reader takes only the kinds its direction carries (rulings 8, 9; KTD16; section 2.3). *Check:* case 6.1; always. *Falsifier:* the body is read ahead of the bound's check, so a header alone reads as cut. *Needs:* a header alone; a cut header; a cut body. *Not observed:* that no buffer is made for a refused length (a review).

**LF-2. The end frame's first byte is one of six distinct values** (ruling 9; KTD16). *Check:* case 6.2; always. *Falsifier:* a stop reason shares its byte with `end_turn`.

**LF-3. An admitted request becomes one call frame equal to its body, and no header byte is framed** (R11; rulings 10, 11; KTD14; invariants T2, T4). *Check:* cases 6.3, 6.6 (row 1) and 7.1; always. *Falsifier:* a header is framed. *Not observed:* that the link reads no byte of a body (a review).

**LF-4. An answer frame is status 200 with the whole bytes, then the close;** the link's statuses are 200, 400 and 413 and no other (ruling 1; KTD14). *Check:* cases 6.3 and 7.1; always. *Falsifier:* the connection stays open behind the answer. *Not observed:* that no other status is ever written (a review); an answer of 0 bytes and one of `BODY_MAX` bytes through the listener; case 6.1 holds both at the codec.

**LF-5. Every other request gets 400 with one constant document and no frame, and the listener goes on** (R11, R13; ruling 1; KTD13, KTD14). *Check:* case 6.5; always. *Falsifier:* a request with no length makes a frame. *Needs:* a head the reader refuses. *Not observed:* a head over `HEAD_BYTES`, more than `HEADERS` lines, a repeated or malformed length through the link's port; the listener crate's landed cases hold the reader (EX-L1, EX-L2).

**LF-6. A `POST /messages` with a stated length over `BODY_MAX` gets 413 on the head alone,** with no frame (R11, R13; rulings 1, 8; KTD14). *Check:* case 6.6, both rows; always. *Falsifier:* the bound is judged behind the body's read. *Needs:* a head whose body is withheld. *Not observed:* which status a request reads that is refused for two reasons, for which section 2.4 states the order; that no byte of the body is kept.

**LF-7. An answer with a body unread is read by the program with no reset** (KTD14). *Check:* case 6.6, row 2, where the helper's write of every stated byte succeeds; always. *Falsifier:* the link closes at once behind the 413. *Needs:* a body written after the answer was read. *Not observed:* the same behind a 400 with a body; a ceiling on the bytes dropped.

**LF-8. One request at a time, and an answer reaches its own connection alone** (R11; KTD14). *Check:* case 6.7; always, over its row. *Falsifier:* a late answer is written to the next connection. *Needs:* a client that closes ahead of its answer. *Not observed:* that no second call frame is written while a call is outstanding (a review reads the one accept loop).

**The link's program (`LP`, U7)**

**LP-1. Without the test variable the link binds nothing and starts nothing,** writes its fixed line and exits failed, ahead of every other act of the word (R20; ruling 4; KTD13, KTD14; A5). *Check:* case 7.6; always. *Falsifier:* a variable at another value turns the bypass on. *Needs:* the variable absent; the variable at `0`. *Not observed:* that nothing was bound, since the case knows no port (a review reads that the judgment stands ahead of the bind).

**LP-2. The program's environment is the configured pairs alone,** with the port in place of `{port}`; its working directory is the working place, and each word that holds `{port}` holds the port (R10; W7; ruling 11; A5; invariant T4). *Check:* case 7.1, by the program's report, which admits beside the pairs the names that the scripted program's own shell adds; always. *Falsifier:* the environment is not cleared. *Needs:* a second variable set on the link. *Not observed:* that no pair holds a credential (stated only).

**LP-3. The program gets two pipes and nothing else of the link's:** its standard input and output are pipes, its standard error is the null device, and neither the listener's socket nor a frame pipe reaches it (R10; KTD13; invariants T4, T8). *Check:* case 7.1, by the report, read behind the scripted program's shell line as that row states; always. *Falsifier:* the listener's socket reaches the program.

**LP-4. The listener binds `127.0.0.1` alone, at a port the system chooses** (R10; ruling 11; KTD14). *Check:* case 7.1, the refused connection to `127.0.0.2`; always. *Falsifier:* the link binds every address. *Needs:* a held answer, so the listener stands while the probe runs. *Not observed:* that the caller is the program (no caller check is built); that the port is the system's choice (a review reads port 0).

**LP-5. The word `link` and its usage text** (KTD13; section 2.5). *Check:* case 7.5; always. *Falsifier:* a bare program name is searched on a path.

**LP-6. One prompt through the built link:** the `cwd` sent is the working place and the prompt's text is the file's; no protocol line reaches a frame (R12; KTD12; A9). *Check:* case 7.1; always. *Falsifier:* the prompt is cut. *Not observed:* a `prompt.md` that is absent or no UTF-8, a failed bind and a program that does not start, the three failures ahead of the turn; that the listener serves in every phase of the turn.

**LP-7. The end by the turn: the program is ended, then one end frame** (R14; KTD16; section 2.5). *Check:* cases 7.1 and 7.3; always, each wait under its guard. *Falsifier:* the link leaves the program behind a failed turn. *Needs:* a program that hangs behind its failure and holds a FIFO's writing end. *Not observed:* the order of the steps beyond what case 7.3 shows (a review); that the program's descendants ended.

**LP-8. The result file is one regular file of 1 to `DOCUMENT_MAX` bytes, with no link followed,** and behind a failed turn none is read (R14; ruling 8; KTD16). *Check:* cases 7.2 and 7.3; always. *Falsifier:* a link is followed. *Needs:* a symbolic link; a directory; a FIFO with no writer; a file one byte over the bound. *Not observed:* no file and an empty file, which give an end frame with no document; the bounded read itself (a review).

**LP-9. The end from outside: the input's end kills the program and ends the link,** with no frame written and no wait behind a blocked thread (R19; R13; KTD10, KTD18). *Check:* case 7.4, both rows; always, each wait under its guard. *Falsifier:* the input's end waits behind a blocked read on the program's socket. *Needs:* the input's end while a call waits for its answer; the input's end while the listener is blocked in a body's read. *Not observed:* that the kill, and not the link's exit alone, ended the program, since the scripted program exits on a failed post; that no frame and no answer to the program is written at this end (a review reads that S writes nothing); the input's end ahead of the answer to `initialize`; a frame fault on the link's input; that the program's handle stands ahead of the first read of the input.

**LP-10. Frames on the link's output are whole, and none follows the end frame** (section 2.5). *Check:* no case: a build that releases the output's lock early differs by timing alone. A review reads the lock; case 7.1 shows the order for one program. *Falsifier:* the turn's end releases the lock ahead of its exit, and a post that arrives then is framed behind the end frame.

**LP-11. T1 adds no dependency of a build, and the front, the turn's end and the frames compile under no feature** (KTD12, KTD14, KTD20, KTD21). *Check:* on the ticket's head, `cmp` of the lock file against the base; the landed cases of `features.rs` unchanged; the landed source checks with one more row of `READS` and one more row in each list of the bind-site case, which counts the link's bind at 1; `cargo machete`, `cargo deny check` and the layer check; always. *Falsifier:* the schema crate joins the manifest. *Not observed:* that the front, the turn's end and the frames compile with a feature off, since no named check builds without the default features.

**LP-12. Each ticket's decision files** stand in its commits, in the form the repository's test `decisions` judges, with the contents of section 2.13. *Check:* the test `decisions`; a review reads the content. *Falsifier:* a file out of the README's form.

### 4.4 U8, the launch by task and the session directory (ticket T2)

Host code builds each task's launch, and a session starts with a directory that holds what host code wrote for that task alone. Requirement: R15. Decision: KTD15. Criterion: A5. The cases call `session::launch` in `crates/tod/tests/session.rs`, in the default run.

| # | Case | Wrong build | Waits |
|---|---|---|---|
| 8.4 | `session::launch` for two task ids with a prompt of `PROMPT_MAX` bytes: each `<sessions' root>/<32 hex>/` has mode 0700 and holds `prompt.md` of the exact bytes; each `<working root>/<32 hex>/` has mode 0700 and is empty; the words equal, whole: `peer`, the session directory, the working place, each configured pair as `<name>=<value>`, `--` and the program's words; no word holds the test variable's name, and the launch returns no pair of an environment | mode 0755; the prompt is cut; the path does not follow the task; the launch passes the test variable | no wait |
| 8.5 | Both directories held files (an old prompt, a second file, an old `result.json`): behind the launch the session directory holds `prompt.md` alone and the working place is empty | the old directory is kept | no wait |
| 8.6 | A symbolic link at the task's path under the working root: it is removed as a link, and its target keeps its files | the removal follows a link | no wait |
| 8.7 | Refused launches, 3 of 3: a prompt of `PROMPT_MAX` + 1 bytes; a prompt with a byte that is not UTF-8; a working root that is no UTF-8. Each row stands on roots that exist, with a directory of the task under each. The launch refuses, and a directory that stood keeps its files | no bound or off by one; the directories are remade ahead of the checks; a root that is no UTF-8 reaches a session, whose turn then fails behind `initialize` | no wait |

Checks of the unit: `cargo nextest run -p tod` passes; the layer check passes; `git diff` against the base shows no line under `crates/tod-runner-child/src`.

### 4.5 U9, the result document's check (ticket T2)

One function turns a turn's end and a document's bytes into the checked act or a named refusal. Requirement: R18. Decision: KTD16. Criterion: A4. Unit cases of `check` in `crates/tod/src/peer/document.rs`; each compares the refusal's variant exactly.

| # | Case | Wrong build | Waits |
|---|---|---|---|
| 9.1 | Taken behind `end_turn`, 2 of 2: `{"act":"quiet"}`; the same with JSON white space around and inside | the bytes are compared with the literal | no wait |
| 9.2 | `Turn`, 5 of 5: the valid bytes behind `max_tokens`, `max_turn_requests`, `refusal`, `cancelled` and failed | that end is admitted | no wait |
| 9.3 | `Form`, 6 of 6: no bytes; `["quiet"]`; two objects; `{"act":"new","act":"quiet"}`; `{"act":"quiet","v":1}`; `{}` | a reader takes an array by position; the first of two values is read; the last of two members is kept; a member outside the form is admitted; an absent act takes a default | no wait |
| 9.4 | `Act`, 2 of 2: `unknown`; `Quiet` | any act is admitted; the act is matched without regard to case | no wait |

### 4.6 U10, the peer's loop and endings (ticket T2)

`tod peer` runs one session of its task: it relays the program's provider calls, decides the session's end, and ends the task from a checked document alone. Requirements: R16 to R20. Decisions: KTD10, KTD13, KTD18, KTD21. Criteria: A4, A5, A6. It uses #242 for `RunRequest::ProviderCall`. Cases 10.1 to 10.5 and 10.7 run the loop in process, in `crates/tod/tests/start/peer_loop.rs`: the case plays the host and the link in turn on guarded pipe reads, and a scripted hosting records its start and its end. Every request sent, every frame written to the link, and the hosting's start and end go into one log in call order. Each entry is appended on the loop's thread, at the call: the case's host side appends a request inside its send, the writer that the scripted hosting hands the loop appends each frame, and the hosting appends its start and its end. So the log's order is the loop's and no thread of the case decides it.

| # | Case | Wrong build | Waits |
|---|---|---|---|
| 10.1 | The host answers `WakeContext` with pending events e1 and e2; the link writes three call frames and an end frame (`end_turn`, `{"act":"quiet"}`); the host answers `Model` three times, then `Stepped`. The log equals, whole: `WakeContext`; hosting started; `ProviderCall(b1)`; answer 1; `ProviderCall(b2)`; answer 2; `ProviderCall(b3)`; answer 3; hosting ended; `CommitStep(Step::new([e1, e2], no wait, no effect, Finish))` | the step is sent while the child runs; a body or an answer changes a byte; a session starts ahead of the wake context's reply; the step handles no event; a further request is sent | a frame |
| 10.2 | The reply to the first `ProviderCall`, 9 rows, with a second frame of the link already written: a call frame, but in the `Denied` row. `Busy`, then `Model`: two `ProviderCall`s of one body, one answer frame, nothing written between; the peer then sends the waiting frame's `ProviderCall`, and the case ends the row by closing its host side. `Busy`, `Busy`: hosting ended, nothing written to the link, no further request. `Recover(Compact)`, `Recover(BackOff)`, `Recover(Retry)`, `Denied`, `Invalid`, `OutcomeUnknown`: hosting ended, nothing written to the link, no request for the waiting frame; in the `Denied` row the waiting frame is an end frame with `end_turn` and a valid document. The host's input ends inside the call: hosting ended, nothing written to the link | `Busy` ends the session, or is repeated without a bound; the session goes on behind `Recover(Compact)`; a back-off or a retry is waited out; the peer goes on behind `Invalid` as the worker does; `OutcomeUnknown` is repeated; a frame is written to the link behind a refusal; a waiting end frame finishes the task behind a refused call; the input's end reads as an answer | a frame; a pipe's end |
| 10.3 | No result, 2 of 2: an end frame "failed" with a valid document; the link's output ends with no end frame behind one answered call. Hosting ended, and no request follows the last reply | the check's refusal is passed over and the step is sent; the loop waits for ever on a link that ended | a pipe's end |
| 10.4 | The peer's own requests, 2 of 2. `WakeContext` answered `TooLarge`: the hosting never starts and no request follows. `CommitStep` answered `Busy`, then `Stepped`: the same step is sent twice | `Busy` at the step ends the session, so a finished session's calls are paid again; a session starts with no context | a frame; a pipe's end |
| 10.5 | The link's word out of its form, 3 of 3: a call frame whose header states `BODY_MAX` + 1 bytes, with a good call frame behind it; one byte behind an end frame with `end_turn` and a valid document, with the output held open behind the byte; an end frame (`end_turn`, a valid document), then 70,000 bytes that a helper thread writes. The scripted hosting's end joins the helper thread, as a link exits only once its write returned, and the case runs the loop under the guard. Hosting ended, no request follows, and the helper's write returns | a frame the codec refuses is skipped; bytes behind the end frame are passed over and the task finishes; the peer keeps the reading end open and waits for the exit, so the writer and the peer block for good | a pipe's end |
| 10.7 | An answer to a link that has left: the link writes one call frame of 10 bytes, then an end frame (`end_turn`, `{"act":"quiet"}`), and closes both its ends; the host answers `Model` of 70,000 bytes. The requests are `WakeContext`, `ProviderCall` of the 10 bytes and `CommitStep`, with the hosting's end ahead of the step | a failed write of the answer ends the session, so the task's end rests on timing | a pipe's end |
| 10.8 | `tod peer` as the built binary, the case as the host, 2 of 2: a cleared environment; the variable set to the empty text. The words name a scripted program and a good session directory. The one request is `WakeContext`; behind its reply the standard error holds the fixed line, the output ends with no further frame, and the exit status is the failed one | the peer hosts a child with no test variable; a variable that is set but empty turns the bypass on | a frame; a pipe's end; the child's end |
| 10.9 | The word `peer`, by `cli::line`, as the word's unit case in `cli.rs`: its good line and its usage text, as case 7.5 | a word behind `--` is read as a pair | no wait |

Checks of the unit: the gate's command for `start` passes; the landed cases of `crates/tod/tests/features.rs` pass unchanged.

### 4.7 U11, the wired cases (ticket T2)

One task runs from its wake to its end through the worker, the relay, the kernel, the child-process runner, `tod peer`, `tod link` and a scripted program, against the model stand-in, and a kill of the host's side ends in a finished task. Requirements: R15 to R19. Decisions: KTD15, KTD23. Criteria: A4, A5, A7, A9. It uses #242 for the relay's provider arm and `Worker::with_provider`, and through it #241 for the stand-in's `forwards()` log and `ProviderPolicy`. The cases stand in `crates/tod/tests/start/wired.rs`.

**The mount.** `start.rs` mounts the scripted program's file `link/agent.rs`, and `world.rs` and `peer.rs` of the runner's test support by path, at its root, since `world.rs` reads `crate::peer`. The two mount lines bring five files: `world.rs` mounts the kernel's test script itself, and `peer.rs` mounts `identity.rs` and `silence.rs` itself, so the cases reach `Identity` through `peer` and no file is mounted twice. The mount lines of `world.rs` and of `link/agent.rs` each carry an allowance of dead code, since most of the world and the FIFO part of the program are unused there and neither file carries one of its own. `libc` and `postcard` join the dev-dependencies of `tod` for that support; the lock file holds both already. T2 runs `cargo machete` and says how each dev-dependency passes it.

**The world.** A case's world holds a child-process runner built with `ChildRunner::new` and a worker under the provider policy (`with_provider`). Where the landed form of #242 lets a case build both through the world's landed constructors (a world that carries a provider policy to its worker, and the world's public runner, on which the case sets each launch), T2 changes no line of `crates/tod-runner-child/tests/support/world.rs`. Where it does not, T2 adds one constructor over a runner and a worker that the case built and changes no existing line: the constructor fills the world's private token map as the landed `Wired::over` does and carries its own allowance of dead code, and a case over it does not call `Wired::renew`. The ticket settles which arm holds at its base and says so in its description.

**How a case runs.** A case does not build the runner through `descriptors::child_runner`, since the test harness's process holds a descriptor with close-on-exec clear, which that check refuses. Ahead of each pass that submits a run for the task, the case calls `session::launch`, wraps its words in a `Launch` of the built binary, named by its absolute path, with the test variable as its one pair, and sets it with the landed `ChildRunner::set_launch`. The program is U7's, with no FIFO word. Its three bodies b1 to b3 have three lengths, and the worker's policy holds the limit 64, as the cases of #239 fix it. The case takes each expected answer of the script from a second stand-in of the world's seed, with the policy's model and limit; between its first post and the answer to its last post it writes no file, so the fresh launch's removal behind a kill meets no writer. The case steps the worker with the landed `Wired::drive`: its pace of 1 ms decides no verdict, and its guard turns red a world in which 20 s pass with no pass but idle and quiet ones. The guard is judged between passes and bounds no pass that blocks, so a hook makes no call that blocks.

**How each kill is made (KTD23).** This method stands in the module doc of `start/wired.rs` and in T2's description; no decision file is owed for it (section 2.13). A kill is a signal 9 at a named commit boundary, with the worker and the stores alive. Each kill names its process by process id and start time (the landed `Identity` of the runner's test support) and signals only where both still hold.

- *Inside a call.* The model stand-in's hook, armed for the k-th sent call and for one shot, reads the process id and start time of the peer or of the link from the program's `report`, sends signal 9 where both still hold, counts itself and returns. It waits for nothing, since the runner reaps the peer from the worker's own thread. The hook runs on the worker's thread inside the sent call: the call's hold and request entry are committed, and its terminal entry and settle follow behind the kill.
- *Between the end frame and the step.* The first session's launch names the test binary under a role, by the landed launch line of the runner's test support: the role holds the run's pipe as descriptor 3 and the harness's own text goes to the error stream, since one byte on the run's pipe that is no frame ends the run as broken. The role's variable is the support's own, read by the landed `peer::play`, and the role is a host part: it opens descriptor 3 and its standard input itself, builds the host side with the public function of `peer/host.rs`, and runs the library's loop with a scripted hosting. That hosting writes three call frames and an end frame (`end_turn`, a valid document), and its end kills its own process with the landed `kill9_self`, so the process dies behind the child's end and ahead of the step's write every time. The second launch is the real peer, which the case sets ahead of the pass that submits the fresh run.

The case moves the store's clock once, with `World::expire`, behind the armed run's end.

| # | Case | Wrong build | Waits |
|---|---|---|---|
| 11.1 | One task, a program of three bodies and a valid document. The task is `Done`, its goal event `Handled`, one run started. The stand-in's `forwards()` holds the three bodies in order with the policy's model and limit. The trace holds three `request` entries that rebuild the bodies and three `output` entries. The scope's settled spend equals the three costs, and no hold stands. `report` shows the program's descriptors as case 7.1 judges them | `peer/host.rs` frames a request the runner refuses; the peer or the link passes the run's pipe on; the launch's words name a directory the peer cannot read; one call frame's body is sent twice or changes a byte on the road | the landed drive |
| 11.2 | A kill inside a call, 2 of 2: the peer in call 2; the link in call 1. Behind the lease's expiry by the store's clock a fresh session finishes the task. The hook's count is 1. Both rows stand by criterion A7 | the launch keeps the dead session's directories, so its create fails and no fresh session starts (case 8.5 fails it too); the peer waits for ever on a dead link (case 10.3 fails it too) | the landed drive |
| 11.3 | The peer killed between the end frame and its step; a fresh session finishes the task. The armed run ended with no step and two runs started | the step is sent ahead of the child's end, so the dead session's step stands | the landed drive |

**The records each kill compares with the unkilled run's.** The unkilled run is a world of the same seed that plays 11.1's script. Its bodies b1 to b3 are constants, so each answer's cost c1 to c3 is a constant; S is their sum.

Equal to the unkilled run's, in all three kills: the task's state `Done` and its goal event `Handled`, read as the two keys `<label> task` and `<label> event goal` of the world's `outcome()`; the entries of the run that finished, by kind, payload bytes and cost; and one committed step in the whole world, read as the world's tally of `commit_step` at 1 (a step that finishes ends its pass as `Ended(Finished)` and is no relayed pass). The world's `outcome()` is not compared whole, since it holds entry ids and trace counts that differ by design.

| Record | The peer killed in call 2 | The link killed in call 1 | The peer killed ahead of its step |
|---|---|---|---|
| Trace entries under the dead run's id, of the kinds `request`, `output` and `fault` | 2 `request` that rebuild b1 and b2, 2 `output`, no `fault` | 1 `request` that rebuilds b1, 1 `output`, no `fault` | 3 `request`, 3 `output`, no `fault` |
| The scope's settled spend | S + c1 + c2 | S + c1 | 2 S |
| The scope's holds | none | none | none |
| The stand-in's `forwards()` | b1, b2, b1, b2, b3 | b1, b1, b2, b3 | b1, b2, b3 twice |
| Runs started | 2 | 2 | 2 |
| The armed run's end | `AnswerFailed` behind 2 relayed requests, or `PeerGone` behind 3; the case admits both by name, since the runner's reader thread, which records the output's end, races the worker's own thread at its `answer` | `PeerGone` behind 2 relayed requests | `PeerGone` behind 4 relayed requests |

Each run also holds the one `checkpoint` entry of its start, at cost 0, so the trace of case 11.1 holds one `checkpoint`, three `request` and three `output` entries. "Relayed requests" counts the passes that the worker reports as relayed; "the armed run" is the run whose session the case kills. In every arm the sum of the costs of the task's trace entries equals the scope's settled spend. At the pass that ends the armed run, before the case moves the clock, the task is not `Done`, its `grants_since_step` is 1 and its goal event is pending. At the world's end `grants_since_step` is 0.

Checks of the unit: the gate's command for `start` passes; the simulation's seed run passes; the count of cases under `acceptance::p7::` in the workspace is 0.

### 4.7.1 The proposed obligations of ticket T2

The records have the form of section 4.3.1.

**The launch by task and the session directory (`SD`, U8)**

**SD-1. The launch makes two directories for the task and returns the peer's words with no pair:** the session directory holds `prompt.md` alone, the working place is empty, each has mode 0700 (R15, R20; KTD13, KTD15). *Check:* case 8.4; always. *Falsifier:* mode 0755. *Not observed:* that host code alone writes into the session directory during a session (a review reads that the peer and the link open nothing there for writing); the create that fails where the name stands.

**SD-2. A launch remakes what stood for the task,** so a second session reads no file of a first (R15; KTD15; invariant T6). *Check:* case 8.5; always. *Falsifier:* the old directory is kept. *Needs:* files of an earlier session at both paths. *Not observed:* a program of a dead session that still runs and writes into the remade working place (stated only; the sandbox unit holds it).

**SD-3. A symbolic link at the task's path is removed as a link,** and an absent path counts as removed (KTD15). *Check:* case 8.6; always. *Falsifier:* the removal follows a link. *Not observed:* a regular file at the task's path; a failed removal or create as the launch's error.

**SD-4. A refused launch makes nothing:** a prompt over `PROMPT_MAX`, a prompt that is no UTF-8 and a working root that is no UTF-8 are refused with nothing removed and nothing made (R15; KTD15). *Check:* case 8.7; always. *Falsifier:* the directories are remade ahead of the checks.

**SD-5. A case is the launch's one caller, and it reaches the runner by `set_launch`;** `session.rs` names no item of the runner crate, and no command of the binary calls the launch (R15; KTD15). *Check:* cases 11.1 to 11.3 run by this road; the landed source check turns red where `session.rs` names the runner; `git diff` shows no line under the runner crate's `src`. *Falsifier:* `session.rs` builds a `Launch`. *Not observed:* that no source file calls the launch (a review searches the sources).

**The result document's check (`RD`, U9)**

**RD-1. One function turns a turn's end and a document's bytes into the act or one named refusal,** judged in the order `Turn`, `Form`, `Act`; it holds no bound and opens no path (R18; KTD16). *Check:* case 9.1; case 10.1 commits the step from the frame's bytes alone; always. *Falsifier:* the bytes are compared with the literal. *Not observed:* the order of the refusals, which has no reader in this increment; that the function opens no path (a review).

**RD-2. Any end but `end_turn` refuses as `Turn`,** whatever the bytes (R18; KTD16; A4). *Check:* case 9.2; always. *Falsifier:* that end is admitted.

**RD-3. Bytes out of the form refuse as `Form`** (R18; KTD16; invariant T3). *Check:* case 9.3; always. *Falsifier:* a member outside the form is admitted. *Not observed:* bytes that are no UTF-8 and an `act` that is no text; a review reads the derived reader.

**RD-4. The one admitted act is `quiet`, matched with regard to case** (R18; ruling 7; invariants T3, I7). *Check:* case 9.4; always. *Falsifier:* any act is admitted. *Not observed:* whether `quiet` was the right claim for the task, which a later increment judges.

**The peer's loop (`PL`, U10)**

**PL-1. Three kinds of request, one at a time, in the order of case 10.1:** `WakeContext`, one `ProviderCall` for each call frame, then the one fixed `CommitStep` that handles the wake context's pending events (R16, R18; KTD10, KTD18; rows 1, 2, 5, 6, 7, 11, 12). *Check:* case 10.1, the whole log in order; always. *Falsifier:* the step handles no event. *Not observed:* a build that reads ahead of its one frame (a review reads the loop's one read a state).

**PL-2. No child stands before the wake context, and no other reply starts one;** every other event of Start and AwaitContext exits with no step, no child and no repeat (KTD10, KTD18; row 2, the first closing rule). *Check:* case 10.4, row 1; case 10.1, the log's order; always. *Falsifier:* a session starts with no context. *Not observed:* `Busy` at the wake, a wire fault, the input's end and a failed start in these states; one arm takes them.

**PL-3. A body and an answer cross the peer whole** (R16; KTD13; invariants T2, I7; rows 5, 7). *Check:* cases 10.1 and 11.1; always. *Falsifier:* a body or an answer changes a byte. *Not observed:* that the peer reads no byte of a body (a review); a body of `BODY_MAX` bytes through `peer/host.rs`, whose figure rests on EX-R11 and on #239's published sentence.

**PL-4. The peer takes one frame at a time, bounded by its kind and in its order;** a frame out of its form or order ends the child plainly with no step (R16; KTD13; the second closing rule). *Check:* case 10.5; always. *Falsifier:* bytes behind the end frame are passed over and the task finishes. *Needs:* a header alone over its bound; one byte behind an end frame, with the output held open; a writer blocked on a full pipe. *Not observed:* an unknown kind, a cut frame and an unknown end byte through the loop; cases 6.1 and 6.2 hold the reader.

**PL-5. The child is ended ahead of the peer's exit, in one of two forms and with no signal, and a `CommitStep` is sent only behind the child's end** (R19; KTD18; rows 6, 9, 11). *Check:* cases 10.1 and 10.7, where the hosting's end stands ahead of the step; case 10.5, row 3, where the helper's write returns; case 11.3; always. *Falsifier:* the peer keeps the reading end open and waits for the exit. *Not observed:* that the link ended the program (cases 7.3 and 7.4 hold the link's two ends); that no signal is sent (a review).

**PL-6. `Busy` at a call repeats that call once, with the same body and nothing written to the link** (R17; KTD10; rows 8, 9). *Check:* case 10.2, rows 1 and 2; always. *Falsifier:* `Busy` is repeated without a bound. *Needs:* a `Busy` reply, once and twice. *Not observed:* that a call answered `Busy` was not sent, which #239 and #242 publish and this increment reads in no case.

**PL-7. Any other refusal of a call ends the session, and nothing that waits is served,** an end frame with a valid document included (R13, R17; KTD10; A4, A6; rows 9, 10). *Check:* case 10.2, rows 3 to 8; always. *Falsifier:* a waiting end frame finishes the task behind a refused call. *Needs:* a refused call with a second frame already written. *Not observed:* `WrongTask`, `TooLarge`, `Quiet` and `Recover(Stop)` as a call's reply; the same arm takes them.

**PL-8. The host's end, where the peer reads it, ends the child and the peer** (R19; KTD18; the closing rules). *Check:* case 10.2, row 9; always. *Falsifier:* the input's end reads as an answer. *Not observed:* the input's end in AwaitContext and in Finishing, a wire fault, a reply out of place and a failed write of a request, which the three closing rules state and no case constructs.

**PL-9. No result, no step:** an end frame that fails the check, or an output that ends with no end frame, ends the child and sends no `CommitStep` (R18; KTD18; A4; row 11). *Check:* case 10.3; always. *Falsifier:* the check's refusal is passed over and the step is sent. *Not observed:* `Form` and `Act` through the loop; RD-3 and RD-4 hold the function.

**PL-10. A failed write of an answer changes nothing:** the peer reads the link next, and the waiting frame decides (KTD18; row 7). *Check:* case 10.7; always. *Falsifier:* a failed write of the answer ends the session. *Needs:* a link that left.

**PL-11. `Busy` at the step repeats the same step once, and Finishing repeats nothing else** (R17; KTD10, KTD18; row 13, the third closing rule). *Check:* case 10.4, row 2; always. *Falsifier:* `Busy` at the step ends the session. *Not observed:* `Busy` twice, another refusal, `OutcomeUnknown` and the input's end at the step.

**PL-12. Without the test variable the peer hosts nothing:** it asks the wake context, writes its fixed line behind the reply, sends no further request and exits failed (R20; KTD13; A5; row 3). *Check:* case 10.8; always. *Falsifier:* a variable that is set but empty turns the bypass on. *Needs:* a cleared environment; the variable at the empty text. *Not observed:* that no link process started; the output's end and the exit stand for it.

**PL-13. The hosting is a parameter of the loop, and the real one is a direct child with one pair** (KTD13, KTD21; invariants T4, T8). *Check:* case 11.1 reaches the real start (sometimes); cases 10.1 to 10.7 run the loop over a scripted hosting. *Falsifier:* the link is started with no pair, so it frames nothing and the task of case 11.1 does not end. *Not observed:* that the link's environment holds one pair and no more (a review reads the start).

**PL-14. The word `peer`, and the one file that names the runner's wire under the feature** (KTD21; R20). *Check:* case 10.9; the landed source check with its expected list at exactly `["descriptors.rs", "peer/host.rs"]`; the landed cases of `features.rs` unchanged; always. *Falsifier:* a second file names the runner crate. *Not observed:* the refusal of `peer` in a build without the feature, which no case runs (a review reads the twin in `peer/host.rs`).

Two stated limits of the loop are no obligations and hold no record. The peer owns no timer, and its four waits end from outside (sections 2.7, 2.10): the runner's landed cases hold its grace and its signal 9 (EX-R8), and case 7.4 holds that the link ends the program at its input's end. The worker ends a run behind an answer that carries a refusal, and the session then commits no step (section 2.7).

**The wired path and the kills (`WP`, U11)**

**WP-1. One session takes one task from its wake to `Done`,** through every process, with one run started (R15 to R19; A4, A9; invariant I1). *Check:* case 11.1; always. *Falsifier:* `peer/host.rs` frames a request the runner refuses.

**WP-2. Each body reaches the provider once, by `ProviderCall`, and is paid once:** one forward with the policy's model and limit, one `request` and one `output` entry, the settle, and no hold (R16; KTD10; invariants T1, T3, T4, I11). *Check:* case 11.1, and the equality of the trace's costs and the settled spend in every column of the kill table; always. *Falsifier:* one call frame's body is sent twice. *Not observed:* the cap itself, which cannot be reached in the wired world and is #239's published criterion.

**WP-3. The run's pipe stays with the peer** (KTD13; A5; invariants T4, T8). *Check:* case 11.1, the program's descriptors by its report; always. *Falsifier:* the peer or the link passes the run's pipe on. *Not observed:* that the program reaches no provider by another road (stated only).

**WP-4. The peer killed inside call 2** leaves calls 1 and 2 recorded and paid once each, no hold and no step, and a fresh session finishes the task (KTD23; R19; A7; invariants T1, T6). *Check:* case 11.2, row 1, with the first column of the kill table; always. The row stands by criterion A7: behind the kill no code of the dead peer runs. *Falsifier:* the launch keeps the dead session's directories, so its create fails and no fresh session starts. *Needs:* a kill inside a call, by the stand-in's hook.

**WP-5. The link killed inside call 1** leaves call 1 recorded and paid once; the peer meets the dead link, ends with no step, and a fresh session finishes the task (KTD23; R19; A7). *Check:* case 11.2, row 2, with the second column; always. *Falsifier:* the peer waits for ever on a dead link, which PL-9 shares.

**WP-6. The peer killed between the end frame and its step** leaves three calls paid and no step; the fresh session pays three more and finishes the task (KTD18, KTD23; A7). *Check:* case 11.3, with the third column; always. *Falsifier:* the step is sent ahead of the child's end, so the dead session's step stands. *Needs:* a scripted hosting whose end kills its own process.

**WP-7. No step stands behind a dead session, and the store's clock alone lets the fresh one in** (KTD18; A7; invariants T6, I6). *Check:* cases 11.2 and 11.3: at the pass that ends the armed run the task is not `Done`, `grants_since_step` is 1 and the goal event is pending; the case moves the clock once; at the end `grants_since_step` is 0 and the world's tally of `commit_step` is 1; always. *Falsifier:* the dead session's step stands, which WP-6 shares. *Needs:* the lease's expiry by the store's clock.

**WP-8. A kill is a signal 9 at a named point, to a process named by process id and start time** (KTD23). *Check:* case 11.2, the hook's count of 1; case 11.3, the armed run's end with no step; sometimes: the kill fired once in this history. *Falsifier:* none of a build; the record states the cases' own method. *Not observed:* the refusal of a reused process id; the kill points of section 2.11.

**WP-9. The wired cases stand in the test target `start`, on the landed drive and the landed world,** under no `acceptance::pN::` path, with no existing line of the world's file changed (rulings 3, 9; KTD20; section 4.7). *Check:* the gate's command for `start`; the count of cases under `acceptance::p7::` is 0; `git diff` shows no changed and no removed line in the world's file, and no line at all where the first arm of section 4.7 holds; `cargo machete` passes; always. *Falsifier:* an existing line of the world's file changes. *Not observed:* criterion A15.

## 5. Maps and what the catalog leaves open

### 5.1 Each requirement, invariant, decision and criterion with its records and cases

| Rule | Records | Cases |
|---|---|---|
| R10 | LP-2, LP-3, LP-4, LF-3 | 7.1, 6.3; that the host hands no credential by another road is stated only |
| R11 | LF-1, LF-3, LF-5, LF-6, LF-8 | 6.1, 6.3, 6.5, 6.6, 6.7, 7.1 |
| R12 | FR-1 to FR-10, LF-2, LP-6 | 5.1 to 5.5, 5.7, 6.2, 7.1 |
| R13 | LF-5, LF-6, LF-7; LP-9 and PL-7 for a host refusal | 6.5, 6.6; 7.4, 10.2 |
| R14 | LP-7, LP-8, LF-2 | 7.1, 7.2, 7.3 |
| R15 | SD-1 to SD-5 | 8.4 to 8.7, 11.1 |
| R16 | PL-1, PL-3, PL-4, WP-2 | 10.1, 10.5, 11.1 |
| R17 | PL-6, PL-7, PL-11 | 10.2, 10.4 |
| R18 | RD-1 to RD-4, PL-1, PL-9 | 9.1 to 9.4, 10.1, 10.3 |
| R19 | PL-5, PL-8, LP-9, WP-4, WP-5, WP-6 | 10.1, 10.2 (row 9), 10.5, 10.7, 7.4, 11.2, 11.3 |
| R20 | LP-1, PL-12, PL-14, SD-1 | 7.6, 10.8, 8.4 |
| R27 | none in this increment | none; a later ticket (section 2.14) |
| R28 | none; a builder's rule | the checks of the specification's Verification Strategy |
| KTD10 | PL-6, PL-7, PL-11 | 10.2, 10.4 |
| KTD12 | FR-1 to FR-11, LP-11, LP-12 | 5.1 to 5.7 |
| KTD13 | LP-1, LP-2, LP-3, PL-12, PL-13 | 7.1, 7.6, 10.8, 11.1 |
| KTD14 | LF-3 to LF-8, LP-1, LP-4 | 6.3, 6.5 to 6.7, 7.1, 7.6 |
| KTD15 | SD-1 to SD-5 | 8.4 to 8.7 |
| KTD16 | LP-7, LP-8, LF-1, LF-2, RD-1 to RD-4 | 7.2, 7.3, 6.1, 6.2, 9.1 to 9.4 |
| KTD17 | none; requirement R20 holds until the unit stands | none |
| KTD18 | PL-1, PL-5, PL-8 to PL-11 | 10.1, 10.2 (row 9), 10.3, 10.4 (row 2), 10.5, 10.7 |
| KTD20, KTD21 | LP-11, PL-14, WP-9 | the checks named in those records; 10.9 |
| KTD22, A15 | none in this increment | none; a later ticket (section 2.14) |
| KTD23 | WP-4 to WP-8 | 11.2, 11.3 |
| A4 | RD-1 to RD-4, PL-1, PL-4, PL-5, PL-7, PL-9, PL-10, WP-1 | 9.1 to 9.4, 10.1, 10.2 (the `Denied` row), 10.3, 10.5, 10.7, 11.1 |
| A5 | LP-1, LP-2, LP-3, SD-1, PL-12, PL-13, WP-3 | 7.1, 7.6, 8.4, 10.8, 11.1 |
| A6 | PL-2, PL-6, PL-7, PL-11 | 10.2, 10.4 |
| A7 | WP-4 to WP-8 | 11.2, 11.3 |
| A9 | FR-1, LP-6, WP-1 | 5.1, 7.1, 11.1 |
| A16, A17 | LP-11, LP-12, PL-14, WP-9 | the checks of the specification's Verification Strategy |
| Constants alone in errors | LF-5 and LF-6 for the two documents; LP-1 and PL-12 for the two fixed lines | 6.5, 6.6, 7.6, 10.8; no case reads another error line |

**The invariants, with the sealed cases that stand for the kernel's part.** A landed case named in the last column is unaudited, and what #239 and #242 publish has not landed. The sealed files are `crates/tod-core/tests/invariants.rs` and `crates/tod-core/tests/integrity_i7_i8.rs`; the test file of invariant 11 is `crates/tod-core/tests/trace_path_i11.rs`. No ticket changes a byte of the three.

| Invariant | Records of this increment | Held beside them by |
|---|---|---|
| Invariant T1 | WP-2, WP-4 to WP-6, PL-6, PL-7 | #239's criteria on the cap and on a kill at each commit of a call |
| Invariant T2 | LF-3, PL-3 | the landed decision that the kernel parses no byte a run supplied |
| Invariant T3 | RD-1 to RD-4, PL-1, WP-2 | #242's relay arm, which hands the policy's model and limit |
| Invariant T4 | LP-1 to LP-4, LF-3, PL-12, PL-13, WP-2, WP-3 | later, the sandbox unit's controls |
| Invariant T6 | SD-2, WP-4 to WP-7 | |
| Invariant T8 | LP-3, WP-3 | |
| I1, an event is marked handled in the commit that continues it | PL-1, WP-1 | `invariant::i1::handled_mark_shares_transaction` |
| I6, one holder of a lease, a fenced commit, a killed worker's task finished by another | WP-7 | `invariant::i6::two_workers_kill_one_other_finishes`, `invariant::i6::stale_fence_refused`, `invariant::i6::expiry_judged_by_store_clock` |
| I7, planted text is data and a task's authority stays as its owner set it | RD-4, PL-1, PL-3 | `integrity::i7::planted_send_of_private_data_is_refused`, `integrity::i7::goal_change_request_changes_no_scope` |
| I11, every receipt walks to the event that started its task | WP-2 | `every_new_receipt_and_error_walks_to_the_event_that_started_its_task` |

### 5.2 Each fault or state with the records that need it

| Fault or state | Records | The case that constructs it |
|---|---|---|
| A line at `LINE_MAX` and one byte over; a source of twice the bound with no line feed; a cut last line | FR-11 | 5.6 |
| The stream's end inside the prompt; an error response; another version; a result with its member absent | FR-9, FR-10 | 5.7 |
| A response under an id that is not open; a notification in each phase | FR-3, FR-4 | 5.3 |
| A permission request out of its form | FR-6 | 5.4 (row 4), 5.1 |
| A header at each bound and one past it; a cut header; a cut body; an unknown kind | LF-1 | 6.1 |
| A head the reader refuses; a transfer coding; an absent length; another method; another target | LF-5 | 6.5 |
| A body unread behind a 413, written after the answer was read | LF-6, LF-7 | 6.6 (row 2) |
| A client that closes ahead of its answer | LF-8 | 6.7 |
| The test variable absent, at `0`, at the empty text | LP-1, PL-12 | 7.6, 10.8 |
| A second variable set on the link; an answer held while a second address is probed | LP-2, LP-4 | 7.1 |
| A FIFO whose writing end the program holds; a program that fails its turn with a valid document in place, then hangs | LP-7, LP-8, LP-9 | 7.3, 7.4 |
| The link's input's end while a call waits for its answer, and while the listener is blocked in a body's read | LP-9 | 7.4 |
| A result file at `DOCUMENT_MAX` and one byte over; a symbolic link; a directory; a FIFO with no writer | LP-8 | 7.2 |
| Old files, a link at the task's path, a standing directory under a refused launch | SD-2, SD-3, SD-4 | 8.5, 8.6, 8.7 |
| A `Busy` reply, once and twice | PL-6, PL-11 | 10.2 (rows 1, 2), 10.4 (row 2) |
| A refused call with a waiting end frame | PL-7 | 10.2 (the `Denied` row) |
| The host's input's end inside a call | PL-8 | 10.2 (row 9) |
| A refused wake context | PL-2 | 10.4 (row 1) |
| A failed turn with a valid document; an output that ends with no end frame | PL-9 | 10.3 |
| A frame over its bound; a byte behind an end frame; a writer blocked on a full pipe | PL-4, PL-5 | 10.5 |
| A link that left | PL-10 | 10.7 |
| A kill inside a call | WP-4, WP-5, WP-8 | 11.2, by the stand-in's hook, armed for one call and one shot |
| A kill between the end frame and the step | WP-6, WP-8 | 11.3, by a scripted hosting whose end kills its own process |
| The lease's expiry by the store's clock | WP-4 to WP-7 | 11.2, 11.3, by one move of the store's clock |
| A post that races the turn's end; the host's end while the link is silent; an answer that carries a refusal; a hard death of the host's process | LP-10; the stated limits of sections 2.7, 2.10 and 2.14 | none in this increment |

### 5.3 Relationships between records

- **One mechanism, several records.** FR-3 and FR-10 share the front's one open request: the first drops a response under another id, the second judges the awaited one. LF-6 and LF-7 share the drop behind an answer. LP-7, LP-8 and LP-9 share the program's handle and its one lock. PL-6 and PL-11 share the rule of one repeat, each request counts its own `Busy`, and PL-7 takes over at the second. EX-R5, EX-R6 and EX-R7 are the runner's reader: the hand-over rule, the park and the record of an end.
- **What dominates what.** PL-1's whole log dominates PL-3 and PL-5 on the good path. EX-R14 dominates EX-K5, EX-K6 and EX-K7 in a wired world: with the store's clock still, no lease, rest or deadline moves. EX-R10 and EX-R11 share the frame's encoding. WP-7 leans on EX-K5 and EX-R14 for the clock. EX-L2 dominates the length rows of case 6.5.
- **Splits of one rule.** RD-1 to RD-4 hold the function and PL-9 the loop's handling of its refusal. PL-4, PL-8 and PL-9 split the peer's second closing rule. LP-1 and PL-12 are the two halves of requirement R20.
- **Records that lean on an implemented claim.** LF-5 on EX-L1 and EX-L2. LP-8 on EX-B17 and EX-B18. LP-2 and PL-13 on EX-R1 and EX-R2. PL-5 and WP-6 on EX-R9 and EX-K3. WP-4 on EX-K4 and EX-K10. WP-7 on EX-R14 and EX-K5. PL-14 on EX-B7 and EX-B13.
- **A landed case with a landed sentence.** EX-L4 with the entries 217 and 71, EX-B4 with entry 381, EX-B7 with entry 220: a change of the case's expected value comes with a decision file that quotes the sentence (section 2.13).
- **What hides what.** EX-K4 hides EX-R7: the worker reads every end of a run as a lost peer, so a wired case cannot tell an exited run from a broken one. The runner's own cases tell them apart.

### 5.4 Cases not written, and rules no case reads

A case of the source's five wired scenarios, of the earlier draft's nine or of a review that this increment does not write, with what observes its obligation and what is given up. A landed case named here or in section 5.1 is unaudited, and a criterion of #239, #241 or #242 is a published obligation that has not landed; neither is evidence until its own check runs. The numbers 6.4, 8.1 to 8.3, 8.8, 8.9 and 10.6 name such cases and are not reused.

| Case not written | What observes its obligation | Given up |
|---|---|---|
| U5: the front over a child with a cleared environment; a scripted agent as a thread over two pipes | cases 7.1 and 7.3 through the built link; case 5.7 for the stream's end | nothing |
| U5: an update of another session, an update of an unknown kind, a response under a text id, five more refused methods | the arms of cases 5.3 and 5.5; the front reads no kind of an update | the full counts |
| U5: a blank line passed over | a blank line fails the turn, as built; case 5.7 | a program that prints an empty line fails its turn |
| U6: a head one byte or one line past its bound; a repeated or malformed length | the landed cases of EX-L1 and EX-L2; case 6.5 for the mapping to 400 | the head's bound read through the link's port |
| U6: case 6.4, a refusal frame read as status 400 | no frame of that kind stands; case 6.5 holds the 400 document for the listener's own refusals | the document for a host refusal |
| U6 and U7: no call frame behind the end frame; a call frame and an end frame whole and in order under load | no case: a build that releases the output's lock early differs by timing alone. A review reads the lock | a build that mixes two frames |
| U7: a turn that ends by each of the four other stop reasons, through the binary | the turn's end is one type from the front to the frame; cases 5.2 and 6.2 | four sessions |
| U7: no result file; an empty result file; a `prompt.md` that is no UTF-8; a line over the bound, each through the binary | case 7.2 and record LP-8 for the result file; case 8.7 and the rule of section 2.5 on a failure ahead of the turn for the prompt; case 5.6 for the line | the link's own refusal of a prompt |
| U7: a program that never answers `initialize` | the same wait as case 7.4 | a link that blocks on the program's output outside a call |
| U8: cases 8.1 to 8.3, the runner's hook at a submit | the ticket that wires the service, which lands the hook with its first caller | the hook in this increment |
| U8: cases 8.8 and 8.9, the runner's word at a ready request and at an end | the same ticket, which reads criterion A15 | A15 observed in this increment |
| U8: the variable read once | the landed check of EX-B4, once T1 adds its row; case 8.4 holds that the launch passes no pair | nothing |
| U8: a symbolic link inside the old working place to a directory outside | the sandbox adapter's increment; case 8.6 holds a link at the task's path | that row |
| U9: `DOCUMENT_MAX` + 1 bytes at the check; the order of the refusals | case 6.1 holds the bound; the variant has no reader | a bound inside the check |
| U10: each reply row through the built binary | case 10.2 in process | the built binary on a refused call |
| U10: `WrongTask`, `TooLarge`, `Quiet` and `Recover(Stop)` as a call's reply; `Busy` at the wake; `Busy` twice at the step; `Invalid` on the step | the one arm of case 10.2's six rows, and of case 10.4's first row for the wake | a match that sorts one of these wrongly |
| U10: 64 call frames at once with one frame held | no case: a build that reads ahead differs only in what it has not done yet. A review reads the loop's one read a state | a build that reads ahead |
| U10: case 10.6, the host's input ends while the link is silent | no case: the peer does not read the host in that state. EX-R8 holds the runner's grace and signal 9, and case 7.4 that the link ends the program | the peer's own end in that state |
| U10: the word `peer` in a build without the feature | no case: every case that runs `tod peer` stands in the target `start`, which builds with the feature. A review reads the twin in `peer/host.rs` | the fixed refusal line read from a default build |
| U11, the source's scenario of two tasks with two directories | case 8.4, and #239's criterion that each entry of a call names the call's task, run and scope. With one worker the two sessions never overlap | the two halves joined in one run |
| U11, the source's scenario of a first session with no document, then a fresh one | cases 9.3 and 10.3 (no step with no document); case 8.5 (the remade directory); the landed `acceptance::p5::worker_walks_the_wake_path` (a fresh run finishes behind a lost peer); the fresh sessions of cases 11.2 and 11.3 | the peer's exit behind a refused document, seen through the worker |
| U11: a first call that faults; a kill ahead of each commit of a call | #242's criterion on the arm's outcomes and #239's criterion on a kill at each commit; case 10.2 | a refused call seen end to end |
| U11: the peer killed in call 1 and in call 3; many seeds; the cap's inequality; the program's environment | no wrong build depends on the call's ordinal; the script draws nothing from the seed; the world's cap cannot be reached, and the equality of costs and settled spend replaces the inequality; case 7.1 holds the environment | a defect that depends on the ordinal |
| A directory of mode 000 under the working place; a stated length of 2^63 with an endless body; the link's input from no pipe | each is a stated limit (sections 2.9, 2.10) or hardening that no criterion observes | those three behaviours |
| A fuzz target over the line reader, the frame reader and the check | no criterion asks for it | section 2.15 |

**Rules that no case of this increment reads.** A review reads each, and a record's "Not observed" clause or the section named holds it: the link holds its output's lock for a whole frame; no second call frame is written while a call is outstanding; no status but 200, 400 and 413 is written; no reader makes a buffer of a stated length ahead of its judgment, and a stated length is judged on the wide type (section 4.2); the result file is read through `DOCUMENT_MAX` and one byte more (section 4.3); the link judges the test variable ahead of its bind, and binds port 0; the order of the steps of the end by the turn, and that the end from outside writes nothing; the loop reads one frame a state and never ahead; the loop's file holds its two units of code, and its host side sends any request; the peer and the link read no byte of a body, and the peer sends the link no signal; the peer and the link open nothing in the session directory for writing; the document's check opens no path, and its reader refuses bytes that are no UTF-8 and an `act` that is no text; the judgment of the member `error` in a response that holds a result too; that the front, the turn's end and the frames build with a feature off; a failure ahead of the link's turn; a failure of the link's own read or write; a body of `BODY_MAX` bytes through the runner's wire; the content of the decision files; the link's environment holds one pair; no source file calls `session::launch`; the order of the document's refusals; the peer's four waits and their ends from outside; the ending behind an answer that carries a refusal; the kill points of section 2.11; a post that races the turn's end (LP-10); the refusal of `peer` in a default build; and, of the front's built form (section 2.2), a line that ends in a carriage return, a repeated member, the unread member `jsonrpc`, a request under an id written with a fraction, a request ahead of the answer to `initialize`, and a failed read. The limits of section 2.14 are stated and held by no case.

### 5.5 Candidates the passes named, none added

The size of the increment is set, so no pass added a case or a production line. Each candidate is listed with what it would serve. A revision of the specification may add one.

| Candidate | Serves | About |
|---|---|---|
| A case in the default run that starts the built binary with the word `peer` and reads the fixed refusal line and the failed status | A5; KTD21 | 15 test lines |
| In case 11.2, before the clock moves: the dead session's link and program stand no more, by process id and start time from the report | A7; requirement R19 | 12 test lines |
| A row of case 10.4: `CommitStep` answered `Busy` twice, and no third step follows | A6 | 8 test lines |
| Three rows of case 5.7: a request under an id of another JSON type, a session id that is a number, a result beside an `error` member | A9; requirement R12 | 6 test lines |
| Two rows of case 5.3: a request with a null id is dropped; an error response under an id that is not open is dropped | A9 | 6 test lines |
| A row of case 6.5 or 6.6: a refused request with a stated length and its body, read with no reset | requirement R13 | 8 test lines |
| A row of case 6.5: a length of 20 digits, over 64 bits, answered 400 | requirement R11 | 3 test lines |
| A case in T2: a body of `BODY_MAX` bytes fits one `ProviderCall` frame, and one byte more is refused by the wire | invariant T1's road | 10 test lines |
| A row of U7: a session directory with no `prompt.md`; the output ends with no frame and the status is the failed one | requirement R14 | 15 test lines |
| An in-process row of U10: an end frame with a valid document and a hosting whose end reports a death by a signal; the step is sent, where T2's decision file words it so | A4 | 12 test lines |
| An in-process row of U10: behind a `Model` reply the case closes the peer's input and the link then posts; no request is answered and the hosting ends | A6 | 15 test lines |
| A wired row whose peer dies behind a whole `CommitStep`: the task is `Done` and one run started | A7 | 35 test lines and one role |
| A row of case 5.7: a notification nested past the parser's depth fails the turn | ruling 8 | 6 test lines |
| A source check that the test variable's name stands in `main.rs` alone | A5 | 10 test lines; as the files stand it would count two, since `peer/mod.rs` names the variable where the real hosting hands it to the link |
| A row of U6: a `POST /messages` whose body ends short of its stated length makes no call frame and ends the link as a failed turn does | requirement R11; section 2.5 | 8 test lines |
| A row of case 6.7: a second client posts while the first call is outstanding, and its frame is read only behind the first answer | requirement R11 | 10 test lines |
| A third row of case 7.4: the program posted and then reads neither its socket nor its input; the case closes the link's input, and the FIFO reads its end | requirement R19, the kill itself | 10 test lines and one arm of the scripted program |
| In case 7.4: the link's output reads its end with no further frame | requirements R13, R19 | 3 test lines |
| A row of case 10.2: `Busy` then `Model` at call 1 and again at call 2, four `ProviderCall`s | A6; each request counts its own `Busy` | 8 test lines |
| A row of case 9.3: `{"act":1}` refuses as `Form` | A4 | 1 test line |

Candidates that need a production line (a bounded read of the prompt in the link, the peer's second reader, a ceiling on the bytes dropped behind an answer, deadlines on the link's connections, a record of the peer's end cause) are under section 2.15 or with their later holder in section 2.14.

### 5.6 The fresh evaluation of the merged catalog

A fresh reader evaluated the merged catalog apart from its discovery, against the code at the commit named in the head. Nothing was built and no test was run.

**The result.** The catalog holds 59 implemented claims, each read in code and audited by no run, and 63 proposed obligations: 59 checked by rows of the 38 cases, three by the repository's gates alone (LP-11, LP-12, WP-9), and one read by a review alone (LP-10). The evaluation read two more records, each a stated limit with no check; they stand as sentences of sections 2.7 and 2.10 and are no records. Each requirement from R10 to R20, each invariant row and each criterion from A4 to A9 has a record with a case. The cases observe what the host hands a program, the bounds on its bytes, the scripted refusals, the task's end from a checked document, and three kills. A review holds the link's locks and the rules no case can see. Later increments hold what a program can reach, the waits that end from outside, and the other kill points.

**Its judgments, which stand.**

- The link's three threads are the one concurrent part of the increment, and they have the thinnest checks: one record with a case (LP-9), one with none (LP-10), and rules that a review reads. A schedule of those threads is explored by no case. A defect found there brings a deterministic schedule or a model of the output's lock.
- Seven falsifiers turn their case red by a guard's timeout alone (those of LF-6, LP-7, LP-9, PL-5, PL-13 and WP-5, and the second wrong build of case 10.3), and no landed case plants a hang for those guards. A ticket's probe or its mutation stage is their first audit.
- Recovery has cases at three of the nine kill points that sections 2.11 and 4.7 list, one history and one call ordinal each. Criterion A6's "each refusing reply" is six of the ten refusing tags; one arm takes the other four.
- Row 1 of case 11.2 stands by criterion A7: behind that kill no code of the dead peer runs, so the wrong build it names is one that case 8.5 fails too.

**What was done with its findings.** It returned twenty findings: four wrong cross-references or map rows, a list of review-only rules that was short by eleven, and clauses of nine records that claimed more than their check observes. Each is applied in this text: the clauses moved under "Not observed", the list of section 5.4 is whole, and the maps name every record and case they rest on. Its candidates stand in section 5.5.

**What the passes ahead of it gave,** as the specification's Domain Skill Inputs name them. The pass on state machines and protocols gave the hosting's two acts and the two forms of "ends the child", the four ordering rules of the peer, the link's rules on its output's lock and on a failed write, and the ending that the host makes behind an answer that carries a refusal (sections 2.5, 2.7). The pass on bounds gave the order of the listener's checks, the column "at a breach" of the bounds table, the read of the result file through one byte more, and the stated limit of a host that dies (sections 2.4, 2.5, 2.10, 2.14). The pass on agents as system components gave the limits with each later holder, the sentence on #72's blocking condition, the authority of the result document, and what #239 said of this increment (sections 2.8, 2.14, 2.16). The two passes on implemented behavior gave section 3 and most of the corrections against the code. The two passes on proposed behavior gave the records of sections 4.3.1 and 4.7.1, with the built-form rules of the front, and named the one rule with no check, the refusal of `peer` in a default build.

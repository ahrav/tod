# Tod for one person on one Linux host: the forms, the play and the property catalog

This file is the companion of the specification of Tod for one person on one Linux host with no cloud account (the issue names this file at the commit that added it). It holds what the specification's body is too short for: the landed sentences that the increment ends or restates, each quoted word for word (section 1); each form of the new parts in full (section 2); what the code keeps today on the surfaces that the increment rests on, as facts with their evidence and their landed checks (section 3); the proposed obligations for the new behavior, each with its check, a legal witness and a smallest falsifier (section 4); and the maps between criteria, requirements, obligations and faults, the proposed places, and the result of a fresh evaluation of the catalog (section 5).

It is a dated document. The code was read on 2 January 2027 at the default branch's commit `9c3cd5d312c3d3513e542c7940a4d3167e9c3fc8`; every line number here is of that commit, and a ticket reads the code again at its own base. No crate of the workspace was built and no test of it was run for this document, so every landed check that section 3 names is unaudited: whether a case proves its claim is a later review's verdict. One trial ran ahead of it, of the HTTP library on a copy of the default branch (section 5.5). A record of section 3 is a claim with evidence; a record of section 4 is a design obligation for code that does not exist yet, and none is proven. No check of the repository reads this file.

Short names of places: `gate.rs`, `server.rs` under `crates/tod-listener-https/src/`; `reader` is `crates/tod-reference-reader/src/lib.rs`; `cli/` is `crates/tod-model-cli/src/`; `port` is `crates/tod-core/src/ports/model_access.rs`; `serve.rs`, `main.rs`, `cli.rs` under `crates/tod/src/`; `wire.rs`, `setup.rs`, `agent.rs`, `launch.rs`, `run.rs` under `crates/tod/src/serve/`; `intake.rs`, `reports.rs` under `crates/tod/src/serve/endpoints/`; `course.rs`, `judgment.rs`, `inputs.rs`, `route.rs`, `envelope.rs` under `crates/tod/src/triage/`; `relay.rs` and `worker/mod.rs` under `crates/tod-kernel/src/worker/`; `provider.rs` under `crates/tod-kernel/src/model/`. Test targets: L is `crates/tod-listener-https/tests/listener.rs`, R is `crates/tod-reference-reader/tests/reads.rs`, SV is `crates/tod/tests/serve.rs`, SP is `crates/tod/tests/serve_parts.rs`, E is `crates/tod/tests/endpoints.rs`. A decision file is named by its number and its first words, under `docs/decisions/`.

## 1. The landed sentences that the increment ends or restates

Each is quoted word for word; Q1 is the clause behind the colon of its sentence. "Ends" means that a new decision file says, by the quoted file's name, that the sentence does not hold for the named form; the sentence stays true for a deployment. Each decision file lands in the commit that makes its decision, with the ticket's number in its name.

| # | The landed sentence | Where it stands | What the increment does with it |
|---|---|---|---|
| Q1 | "the authentication of each endpoint's caller is the front's SigV4 check joined to the host's check of the front's certificate, and neither part is a protocol of Tod's own." | decision 218, "A managed front names the caller and the gate authenticates the front", lines 13-15 | M1's decision file ends this reading for the local form: the caller is the person, and the host's check of his own certificate is the whole authentication. The same paragraph's rule stays: Tod's code "implements no authentication protocol of its own and mints no secret". The same file says for the local form where credentials come from: files that the person's user alone can read. |
| Q2 | "No key stands in a file, a log or an error." | decision 218, "The reader of referenced values is a child of the platform's client", line 8 | M2's decision file ends the word "file" for the reader's file form. "a log or an error" stays for both forms. |
| Q3 | "The bytes are sent or refused, and never rewritten." | decision 241, "forward sends a provider request body once as received", line 25 | M3's decision file ends it for the HTTP client, which builds its wire body by F-WIRE. |
| Q4 | "An adapter must send the body's bytes unchanged." | the port's text, `port:223` | The port and its text stay. M3's decision file records the one client's departure by name. |
| Q5 | "An implementation must send `body` unchanged, at most once, and must return `Ending::NotStarted` or `Ending::Held` only where it sent nothing." | the seam's text, `cli/lib.rs:35-36` | M3 restates the seam's sentence in its place: the HTTP client sends the wire body of the checked body; the rest stays. |
| Q6 | "The adapter never rewrites a body (entry 241), so a body's shape is the duty of the link that builds it." | decision 543, "A forwarded body is checked against a closed form", line 105 | M3's decision file ends it for the HTTP client. |
| Q7 | "The crate starts no process and reads no environment variable, no file and no credential." | decision 543, "tod-model-cli joins the workspace; fourteen crates", lines 10-11 | M3's decision file restates it: the adapter reads none and is handed one credential by its caller. |
| Q8 | "**No credential passes through the adapter.** The client reads the host's role and signs by itself. No code of the workspace reads a credential for a model call, so the core's port `Secrets` keeps no caller." | decision 544, "A model call starts the platform's client as one child", lines 103-104 | M3's decision file ends the first sentence for the HTTP client. M4's decision file ends the third for the HTTP form of a start, which reads the model key. |
| Q9 | "A fault's detail is fixed words chosen by the row. No byte of a body, of an answer or of the client's error text stands in it, and the crate writes no log and no trace." | decision 543, "An answer costs at most its quote and each ending has a class", lines 68-69 | Kept, and M3's decision file widens it for the HTTP client: no header either. |
| Q10 | "A value of functions stands in the place of a variable that the built binary would read, since such a variable would put a switch for a refusal into a deployed binary." | decision 304, "A start refuses four states of a root, and the set-up's syncs run through one seam", lines 104-105 | Kept. It is the ground of the feature `personal`: no variable of a deployed binary moves its secrets to files or its calls to another address. |

Two further files are named and not quoted. Decision 219, "The four endpoints, what each answer promises and the sender's rule", holds the sender's rule (an event stays with its sender until a 202 or a 400); M5's decision file says where the word departs from it: it ends behind a 403. Decision 242, "A run is of one kind and the relay alone keeps the rule", is why the job sends a provider call and not a model call.

What the decision file of M1 also states, since no landed text does: the listener sets no early data, and the TLS library leaves it off for a server by default; the two taped cases of F-REFUSED are its evidence.

**What each decision file holds,** beside the sentences of the table. Each lands in the commit that makes its decision, with the ticket's number in its name, in an area that `docs/decisions/README.md` lists.

| Milestone | Decision file, and its area | What it holds |
|---|---|---|
| M1 | the admission of one person ("Listener and gate") | Q1; the list with one entry; the three roles; the certificate's fields and its 365 days; the replacement; what the body, the time and the number are under TLS; the default of early data; what a copied request and a copied key can do; that an entry of the gate's list admits its holder to every path and every report |
| M2 | the reader's file form ("Service") | Q2; the rule's reach and its limit (F-FILE); the reader's feature `files` |
| M2 | the feature `personal` ("Service") | what each build does with each name (F-BUILD); the widened list of environment reads and the count of fault words (3.4) |
| M3 | the HTTP client ("Model access adapter") | Q3 to Q9; the library, its seven packages, its settings and its four limits (the proxy variables that it reads, the trait behind the mark, the helper thread of a resolution, the copies of the key that it frees unzeroed); F-END with the page behind each zero charge; that `Unknown` is final; the raw search for the key with its limit and its floor of 16 bytes; the feature `http` |
| M4 | the HTTP form of a start ("Service") | Q8's third sentence; the roots; the fixed values; the refusal lines and the two lines at a run's end (F-START) |
| M4 | the course `Note` ("Triage") | the rule of the first grant, what it costs and the ways a grant is spent with no call; the payload's form; the text's bound; what `cap` names; the second pin of the inputs bound |
| M5 | the word `ask` ("Operator commands") | its statuses as its own; its outcome table and where it departs from the sender's rule; its read by `--read`; its sentences and their acts; its one `id`; its pin; its visible set |
## 2. The forms in full

Each form has an id that the specification's body, a ticket and a review cite. A form states what is built. Where a sentence of it is a reading of the landed code, section 3 holds the fact with its place.

### F-DIR. The person's directory

One directory of the person's own, on XFS, made under `umask 077`, holds four things:

| Entry | What it is | Mode |
|---|---|---|
| `tod` | the program, copied or built | as copied |
| `tod.env` | the unit's `EnvironmentFile`: ten lines, each a name and a value; no value is a secret | as written under `umask 077` |
| `secrets/` | the secrets directory: `door.key`, `door.crt`, `model.key` | the directory 0700, each file 0600 or 0400 |
| `var/tod/` | the service's files, which the service makes and writes below its working directory | as the set-up makes it |

`secrets/` stands outside `var/tod`: on a first start the set-up refuses an entry of `var/tod` that no start makes. Where the person runs a model server on the host that checks a key, that server reads it from `secrets/model.key` too, as a program of the person's own user that is given the file's path, so each secret stands in one place.

### F-ENV. The names of `tod.env`

Every name is read in `crates/tod/src/main.rs`, as each landed name is, and each name is read at one place there (EX-15). Each value is a path or a name, never a secret.

| Name | Read by | Value | State |
|---|---|---|---|
| `TOD_SECRETS` | `serve`, `ask` | the absolute path of the secrets directory | new |
| `TOD_TLS_KEY` | `serve`, `ask` | the file name of the door key, read sealed | landed name |
| `TOD_TLS_CERT` | `serve`, `ask` | the file name of the certificate | landed name |
| `TOD_FRONT_CERT` | `serve` | the same file name: the gate's pin, a list of certificates with one entry here | landed name |
| `TOD_MODEL_URL` | `serve` | `https://<host>[:<port>][/<prefix>]`, or `http://` with a literal loopback address | new |
| `TOD_MODEL_KEY` | `serve` | the file name of the model key, read sealed; unset for a model server that asks no key | new |
| `TOD_MODEL` | `serve` | the model's name | landed name |
| `TOD_SPEND_CAP` | `serve` | the cap, in billionths of a dollar | landed name |
| `TOD_PRICE_IN`, `TOD_PRICE_OUT` | `serve` | the price of one input and one output token, in billionths of a dollar | landed names |

### F-UNIT. The unit's line

The unit is a transient unit of the person's own user manager. Its line carries no secret and no path outside the directory:

```bash
systemd-run --user --collect --unit=tod -p WorkingDirectory="$PWD" \
  -p EnvironmentFile="$PWD/tod.env" "$PWD/tod" serve --mode shadow --port 8443 \
  --destination private --region host
```

`--region` is a required word of `serve`; under the file form it is the label of the health lines alone. The line names no `--bind`, so the listener binds `127.0.0.1`, the landed default, and nothing is open to another machine (`crates/tod/src/serve/args.rs:132,157-162`). `--collect` lets a failed unit leave the manager. `systemd-run` ends at 0 for a start that is then refused, so the good end of a start is the word `healthy` in `var/tod/health.json`, and a refused start is read there and in `journalctl --user -u tod`.

### F-BUILD. What each build does with each new name and word

| Build | `TOD_SECRETS` set | `TOD_MODEL_URL` set | A body of the feed `ask` | `tod ask` |
|---|---|---|---|---|
| default features | the start is refused with one line at status 1; the root holds no new path | the same line | held under `intake`, as today | a usage error, status 2 |
| `agent` | the same | the same | held under `intake`, as today | a usage error, status 2 |
| `personal` | every reference of that start is read from the directory; the platform's client is started for no read | every model call goes through the HTTP client | one task on the triage source, where the service is configured for the agent | the word |
| `personal`, the name unset | the platform's client reads, as today; a missing parameter stays a refused start | the platform's client calls, as today | as in the row above | the word refuses with a line that names the absent name, status 1 |

- The feature is `personal = ["agent", "tod-reference-reader/files", "tod-model-cli/http", "dep:rustls"]` of the package `tod`, outside `default` and `agent`. The reader's crate has `files = []` and the adapter `http = ["dep:ureq", "dep:log"]`. Neither crate has a default feature, and the two dependency lines of `tod` stay as they are, so a build that does not ask for `personal` compiles none of the new forms, whichever packages it builds. The optional `rustls` line of `tod` holds `default-features = false` and exactly the features `ring`, `std` and `tls12`, as the landed scan of the manifests asks (EX-7). The feature line grows by milestone: `personal = ["agent", "tod-reference-reader/files"]` in M2, the two further entries in M4 with their first use.
- The names grow by milestone too. M2 reads `TOD_SECRETS` and refuses it in a build without the feature. M4 reads `TOD_MODEL_URL` and `TOD_MODEL_KEY` and refuses `TOD_MODEL_URL` in a build without the feature; ahead of M4 no build reads either. `TOD_MODEL_KEY` by itself selects nothing: every build passes it over where `TOD_MODEL_URL` is unset.
- A pin reads that the closure of `default`, of `agent` and of each kept test table reaches none of `personal`, `tod-reference-reader/files`, `tod-model-cli/http` and the optional `rustls`. Since neither crate's feature is a default, the print of `cargo tree -p tod --features agent`, with and without `-e features`, is the same before and behind each milestone; the pull requests of M2, M3 and M4 show it. The cases of the two crates' features run by two check lines of their own (V13, V14), as the landed line of the kernel's feature `retrieval` does.
- The line of a build without the feature is the same for either name and for both: `agent: the feature personal: absent from this build`, after the landed line of an absent feature `agent`.

### F-START. A start under the new names

A start judges in this order and reports the first that fails: its words (usage, status 2); the core dumps, which it forbids ahead of its first read of a secret; a new name without its feature; `TOD_AGENT` or `TOD_UNIT_WRAP` beside `TOD_SECRETS`; the address's form and the fixed values; the landed judgment of the agent's names; the stores; the listener's three reads; the model key's read and form; the trust roots. The client is then built from values that were each judged.

- **How the new values travel.** `main.rs` reads the three new names in every build and hands them to a new start beside the landed `start`. The landed `start` and the landed entry for cases, `entry`, keep their signatures and the array of ten names, since landed cases call both; a new entry beside `entry` serves the cases of a `personal` build. The new start and the new entry forbid core dumps as `start` does; the landed `entry` calls no such step. Below them the new values travel on the parsed arguments, set behind the parse as the agent's value and the projects are today, so that the shapes that section 3.4 lists stay.
- **One name, one form.** `TOD_SECRETS` selects the file form for every reference of that start: the key, the chain, the anchor and the model key. A start holds one form, and no read is tried under the other. Without `TOD_SECRETS` the model key, where `TOD_MODEL_KEY` is set, is read as a sealed value of the platform's store.
- **No session beside the secrets.** With `TOD_SECRETS`, a `TOD_AGENT` or a `TOD_UNIT_WRAP` that the environment sets refuses the start with one line, ahead of any path and of any read of a file of the directory. A session's unit hides the data directory and the homes and leaves every other file of the service's user readable to the programs that it runs, the secrets directory among them. The judgment reads both names as the environment gave them, ahead of the fixed values, and judges `TOD_AGENT` first.
- **The fixed values.** With `TOD_MODEL_URL`, each of four landed names that is unset takes a fixed value ahead of the landed judgment: `TOD_AGENT` `/usr/bin/false`, `TOD_UNIT_WRAP` `/usr/bin/env`, `TOD_MODEL_REGIONS` `host`, `TOD_REGION_UNITS` `1000000`. Neither program runs, since the job starts no session. A value that is set is taken as given, but for the two names that `TOD_SECRETS` refuses. A start without `TOD_MODEL_URL` fills none. `TOD_MODEL_URL` makes the service one configured for the agent, so `TOD_MODEL`, `TOD_SPEND_CAP`, `TOD_PRICE_IN` and `TOD_PRICE_OUT` are needed, and an absent one refuses with the landed line `agent: <NAME>: absent`.
- **The model key's read.** `TOD_MODEL_KEY` is used only where `TOD_MODEL_URL` is set. The key is read once, through the start's reader as a sealed value, behind the listener's three reads. Exactly one line end (`\n` or `\r\n`) is cut at its end, in place inside its zeroed buffer. The key that remains is not empty and holds bytes from 0x21 to 0x7E alone; any other key refuses the start. A key of fewer than 16 bytes is admitted, since a person's model server often takes a short word for its key. The start then writes one line to standard error and goes on: `tod serve: the model key holds fewer than 16 bytes: no answer is searched for it`. The echo rule of F-WIRE holds for a key of 16 bytes or more; a shorter one would stand in ordinary answers and make each of them "no answer".

**The refusal lines.** Each stands on standard error behind the landed prefix `tod serve: `, ends the start at status 1 and holds no part of a key. The first four are judged with the names, ahead of any path, as the landed lines of the agent's names are. The last five are judged behind the listener's reads, where the root stands; they carry the landed reason word `stores`, as the landed refusals of the agent's making at that place do, and the health file then reads `unhealthy` with it. The health document's set of reason words does not change.

| Judgment | Line |
|---|---|
| a new name in a build without the feature | `agent: the feature personal: absent from this build` |
| `TOD_AGENT` beside `TOD_SECRETS` | `agent: TOD_AGENT: set beside TOD_SECRETS` |
| `TOD_UNIT_WRAP` beside `TOD_SECRETS` | `agent: TOD_UNIT_WRAP: set beside TOD_SECRETS` |
| an address outside its form (F-WIRE) | `agent: TOD_MODEL_URL: outside its form` |
| a fault of the model key's read, platform form | `stores: the model key reference: <word>` |
| a fault of the model key's read, file form | `stores: the model key reference: <path>: <word>` |
| a key outside its form | `stores: the model key: outside its form` |
| no path of F-ROOTS opens | `stores: the trust roots: absent` |
| a bundle of which no entry is taken | `stores: the trust roots: <path>: empty` |

**Two lines at a run's end.** In a build with `personal`, the service's loop writes one line to standard error where a pass ends a run at a model stop (the model service refused the credential), and another where it ends a run at a refused answer:

```
tod serve: task <id>: the run ended at a model stop: the model service refused the key
tod serve: task <id>: the run ended at a refused answer
```

It writes none for any other end, and a build without `personal` writes none. The lines hold the task's id and fixed words: no part of a key, of an answer or of a fault's detail. The first is the journal's line that tells a wrong key from the other causes.

### F-FILE. The rule of a secret's file

With `TOD_SECRETS` naming a directory, a start reads each referenced value as the file of that name in the directory, through the landed call `Reader::read(reference, kind)` with its bound of 16,384 bytes and its zeroed buffer. The file form is a second constructor of the one reader, `Reader::files(directory, user)`; the user is the process's own, which the start hands in. The constructor and every line of the file form stand behind the reader's Cargo feature `files`, which is off unless a build asks for it; the feature `personal` of `tod` asks for it (F-BUILD). Under this form `kind` picks nothing: every file takes this rule. The reader's two other calls, `operate` and `post`, start no child under this form and return the landed fault `start`.

A file is admitted where all of these hold. They are judged in this order, and a state that breaks several gives the word of the first:

| Order | Condition | Word of the refusal |
|---|---|---|
| 1 | the reference passes the landed grammar of a reference, holds no `/` and is neither `.` nor `..` | `reference` (landed word) |
| 2 | `TOD_SECRETS` is an absolute path; read by its own metadata without following a link it is a directory of the given user, and its mode holds no group or other bit (`mode & 0o077 == 0`) | `directory`, for every refused state of the directory |
| 3 | the file exists | `absent` |
| 4 | the open follows no link | `link` |
| 5 | the open is not refused for its permission (a file at 0200 or 0000 is) | `mode` |
| 6 | the open descriptor shows a regular file; a FIFO or a directory in the file's place is refused without a wait | `kind` |
| 7 | the open descriptor shows one name | `names` |
| 8 | the open descriptor shows the given user as owner | `owner` |
| 9 | the open descriptor shows permission bits, of `0o7777`, equal to 0600 or 0400 | `mode` |
| 10 | the file holds at most 16,384 bytes; at most one byte past the bound is read | `long` (landed word) |
| 11 | the file's bytes are UTF-8 | `answer` (landed word) |

- The file is opened with `O_NOFOLLOW | O_NONBLOCK`, so the open follows no link and does not wait on a FIFO. The crate holds its own constant of the two flags; on a target that holds no such flags the file form refuses every read. Every other failure of the open or of the read gives the landed word `status`.
- Every judgment from row 6 on reads the open descriptor, never the path again, and the read is of that descriptor.
- The refusal line of a start under the file form is `<reason>: <fixed name>: <path>: <word>`, as in `listener: the key reference: <path>: mode`. The path is the file's, and for row 2 the directory's; the line of row 1 holds no path, as the landed line. The reason and the fixed name are those of the reference: the landed ones for the key, the chain and the anchor, and `stores: the model key reference` for the model key (F-START). Under the platform form the landed line `<reason>: <fixed name>: <word>` stands byte for byte. No line, fault or debug text holds any part of the file's content: the fault stays a value with no payload.
- The rule answers a mode or an owner set by mistake and a read or a swap by another account of the host. It leaves a process of the same user and root. The directory is judged by its path and the file is opened by its path, so whoever can rename inside the directory's parent can change the directory between the two steps; the page makes the parent the person's own, and the decision file of M2 names this limit.

### F-WIRE. One model call over HTTP

With `TOD_MODEL_URL` naming a base address, each model call is one exchange over HTTP/1.1 on one connection of its own, sent through the HTTP library `ureq` (K4). The request as a server reads it:

```
POST <prefix>/v1/messages HTTP/1.1
host: <host>[:<port>]
content-type: application/json
content-length: <n>
anthropic-version: 2023-06-01
accept-encoding: identity
connection: close
authorization: Bearer <key>          (exactly where a key was given)

<the wire body>
```

The request line, each line's name without its case, each value and the body are the form; the lines' order and the names' case are the library's, and the request holds no further line. The interface's own page lists, for a direct request, `Authorization: Bearer <token>` with an access token or a key as the token, `anthropic-version` and `content-type: application/json` (https://platform.claude.com/docs/en/api/overview, read 2027-01-02).

- **The wire body** is a fixed function of the checked body and the policy's model: the checked closed-form body with its one member `anthropic_version` replaced in place by `"model":` and the model written as a JSON string with its escapes, and every other byte kept. The cut walks the body's own members by byte offset, since a key written with an escape is the key it decodes to, and a nested member of that name in a free part is no member of the body. The stored body of the trace stays the checked closed-form body. A body that holds no such member of its own sends nothing (`NotStarted`).
- **The header value `2023-06-01` is a constant.** A newer version of the interface refuses `temperature`, `top_p` and `top_k`, which the closed form admits.
- **The address** is a scheme, a host, an optional port of 1 to 65,535 (443 or 80 with none) and an optional path prefix, with one trailing `/` of the base cut. Under `https://` the host is a name or an IPv4 address. Under `http://` the host is a literal IPv4 address of `127.0.0.0/8`: plain HTTP goes to the loopback alone, and a name there is outside the form. User information, a query, a fragment, a space, a control byte and an IPv6 literal are outside the form. The client judges the form itself, ahead of the library's parse; an address outside its form builds no client, and the start refuses it with the names (F-START).
- **One client serves both kinds of model:** a hosted service over TLS and a model server on the host over plain HTTP. The adapter's manifest names the HTTP library and no TLS crate. The package `tod` builds the TLS configuration, which holds the roots of F-ROOTS and the `ring` provider, from the library's types as the adapter's module hands them on, and gives it to the client at its making. Under `https://` the library sends a request only behind a finished handshake and a verified certificate.
- **The exchange** is one public function of the adapter's HTTP module, which the model client and the word (F-WORD) both call. It takes the method, the address, the header lines, the body, the TLS configuration, the bounds, the deadline and, for the word, the one address to dial in the place of a lookup. It returns one of three endings: no request byte was handed over; a request byte was handed over and no whole answer was read; or the status and, of a 200, the body.
- **The library's settings** are fixed in that function: no proxy (`proxy(None)`), no redirect (`max_redirects(0)`), a status is no error, no kept connection (`max_idle_connections(0)`), none of the library's own header lines (`user-agent`, `accept`), the one deadline (`timeout_global`), the head's bound, and an agent of its own for each attempt, so that no attempt holds a connection or a TLS session of an earlier one. The manifest takes the library as `~3.6` with `default-features = false` and the one feature `rustls-no-provider`: a build holds no decompression, no cookie store and no second TLS provider. It takes `log` with `max_level_off`, which compiles the library's log lines out.
- **The key** is handed to the client once, as a sealed, zeroed value (its form: F-START). It stands in the one header line and in no other byte that the client writes, stores or returns. The client formats no error of the library and has no `Debug` form. The library copies the key into the request's head for the length of one attempt and frees those copies unzeroed; they stand in the service's memory, where F-SEARCH lets the key stand.
- **The environment.** The adapter's own code reads no variable of the process. The library reads the proxy variables (`ALL_PROXY`, `HTTPS_PROXY`, `HTTP_PROXY`, their lowercase names and `NO_PROXY`) when it builds its configuration and has no constructor without that read. The client's `proxy(None)` replaces what was read, so no variable changes a byte of a request or the address that is connected.
- **One deadline** covers the whole attempt (the service's landed 45 s of a call) from the attempt's entry: the resolution of a name, each dialed address, the handshake, each write and each read to the body's end. No step sets a fresh timeout, and no request is sent once the deadline has passed. **Its limit:** the resolution runs on a helper thread of the library. Where the system's resolver outlasts the deadline, the attempt ends at the deadline with nothing handed over, and that thread ends when the resolver returns.
- **At most once.** The client opens at most one connection for one attempt, sends at most one request on it, follows no redirect, and the connection is closed when the attempt returns. A call that ends `Unknown` is never sent again, looked up or reconciled: the interface carries no identity of a request in this increment.
- **Nothing handed over, nothing charged.** An attempt counts as written from the moment the library hands the first bytes of the request to the stream, whatever that write returns. A connector that the client chains behind the library's TLS connector marks that call (`Transport::transmit_output`), so a handshake's bytes pass below the mark. `Held` and `NotStarted` are returned only with the mark unset; every failure and the deadline with the mark set return `Killed`. The kind of the library's error decides nothing, since a failure ahead of the request and one behind it can read the same. **Its limit:** the library's documents call this trait public and promise its form across patch releases alone. The requirement `~3.6` holds the manifest to those, and a release that changes the trait fails the build.
- **The answer.** Of an answer the client keeps the status and, of a 200, the body. An answer that is no 200 ends the attempt at the end of its head: the client reads no byte of its body. No reason phrase, no header value, no byte of such a body and no text of a library's error leaves the exchange; a fault's detail is one of a fixed set of constants.
- **The bounds.** The head of an answer is read inside 32 KiB. The body of a 200 is read up to the adapter's landed answer bound of 1,048,577 bytes plus one byte, and a body past the bound is no answer. The framing is the library's: what it returns as the whole body of a 200 is the body, also while the server holds the connection open behind it. A body that the library does not return whole is no answer: one cut short of its length, two lengths that differ, and under TLS an end with no closure alert. A coded body (`Content-Encoding` other than identity) comes back as sent, and the landed answer reader refuses it.
- **An echo is no answer.** A 200 whose body holds the key's bytes is no answer, and no byte of it is returned. The rule holds for a key of 16 bytes or more; a shorter key would stand in ordinary answers, so no answer is searched for it, and the start says so (F-START). The search reads the raw bytes; a spelling of the key with JSON escapes passes it, a limit that the decision file of M3 states.

### F-END. The class and the charge of each ending

The adapter's seam gains one variant, `Ending::Status(u16)`; `Status(200)` alone reaches the landed answer reader. The class comes from the status alone. "Hold" is the amount reserved for the call ahead of its send; the port charges zero only where nothing was billed.

| Ending of the attempt | `Ending` | Class | Charge |
|---|---|---|---|
| No connection, a failed handshake (a refused certificate among its causes) or the deadline, with no request byte handed over | `Held` | `Overloaded` | 0 |
| The body holds no version member of its own | `NotStarted` | `Invalid` | 0 |
| A failure or the deadline from the first request byte on | `Killed` | `Unknown` | hold |
| 200 that the answer reader accepts | `Status(200)` | answer | price, at most the quote |
| 200 whose whole body the answer reader refuses, a coded body among them | `Status(200)` | `Unknown` | hold |
| 200 past the bound, not returned whole, or holding a key of 16 bytes or more | `Killed` | `Unknown` | hold |
| 400, 404 | `Status` | `Invalid` | 0 |
| 401, 402, 403 | `Status` | `Unauthorized` | 0 |
| 413 | `Status` | `TooLong` | 0 |
| 429 | `Status` | `Throttled` | 0 |
| 503, 529 | `Status` | `Overloaded` | 0 |
| 500, 504, every other 5xx | `Status` | `Server` | hold |
| 409, every other 4xx, every other 2xx, every 1xx and 3xx that the library returns, and every status that no row names | `Status` | `Unknown` | hold |

**The page behind each zero.** The first two rows charge nothing since no byte of a request left the client. Each status row that charges nothing names an error status of the interface's own list (https://platform.claude.com/docs/en/api/errors, read 2027-01-02; 503 stands there as a status that carries `overloaded_error`), and the service's page on what it bills says: "You're billed only for successful API calls and completed tasks. Failed requests aren't charged." (https://support.claude.com/en/articles/8977456-how-do-i-pay-for-my-claude-api-usage, read 2027-01-02). A 3xx stands on neither page, so it charges the hold. A model server on the host makes no bill, and its ledger follows the same table. The decision file of M3 records both pages with each row.

### F-ROOTS. The trust roots of a hosted model

For a start whose address opens with `https://`, the client's TLS configuration trusts the certificates of the host's PEM bundle, read once at the start from the first of six fixed paths that opens for reading, by the PEM reader that the TLS library re-exports:

1. `/etc/ssl/certs/ca-certificates.crt`
2. `/etc/pki/tls/certs/ca-bundle.crt`
3. `/etc/ssl/ca-bundle.pem`
4. `/etc/pki/tls/cacert.pem`
5. `/etc/pki/ca-trust/extracted/pem/tls-ca-bundle.pem`
6. `/etc/ssl/cert.pem`

These are the paths of the Go standard library's list for Linux (https://github.com/golang/go/blob/master/src/crypto/x509/root_linux.go, read 2027-01-02). An entry that the TLS library refuses is passed over. A host with no bundle, or with a bundle of which the TLS library takes no entry, refuses the start, each with its line of F-START: the start counts the entries itself, since the HTTP library passes a refused entry over in silence. No variable of the process adds a root. A start with an `http://` address reads no bundle. The configuration holds the `ring` provider. The module stands in the package `tod` behind `personal`, and a case hands the paths in, since the six fixed paths belong to the host.

### F-ASK. The posted body of the feed `ask`

```json
{"v":1,"feed":"ask","id":"<id>","body":{"text":"<text>"}}
```

- `text` is one string of 1 to 8,192 bytes as decoded. The bound counts the decoded bytes of UTF-8, not characters and not the bytes as written in JSON. The word and the route read one constant.
- Posted to `POST /v1/intake` of a service configured for the agent, in a build with `personal`, such a body routes to the landed triage source with no subject and gives one task in the capped scope, which publishes to the private sink alone.
- Every other envelope of the feed `ask` is held under `intake`, as a body of an unknown feed is held today: an empty text, a text past the bound, `text` twice or absent, a `body` that is no object. Members beside `text` are passed over, as the landed decode passes them over for a bundle. A body that is no UTF-8 has no route and reads the landed 400 with nothing appended.
- In a build without `personal` every body of the feed `ask` is held as today.
- **A request is one `id`.** Inside one root and one source, for as long as the root's record store stands, every post under one `id` gives one event, one task, at most one call that a provider can bill and at most one line of the sink, whatever a later post's text reads; the call carries the first stored text. Two `id`s are two tasks, two calls and two lines, whatever their texts. Behind the removal of the directory an `id` is new again.
- The route's arm for the feed passes a project's path on as the landed arm for a bundle does, so nothing bars a later sender with a project of his own. **The limit of that sentence:** an entry of the gate as built admits its holder to every path and to every report, so a second sender needs more than a second certificate, and a later increment builds that entry. No case of the increment posts under a project's path.
- The bound of the inputs file grows by six bytes for each text byte, under `personal` alone: 164,368 plus 49,152 is 213,520 bytes. The landed case that pins 164,368 stays for a build without `personal`, and a second case pins the grown figure under `personal`.

### F-COURSE. The course `Note`

A course is the part of `tod peer` that works one task of one kind. `tod peer` runs `Note` exactly where the snapshot of its inputs file holds a text; a bundle and an empty delivery run the triage course as before, in every build. The launcher's line, the worker and the triage course stay as built. The course's moves are a request for a provider call, a request for an effect of the landed kind `report` to the private sink, the finishing step, and an exit with no step. It starts no session and commits no step ahead of its finish.

The wake judges in the order of the landed triage course's wake, and the first row that holds gives the move:

| State | Condition, judged in this order | Move |
|---|---|---|
| Waking | a wait of the task stands open | exit with no step (the job opens no wait; the triage course commits a parking step here, which would store the count 0) |
| Waking | an operation row of the task stands `Failed` or `Unknown`, or is not the task's own report | exit with no step |
| Waking | the report row stands `Dispatched`, or `Intended` with stored bytes that hold by their hash | the same report again, with no bytes or with the stored ones; no new payload is built (Reporting) |
| Waking | the report row stands `Intended` with stored bytes that do not hold | exit with no step |
| Waking | the report row stands `Confirmed` | the finishing step |
| Waking | no row stands, and the pending events are not the delivered event alone | exit with no step |
| Waking | no row stands, and the wake context's task reads `grants_since_step == 1` | one `RunRequest::ProviderCall` (Calling) |
| Waking | no row stands, and the count is any other | the report with the end `earlier-run`; no call (Reporting) |
| Calling | an answer | the report with `answer` or `no-text` (Reporting) |
| Calling | the first `Refused(Busy)` | the same call once more, with the same bytes (Calling) |
| Calling | every other reply | the report with its end word (Reporting) |
| Reporting | the effect of its own id reads `Confirmed` | the finishing step |
| Reporting | every other reply | exit with no step |

- **The call's body** is the closed form that the adapter checks: the form's version member, `max_tokens` 512 (inside the policy's 2,000), a fixed instruction as `system` that asks for a short note, and the text as one user turn.
- **The rule of the first grant.** A granted claim stores the count it read plus one, and a committed step stores 0. The course commits no step ahead of its finish, so the count reads 1 on the task's first grant alone. Three events leave the task with no report. A refused credential ends the run before the course gets a reply. An answer that stops with a refusal reaches the course, but the worker ends the run before it reads the course's report request. A kill between the call and the report ends the peer. The next grant writes `earlier-run`. A step ahead of the finish would store 0 and admit a second call.
- **What the rule costs.** The first grant can be spent with no call: a launch that fails, a run that cannot read its inputs, a commit whose answer was lost, a stop or a kill ahead of the call. `earlier-run` says that an earlier grant ended with no report, not that a call was made; a cost of 0 beside it says that no charge is recorded. The person asks again under a new `id`.
- **Where no line stands.** A report that stands `Failed` or `Unknown` ends each later run until the restart rest; an effect stored `Unknown` takes no further send, and its line may or may not stand. The word then ends at status 3.

The end word of each reply to the call, with no reply left without one:

| Reply to the call | `end` |
|---|---|
| an answer whose text parts, joined in their order, hold at least one byte | `answer` |
| an answer with no text part, or with an empty join | `no-text` |
| `Refused(Denied)`: the host denied the call, since the room left under the cap is below the hold of the call, or since the store was paused behind the grant | `cap` |
| `Refused(Invalid)` | `invalid` |
| a second `Busy`, each `Recover`, `OutcomeUnknown`, `Quiet`, and every other refusal | `fault` |
| (no call: a later grant with no report row) | `earlier-run` |

### F-NOTE. The payload of the report

One JSON object of at most 32,768 bytes, the landed bound of a judgment's payload, with these members in one written order:

| Member | Value |
|---|---|
| `verdict` | `"note"` |
| `v` | `1` |
| `delivery` | the landed delivery object of a triage report; its `key` is the posted `id` |
| `end` | one of `answer`, `no-text`, `cap`, `invalid`, `fault`, `earlier-run` |
| `text` | behind `answer`, the answer's text parts joined in their order; else empty |
| `cut` | `true` exactly where `text` is a shorter prefix of the answer's text, cut at a character's edge so that the payload keeps its bound; else `false` |
| `model`, `stop`, `input_tokens`, `output_tokens` | behind `answer` and `no-text`, the answer's values, `stop` as the answer writes it; behind every other end `null` |

The cost is no member: the reports endpoint gives it as the line's fact, the sum of the task's recorded charges at the last scan that covers the line (EX-14). It reads `null` until such a scan stands and can rise behind a later charge.

### F-WORD. The word `tod ask`

```
tod ask --port PORT [--wait SECONDS]      reads a text from standard input, posts it, prints the report
tod ask --port PORT --read ID             posts nothing, prints the report of an earlier request
```

The word exists in a build with `personal`; in every other build `tod ask` is a usage error at status 2, as every unknown word. `main.rs` reads `TOD_SECRETS`, `TOD_TLS_KEY` and `TOD_TLS_CERT`, the two landed names at their one landed place, and hands the values on. `--wait` takes 1 to 3,600 seconds and counts from the post's first attempt; its default is 90 s, which stands above the code's bound on the rest of a task behind a run that ended with no step, plus one call's time (EX-27, OQ-3). `--read` takes an `id` of the word's own form; `--wait` beside `--read`, and an `id` of another form, are a line outside its form.

**Its steps, in this order.** A step that fails ends the word with the status that the step or the table of statuses names.

1. It judges its line (status 2).
2. It forbids core dumps, by the landed call of the host crate, ahead of its first open below the secrets directory; where that fails, it ends at status 1 with one line. The word's entry takes that call as a function, as the landed start does, so that a case can hand in one that fails.
3. It takes its three names (an absent one: status 1 with the name) and reads the key and the certificate through `Reader::files` under F-FILE (a refused file: status 1 with the file's path and its word, and no part of a file).
4. Without `--read`, it reads the text from standard input, cuts one line end (`\n` or `\r\n`) at its end, and refuses a text that is then empty, longer than 8,192 bytes or no UTF-8 (status 2). It opens no connection for a refused text.
5. It builds one TLS configuration from two values that it keeps apart: the service's certificate as its one trusted root, and the sender's pair as the client's certificate and key. Here both come from the same two files. It judges the pair by the TLS library ahead of its first connection, since the HTTP library stops the process on a pair that the provider refuses; a refused pair ends the word at status 1 with one line. Every connection is dialed at `127.0.0.1:PORT` by a resolver of the exchange's own, with no lookup of a name, and verifies the service under the constant name `localhost`. Each exchange runs on an agent of its own, so none holds a session of an earlier one. The workspace holds no certificate verifier of its own (EX-7), so the pin is the root store: against a listener that does not hold the door key the word ends the handshake and sends no byte of a request. Each exchange, its connect and its handshake among it, stands under one bound of 10 s. Each request carries `x-tod-principal` with the fixed value `tod-ask`, and each request has a connection of its own, since the listener serves one request a connection.
6. It reads `GET /v1/reports?limit=1` and keeps the cutoff, ahead of the post's first byte. A 503 is read again about once a second for at most 10 s. A read that then still fails, a failed connection or handshake, a 400 and a 403 end the word at status 1: nothing was posted.
7. It draws a fresh `id`: `ask-` and the 32 lowercase hexadecimal digits of one draw of the host crate's entropy source. The `id` is the same in every repeat of the post and is the `id` that status 3 prints.
8. It posts F-ASK. An attempt's outcome is *unknown* where a byte of the post was written and no 202, 403 or 400 was read; a 503 is unknown too, since the endpoint answers it for a failed append. The word acts by this table:

   | Outcome of an attempt | What the word does |
   |---|---|
   | 202 | the post is taken; go on to the reads |
   | 403 (the gate's one answer) or 400 | the post is refused: status 1 where no earlier attempt was unknown, else status 3 with the `id` |
   | no byte of the post written (a refused connection, a failed handshake) | status 1 where no earlier attempt was unknown, else again as in the next row |
   | an unknown outcome, a 503 among them | the same body under the same `id` again, about once a second, until a row above is read or the wait ends at status 3 with the `id` |

   So the word ends at status 1 for a post only where the post is certainly not taken: every attempt wrote no byte or read a 403 or a 400. This table is the one statement of the post's statuses.
9. Behind a 202 it reads the pages behind the cutoff, `limit` at most 8, about once a second. It follows `next`; a `next` holds its own page's cutoff, so at the end of a chain it asks again from the last line's edge. A 503 or a failed connection means again. A 400 or a 403 of a read behind a taken post ends the word at status 3 with the `id` and one line that says that the read was refused. It decodes each line's payload from hex and takes the line whose `delivery.key` equals its `id` byte for byte, with the fact that belongs to that line. To wait for a cost it reads that line's own page again.
10. It ends when that line stands with its cost, or when the wait ends.

It calls the exchange function of the adapter's HTTP module (F-WIRE) with its own header lines, its TLS configuration, the one address to dial and the adapter's answer bound as the body's bound; a page of 8 lines stays under it.

**What it prints.** Its own lines first: the end, the model, the two token counts and the cost; then the note. A cost that is `null` prints as not yet summed, never as 0. In every string of the report that it prints, each control character but U+000A and U+0009 is written as `\u{` its hexadecimal number `}`: U+0000 to U+0008, U+000B to U+001F (U+000D among them) and U+007F to U+009F.

**Its statuses,** which are the word's own: among the landed words 3 means a root that another process holds, and none ends at 4.

| Status | When | What it prints beside |
|---|---|---|
| 0 | a report with the end `answer` is printed | |
| 4 | a report with another end is printed, also with a cost not yet summed | for `cap`, that no call went out: the room left under the cap is below the hold of one call, or the store is paused; for a line whose payload is no note or whose `end` it does not know, the `end` as it reads |
| 3 | the post is taken or its outcome is unknown, and no report was read: the wait ended, or a read was refused. Under `--read`: no line holds the `id` | the `id`; the whole command that reads the report later, as it is typed in the person's directory, with the port and the `id` filled in: `env $(cat tod.env) ./tod ask --port PORT --read ID`; and the words that the report may not be visible yet. It never says that the request did not land, and it never advises a new ask |
| 1 | core dumps cannot be forbidden; a name is absent; a secret's file or the pair is refused; the first read fails or is refused (step 6); the post is certainly not taken (step 8). Under `--read`: a read fails or is refused | one line that says which; where the service's certificate is refused, that line says so |
| 2 | a text or a line outside its form | the usage line |

Where the report's end is `invalid`, `earlier-run` or `fault`, the word prints one sentence more, a constant of the word for that end and cost. Each names its own cause at a first use and its own act:

| The report reads | The sentence says | The act that it names |
|---|---|---|
| `invalid` | the model service refused the request as it stands, and at a first use the usual cause is the model's name | a name that the model serves as `TOD_MODEL` in `tod.env`, then `systemctl --user restart tod` |
| `earlier-run` | an earlier run of this request ended with no report, and `journalctl --user -u tod` shows why: the line of a model stop (F-START) says that the model service refused the key, the line of a refused answer says that the model declined the text, and neither line says that the run was stopped, was killed or did not start | behind a model stop: the key file is read once, at a start, so a new `secrets/model.key`, then `systemctl --user restart tod`; a model server on the host that reads the same file is started again too |
| `fault` with a cost of 0 | the model gave no answer, and nothing is charged: at a first use the model server is down or `TOD_MODEL_URL` names another address; a certificate that is refused and a service that is overloaded read the same | the model server started, or the address in `tod.env` corrected, then `systemctl --user restart tod` |
| `fault` with another cost | the model gave no answer that Tod could read inside a call's 45 s, or an error that may be billed, and the call is charged its hold | none of the configuration |

The cost that tells the two rows of `fault` apart is the line's fact. Where it is not yet summed, the word prints both sentences, each opened by the cost that it belongs to.

**`--read ID`** reads no standard input and writes no `POST`. It reads the sink from its start in pages of at most 8 lines, once, and prints the line of that `id` by the same rules and statuses, without a wait for a cost. Where no line holds the `id`, it says in one line that no report of that `id` is visible yet and ends at status 3; a 400, a 403, a 503 or a failed connection of a read ends it at status 1.

### F-REFUSED. The requests that are refused and store nothing

The gate, the listener, their one answer for every refusal and their two counts stay as built. The person's one self-signed certificate is the listener's chain, the gate's pinned anchor and the client certificate of the word. The chain, the anchor and the word's client certificate are three roles under two names, `TOD_TLS_CERT` and `TOD_FRONT_CERT`, which name one file here; no code of the increment assumes that the pin equals the listener's own chain.

**Where each row is proven.** All nine rows stand at the listener's own test target, each with the bytes that the sender reads, its counts and no call of the handler, which is the one writer of a request. At the built service one row of each class that reaches it stands with the reads below: row 1 (no certificate, refused ahead of a verified connection), row 5 (a verified connection with no principal) and row 7 (the old pair behind a restart, a handshake that ends).

**The reads** at the service. For each of those three rows, these reads, taken while the service's loop is idle, are equal before and behind the request: the spool's files, the blob store's files and the sink byte for byte; the keys and versions of every record but the source cursors; each source's `accepted` and `pending` in the health document; and the reports as the admitted client reads them. The source cursors stand outside the reads, since each pass of the loop of a configured service commits a cursor's check time with no request at all. The read behind is taken after one more pass of the loop, since the health document shows the counts of the loop's last pass. Two controls stand in the same case: a pass with no request shows what a pass alone changes, and an admitted post changes the reads, which shows that they can differ.

| # | The request | What the sender reads | Gate counts |
|---|---|---|---|
| 1 | a TLS client with no certificate | the one 403 of every refusal | `refused_direct` plus 1 |
| 2 | plain HTTP bytes on the port | 0 HTTP bytes | none moves |
| 3 | a certificate of another key under the same names | 0 HTTP bytes: the handshake ends; the case asserts no single alert | none moves |
| 4 | a certificate issued again for the person's key: other bytes, the same key and name | the one 403 | `refused_direct` plus 1 |
| 5 | the right certificate with no `x-tod-principal`, then with two | the one 403, twice | `refused_verified` plus 2 |
| 6 | a certificate past its last day, presented by a client to a listener whose anchor holds it beside a valid one (such a bundle starts, EX-3) | 0 HTTP bytes: the handshake ends. A start whose anchor holds the expired certificate alone ends at status 1 with `gate`, which a landed case shows | none moves |
| 7 | the pair from before a replacement, from the start over the new pair on | 0 HTTP bytes | none moves |
| 8 | the recorded client bytes of an admitted post, written unchanged on a new connection, under TLS 1.2 | 0 HTTP bytes, behind handshake bytes of the listener, which show that the connection reached it | none moves |
| 9 | the same under TLS 1.3 | the same | the same |

- Rows 6 to 9 are the readings of "an old proof" and "a copied proof that was already used" under a client certificate. The number used once is the handshake's two random values and key shares, which the TLS library makes for each connection. The body is bound by the record layer under that handshake's keys. The time is the life of one connection (10 s to the head, 30 s to the body, 40 s to the answer, each from the accept) beside the certificate's period. The listener keeps no session and sends no ticket, so every connection is a full handshake (EX-5); it sets no early data, which the library leaves off for a server by default. Rows 8 and 9 show the library's fresh handshake: a recorded hello offers no session, so no setting of Tod's own is the guard of these two rows.
- A second send by the key's holder through a new handshake is a new proof. It is admitted, answered 202 and dropped at take-in, which keeps one event for one `id`: the landed rule for every sender.
- **The replacement.** A new pair in the two files, then a restart. From that start on a connection with the earlier pair reads 0 HTTP bytes (row 7). Until the restart the running service holds the earlier pair, since each value is read once at a start; the word with the new files then ends at status 1 and sends no byte of a request (F-WORD, step 5).
- **What a copy can do,** in the page's plain words: somebody who reads the wire cannot send the same bytes again, and somebody who has the person's key can send anything.

### F-SEARCH. The search for the two secrets

The door key and the model key stand in their files of the secrets directory and nowhere else on the host behind a run. A model server on the host that checks a key reads `secrets/model.key` itself (F-DIR), so each secret stands in one place. **The promise's reach:** it holds for what Tod writes and against the other users of the host. It does not hold against the superuser, against the swap, or against a program of the person's own user, each of which can read both files and the service's memory.

| Secret | May stand | May never stand |
|---|---|---|
| door key | `secrets/door.key`; the memory of the service and of the word | an argument list, an environment, `tod.env`, a file under `var/tod`, an output stream, the journal, a fault, a refusal line, a core file |
| model key | `secrets/model.key`; the memory of the service and of a model server on the host; one `Authorization` line of a request, inside TLS or on the loopback | the same places, and: a field of the start's agent value, the launch's words, the peer's process, the inputs file, a prompt, the stored body, the trace's output, a report, a value that the adapter returns |

- **The spellings** that a search reads: the bytes as they stand in the file; their lowercase hexadecimal digits, the sink's form for a payload; their bytes as a JSON list of numbers, the inputs file's form for a stored payload; and for the door key the lines of its PEM body. The bytes that the PEM body decodes to are read by the cases alone, since patterns of lines cannot hold them. The PEM frame lines and an empty line are no pattern: they match every key file.
- **A report's text is searched behind its decoding too:** the payload of each sink line is decoded from its hexadecimal digits and its `text` from JSON, and the decoded text is searched for each secret's bytes as they stand in the file. On the play's hosts the print of `tod ask --read` serves as that decoding.
- **A place is evidence only where it was read.** Each place is recorded as read or unread. A process that forbade core dumps gives its `environ` to root alone, so a case asserts the environment that it handed to a child, and the play's search of `/proc` runs as root.
- **Two controls for each search:** the same search over `secrets` prints both files, and a marker in the person's text is found in the sink by its hexadecimal spelling. A search that finds no key is thereby shown able to find one.
- **Where the search runs.** At the built service, behind each of five runs: a served request, a start refused at each file, a model server that echoes the request's head, a call that ends at 401 and a call that ends at a cut connection. It reads both output streams, every file of the root outside `secrets`, and the argument list and environment that the case handed to the service and to the word, with the launch's words for the peer. On the play's hosts: F-PLAY, steps 4 and 7.

### F-PAGE. The page

One file, `docs/runbook/tod-for-one-person-on-one-host.md`, with one index line in `docs/runbook/README.md`. It holds no command that needs root's rights. The unit's line and `tod.env` stand as text of the page, since `languages.toml` holds no kind for a unit file.

**Its order** is that of a procedure of this repository's runbook: its state in one line (a Linux host that never ran Tod, and a directory on XFS), the steps, the cleanup, and "What was measured". A procedure's one command that sets `data` has no place here: from step 2 on every command runs inside the person's directory, and the index line says so, as it does for the page of the carry word.

**The first part** is the page's section under the heading `## The first answer`. It leads from the first command to the first answer within 40 lines of at most 100 columns, counting every line of the section behind its heading, fence lines and empty lines among them. This command prints the count and each line that is too long:

```bash
awk '/^## /{f=($0=="## The first answer");next} f{n++; if(length($0)>100) print "long: " n} END{print n}' \
  docs/runbook/tod-for-one-person-on-one-host.md
```

Each step ends in one print that the person can read as its good end. "Status 0" is the exit status that `echo $?` prints, as the runbook defines it; a step whose good end is status 0 shows its fault at step 6, by a refusal line of the later part.

| # | Step | Good end |
|---|---|---|
| 1 | the check of the file system, `stat -f -c %T .`, and `systemctl --user is-system-running` | `xfs`; the second print's good words are quoted from the rehearsal (OQ-5) |
| 2 | `umask 077`, the new directory with `secrets` in it, and the copy of the program into it (the copy line holds a placeholder for the source) | `./tod version` prints a line that opens with `version build=` |
| 3 | the `openssl` line that makes the key and the one self-signed certificate, with `basicConstraints=critical,CA:FALSE`, `subjectAltName=DNS:localhost` and `-days 365` | status 0 |
| 4 | `cat > secrets/model.key`, typed at the terminal, so that no key stands in the shell's history; then, for a model server on this host, the line that starts it as the person's user with that file as its key file (the line holds a placeholder for the server's command) | status 0, and the server's own print that it listens |
| 5 | the ten lines of `tod.env` (F-ENV) | status 0 |
| 6 | the unit's line (F-UNIT) | `var/tod/health.json` holds `"status":"healthy"` |
| 7 | the request, `env $(cat tod.env) ./tod ask --port 8443` | the expected print, at status 0 |

**The later part** holds:

- the build of the program as the second way (the repository holds no release to download): `RUSTUP_HOME` and `CARGO_HOME` inside the directory, with a C compiler and `git` as its conditions;
- what one worked price line and a cap mean, with `1` and `1` for a model server on the host; the cap is judged against the hold of a call, which is quoted at the service's output limit of 2,000 tokens, the body's length and the framing's 1,024 input tokens, not at the 512 tokens that the note asks;
- each refusal line with its meaning: `stores: ... file system <type>`, `gate`, `agent: <NAME>: absent`, each fault word of the key files with its path (F-FILE), the two lines for an unset name and a missing file, which differ by the path alone, and the lines of F-START (the absent feature, a session's name beside the secrets, the address, the model key and the trust roots);
- what to do where the unit started and no answer came: `starting` is read again; a refused start is cured and the unit's line said again, since `--collect` unloaded the unit; the three sentences of F-WORD with their acts, a new key file and `systemctl --user restart tod` behind a wrong key among them; behind status 3 the person types the whole command that the word printed, and a report that it does not find may not be visible yet; each ask is a new `id` and can be a new charge; a post to a service that is not configured for the agent ends at status 3 behind the whole wait;
- the replacement of the pair (F-REFUSED);
- the cleanup: `systemctl --user stop tod`, with the unit's main process gone as its good end, the end of a model server that step 4 started, then one command that removes the directory by its printed path only where that path is a directory, no link, and holds `tod.env`; said a second time, the command removes nothing;
- what a copy can do, in plain words (F-REFUSED);
- one sentence that the hosted kind of model was not played, and no more than that;
- the limits: a hosted service receives the text; a key scoped to an organization is not served; a model server that takes longer than 45 s for an answer, as one on a CPU can, gives `fault` with the hold as its cost; a stop or a kill inside a call charges it and leaves the report to the next grant, and where the service itself was killed inside a call the charge can show later; `earlier-run` with a cost of 0 means that no charge is recorded; a report that `--read` does not find is not visible yet or will not come (F-COURSE), and the page names no time behind which a new ask is free of a second charge; a changed cap needs `tod spend` on the stopped root; the unit ends at the last logout; the journal keeps the unit's lines; a process of the same user can read the key files, and root can read them and the swap, so "nowhere else on the host" holds for what Tod writes and against other users; a model server on the host reads `secrets/model.key` as a program of the person's own user; another account of the host can reach the loopback port and hold the listener's connections for a time, and stores nothing; a model server on a loopback port is trusted by that port alone;
- "What was measured" (F-PLAY), which names the played commit and marks what no step played: the replacement of the pair and the key files' refusal lines (shown by cases), the `stores` line (the author's own start in a directory on ext4, on a host whose class the part states), the way to the program that neither host took, and the hosted kind in its one sentence.

### F-PLAY. The play of the page

The play proves two criteria that no case can: the page gives one report with one real answer and its cost on two fresh hosts, timed; and behind the removal the host is as it was.

**The player** wrote and reviewed no line of the page or of the changes, and no author tells the player what to type in the timed step. The page's author writes the other commands ahead of the play: the list script, the search, the two refused requests and the second directory of step 6. They are part of the record and no part of the page, and the player gets them with the page. **A rehearsal** is a run by the page's author on a host that is then discarded: the page's first part; one ask with a wrong key, made by a new key file behind which the model server alone is started again; the act of that end's sentence (`systemctl --user restart tod`) and a second ask that is answered; and the cleanup. It settles OQ-3, OQ-4 and OQ-5, counts for nothing and voids nothing.

**The hosts** are two, aarch64 and x86_64, that never ran Tod, each with a home on XFS, a login over ssh with a user manager, no swap, no cloud role and no metadata service that answers. Where a host is started with a role, the role is taken off and the metadata service is switched off ahead of the play, and both are read back. The entry state is also read on the host as the player's user, twice: before the first clock reading and after list B, one request to the link-local metadata address must get no answer. A host on which a role still stands does not count for C1: its run is void, and another host is taken.

**The steps.**

1. The conditions that stay on the host: `cc` and `git` where the program is built, and, as the model that needs no account, the program and the model file of a model server that serves `POST /v1/messages` on the loopback and checks a bearer key from a file whose path it is given (`llama-server --api-key-file`). The page's step 4 starts it as the player's user with `secrets/model.key` as that file, so each secret stands in one place. The key is one made for that host alone. No hosted service is played.
2. List A, as root, with no directory and no program of the increment on the host, behind the player's first login and logout, with one idle session open. One script, whose text the record holds, makes every list under `LC_ALL=C`, sorted, onto standard output, so that a list is no file of the host: path, type, mode and owner of each file, and for a regular file its size and modification time, over the root file system, `/run/user/<uid>` and each other mounted file system that holds a path the player's user can write; without `/proc`, `/sys`, `/dev`, the journal's directory and the login records. List A holds no path named `tod` below the home, and `journalctl --user -u tod` prints no entry. Then the control: the player logs out and in again with no other command, and the script makes list A'.
3. A clock reading, the page from its first command to the printed answer, a clock reading. Between the two readings the player runs the page's commands alone; the copy line of the program and the line that starts the model server, each filled in ahead of the play, are the two lines that the page holds with a placeholder. The player goes on only behind each step's good end.
4. With the unit up: `ss -ltn` shows the listener at `127.0.0.1:8443` alone. Then the search for the two secrets (F-SEARCH), by `grep -rlF -f`, which prints the names of matching files alone: over each process's `environ` and `cmdline` as root, the journal's text, the directory without `secrets`, the home with the shell's history, `/tmp`, `/var/tmp` and `/run/user/<uid>`, and the print of `tod ask --read` for the served `id` (F-SEARCH). The search's script hands the patterns to `grep` through a pipe from the files of `secrets`, so that no further file of the host holds a secret: for each secret its lines as written, their hexadecimal spelling and their JSON list; no line of the PEM frame and no empty line. The record holds a hit by its path and never by its line, and each place as read or unread.
5. Two refused requests by `curl`, one with no certificate and one with a second certificate, with the sink's line count before and behind. The old and the copied proof are shown by cases, not by the play.
6. The cap under one call's hold, in a second fresh directory, port and unit name with `TOD_SPEND_CAP=1`: no call goes out, and the report says why.
7. The stop, and the search again.
8. The page's cleanup, once for each directory and unit that the play made.
9. List B, by the same script in the same login state, and its difference from list A.

**The difference.** Each line of it gets the first class that fits, in this order, fixed ahead of the play. The play's own: the model server's files, named in the record. A host service's: the path's owner is another user, the player's user can write neither the path nor its directory, and the record names the service. The session's: a path that also differs between list A and the control list A'. The page's: every other line, a path at or below a directory of the play and a path of the unit below `/run/user/<uid>` among them. One line of the page's class fails the criterion for that host. The journal's directory and the login records stand outside the lists by name, and the page says that the unit's lines stay in the journal.

**A run does not count** where the player wrote or reviewed a line of the page or of the changes; ran between the two clock readings a command that the page does not hold; used a host that had run Tod; took list A behind the directory's making, or the lists by two scripts or in two login states; where the metadata service answered at either read, or a role stood on the host; where the record holds any part of a secret; or where the played program is not the file whose commit and sum the record names. Each command that the player needed in step 3 and the page lacks is a finding against the page, fixed in the page's pull request, and the play of that step is repeated on a host that is fresh again.

**The record** stands outside the repository, one for each host. It holds: the page's commit as played; the program's commit and sha256, and whether it was copied or built; the date; the host's class (architecture, distribution, kernel, file system, systemd, `openssl`); the two prints of the read-back (the role off, the metadata service off); the model; for step 3 each typed line with its status and its good end, and the clock at the first line and at the answer; for steps 4 to 9 each command with its status, the list script, each list's line count and sha256, and the classed difference; and one result, pass or fail, with the limits listed apart. It never holds any part of either key, a matched line of a search or a pattern.

**"What was measured"** on the page, and the pull request's description, hold for each host: the played commit, the date, the host's class, the two prints of the read-back with each account's and each host's name written `<account>` and `<host>`, whether the program was copied or built, the model, both clock readings and their difference, and the classed difference of the two lists, with the login name written `<user>`. Each figure is one run and no bound. Between the played commit and the pull request's head the page changes inside "What was measured" alone, and nothing changes under `crates/` or in `Cargo.lock`; a changed first part or a changed cleanup is played again. The pull request leaves draft where both hosts read pass and no line of either difference is the page's.

## 3. What the code keeps today: facts, landed checks and differences

Each record is a claim about the landed code with its evidence: a stable id and slug, the guarantee with its quantification, the check and its semantics (`always`: it holds whenever evaluated), the faults and states that the check needs, the place in the code, and the landed check, which is unaudited. The increment rests on each and changes none, but for the three pins of 3.4. Each refusal line that a record quotes stands on standard error behind the prefix `tod serve: `. Confidence is high for each unless a record says otherwise.

### 3.1 At the door

**EX-1 `gate-admits-the-pinned-certificate-by-bytes`** (safety, `always`). A wired gate classes a connection as verified only where the TLS library verified the presented chain against the anchor and the chain's first certificate equals a certificate of the anchor's bundle byte for byte; the anchor is a list of one or more certificates, and every other completed handshake is direct and reads the refusal. Needs: no certificate; a certificate that verifies and equals none; the pinned one as control. Place: `gate.rs:387-395,410-416`. Landed check: L:3059, L:3086, L:3109, L:3196. Open: no landed fixture holds an explicit `CA:FALSE`; the one pinned certificate that is admitted as a client's holds no extension; and none serves one certificate as chain, anchor and client certificate. M1's first case is the first evidence.

**EX-2 `one-refusal-and-two-counts`** (safety, `always`). Every request that the gate refuses reads the same bytes (`403` with a length of 0 and `Connection: close`) and moves exactly one of the two counts by one; a connection that ends ahead of the gate's judgment writes no HTTP byte and moves neither. Needs: each cause on either kind of connection; a failed handshake; plain HTTP bytes. Place: `gate.rs:97-114,398-408`, `server.rs:248-261`. Landed check: L:962, L:4762, L:3248, L:576, and the gate's own target. Note: the health document shows the counts of the loop's last pass.

**EX-3 `start-refuses-a-pin-no-client-can-present`** (safety, `always`). A wired start ends at status 1 with `gate: the trust anchor: Anchor`, ahead of the bind, where every pinned certificate is an authority, lacks client authentication in a stated key usage, or stands outside its period at the start's clock reading. Needs: a bundle of one authority; one past its last day. Place: `gate.rs:367-383`, `wire.rs:304-314`. Landed check: L:4830, L:4897, L:4967. Open: a bundle of one valid and one expired pin starts; that a client with the expired one ends in the handshake has no case (F-REFUSED, row 6).

**EX-4 `one-principal-header-on-a-verified-connection`** (safety, `always`). On a verified connection the gate admits only a head with exactly one `x-tod-principal`, whose value holds 1 to 2,048 bytes of 0x21 to 0x7E and no comma. No handler reads the value. Place: `gate.rs:428,462-471`. Landed check: L:3373, L:3508, L:3567.

**EX-5 `every-handshake-is-full`** (safety, `always`). The listener keeps no session and sends no TLS 1.3 ticket, so each connection makes a full handshake under TLS 1.2 and 1.3. Needs: a client that offers a stored session. Place: `server.rs:191-192`. Landed check: L:1018, L:3717. Open: early data has no line and no case; no case writes recorded bytes to a new connection. The landed tape of the bytes that a client reads (L:2933-2973) is prior art for M1's tape.

**EX-6 `one-request-a-connection-under-three-deadlines`** (safety, `always`). A connection serves at most one request and one answer with `Connection: close`. The handshake and the head end by 10 s, the body by 30 s, the answer's write by 40 s, each from the accept. Place: `server.rs:22-29,229-279,427-474`. Landed check: L:529, L:4600, L:717, L:4276, L:4311. A client therefore opens one connection for each request.

**EX-7 `three-source-scans-of-the-listeners-target`** (safety, static). (a) No `.rs` file under `crates/` names a certificate verifier of its own or a `danger` item of the TLS library. (b) Every manifest line that names `rustls` holds `default-features = false` with exactly `ring`, `std`, `tls12`, and three manifests name it. (c) The `src` trees bind a listening socket in two files alone, and `wire.rs` holds exactly two lines with `bound(`, by their landed text. Needs: an edit. Place: L:1453-1465, L:1894-1938, L:1760-1838. What it asks of the increment: the word pins by its root store; the optional `rustls` line keeps the form, and no fourth manifest names `rustls`, as a dev-dependency either; every stand-in listener lives in a `tests` tree, since the scan of bind sites reads each `src` tree with its unit-test modules; M2 keeps both texts of `bound(` and adds no line of `wire.rs` with a name that ends in `bound(`.

**EX-8 `reader-read-is-bounded-zeroed-and-faults-are-bare-words`** (safety, `always`). `Reader::read(reference, kind)` returns a value of at most 16,384 bytes as a zeroed string, reads at most one byte past the bound, starts no child for a reference outside its grammar, refuses under the sealed kind a value that is not stored sealed, and reports each failure as one of eight faults that hold no data and print one lowercase word. The bound counts the platform client's whole output. Place: `reader:21,111-135,197-204,446-449,543-560`. Landed check: R:405, R:473, R:519, R:539, R:615, R:1106, R:1301. The type also holds `operate` and `post`.

**EX-9 `a-start-forbids-dumps-then-reads-key-chain-anchor-in-order`** (safety, `always`). A start forbids core dumps before it touches the root. Behind the open of the data directory it reads the key as sealed, then the chain and the anchor as plain, ahead of the bind. A fault ends the start at status 1 with `<listener|gate>: the <key|chain|anchor> reference: <word>` and a health file that reads `unhealthy` with that reason; an unset key or chain reads the word `absent`. Place: `serve.rs:484-515`, `wire.rs:277-296`. Landed check: SV:8703, the unit case of `serve.rs:539`, the host crate's case of `forbid`. The landed entry for cases, `entry`, calls no `forbid`.

**EX-10 `first-start-refuses-off-xfs-and-a-foreign-entry-and-builds-nothing`** (safety, `always`). On a root with no data directory the set-up refuses a file system of `var/tod` that is not exactly `xfs`, with `stores: <var/tod>: file system <type>`, and then an entry of `var/tod` that no start makes; either refusal builds nothing. On a root with a data directory it judges the file system of four directories and no names. Place: `setup.rs:273-283,353-365,613-624`. Landed check: SP:4668, SP:4793, SP:1097, SP:1135. The ground stands in decision 304, lines 52-55: a fault run lost acknowledged items on ext4.

**EX-11 `intake-door-takes-three-members-and-holds-other-feeds`** (safety, `always`). `POST /v1/intake` answers 202 behind one append for a body that is one UTF-8 JSON object with `v` 1, a `feed` and an `id` of 1 to 256 bytes, and 400 with nothing appended for every other body; ahead of a start's settled write each post reads 503. A routed endpoint sends a bundle, and an envelope of the bundle's feed whose `body` is `null`, to the triage source and every other envelope to the held source, so a body of the feed `ask` is held today. The route refuses exactly what the door refuses. Place: `intake.rs:23-54,72-81`, `route.rs:49-68`, `envelope.rs:33-52`. Landed check: E:818, E:1078, the route's unit cases.

**EX-12 `one-id-one-event-per-source`** (safety, `always`). Take-in stores at most one event for a pair of source and `id`, however often and with whatever bytes the `id` is posted; each repeat is answered 202, takes one position of the spool and leaves the first event. The key is one namespace across the feeds of a source. Needs: a repeat with another body, behind a handled event, across a kill. Place: `crates/tod-kernel/src/intake/mod.rs:213-230,293-315`; decision 219. Landed check: E:1139, E:2415, E:3454.

**EX-13 `reports-page-is-whole-lines-with-one-fact-each`** (safety, `always`). `GET /v1/reports` answers the sink's complete lines in file order from the cursor, at most `limit` of them (1 to 1,024), with one fact a line, a `cutoff` and a `next` that is `null` exactly where the cutoff is reached. A sink line holds its key, its destination, the payload as lowercase hexadecimal digits, the payload's hash and a receipt. A limit or a cursor outside its bounds reads 400; an unreadable sink, a failed store read or an eighth read beside seven reads 503. Neither the sink nor the endpoint bounds a payload: the 32,768 bytes are the triage course's own bound. Place: `reports.rs:97-131,163-189,310-328`. Landed check: the page cases of the endpoints target.

**EX-14 `a-lines-cost-stands-behind-the-next-covering-scan`** (liveness with a bound). A line's cost is `null` until a scan of the trace entries covers it; a read of the line's page scans where the last scan ended at least its rest back, the greater of 10 s and twenty times that scan's length. The figure is the sum over the task's trace entries at that scan, and a later scan can raise it. A read behind the cutoff holds no line and scans nothing. Place: `reports.rs:25-27,196-260`. Landed check: the facts cases of the endpoints target.

**EX-15 `environment-is-read-in-main-by-a-closed-list`** (safety, static). The sources of the package `tod` and of the reader's crate read the environment at 18 named places, each once, all in `main.rs`. Needs: an edit. Place: SV:936-958, SP:658-680. Landed check: SV:994, SP:716. A new name fails both cases in every build until their lists gain it.

**EX-16 `an-unknown-word-is-usage-at-2-and-a-held-root-is-3`** (safety, `always`). A line whose first word is none of the binary's words ends at status 2 with the usage line; the binary's statuses are 0, 1, 2 and 3, and 3 means a root that another process holds, but for one hidden word of the drills. Place: `cli.rs:276-370`, `main.rs:64-68`, `crates/tod/src/operator.rs:29-35`. Landed check: the unit cases of `cli.rs`, E:4219.

### 3.2 Around a model call and a task

**EX-17 `answer-cost-at-or-under-quote`** (safety, `always`). Every answer that the adapter returns costs at most the quote of its own request, whatever the client returned. Needs: an answer whose counts price above the quote. Place: `cli/lib.rs:126-130,159,201-204`. Landed check: rule 2 of the port's suites; the adapter's exchange cases.

**EX-18 `correlation-id-spent-ahead-of-every-check`** (safety, `always`). `call` and `forward` spend a correlation id in one set ahead of every check and send, so a second use on that adapter value sends nothing and reads `Invalid`. The set lives in memory, and the kernel mints a fresh id for each call, so this rule stops no second call across grants or restarts. Place: `cli/lib.rs:100,132-135`; `provider.rs:142`. Landed check: rules 3 to 5 of the suites.

**EX-19 `forward-hands-the-seam-a-checked-body-or-nothing`** (safety, `always`). `forward` calls the seam with exactly the request's body bytes, and only for a body that passes the closed form: one JSON object with one version member of the form's own text, one `max_tokens` from 1 to the policy's limit, one `messages`, no `model`, no `stream`, and listed members alone; optional `system` and `tools`; free parts `tool_choice`, `stop_sequences`, `temperature`, `top_p`, `top_k`, `thinking`. A key written with an escape is the key it decodes to. Place: `cli/lib.rs:229-247`, `cli/form.rs:9-18,36-48,108-150`. Landed check: the adapter's conformance cases. The check gives exactly one version member at the body's level, which the wire body's cut rests on.

**EX-20 `each-ending-has-one-class-one-charge-and-fixed-words`** (safety, `always`). An exchange with no answer reads one fault class chosen from the ending, charges zero for `Invalid`, `Unauthorized`, `Throttled`, `Overloaded` and `TooLong` and the hold for `Server` and `Unknown`, and carries one of the adapter's fixed texts as its detail. The seam's endings are four: an exit status, `Killed`, `NotStarted`, `Held`. The function that maps an ending names each variant with no arm for the rest, so a new variant fails the build until it has its rows. The answer's bound is 1,048,577 bytes. Place: `cli/ended.rs:17,131-145,168-212`, `cli/lib.rs:62-74`, `port:116-140`. Landed check: the adapter's exchange cases; `port:749`.

**EX-21 `forms-and-the-region-budget-stand-ahead-of-every-client`** (safety, `always`). For every client the adapter refuses ahead of an attempt a model or a region outside its form and units above a region's room in its window. A call's units are its length, the framing of 1,024 input tokens and the request's output limit, which is the policy's 2,000. The adapter holds its client as a boxed trait object, so a second client changes no function of it but the two that read an ending. Place: `cli/lib.rs:96-124,137-150`, `cli/budget.rs:27-53`, `cli/child.rs:45-57`. Landed check: the child's budget cases.

**EX-22 `a-provider-call-reserves-before-it-records-or-sends`** (safety, `always`). A provider call quotes the body at the policy's output limit, reserves the quote against the cap of the task's scope, then records the body, then forwards at most once. Where the reservation is refused, no part of the body is stored and nothing is sent. Needs: a cap under one quote; two calls that overlap at the cap; a kill ahead of each commit. Place: `provider.rs:133-181`. Landed check: the kernel's acceptance cases of a provider call and of the cap.

**EX-23 `an-over-cap-refusal-notes-one-budget-alert-a-scope-version`** (safety, `always`). The first over-cap refusal at one version of a scope's row commits one budget alert, and each later refusal at that version commits nothing; `tod status` prints it as `alert kind=budget`. Place: `crates/tod-kernel/src/spend/mod.rs:147-166`. Landed check: the cap's acceptance case.

**EX-24 `busy-means-nothing-was-forwarded`** (safety, `always`). A provider call that reads `Refused(Busy)` forwarded nothing; contention behind the send reads `OutcomeUnknown`. The peer repeats a call once behind `Busy`. Place: `provider.rs:162-180`, `relay.rs:522-524`, `crates/tod/src/peer/mod.rs:269-271`. Landed check: the takeover acceptance cases.

**EX-25 `a-fault-s-class-decides-the-reply-and-the-run-s-end`** (safety, `always`). Under a provider policy `Invalid` reads `Refused(Invalid)` and the run goes on; `Unauthorized` ends the run at a model stop with no reply; `Throttled` and `Overloaded` read a recovery to back off, `TooLong` one to compact, `Server` and `Unknown` one to retry; an answer whose stop is a refusal is handed over and the run then ends at a refused answer, and no later request of that run is served. `Refused(Denied)` is one reply for the cap, a read denial and a store's pause. A model call, the other kind, reads `Refused(Invalid)`. Place: `relay.rs:324-415,511-540`, `worker/mod.rs:143-146,621-630`. Landed check: the takeover acceptance cases.

**EX-26 `the-grant-count-has-three-writers`** (safety, `always`). `grants_since_step` is 0 on a new task, the count read plus one behind each granted claim and 0 behind each committed step; every other commit keeps it. A wake context holds the stored task row whole, loaded when the run wakes under its lease, so a course reads there the count that the grant stored. Place: `crates/tod-core/src/records/day_one.rs:106-120,389`, `crates/tod-kernel/src/leases/mod.rs:102`, `crates/tod-kernel/src/tasks/mod.rs:387`, `crates/tod-kernel/src/tasks/wake.rs:55-80`. Landed check: the claim-bound acceptance cases; the kill cases of the service.

**EX-27 `a-running-task-is-granted-again-only-past-its-lease-and-its-rest`** (safety, `always`). A run that ends with no step writes no row, so the task stays running under its lease of 30 s and is granted again from the lease's end on, at most the loop's idle wait of 5 s later; from the eighth such grant on it rests 300 s and more. Place: `crates/tod-core/src/verbs.rs:15-36`, `crates/tod-kernel/src/worker/inbox.rs:421-446`, `run.rs:30,532-544`. Landed check: the claim-bound cases; the start target's case of eight ends. Nothing was measured on a host.

**EX-28 `a-task-holds-one-report-operation-and-a-wake-reads-it-first`** (safety, `always`). The id of a task's effect of the kind `report` to one destination is a function of the task, the kind and the destination, so a task holds at most one such operation, and the file destination holds one line a key. At a wake the triage course exits with no step at an operation that is `Failed`, `Unknown` or not its own, sends an unsettled own operation again (an `Intended` one with its stored bytes from the inputs file, where they hold by their hash), finishes behind a confirmed one, and reads its delivery only where no operation stands. Place: `judgment.rs:112-126`, `course.rs:112-183,285-304`, `inputs.rs:176-205`. Landed check: the course's unit cases.

**EX-29 `a-task-is-launched-only-where-its-scope-publishes-to-private-alone`** (safety, `always`). A launch makes no file and no run for a task whose scope's authority is not exactly a read of its own compartment and a publish to the private sink. Place: `launch.rs:94-135`. Landed check: the start target's launch cases.

**EX-30 `the-inputs-file-is-bounded-and-private`** (safety, `always`). A launch writes the inputs file new at mode 0600, at most 164,368 bytes by a compile-time assertion; a longer file is refused, and the peer then ends with no step. A peer that cannot read its inputs ends with no request. Place: `inputs.rs:91-155`, `launch.rs:182-203`, `crates/tod/src/peer/host.rs:52-58`. Landed check: the start target's cases of the triage arm, the figure among them.

**EX-31 `a-start-is-configured-by-all-its-names-or-by-none`** (safety, `always`). With none of the agent's ten names set a start is unconfigured; with any set, each needed name stands in its form or the start ends at status 1 with `agent: <NAME>: absent` or `agent: <NAME>: outside its form`, ahead of any path. A build without `agent` answers a set name with `agent: the feature agent: absent from this build`. A configured start also needs a program that a session's unit can show, and a session's unit refuses a root below a home. Place: `agent.rs:36-38,68-161`, `launch.rs:63-69`, `crates/tod-sandbox-unit/src/unit.rs:9-10,41-44,82-85`. Landed check: the start target's configuration cases.

**EX-32 `the-manifests-pin-what-a-build-reaches`** (safety, static). The closure of `default` with the features of seven kept target tables reaches no name of the child-process runner, and the target `start` alone is gated. The features target walks the closure of each target's required features, and asserts that the closure of `start`, which holds `agent`, reaches the runner; no landed case asserts what the closure of `agent` must not reach. The package takes the adapter as an optional dependency with default features on, and the adapter's manifest holds no feature table. The lock file holds `httparse`, `zeroize` and `rustls`. Place: `crates/tod/tests/features.rs:32-189`, `crates/tod/Cargo.toml:105-128,147`. Landed check: the features target.

### 3.3 Where a text and the code differ

- **Early data.** No line of the listener sets it, no case reads it, and no decision file names it; the code relies on the library's default for a server. M1's decision file names the default (section 1).
- **"One function."** A landed decision file says that the reader holds one function; the code holds three (`read`, `operate`, `post`). F-FILE says what the two others answer under the file form.
- **The word `absent`.** It stands today for an unset name (`listener: the key reference: absent`). The file form adds it for a missing file, with the path in the line.
- **The run's end at a model stop.** The landed text of that end names a fault of the class that stops; under a provider call the class `Invalid` ends no run, so a 400 or a 404 of the model's interface reads `Refused(Invalid)` inside the same run, and a refused credential alone reaches the stop.
- **The call bound.** The kernel bounds one call's time at 60 s, and a landed case holds the service's deadline of 45 s with its allowances under it. A name's resolution stands outside that sum (F-WIRE).

### 3.4 Three landed pins that the increment widens, and the landed shapes that it keeps

Every landed case passes with no assertion weakened. Three landed pins hold a source text, a closed count or a figure that the increment must widen; they stand in four landed cases and one compile-time assertion. Each edit is named in its pull request and in its decision file, as the landed change that first added reads of the environment did:

| Pin | Where it stands | The edit | Milestone |
|---|---|---|---|
| the closed list of environment reads (18 today) | SV:994 and SP:716, by their lists at SV:936-958 and SP:658-680 | three names more, 21 in all: `TOD_SECRETS` in M2; `TOD_MODEL_URL` and `TOD_MODEL_KEY` in M4; each read once in `main.rs`. The word takes `TOD_TLS_KEY` and `TOD_TLS_CERT` from their one landed place | M2, M4 |
| the count of the reader's fault words | R:1106, with the list at R:35 and the message at R:1108 | eight words stay for a build without the reader's feature `files`: the landed case gains one attribute that keeps it to such a build, and its assertions stay; under the feature the words are fifteen, and a second case pins that count; each fault keeps its own bare word | M2 |
| the bound of the inputs file | the compile-time assertion at `inputs.rs:94,101`, and the case at `crates/tod/tests/start/triage_arm.rs:405` | 164,368 stays for a build without `personal`; the landed case gains one attribute that keeps it to such a build, and its assertions stay; under `personal` the figure is 213,520, and a second case pins it | M4 |

**Landed shapes that stay.** Each is named whole by landed test text, so a new field or parameter on it fails the build of a landed target in every build, also behind `personal`, since the lint line builds every target with every feature:

| Shape | Named whole at |
|---|---|
| the parameter list of `tod::serve::entry`; the fields of `tod::serve::Host` and of `tod::serve::References` | SV:1994-2027 |
| the fields of `tod::serve::Reads` | `crates/tod/tests/service/stand_in.rs:291-298` |
| the six parameters of `wire::wire` | `crates/tod/tests/service/root.rs:142`, `crates/tod/tests/shadow.rs:268`, `crates/tod/tests/start/configuration.rs:236`, `crates/tod/tests/start/configured.rs:246` |
| the fields of `Agent` and of the adapter's `Values` | `crates/tod/tests/start/configuration.rs:107-121` |
| the signature of `bound` and its one call in `wire.rs` | L:1776-1788 |

The parsed arguments of a start are built by the parse alone and hold private fields, and the landed `served` already sets the agent's value and the projects on them behind the parse (`crates/tod/src/serve/args.rs:46-57`, `serve.rs:341-342`). A value carried there touches no landed test file (F-START). The path of a refused file reaches `bound` through the reader or the arguments, since its signature stays.

M3 edits two landed functions of the adapter that serve every client, the one that hands an output to the answer reader and the one that maps an ending to a fault, and the seam's doc sentence (Q5); the adapter's landed cases pass unchanged. The target `start` stays the one test target whose required features reach the runner (`crates/tod/tests/features.rs:183-187`), so the increment adds no test target that requires `personal`.

## 4. Proposed obligations for the new behavior

Each record is a design obligation for code that does not exist at the commit read. It holds: a stable id and slug; the boundary of its check in brackets; the obligation with its quantification; the check; a legal witness; a smallest falsifier, which is a wrong build or state that the check must catch; what the check needs so that it is no empty pass; and what it serves (R and AE of the body, K its decisions, C the six criteria). The boundary names where the check stands, not its form: the choice of a test's form is each ticket's, through its review of the testing approach.

The boundaries: **listener** is the listener's own test target; **reader** and **adapter** are a crate's own cases, those of a new form under the crate's feature (V13, V14); **course** is the course over a scripted host; **service** is the built service over files with a stand-in model server on the loopback, in the target `start` under `personal`; **word** is the built `tod ask`; **play** is F-PLAY. A check at the service stands at the entry in the case's process where the case hands in the client's path, the clock, the roots' paths or the launch hook (PO-3, PO-25, PO-26, PO-31 and the reads of PO-2), and at the built binary in a child where it reads a status, a stream, an argument list or an environment (PO-8, PO-11, the error stream of PO-27, PO-47). Almost every record is a safety record that holds whenever it is evaluated; PO-34 holds the one bounded liveness clause.

### 4.1 M1: the admission

**PO-1 `three-roles-and-a-list`** [listener; service in M2]. For every start over files, the chain, the anchor and the word's client certificate are three roles under two names, which name one file here; a connection is admitted exactly where its leaf equals an entry of the anchor's bundle. *Check:* at the listener, one self-signed certificate with a critical `CA:FALSE`, `DNS:localhost` and no extended key usage serves as chain, anchor and client certificate, and a client that trusts it as its one root and presents it is admitted under TLS 1.2 and 1.3; at the service, from M2 on, a start whose anchor file holds another certificate than its chain file admits the holder of the anchor's certificate. *Witness:* one file in three roles. *Falsifier:* a start that takes the chain as the anchor; a word that takes its client certificate as its root. *Needs:* two certificates for the second case. *Serves:* R4; K3; AE5's ground; C2.

**PO-2 `refused-request-stores-nothing`** [listener: rows 1 to 5 by the landed cases, rows 6, 8 and 9 in M1; service in M5 for rows 1, 5 and 7]. For each row of F-REFUSED the answer and the counts are as its row says and the handler is not called; for one row of each class that reaches the service, the reads of F-REFUSED are equal before and behind it. *Check:* at the listener, each row with the bytes that the sender reads, the two counts and the handler's count at 0, the tape once from each TLS version; row 7 is there the landed row of a certificate of another key. At the service, the reads around row 1, row 5 and row 7 with its restart. *Witness:* an admitted post in the same case changes the reads. *Falsifier:* a gate that reads a body ahead of its verdict. For rows 8 and 9 no setting of Tod's own is a falsifier: they show the library's fresh handshake, and the guard of the listener's setting is the landed EX-5. *Needs:* the admitted post and a pass with no request as controls; the read behind taken after one more pass of the loop; handshake bytes of the listener that show the taped connection reached it; for row 6 an anchor file of two certificates, one of them past its last day. *Serves:* R5; K3; AE5; C2.

### 4.2 M2: the reader's file form and the feature

**PO-3 `one-name-one-form`** [service]. For every start of a build with `personal`: with `TOD_SECRETS` set every reference is read through the file form and no child is started for a read; with it unset every reference is read through the platform form and no file of a secrets directory is opened. *Check:* with the name and a client path that names no program the start reaches `healthy`; without the name, with the same path and a valid `secrets` directory in the working directory, the start ends at status 1 with the landed line of a client that does not start; `operate` and `post` of a reader built by `Reader::files` return `start` and start no child. *Witness:* the first start. *Falsifier:* a build that tries the file where the client fails. *Needs:* the valid directory in the second start. *Serves:* R1, R3; K2.

**PO-4 `file-admitted-iff`** [reader]. For every state of the directory and the file, the file form returns a value exactly where F-FILE admits it. *Check:* each admitted row returns the file's bytes and each refused row an error. *Witness:* files at 0600 and 0400 in a directory at 0700. *Falsifier:* a mask of `0o777`, which admits 04600; a followed link, which admits a link to a valid file. *Needs:* the rows 0640, 0604, 0644, 0700, 04600, 0200, a link whose target is itself admissible, a second name, a directory at 0750, a link to a valid directory. *Serves:* R2; K2; AE6.

**PO-5 `each-state-its-word`** [reader]. For every refused state the fault is the one word of F-FILE, a state that breaks several rules gives the first of its order, and a FIFO or a directory in the file's place gives `kind` without a wait. *Check:* the exact word of each row, two rows that break two rules among them; the FIFO row returns inside the case's own bound with no writer on the FIFO; the word `owner` is read at the judgment of a descriptor's metadata, since a case with no capability cannot make another owner's file in its own directory. *Witness:* a FIFO with no writer gives `kind`. *Falsifier:* an open that waits on the FIFO; one word for two rows to which F-FILE gives two words. *Needs:* a bound in the FIFO case. *Serves:* R2; K2.

**PO-6 `bound-and-zeroed`** [reader]. For every read of either form at most the bound plus one byte leaves the source, a source of the bound's size is returned, one byte more is `long`, and the bytes stand in zeroed buffers of one allocation alone. *Check:* one table for both forms; the file form reads through the landed bounded read, whose landed case counts the source's position, and its rows are a file of 16,384 bytes (returned) and one of 16,385 (`long`). *Witness:* a file of 16,384 bytes. *Falsifier:* a read of the whole file into a plain string. *Needs:* both rows. Under the platform form the bound counts the client's whole output, so the row reads "a source of the bound's size". *Serves:* R1; K2.

**PO-7 `no-part-in-a-fault`** [reader, service]. For every refused read, the fault, the refusal line, both output streams and the health file hold no part of a file of the directory, in each spelling of F-SEARCH; the platform form's landed line stands byte for byte. *Check:* a file that holds a marker is refused by each row that read it (`mode`, `long`, `answer`), and the marker is absent from the fault's debug text, both streams and the health file; AE6 reads the exact line. *Witness:* AE6. *Falsifier:* a fault that carries an I/O error or the UTF-8 error with its bytes. *Needs:* rows where the bytes stood in memory at the refusal. *Serves:* R2, R17; AE6; C3.

**PO-8 `feature-absent-refusal`** [service as the built binary, in a default and in an `agent` build]. For every start of a build without `personal` in which `TOD_SECRETS` or `TOD_MODEL_URL` is set, with any value, the start ends at status 1 with exactly the one line of F-START that names the absent feature, and the root holds no new path. *Check:* the status, standard error equal to the one line, and the root's listing equal before and behind. The rows of a default build stand in a target with no required feature, after the landed case of an absent feature `agent`; the rows of an `agent` build stand in the target `start`. M2 holds the rows of `TOD_SECRETS`, M4 those of `TOD_MODEL_URL` and of both. *Witness:* the same build with neither name starts as today. *Falsifier:* a build that passes the name over; one that refuses behind the making of the root. *Needs:* an empty root; a row for each name alone, for both, and for a name with an empty value. *Serves:* R3, R21; K1; AE8; C6.

**PO-9 `secrets-bar-a-session`** [service]. For every start of a build with `personal` and `TOD_SECRETS` set, a `TOD_AGENT` or a `TOD_UNIT_WRAP` that the environment sets ends the start with its line of F-START, ahead of any path and of any read of a file of the directory. *Check:* in M2, each of the two names beside `TOD_SECRETS` gives status 1, its line and an unchanged listing; in M4, `TOD_SECRETS` with `TOD_MODEL_URL` and neither name gives `healthy`. *Witness:* the last start. *Falsifier:* a build that fills the fixed values first and then refuses every start over files. *Needs:* all three starts, since each alone passes on one wrong build. *Serves:* R3; K11; C3.

**PO-10 `closure-reaches-none`** [the features target, in the workspace line; one print]. For every build whose features are the closure of `default`, of `agent` or of a kept test table, whichever packages it builds, no code of `personal`, of the reader's `files`, of the adapter's `http` or of the optional `rustls` of `tod` is compiled. *Check:* the closure over the feature table reaches none of the four; the reader's crate and the adapter hold no default feature; the pull requests of M2, M3 and M4 each show the print of `cargo tree -e features -p tod --features agent`, equal to the print at its base; in M4, the optional `rustls` line holds the three features that the landed scan asks. *Witness:* the manifest of F-BUILD. *Falsifier:* a default feature `http` of the adapter, under which a build of the whole workspace compiles the client into a `tod` with `agent` alone. *Needs:* the read of the two crates' feature tables. *Serves:* R21; K1, K4; C6.

**PO-11 `dumps-forbidden-before-a-read`** [service, word]. For every start through the new start and the new entry, and for every run of the word, core dumps are forbidden ahead of the first open below the secrets directory. *Check:* in M2, the healthy service reads a hard core limit of at most 1 byte, and a start whose `forbid` fails ends at status 1 and opens no file of the directory; in M5, the waiting word reads the same limit, and the word's entry with a failing `forbid` and both files at mode 0640 ends with the line of `forbid` and not with the word `mode`. *Witness:* the landed `start`. *Falsifier:* a new entry that mirrors the landed entry for cases, which calls no `forbid`; a word that reads a file first. *Needs:* a host whose hard core limit is above 1 byte, which the check list asks of the workspace's line and which the line of V12 now needs too. *Serves:* R16, R17; K12; C3.

### 4.3 M3: the HTTP client

The stand-in is a server on `127.0.0.1:0` in a thread of the case, with a script of raw answers and moves and a record of each request's bytes. It stands in the adapter's `tests` tree, since the landed scan lets no `src` tree bind a listening socket. The adapter's manifest names no TLS crate, so the adapter's cases run over plain HTTP; the rows that need a handshake stand with PO-25 and PO-45 in the package `tod`, whose dev-dependencies hold the TLS library. The grammar of an answer is the library's, so a record of this section states what the client's caller observes and no rule of the grammar. Each ticket names the obligation of each group of its cases, and a group whose obligation another group shows goes.

**PO-12 `at-most-once`** [adapter]. For every attempt and every ending the client opens at most one connection, sends at most one request on it, follows no redirect, and the connection is closed when the attempt returns. *Check:* the server counts at most one connection and one head for each attempt under each script (a reset behind the head, a 503 with `retry-after`, a 429, a 401 with a body that the client leaves unread, a 3xx whose `Location` names a second listener that counts 0), and reads the connection's end once the attempt has returned. *Witness:* a 307 gives `Unknown` and the hold, and the second listener counts 0. *Falsifier:* the library's default of followed redirects; a connection kept for a later attempt. *Needs:* the second listener. *Serves:* R6, R7; K4, K6.

**PO-13 `nothing-handed-over-zero`** [adapter; the handshake's rows in the package `tod`]. For every attempt, `Held` and `NotStarted` are returned only where no request byte was handed to the stream, and every failure or deadline from the first request byte on returns `Killed`. *Check:* for a refused connection the stand-in recorded 0 request bytes and the ending is `Held`; for a connection that ends with nothing read, inside the head and inside the body, the ending is `Killed` and the adapter gives `Unknown`; in `tod`, a server under another root and a peer that speaks no TLS give `Held` with 0 request bytes, and a connection closed behind the handshake gives `Killed` (PO-25). *Witness:* a refused connection gives `Held`, `Overloaded` and a charge of 0. *Falsifier:* an ending taken from the kind of the library's error, which reads the same for a refused connection and for a cut behind the request; a mark below the TLS connector, which the handshake's bytes set. *Needs:* a peer that closes behind the request; the rows under TLS, since the mark's place shows there alone. *Serves:* R7; K4, K6; the port's charge rule.

**PO-14 `status-table-total`** [adapter]. For every status code the fault is the class of the code's row of F-END, a code that no row names gives `Unknown`, and `Status(200)` alone reaches the answer reader. *Check:* the function that maps a status is compared with the table for every `u16`, the table written once in the case; at the wire, a 429 and a 502 show that the status read is the status mapped, and a 101 and an interim head ahead of a 200 end as the table says for what the library returns. *Witness:* 429 gives `Throttled` and 0; 529 `Overloaded` and 0; 502 `Server` and the hold; 418 and 307 `Unknown` and the hold. *Falsifier:* a last arm of `Invalid`, which charges zero for a billed 2xx. *Needs:* the whole range, since sampled rows miss the last arm. *Serves:* R7; K6.

**PO-15 `class-from-the-status-alone`** [adapter]. For every answer that is no 200, the class, the detail and the charge are equal across answer bodies, the returned output is empty, no error text is returned, and the detail is one of a fixed set of constants. *Check:* a 400 whose body reads as an overload, a 500 and a 401, each with a marker in its body, its reason phrase and a header, give the faults of their rows, and the marker stands in nothing returned; the 401 holds the key itself in a header and in its body. *Witness:* a 400 whose body reads as an overload gives `Invalid`. *Falsifier:* a detail formatted from the body, from the reason phrase or from an error of the library. *Needs:* the body that contradicts its status. *Serves:* R7, R8; K6; Q9.

**PO-16 `one-deadline`** [adapter]. For every attempt the waits of the resolution, the connect, the handshake, each write and each read end at one deadline counted from the attempt's entry. *Check*, with a deadline of 300 ms and a stated margin: a server that accepts and stays silent gives `Killed` inside the bound; a server that sends one byte of the head each 100 ms gives `Killed` inside the same bound; a connect to a listener whose accept queue the case filled gives `Held`. *Witness:* an answer inside the deadline. *Falsifier:* a timeout for each read in the place of the one deadline. *Needs:* the slow server; the full queue, as the landed queued-request cases make one. The helper thread of a resolution that outlasts the deadline stands outside the check (F-WIRE). *Serves:* R7; K4, K7.

**PO-17 `wire-body-function`** [adapter]. For every body handed to the client with exactly one version member of its own, the wire body is that body with the member replaced in place by the model member, and every other byte is kept; every other body sends nothing. *Check:* for the landed bodies of the adapter's conformance cases, a key written with an escape, the member first, in the middle and last, and a tool's input that holds a member of that name ahead of the body's own, the recorded body equals the expected bytes; putting the version member back in the model's place gives the checked body byte for byte. *Witness:* a body with spaces around its members. *Falsifier:* a rewrite through a parsed value, which drops a repeated key of a free part and changes order and spacing; a text search for the first occurrence of the name; a model name written without its escapes. *Needs:* the nested member; a model name that holds `"`. *Serves:* R6; K5.

**PO-18 `request-lines`** [adapter; the row of the proxy variables at the service in M4]. For every request the server reads the request line, exactly the header lines of F-WIRE and the wire body, and no variable of the process changes a byte of it or the address that is connected. *Check:* the recorded request line, the set of header lines (names without their case) and the body equal F-WIRE's, with and without a key, for a base with a port and a prefix; at the service, a start whose environment names a second listener in each proxy variable serves AE1, and that listener counts 0 connections; a source scan in the adapter's target finds no read of the environment in the adapter's `src`, after the landed scan of the package `tod`. *Witness:* a client with no key sends no `authorization` line. *Falsifier:* a configuration without `proxy(None)`, which sends the key to the address that `HTTPS_PROXY` names; a `user-agent` line of the library. *Needs:* the start with the variables, since a case cannot set a variable of its own process; the scan for the adapter's own code. *Serves:* R6; K4, K5, K7.

**PO-19 `key-one-line`** [adapter]. For every client built with a key, each request holds the key's bytes exactly once, as the value of the one `authorization` line behind `Bearer `, and nothing that the adapter returns, formats or logs holds them; a key outside its form builds no client and opens no connection. *Check:* the recorded bytes hold the marker once; every value returned under each ending lacks it; a logger that the case installs at the level `trace` hears no record during an attempt; the constructor fails for a key with a line end or a carriage return inside and for an empty key, and builds a client for a key of one byte. *Witness:* the marker once. *Falsifier:* a debug form on the client; a formatted error of the library; `log` without `max_level_off`, under which that logger hears the wire's bytes; a key that carries a second header line. *Needs:* each ending, since a fault's path builds a text of its own; the logger. *Serves:* R8, R17; K4, K7; C3.

**PO-20 `an-echo-is-no-answer`** [adapter]. For every 200 whose body holds the bytes of a key of 16 bytes or more, the attempt returns no answer and no byte of that body: the adapter gives `Unknown`. For a shorter key no body is searched. *Check:* a stand-in that echoes the request's head inside the text of a well-formed answer, whole and split over two chunks, gives `Unknown`, and the returned output lacks the marker; with a key of 15 bytes the same answer is returned. *Witness:* the same answer without the echo is returned. *Falsifier:* the answer returned; an output kept whole beside `Killed`; a search for a key of two bytes, which refuses ordinary answers. *Needs:* a well-formed answer, so that the refusal comes from the echo. *Serves:* R8, R17; K7; C3.

**PO-21 `bounds-at-the-caller`** [adapter]. For every byte sequence that a server sends, the attempt returns inside the one deadline, takes at most the head's bound and the body's bound plus one byte of an answer, and gives an answer only where the library returned the whole body of a 200. *Check*, by what the client's caller observes, since the grammar is the library's: an answer with a length and a chunked answer are each returned whole, and at once while the server holds the connection open behind the body; a body at the bound is returned, and one byte more gives `Unknown`; a head past 32 KiB gives `Unknown`; a body one byte short of its length, a chunked body with no last chunk and two lengths that differ give `Unknown`; a coded body gives `Unknown` through the answer reader; a server that sends one byte a second ends at the deadline. *Witness:* a chunked answer of two chunks. *Falsifier:* a read with no limit, which takes a body of any length into memory; the library's own head bound of 64 KiB in the place of the client's. *Needs:* the server that stays open; bodies one byte on each side of the bound. *Serves:* R6, R7; K4, K6.

**PO-22 `address-form`** [adapter]. For every base address the constructor builds a client only for the form of F-WIRE, and under `http://` only for a literal address of `127.0.0.0/8`. *Check:* user information, a query, a fragment, another scheme, an empty host and an IPv6 literal build no client; under `http://` the name `localhost` and a literal address off the loopback build none; `http://127.0.0.1:<port>` reaches the stand-in. *Witness:* `http://127.0.0.1:<port>`. *Falsifier:* a name admitted under `http://` and connected after a lookup; a key sent in the clear off the loopback. *Serves:* R6, R8; K7.

**PO-23 `the-ports-rules-hold`** [adapter]. For every call through the adapter over the new client the port's rules hold as over the child client: a spent id and a body outside the closed form send nothing, an answer's cost is at most its quote, and the answer's output is the body as received. *Check:* the port's four conformance suites; the stand-in counts 0 requests for each refused body of the landed list; a 200 whose usage prices above the quote costs the quote; the example answer of the interface's public reference (https://platform.claude.com/docs/en/api/messages/create, read 2027-01-02) is returned as an answer. *Witness:* the suites over the scripted client today. *Falsifier:* a path to the client that passes the form check by. *Needs:* usage counts that price above the quote; an answer that the case's author did not write. *Serves:* R6, R7; K4: the ports stand and do not change.

### 4.4 M4: the HTTP form in a start, the feed and the course

**PO-24 `key-read-once-and-cut`** [service]. For every start with `TOD_MODEL_URL` and `TOD_MODEL_KEY`, the key is read exactly once, through the start's reader as a sealed value, behind the listener's three reads; exactly one line end is cut at its end; a key outside the form of F-START refuses the start with its fixed line; a key of fewer than 16 bytes starts with the one line of F-START; a start without `TOD_MODEL_KEY` reads no fourth value and sends no `authorization` line. *Check:* a key file `K\n` and one `K\r\n` reach `healthy`, and the stand-in reads `Bearer K`; `K\n\n`, `K\nL`, an empty file and a key that holds a space end the start at status 1 with standard error equal to the line of F-START, and both streams and the health file lack the key's marker; a key of 15 bytes reaches `healthy` with the one line on standard error, which holds no byte of the key, and a key of 16 bytes writes no such line; with the key file replaced behind the start, the next call still carries `K`. *Witness:* `K\n`. *Falsifier:* a trim, which cuts every line end, so `K\n\n` passes; a read at each call; a copy of the value in a plain string; a refusal line that quotes the key; a floor that refuses a person's short key. *Needs:* a call behind the replacement, which shows the one read. *Serves:* R8, R17; K7; C3.

**PO-25 `roots-from-the-host-alone`** [service, the roots' paths handed in by the case]. For every start whose address opens with `https://`, the trust roots are the certificates of the first path that opens, read once; no bundle, or a bundle of which the TLS library takes no entry, refuses the start with its line of F-START; no variable of the process adds a root; a start with an `http://` address reads no bundle. *Check:* a stand-in host under a root of the given file is answered over TLS; one under another root and a peer that speaks no TLS give `Held` with 0 request bytes; a connection closed behind the handshake gives `Killed`; a body that ends with no closure alert is no answer; an empty file refuses the start with `stores: the trust roots: <path>: empty`, and paths of which none opens refuse it with `stores: the trust roots: absent`; an `http://` start with no bundle reaches `healthy`. The module's reads of the environment are none, by the landed closed list of the package `tod` (EX-15). *Witness:* the first row. *Falsifier:* a loader that reads the environment; a client that falls to an empty root set and connects; a mark below the TLS connector, under which a refused certificate reads as a request that was sent. *Needs:* two roots. This is the whole proof of the hosted kind: no hosted service is called, and each stand-in is written from the same reading of the interface as the client (OQ-2). *Serves:* R9; K4, K8.

**PO-26 `fixed-values-where-unset`** [service]. For every start with `TOD_MODEL_URL`, each of the four names that is unset takes its fixed value ahead of the landed judgment; a start without `TOD_MODEL_URL` fills none. *Check:* with `TOD_MODEL_URL` and none of the four the start reaches `healthy`, and its launch line holds the wrapper's fixed value and the program's resolved path; without `TOD_MODEL_URL` and with `TOD_MODEL` alone the start ends with the landed `agent: TOD_AGENT: absent`. *Witness:* the first start. *Falsifier:* fixed values in every start of a `personal` build. *Needs:* the second start. *Serves:* R3; K11.

**PO-27 `two-lines-at-a-run-s-end`** [service]. For every pass of the loop of a `personal` build that ends a run at a model stop or at a refused answer, the service writes exactly one line of F-START to standard error, the first or the second; for every other end it writes none; a build without `personal` writes none. *Check:* a model server that answers 401 leaves the first line once (AE3); one whose answer stops with a refusal leaves the second once; a 500, a 429 and a good answer leave none; each line equals its constant with the task's id and holds no marker of the key or of the body. *Witness:* AE3. *Falsifier:* a line at every ended run; a line that quotes a fault's detail; a line at each later grant of the task, which makes no call. *Needs:* the other ends in the same case. *Serves:* R15, R17; AE3.

**PO-28 `ask-text-bounds`** [the route's unit cases; word; service in each build]. For every body that a `personal` service configured for the agent admits, it goes to the triage source with no subject exactly where F-ASK types it; every other envelope of the feed is held; the word refuses what the route would hold; a build without `personal` holds every body of the feed and knows no word `ask`. *Check:* decoded texts of 0, 1, 8,192 and 8,193 bytes; 4,096 and 4,097 two-byte characters; 8,192 quotation marks, which are 16,384 bytes as written; a text that the word refuses opens no connection; in an `agent` build the body of 8,192 bytes posted to a service configured for the agent moves `accepted` of the held source, `intake`, by 1 and binds no task; in a default build `tod ask --port 1` ends at status 2 with the usage line. *Witness:* 8,192 bytes give one task. *Falsifier:* a bound counted in characters or on the bytes as written; a word that admits 8,193 bytes, which the route holds, so the post reads 202 and no report ever stands; a route arm compiled into every build. *Needs:* the `personal` build and a service configured for the agent, since in every other build each body is held and a "held" row passes for the wrong reason; the rows of the two other builds. *Serves:* R10, R14, R21; C6.

**PO-29 `one-id-one-task`** [service]. For every `id`, however often its body is posted and whatever a later post's text reads, the source holds one event, one task in the capped scope and at most one report row, and the call carries the first stored text. *Check:* two posts of one `id` with two texts; the events and the tasks by a scan of the stopped root; the model server's count is 1 and its user turn is the first text. The health document's `accepted` counts appends, repeats among them, so it does not measure this. *Witness:* two posts, one line. *Falsifier:* an arrival keyed by a hash of the body. *Needs:* the repeat behind the first post's take-in. *Serves:* R10, R11; EX-12.

**PO-30 `first-grant-guard`** [course]. For every wake, the course asks for the call only where the context holds no wait and no operation row, its pending events are the delivered event alone and the task's count reads 1; each other context takes the move of its row of F-COURSE. *Check:* contexts with the counts 0, 1, 2 and 8, each with no row and with a report row in each of its states; an open wait; a foreign row beside a confirmed own row; other pending events; the case sets the count itself, since the landed scripted contexts read 0. *Witness:* count 1 and no row give the call. *Falsifier:* `>= 1`; a count taken from the inputs file; a parking step at an open wait, which stores the count 0. *Serves:* R11; K10.

**PO-31 `one-billable-call`** [course, service]. For every task over all its grants the model server receives at most one request; inside one run the course asks for the call at most twice with the same bytes, the second time only directly behind the first `Busy`. *Check:* the count of asks behind each refusal at the course; at the service the stand-in's count is 1 behind a good answer (AE1, which also shows that the first grant reads the count 1), behind a 401 (AE3), behind a 500, and behind an answer held back with the peer killed (AE4: the stand-in frees its answer behind the kill, and the later line's cost is the answer's price; a stand-in that holds to the deadline charges the hold). *Witness:* `Busy`, then an answer: two asks, one request at the server. *Falsifier:* a repeat behind a recovery to retry or behind `OutcomeUnknown`; a step ahead of the report, which stores the count 0 so that the next grant reads 1. *Needs:* a kill between the call and the report; a second grant inside the case's time, which stands one lease term behind the first, so the case moves the store clock that it hands to the entry. *Serves:* R11; K10; AE3, AE4; C1.

**PO-32 `end-word-total`** [course]. For every reply to the call the report's `end` is the one word of F-COURSE, and no reply ends the run with no report. *Check:* one row for each refusal and each recovery of the run's reply type, each followed by the finish; the mapping is a match with no catch-all, so a variant that the core adds later fails the build. *Witness:* a recovery to back off gives `fault`, then the finish. *Falsifier:* a catch-all arm that exits. *Serves:* R12, R13.

**PO-33 `stored-report-wins`** [course]. For every wake where a report row of the task stands, whatever the count reads, the course builds no new payload: it acts by the rows of F-COURSE that stand ahead of the count's. *Check:* count 2 with an `Intended` row whose stored payload reads `"end":"answer"`: the request carries those bytes. *Witness:* a kill between the report's store and its dispatch, then a grant: the sink gains the answer. *Falsifier:* the grant rule judged ahead of the rows, which writes `earlier-run` in the place of an answer that was paid for. *Serves:* R10, R11; K9; EX-28.

**PO-34 `at-most-one-line`** [service]. For every task at every read the sink holds at most one line whose payload's `delivery.key` is the task's key. Under its assumptions (the service runs, the store is not paused, a launch succeeds, the run reads its inputs, the sink confirms) the line stands at the latest in the run of the grant that follows the first run. *Check:* AE1 (one line); AE4 (one line, `earlier-run`); a sink that refuses its write, as the landed target of a failed write makes one: no line, and the word at status 3. *Witness:* AE4. *Falsifier:* a later grant that exits where no row stands, so a killed first run leaves no line for good. *Needs:* a failed effect. *Serves:* R10, R15; C1.

**PO-35 `payload-form-and-bound`** [course]. For every report the payload is F-NOTE: its members in one written order, at most 32,768 bytes, `text` a prefix of the answer's text that ends at a character's edge, `cut` true exactly where `text` differs from it, and the payload parses. *Check:* the payload's bytes against one expected string for each `end`; the bound with an answer of 40,000 bytes, a key of 256 bytes that take six bytes each as written, and a model's name with an escape; a text of four-byte characters with the bound at each offset inside one; a stop at the output limit is named in `stop`. *Witness:* an answer of 100 bytes. *Falsifier:* a fixed budget for the text that leaves out the written length of the other members; a cut inside a character or inside an escape. *Needs:* a scripted answer past the bound, since 512 tokens give none. *Serves:* R13.

**PO-36 `cap-sends-nothing`** [service]. For every request whose scope's cap stands under the hold of its call, the model server receives nothing, the report's `end` is `cap`, its cost reads 0, and the scope holds one budget alert however many such requests follow. *Check:* AE2, then a second ask: still one alert, two lines with `cap`. The arithmetic of the hold at the cap's edge stays with the landed acceptance cases of the cap (EX-22). *Witness:* AE2. *Falsifier:* a course that reports `fault` for the denial. *Needs:* a cap of 1, which stands under every hold: the kernel quotes a call at the policy's output limit of 2,000, the body's length and the framing, not at the body's 512. *Serves:* R12; AE2; C4.

**PO-37 `moves-of-the-course`** [course, service]. For every sequence of events the course's moves are the four of F-COURSE: it starts no session and commits no step ahead of its finish; `tod peer` runs `Note` exactly where the snapshot holds a text. *Check:* each pair of a state and an event of the peer, a cut and an ended run among them; the peer's choice of a course for a snapshot with a text, with a bundle and with neither; under the check line of `personal` a posted empty delivery gives the landed quiet judgment. A bundle's judgment stays with the landed cases under the features `agent,test-no-unit`. *Witness:* an empty delivery gives the landed verdict. *Falsifier:* a fall-back to a session on an event that the course does not know, which starts the program of the fixed value. *Needs:* a text and an empty delivery posted to one `personal` service. *Serves:* R3, R11, R21; K9, K10; C6.

### 4.5 M5: the word, the refused requests, the secrets and the page

**PO-38 `fresh-id`** [word]. For every run without `--read`, the `id` is drawn anew from the host crate's entropy source in the form of F-WORD, is the same in every repeat of that run's post, and is the `id` printed at status 3. *Check:* two runs with one text give two `id`s and two tasks; the taped posts of one run carry one `id`; two draws inside one process differ, and each holds `ask-` and 32 lowercase hexadecimal digits. *Witness:* two asks of one text, two lines. *Falsifier:* an `id` from the text's hash, so a second ask of the same text reads the first report and makes no call; an `id` from the clock's second. *Needs:* the two draws in one process, since two runs rarely fall into one second. *Serves:* R14, R15.

**PO-39 `post-outcome`** [word, against a stand-in in the service's place; service]. For every post the word ends at status 1 only where the post is certainly not taken: every attempt wrote no byte or read a 403 or a 400. It sends again only under the same `id` with the same bytes. Where an attempt's outcome was unknown and no 202 was read by the wait's end, or a refusal followed, it ends at status 3 and prints the `id`. *Check:* against a stand-in, by the table of F-WORD: a cut behind the written post and then a 202 give two posts with one `id` and equal bytes; a 503 and then a 202 the same; cut every time gives status 3 with the `id`; a cut and then a 403, and a 503 and then a 403, give status 3 with the `id`; a 403 alone and a refused connection alone give status 1. At the service, behind a relay that cuts the first answer: one event, one task, one line, one request at the model server, and status 0. *Witness:* the first row. *Falsifier:* status 1 with no `id` behind a cut, so the person asks again and pays twice; a new `id` on the repeat. *Needs:* a lost answer of a post. *Serves:* R15; EX-11, EX-12.

**PO-40 `reads-find-the-own-line`** [service or stand-in]. For every run the cutoff is read ahead of the post's first byte, every line appended behind it up to the wait's end is read in pages of at most 8 lines, and the printed report is the line whose decoded `delivery.key` equals the `id`, with that line's own fact. *Check:* 20 lines of other requests between the cutoff and the word's line, each with another cost; each taped query holds a `limit` of at most 8; one read answered 503. *Witness:* the word's line as the 21st behind the cutoff is printed with its own cost. *Falsifier:* a word that only follows `next`, which holds its page's cutoff and so never reaches a later line; the newest line; a neighbour's cost; a cutoff read behind the 202. *Needs:* 9 lines or more behind the cutoff. *Serves:* R14; AE1; EX-13; C1.

**PO-41 `null-cost-is-no-zero`** [word]. For every print the cost is a number only where the fact holds one; `null` prints as not yet summed, and a report that stands gives status 0 or 4 by its `end` also then. *Check:* a stand-in whose facts read `null` to the wait's end. *Witness:* "not yet summed" beside the note. *Falsifier:* `null` printed as 0, which reads as a call that cost nothing. *Serves:* R14; EX-14.

**PO-42 `status-total`** [word]. For every run exactly one status by F-WORD, and the one sentence of F-WORD for the end stands exactly where the printed `end` is `invalid`, `earlier-run` or `fault`, the two costs of `fault` apart. *Check:* one case for each row: each of the six ends, each cause of 1 and 2, a failed `forbid` and a first read that is refused among them, a refused key file at mode 0640 (status 1 with the path and the word `mode`), a key file that holds no private key (status 1 with its line, and no stopped process), an absent name, `--read` with an `id` outside the form, `--wait` beside `--read`, a read refused behind a taken post (status 3); AE3 at the word, with the sentence of `earlier-run`; a 404 of the model server (`invalid` with its sentence); a 500 (`fault` with the hold and its sentence); a refused connection to the model server (`fault` with a cost of 0 and its sentence); a `fault` whose cost is not yet summed (both sentences); no sentence behind `answer`, `no-text` and `cap`; the sentence for `cap` behind AE2; at status 3 the printed command holds the port and the `id`, and the output holds neither the words that the request did not land nor the advice to ask again. *Witness:* AE1 at 0, AE2 at 4. *Falsifier:* `no-text` at 0; one sentence with three causes; a status 3 that prints `tod ask --read` with no path, no names and no port. *Serves:* R15; AE1 to AE3; C1, C4.

**PO-43 `read-posts-nothing`** [word, service]. For every run with `--read ID` the word writes no `POST`, reads the sink from its start once, and prints the line of that `id`; where none holds it, it says so and ends at status 3; a refused read ends it at status 1. *Check:* the taped requests are reads alone; the model server's count and the source's `accepted` stand; a sink of more than 8 lines with the line past the first page. *Witness:* status 3 with an `id`, then `--read` of that `id` prints the report. *Falsifier:* a text on standard input that sends the run down the post's path. *Serves:* R14, R15.

**PO-44 `control-characters-visible`** [word]. For every string of the report that the word prints, standard output holds no control character but U+000A and U+0009, and every other character passes unchanged; the word's own lines stand ahead of the note. *Check:* a `model` with an escape sequence; a `text` with U+009B, U+000D, U+0000 and U+0085; the output's bytes are compared. *Witness:* a text of two lines with a tab prints as it is. *Falsifier:* a filter on bytes under 0x20, which passes U+0080 to U+009F; U+000D passed as a line end. *Needs:* a report that a scripted answer or a written sink line gives. *Serves:* R14.

**PO-45 `pinned-certificate-loopback`** [word]. For every connection of the word the peer is `127.0.0.1:PORT`; no byte of a request is handed over until the handshake has verified the service under `localhost` against the one pinned certificate; no session is resumed; each exchange ends inside its bound. *Check:* AE7: the other listener's TLS endpoint finished no handshake, holds no peer certificate and read 0 plaintext bytes; the root store that the word builds holds exactly one anchor; the same with a listener that speaks plain HTTP and with one that accepts and stays silent, each ending the word at status 1 inside a stated time. *Witness:* the service's own certificate, then the request. *Falsifier:* the host's roots beside the pin; a lookup of the name; a mark below the TLS connector. *Needs:* a listener with a key of its own under the same names. *Serves:* R16; K4; AE7.

**PO-46 `replacement`** [no case of its own]. For every replacement (a new pair in the two files, then a restart), from that start on each connection with the earlier pair reads 0 HTTP bytes and the reads of F-REFUSED are equal; until the restart the running service holds the earlier pair. *Check:* the first half is row 7 of PO-2; the second is the case of PO-45 with the new files against a service that holds the earlier pair. The increment adds no code to a replacement, and the page marks it as shown by cases. *Witness:* the new pair is admitted after the restart. *Falsifier:* an anchor kept below the root across a restart. *Needs:* two pairs and a restart inside the case of row 7. *Serves:* R5, R18; C2.

**PO-47 `two-secrets-two-files`** [service; play, steps 4 and 7]. For each of the two secrets and each spelling that F-SEARCH gives for the place, behind a run no place but the secret's own file holds it, and no report's decoded text holds it. *Check:* the search of F-SEARCH at the built service behind each of its five runs, every stored file of the root and the decoded text of each report among the places; on the play's hosts with the unit up and again behind the stop, by the patterns of F-PLAY, the print of `tod ask --read` among the places. *Witness:* the hits are the two files, on a play's host too, where the model server reads `secrets/model.key`. *Falsifier:* a `TOD_MODEL_KEY` that holds the key and no file's name; the key as a field of a value that has a debug form, or in the launch's words; an echoed answer stored as the trace's output; a model server with a second copy of the key in a file of its own. *Needs:* the two controls of F-SEARCH; the fault paths, since a search behind a served request alone misses them; markers long and random enough that a chance hit is excluded. *Serves:* R8, R17; AE6; C3.

**PO-48 `removal-lists`** [play, steps 2, 8 and 9; one case at the service]. For every path of the host, its entry in list A equals its entry in list B, or the record gives the difference's line its class by F-PLAY and none is the page's; neither list holds a path of the play's directories; the unit is not loaded behind the stop. *Check:* the play; and ahead of it one case: the built binary as a child with `HOME`, `TMPDIR` and `XDG_RUNTIME_DIR` naming empty directories of the case, which stay empty behind a served request and a stop. *Witness:* A equals B. *Falsifier:* a unit started without `--collect` that stays loaded when it failed; a toolchain written below the home; a line appended to a shell profile, which path, type, mode and owner alone would miss. *Needs:* list A taken ahead of the directory's making; the control list A'. *Serves:* R19; C5.

**PO-49 `first-part`** [the command of F-PAGE; the player's read]. The lines of the page's section `## The first answer` are at most 40, each of at most 100 columns, with the directory's making and the program's copy among them; the page says what a copy of the wire and a copy of the key can do, holds one sentence on the hosted kind and no more on it, and says that the journal keeps the unit's lines. *Check:* the command of F-PAGE prints a count of at most 40 and no long line. *Witness:* 40 lines. *Falsifier:* the check of the file system behind the directory's making; an `openssl` line of 130 columns. *Serves:* R18; C1.

**PO-50 `time-measured`** [play]. For each of the two hosts the page states what F-PLAY's "What was measured" lists, and the record shows that the run counts. *Witness:* two rows, aarch64 and x86_64. *Falsifier:* a time from the unit's start; a command typed that the page lacks. *Needs:* a fresh host for each repeat of step 3. *Serves:* R20; C1.

## 5. Maps, the proposed places and the evaluation of the set

The maps of 5.1 and 5.2 are the "Serves" lines of section 4, turned around.

### 5.1 The six criteria to the obligations

| Criterion | Obligations | Where it is shown |
|---|---|---|
| C1. One report with one real answer and its cost on two fresh hosts, timed | PO-31, PO-34, PO-40, PO-42, PO-49, PO-50 | the play; AE1 at the built service |
| C2. A request with no proof, a wrong one, an old one and a copied one is refused and stores nothing | PO-1, PO-2, PO-46 | the listener's target; the built service; two rows on the play's hosts |
| C3. The two secrets stand in their files alone | PO-7, PO-9, PO-11, PO-19, PO-20, PO-24, PO-47 | the reader's and the adapter's cases; the built service; the play |
| C4. A cap under one call's price sends nothing, and the report says why | PO-36, PO-42 | the built service; the play |
| C5. Behind the removal the host is as it was | PO-48 | the play; one case at the service ahead of it |
| C6. A deployment's cases pass, and its build holds none of the new forms | PO-8, PO-10, PO-28, PO-37 | the check list; the features target; the rows of a build without the feature |

### 5.2 The requirements to the obligations

| Requirement | Obligations | Requirement | Obligations |
|---|---|---|---|
| R1 | PO-3, PO-6 | R12 | PO-32, PO-36 |
| R2 | PO-4, PO-5, PO-7 | R13 | PO-32, PO-35 |
| R3 | PO-3, PO-8, PO-9, PO-26, PO-37 | R14 | PO-28, PO-38, PO-40, PO-41, PO-43, PO-44 |
| R4 | PO-1 | R15 | PO-27, PO-34, PO-38, PO-39, PO-42, PO-43 |
| R5 | PO-2, PO-46 | R16 | PO-11, PO-45 |
| R6 | PO-12, PO-17, PO-18, PO-21, PO-22, PO-23 | R17 | PO-7, PO-11, PO-19, PO-20, PO-24, PO-27, PO-47 |
| R7 | PO-12 to PO-16, PO-21, PO-23 | R18 | PO-46, PO-49 |
| R8 | PO-15, PO-19, PO-20, PO-22, PO-24, PO-47 | R19 | PO-48 |
| R9 | PO-25 | R20 | PO-50 |
| R10 | PO-28, PO-29, PO-33, PO-34 | R21 | PO-8, PO-10, PO-28, PO-37 |
| R11 | PO-29, PO-30, PO-31, PO-33, PO-37 | | |

### 5.3 Faults and states to the records

A safety record holds while its fault is active. A record whose fault no case makes has no evidence for that fault.

| Fault or state | Landed claims | Proposed obligations |
|---|---|---|
| No client certificate; a certificate that verifies and equals no pin | EX-1, EX-2 | PO-2 |
| A certificate of another key; plain HTTP bytes | EX-2, EX-6 | PO-2, PO-45 |
| A pin outside its period, at a start and presented beside a valid one | EX-3 | PO-2 |
| The principal absent or twice | EX-4 | PO-2 |
| Recorded bytes written again; a stored session offered | EX-5 | PO-2 |
| A replaced pair, ahead of the restart and behind it | EX-9 | PO-2, PO-45, PO-46 |
| A file in each refused state; a FIFO; a value past the bound | EX-8 | PO-4 to PO-7 |
| A new name without its feature; a session's name beside the secrets; a body of the feed `ask` in a build without the feature | EX-11, EX-31, EX-32 | PO-8, PO-9, PO-10, PO-28 |
| A refused or reset connection; a failed handshake; a deadline ahead of the first byte | EX-20 | PO-13, PO-16, PO-25, PO-42 |
| A failure or a deadline from the first request byte on | EX-20, EX-25 | PO-13, PO-31 |
| Each status of an answer; a body that contradicts its status | EX-20 | PO-14, PO-15 |
| An answer that the library does not return whole; an answer past a bound | EX-20 | PO-21 |
| The proxy variables of the environment set | none | PO-18 |
| A key of fewer than 16 bytes | none | PO-20, PO-24 |
| An answer that holds the key; a key outside its form | none | PO-19, PO-20, PO-24, PO-47 |
| A refused credential (401) | EX-25, EX-27 | PO-27, PO-31, PO-42 |
| An answer that stops with a refusal | EX-25 | PO-27 |
| A cap under one call's hold; a second refusal at the cap | EX-22, EX-23 | PO-36 |
| `Busy` ahead of a send | EX-24 | PO-31 |
| A kill of the peer between the call and the report | EX-26, EX-27 | PO-31, PO-34 |
| A kill between a report's store and its dispatch; a sink that fails | EX-28 | PO-33, PO-34 |
| An open wait; a foreign operation row; other pending events | EX-28 | PO-30 |
| A repeat of an `id`, with the same and with another text | EX-12 | PO-29, PO-39 |
| A lost answer of a post; a 503 of the intake endpoint; a refusal behind an unknown attempt | EX-11 | PO-39 |
| A 503 of the reports; more than a page behind the cutoff; a cost still `null`; a refused read | EX-13, EX-14 | PO-40, PO-41, PO-42, PO-43 |
| A wait that runs out | EX-27 | PO-39, PO-42, PO-43 |
| Another listener on the port; a silent one | EX-7 | PO-45 |
| A report string with control characters | none | PO-44 |
| A file system other than XFS | EX-10 | none: the page states the condition and quotes the line |

### 5.4 Mechanisms that several records share

- **The hold.** EX-17, EX-20 and EX-22 share it: a cost or a charge above it breaks the cap. PO-13 and PO-14 charge it, and PO-36 stands under it; the kernel quotes it at the policy's output limit.
- **The calls of one request.** EX-24, EX-25 and EX-27 bound what a run can send and when a task is granted again; PO-30, PO-31 and PO-33 add the course's own rule. EX-18 is no part of this bound.
- **One line for one request.** EX-12 (one event for one `id`) and EX-28 (one report operation for one task, one line a key) carry PO-29 and PO-34.
- **The inputs file.** EX-28 and EX-30 share it; PO-33 reads a stored report's bytes from it, and its bound grows under `personal` alone.
- **The reads of a start.** EX-8 and EX-9 carry PO-3 to PO-7 and PO-24; the file form keeps the order, the faults without a payload and the zeroed buffer.

### 5.5 The flow of one request, the proposed places and the parts of each estimate

**The flow.** `tod ask` reads the text, opens a TLS connection to `127.0.0.1` with the person's certificate and posts F-ASK to `POST /v1/intake`. The listener and the gate, as built, admit the connection and the request, and the endpoint appends the body to the spool and answers 202. Take-in stores one event for the `id`, and the route binds one task on the triage source in the capped scope. The worker grants the task and launches `tod peer`, which picks the course `Note` from the inputs file. The course asks the kernel for one provider call; the kernel reserves the hold against the cap, records the body and forwards it once through the model access adapter, whose HTTP client sends the one request to the model. The course then asks for one effect of the kind `report`, which the private sink confirms as one line. `tod ask` reads `GET /v1/reports` until that line stands with its cost, and prints it. Every new production line stands in the word, in the HTTP client, in the course with its route, in the reader's second constructor or in the wiring of a start.

**The proposed places.** Each is a proposal for the ticket's builder; a name may change where the code at the ticket's base asks for it.

| Milestone | New files | Landed files that change |
|---|---|---|
| M1 | one decision file | `crates/tod-listener-https/tests/listener.rs` |
| M2 | `crates/tod/tests/personal_absent.rs` (a target with no required feature); `crates/tod/tests/start/personal.rs` (a module of the target `start`, under `personal`); two decision files | `crates/tod-reference-reader/Cargo.toml` (the feature `files`), `src/lib.rs` and `tests/reads.rs`; `crates/tod/Cargo.toml`; `crates/tod/src/main.rs`, `serve.rs`, `serve/wire.rs`; `crates/tod/tests/features.rs`, `serve.rs`, `serve_parts.rs` (the list of environment reads); `AGENTS.md` (the lines of V12 and V13) |
| M3 | `crates/tod-model-cli/src/http.rs`; `crates/tod-model-cli/tests/http/` (a test target of the adapter that requires `http`); one decision file | `crates/tod-model-cli/Cargo.toml` (the feature `http`, `ureq` and `log`), `src/ended.rs`, `src/lib.rs`; `Cargo.lock` (seven packages); `crates/tod/tests/features.rs`; `AGENTS.md` (the line of V14) |
| M4 | `crates/tod/src/serve/model_http.rs` (the roots and the TLS configuration); `crates/tod/src/triage/note.rs` (the course); `crates/tod/tests/start/ask.rs` (a module of the target `start`, under `personal`); two decision files | `crates/tod/Cargo.toml`; `crates/tod/src/main.rs`, `serve.rs`, `serve/agent.rs`, `serve/run.rs`, `serve/wire.rs`; `crates/tod/src/triage/envelope.rs`, `route.rs`, `inputs.rs`, `mod.rs`; `crates/tod/src/peer/host.rs`; `crates/tod/tests/personal_absent.rs`, `features.rs`, `serve.rs`, `serve_parts.rs`, `start/triage_arm.rs` |
| M5 | `crates/tod/src/ask.rs` (the word, behind `personal`); `docs/runbook/tod-for-one-person-on-one-host.md`; one decision file | `crates/tod/src/cli.rs` (a variant of the parsed line, a usage constant), `main.rs`, `lib.rs`; `crates/tod/tests/start/ask.rs`; `docs/runbook/README.md` (one index line) |

**The parts of each estimate,** in added production lines, none measured:

| Milestone | Estimate | Parts |
|---|---|---|
| M1 | 0 | a decision file and three cases |
| M2 | about 136 | the reader's file form 83, the lines of its feature among them; the new start, the new entry and the wiring 53 |
| M3 | about 240 | `http.rs` 205 (the exchange with its mark and its resolver about 85, the client about 120); `ended.rs` 22; `lib.rs` 13 |
| M4 | about 269 | the course and the feed 183; the roots and the TLS configuration 25; the two new names, the key's read with its one line, the fixed values and the two lines at a run's end 61 |
| M5 | about 223 | the word, its read by `--read`, its outcome table and its sentences among them; the page is no production line |

**With the library and by hand.** The exchange was tried ahead of this text on a copy of the default branch: 146 lines of a trial crate hold the mark, the resolver, the settings and one send, and 17 cases over a stand-in pass, plain and under TLS. By hand the adapter's module was estimated at 275 lines, the TLS step with the roots at 45 and the word's TLS part at 25; with the library they are about 205, 25 and 15. That is about 90 lines less for the model's caller and about 10 for the word's, for seven packages in the lock file: `bytes`, `http`, `log`, `percent-encoding`, `ureq`, `ureq-proto` and `utf8-zero`, each under MIT or under MIT or Apache-2.0. Two landed HTTPS clients were weighed and cannot be called from `tod`: an example of the package `tod` that posts to a listener, which ships in no binary, and the client of the front's binary, which has no library target.

### 5.6 The evaluation of the set

A reader in fresh context evaluated sections 3 and 4 as a set against the body's requirements and criteria and against the code at the commit read: 32 records of section 4 and 24 of section 3 were read against their places. Nothing was built or run. It found 8 gaps, 18 refinements, 6 biases and 9 records that were heavier than what they protect. What was done with each:

**Gaps.**

| Found | Done |
|---|---|
| The cells of F-BUILD for a build without `personal` had no obligation, so a route arm compiled into a deployment's build would pass every check | PO-28 gained the rows of a default and of an `agent` build |
| A start that refuses the model key for its form could write the value into its line | PO-24 reads the line and both streams |
| `cap` stands for three causes, and the word explained one | F-COURSE and F-WORD name the causes: the room under the cap, or a paused store |
| Every answer in a case was written by the case's author | PO-23 gained the interface's own example answer; the play's model server stays OQ-8 |
| A workspace-wide build links the HTTP client | the features of the reader's crate and of the adapter are off unless a build asks for them (F-BUILD, PO-10) |
| A model server that is down read as a wrong key | F-WORD gives each end its own sentence and act; PO-42 gained the rows |
| A body of the feed `ask` under a project's path binds a task in that project's scope | stated in F-ASK and under what waits; no case |
| No record read the listener's bind address | F-UNIT states the landed default with its place, and the play's step 4 reads it |

**Refinements.** The measure of the refused requests failed on a right build, since each pass of the loop commits a source cursor's check time: F-REFUSED now names reads that a pass leaves alone, with a pass with no request as a second control. The rows of the taped requests have no falsifier in a setting of Tod's own, and PO-2 says so. The boundary "service" was two, and section 4 now says which record stands at the entry and which at the built binary. PO-6, PO-14, PO-16, PO-21, PO-37, PO-38, PO-39, PO-45 and PO-47 were reworded to what a case can observe. The TLS rows of PO-13 and PO-21 moved to PO-25 in the package `tod`, since a fourth manifest may not name the TLS library. PO-9, PO-10 and PO-11 name their milestones. PO-20's second clause moved to PO-15 and PO-47. PO-3 gained the row of the reader's two other calls.

**Biases,** stated and kept. Section 3 holds 31 safety records and one bounded liveness record; section 4 holds one bounded liveness clause (PO-34) and no record that a rare state was reached. The two criteria of the play had no evidence ahead of it; PO-48 gained one case at the service, and C1 still rests on the play. The hosted kind rests on PO-25 and on stand-ins that are written from the same reading of the interface as the client (OQ-2). Several checks restate a table of section 2 (PO-4, PO-5, PO-14, PO-18, PO-32, PO-35, PO-42): they catch a build that leaves its form and pass an error of the form. Rows 1 to 5 of F-REFUSED, PO-29 and the alert of PO-36 prove landed behavior again at the service's boundary, since the criteria name that boundary. 28 of the 50 obligations reach a requirement and no criterion, 10 of the 12 adapter records among them: they are what a client written by hand costs in checks.

**Heavier than what they protect.**

| Record or part | Done |
|---|---|
| PO-11: the word's order read under a tracer | cut: the word's entry takes `forbid` as a function, as the landed start does |
| PO-18 and PO-25: variables set in the case's own process | cut: a source scan of the adapter's own code, and the landed closed list of the package `tod`; the library's read of the proxy variables is shown once, by a start of the service (PO-18) |
| PO-22 and F-WIRE: a name under plain HTTP, judged at each attempt | cut: plain HTTP takes a literal loopback address alone |
| PO-46: a case of its own | cut: row 7 of PO-2 and the case of PO-45 |
| PO-36: a cap one under the hold and at the hold, at the service | cut: the landed cases of the cap hold the arithmetic |
| PO-26: a set wrap with no `TOD_SECRETS` | cut |
| PO-6: a sparse file of 1 GiB | cut: the two rows at the bound decide |
| PO-15: four bodies under every status row | cut to three statuses with a marker in the body, the reason phrase and a header |
| PO-2 at the service: nine rows under the stores' reads, where the rows fall into three classes that reach no handler | cut to one row of each class (rows 1, 5 and 7); all nine stand at the listener with their bytes, their counts and no call of the handler |

One further cut came from another reader: PO-12's counts of descriptors and threads over 100 attempts gave way to the connection's end, which the stand-in reads.

**A second reading of the whole text,** by a reader who wrote none of it, led to these changes, each decided by this specification's owner. The HTTP exchange of the model client and of the word rests on a library, which was tried on a copy of the default branch ahead of this text (K4, section 5.5); with it PO-12 to PO-21 state what the client's caller observes, and the rules of the answer's grammar left the records. The key's floor of 16 bytes went, and the echo rule holds from 16 bytes on. Each end of a failed first use has its own sentence and act. On the play's hosts each secret stands in one place too, and a report's decoded text is searched. Each zero charge of F-END names its page, and a 3xx charges the hold. Three limits stand where their promise is made: the helper thread of a resolution (F-WIRE), the reach of "nowhere else on the host" (F-SEARCH), and what an entry of the gate admits (F-ASK).

Open behind the evaluation: OQ-2 and OQ-8 of the specification.

### 5.7 External sources

Each was read on 1 or 2 January 2027.

- The interface's pages on its headers, versions, errors and answer: https://platform.claude.com/docs/en/api/overview, https://platform.claude.com/docs/en/api/versioning, https://platform.claude.com/docs/en/api/errors, https://platform.claude.com/docs/en/api/messages/create.
- Model servers that speak `POST /v1/messages`: https://docs.ollama.com/api/anthropic-compatibility, https://github.com/ggml-org/llama.cpp/pull/17570 and its server's `--api-key-file` (https://manpages.debian.org/unstable/llama.cpp-tools/llama-server.1.en.html), https://lmstudio.ai/docs/developer/anthropic-compat, https://docs.litellm.ai/docs/proxy/virtual_keys.
- The header `Accept-Encoding: identity`: RFC 9110, section 12.5.3.
- The trust root paths: https://github.com/golang/go/blob/master/src/crypto/x509/root_linux.go.
- The HTTP library `ureq` 3.6.1: its documents on the module `unversioned`, which holds the traits of the mark and of the resolver (https://docs.rs/ureq/3.6.1/ureq/unversioned/index.html), and its source as the Cargo registry holds it. Its seven packages were counted in the lock file of a trial build.
- What the hosted service bills: https://support.claude.com/en/articles/8977456-how-do-i-pay-for-my-claude-api-usage.
- `systemd-run(1)` and `systemd.unit(5)` of systemd 252, for `--collect` and what a stopped transient unit leaves.

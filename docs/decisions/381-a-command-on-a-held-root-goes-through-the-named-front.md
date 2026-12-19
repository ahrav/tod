# A command on a held root goes through the named front
Area: Operator commands

This entry carries the ruling `ask:operator-commands-on-a-held-root` of 16 December 2026 into the binary. On a root
that another process holds, the binary's `status`, `pause`, `resume` and `cancel` go through the deployment's front to
`POST /v1/operator`, signed with SigV4 under the instance role, where the environment names a front for that root.
On a stopped root the command runs directly under the lease, as `305-a-root-has-one-owning-process.md` states.

**The road.** A forwarded command starts the platform's command-line client, `/usr/bin/aws`
(`tod::serve::CLIENT_PROGRAM`), once as a child through `tod_reference_reader::Reader::operate`. The client reads the
instance role's credential in its own process, signs the request with SigV4 for the service name `execute-api`, sends
it over TLS and prints the answer. The command reads the child's standard output and its exit status and nothing
else. Three other roads were weighed. A SigV4 library in the workspace adds 48 crates to the 46 of `tod`'s normal
graph, an async runtime among them, and holds the role's credential in Tod's process. `curl` as a second child passes
the credential through Tod's process. A signing proxy on loopback adds a listener that signs for every process of the
host. The client's road costs a host program outside the lock file, a failure read by an exit status alone and about
0.3 s a call. In runs on loopback the client at version 2.38.0 ended at 254 for each answer other than 2xx (403, 400,
429, 502, 503 and 504), each behind one request, at 255 for a read timeout, a closed and a refused connection, at 253
with no credential and at 252 with no model. These are the documented return codes of version 2.

So the sentence of D7 of #209, "Tod's code holds no signer, no client of the metadata service and no credential",
stands for the binary's commands too, where the ruling expected it to end: the client signs, and no line of Tod's code
computes a signature or reads, holds or prints a credential.

**The model.** `operate` writes the client's service model of the one operation, `MODEL` of
`crates/tod-reference-reader/src/operator-model.json`, at `.aws/models/tod-front/2026-12-19/service-2.json` under the
call's home, where the client loads an added model, so the client takes the words `tod-front operator`. Its metadata
holds `protocol` `rest-json`, `signatureVersion` `v4`, `signingName` and `endpointPrefix` `execute-api` and
`apiVersion` `2026-12-19`; the operation `Operator` is `POST /v1/operator` with the input `v`, `command` and `task` and
the output `v`, `exit`, `out` and `err`. The request goes as `--cli-input-json`, since the client reads `--v` as its
own `--version`. The client's words are `tod-front operator --output json --no-cli-pager --cli-connect-timeout 2
--cli-read-timeout 30 --region <region> --endpoint-url <front> --cli-input-json <request>`
(`tod_reference_reader::OPERATOR_ARGUMENTS` ahead of the region). The child's set-up is `read`'s: the fixed
environment of `ENVIRONMENT` with `HOME`, which holds `AWS_MAX_ATTEMPTS=1`, the home as its working directory, its
standard input and standard error at the null device and its output through the pipe. `operate` judges the home as
`read` does, ahead of its own write: a home that is a link, or that holds an entry at a path of `OVERRIDES`, reads
`Fault::Home` with nothing written and no child started. It then makes `.aws` under the home itself, so a home that
already holds `.aws` reads `Fault::Home` with nothing written and no child started. Behind the child's end, whatever
it was, it removes the model and the four directories it made, each one where it stands empty, so an entry that the
client left keeps its directory. The model's directories and file take the default modes of `fs::create_dir_all`
and `fs::write`: the model holds no secret, and on the forwarding road the home is the call's own directory of mode
0700 that `load::within` makes; `operate` takes the home that its caller hands it and makes no home of its own. The
answer is the pair `Operated`, the child's exit status beside its output, since the caller reads the two together
and maps them in one match. `read` and `operate` share one runner; `read` keeps its words, its bound
of 16 KiB and `Fault::Status` for every status other than 0, and `Fault` keeps its eight variants.

**The three names.** `main` reads `TOD_FRONT_FOR`, `TOD_FRONT` and `TOD_FRONT_REGION`, each once, on a held root
alone, and hands them in that order to `tod::forward::held` with `Client::system()`. `TOD_FRONT_FOR` holds the path
that a command is given for the served root, the service's data directory `var/tod/data`; `TOD_FRONT` the front's
address, with its stage where it has one; `TOD_FRONT_REGION` the region that the request is signed for. A front is
named for a root where the first value and the command's root resolve by `stores::resolve` to one path, the address
opens with `https://` and holds visible ASCII and no `@`, and the region holds visible ASCII and opens with a byte
other than `-`. The deployment's configuration sets the three where a command is run. An argument of the command
would change the closed command line and its usage line, and a file under the root is one that a command on a held
root does not open, so the environment holds them. No value of the environment and no argument changes the program
that a command starts.

**The lines and the statuses.** Each line stands behind `tod <word>: ` on standard error, with nothing on standard
output, but for the first row.

| What the command met | Line | Status |
|---|---|---|
| the client ended at 0 and its output is the answer | the answer's `out` lines on standard output and its `err` lines on standard error | the answer's `exit`, 0 or 1 |
| no front is named for the root | `another process holds the root, and no front is named for it` | 3 |
| nothing was sent, by the command's own reading: the call's directory was not made, the home was refused, the model was not written, or the client did not start | `another process holds the root, and the client sent nothing to its front` | 3 |
| the client ended at 254 | `the front or the service answered with a refusal or an error; the command was sent once, and tod status shows what stands` | 1 |
| every other end: 255 or another status, 252 and 253 among them, a signal, the deadline, an output over the bound, an output that is no answer, a `v` other than 1 or an `exit` above 1 | `no answer was read; the command was sent at most once, and tod status shows what stands` | 1 |

The command tells the client's ends apart by the exit status alone: the client's error text can hold the caller's
name, so it stays at the null device. The answer is an object that holds `v`, `exit`, `out` and `err` and may hold
more. A failed write of standard output prints `tod <word>: standard output failed` at status 1, as `operator::run`
does. Status 3 keeps the meaning #305 gave it, another process holds the root and this command did nothing, in the
rows of no front named and of nothing sent; a script runs a command again at status 3. The client ends at 254 for a
refusal of the front (a missing or wrong signature, an expired credential, a caller that IAM does not admit, a
throttle), for a refusal of the host's gate, for the endpoint's 400 or 503, and for the front's own answer where the
host did not answer in time. Each but the last runs nothing, and behind the last the command may stand, so the line
of 254 claims neither and names the read that shows the state, at status 1, the status of a failed command whose
effects may stand. The last line says "at most once", since a refused connection and a deadline that passed ahead of
the request reach it too. The ends 252 and 253 stand in that row: the command says "nothing sent" only where it saw
so itself. One text serves the four commands, and no status enters.

`tod status` shows the store's pause. A forwarded `cancel` whose answer was not read is settled by `tod cancel` on
the same task again, which is a second command: it can finish work that the first left undone, or end as the first
did. A forwarded command whose answer was not read can also commit on the service after the binary returns, since
the listener bounds the write of the answer and the handler runs to its end; `tod status` names the state at the
moment of its read, and a caller that needs a state to hold reads it again.

One meaning moves. The lease tells a service from a command by nothing, so a command beside another command on a
stopped root, with a front named for that root, is sent to a front whose host does not answer. It ended at status 3
and ends at status 1, with the line of 254 where the front answers for its host and the line of no answer otherwise.
Nothing ran, and the line names the read that says so.

**The manifest.** The binary's `required-features` gain `listener-https`, so no build of the binary lacks the
forwarding and the held line has one text. The two test targets that start the built binary under the binary's
features, `acceptance_p8` and `drill`, gain it in the same way, so that a build without it leaves them out with the
binary. Each command of the repository's checks builds the binary with the default features, which hold
`listener-https`, and the lints build it with all features.

**The working figures.** The client's connect timeout is 2 s, as the reader's. Its read timeout is 30 s, one second
above the front's default time for the host's answer, so that the front's own answer for a late host arrives as an
answer. The call's deadline is 40 s (`tod::forward::DEADLINE`), behind which the reader kills the child. The answer's
bound is 1,048,576 bytes (`tod_reference_reader::OPERATOR_BOUND`); an output over it reads as no answer. The 40 s
holds the client's start-up and its read of the instance role's credential beside its connect timeout of 2 s and its
read timeout of 30 s; where the reader kills the child ahead of the answer, the command prints the line of no answer
at status 1.

**What a forwarded command touches.** Ahead of the forwarding the command asks the lease once, as before: one open of
the root, one refused lock, one close. It then reads the three names. Before creating the client's home it resolves
the root and the scratch directory with `canonicalize`. If either lookup fails or the scratch directory is the root
or a descendant of it, the command prints the line of nothing sent at status 3. Otherwise it makes one directory of mode 0700 under
`/var/tmp` through `load::within`, the rule of a load's directory, in which the reader writes the model, and starts
one child. The model and the directory are removed by name behind the call, and the removal's result is not read. The
call's home is that new directory and never the service's client home. The command opens no entry of its root, keeps
no lock, writes nothing under the root, builds no port, draws no entropy and reads no port's clock; it reads the
system's clock for the directory's name and for the deadline. It sends at most once: the child's environment holds
`AWS_MAX_ATTEMPTS=1`, and no code of the command starts a second child or opens the stores behind a failed call.

**The wake behind a command.** The operator's arm of the service's handler keeps the answer of the endpoint, calls
the loop's wake once and hands the answer back, as the intake's arm calls it behind each append. The call stands
behind the command's return, so the loop's next pass reads what the command committed, and it follows every request
that reaches the arm, a refused body among them. The arm of a post ahead of the settled write answers 503 and calls no
wake. In runs outside this repository the health document followed a pause by 409 to 4,204 ms on a service at rest,
within the idle period of 5,000 ms; behind the wake it followed by 6 or 7 ms.

**Two limits.** The ruling admits the instance role, so the operator action is open to each process of the host that
can read the role's credential, and the root's mode no longer bounds it; the command adds no way of its own, since it
asks the lease first, which needs an open of the root. And the three names are trusted as the deployment's
configuration: they hold a path, an address and a region, none of them a secret, and they cannot change the program
or the request's body, but a wrong address receives one request signed for that address's host, with the role's
session token in a header and no secret key.

**The limits of the evidence.** No case calls the front, IAM or the metadata service, and none verifies a signature;
a case hands over a stand-in client and plays the front over the listener with the front's certificate. The evidence
that the client signs as the front verifies is a run of the client at version 2.38.0 against a listener on loopback,
over plain HTTP, with made credentials in its environment: it sent `POST <stage>/v1/operator` with the body of the
closed request and the credential scope `<date>/<region>/execute-api/aws4_request`, printed the answer's four members
at status 0, and ended at 254 behind a 403. The first signed call over TLS with the instance role, the model, the
three names and the role's admission at the front is seen on a host with the first deployment (#223), whose first act
on a host with a running service is one `tod status` through the front. The client's TLS road with the added model,
and what the client writes under its home when it reads the instance role's credential, stand outside the evidence;
a home in which the client left an entry stays, and the line and the status stay. The form of an added model is the
client's own and carries no promise across its versions: a client that no longer takes the model ends at 252, and a
client that ends otherwise, a client of version 1 among them, prints the line of no answer, which claims less.
Whether a later client sends a request again where a credential has expired stands outside the evidence; such a first
request was refused and ran nothing.

**The sentences this decision narrows or ends.** Each is quoted word for word with its file and the line of
`da761b47` at or within which it stands, with what replaces it; every landed entry keeps its bytes.

- `305-a-root-has-one-owning-process.md`, line 49: "Held: the command opens no store, prints `tod <word>: the
  service holds the root` on standard error and nothing on standard output, and ends at status 3, `Exit::Held`."
  Narrowed: a held command opens no store and prints nothing on standard output where no front is named or nothing
  was sent, with the lines of this entry at status 3; with a front named it prints the endpoint's answer or one of
  the two lines at status 1.
- `305-a-root-has-one-owning-process.md`, line 54: "The line says "the service" also where the holder is another
  command, since the lease tells the two apart by nothing." Ended: the held line says "another process".
- `305-a-root-has-one-owning-process.md`, lines 55 to 57: "A later ticket under #209 forwards a command on a held root
  to the owning process and replaces the held arm; until it lands the line above is what a command on a held root
  prints." Ended: this entry's ticket replaces the held arm with the call of `held` in `main`, which forwards through
  the front to the endpoint of the owning service.
- `305-a-root-has-one-owning-process.md`, line 191: "The clause "through ... the binary" holds where the root's lease
  is free. On a root that a live process holds, the binary's command opens no store and ends at status 3." Narrowed:
  on a held root with a front named for it the clause holds through the front, and the command still opens no store.
- `305-a-root-has-one-owning-process.md`, lines 202 to 204: "The record EP-8's "the lines equal the binary's command
  on `var/tod/data` of the root over one reading of the store's clock": the binary's command on the data directory of
  a live service prints the held line at status 3, and the comparison is with the command on the stopped root."
  Narrowed: with a front named the binary's command on the data directory of a live service prints the endpoint's
  lines, which equal those of the command on the stopped root.
- `305-a-root-has-one-owning-process.md`, lines 210 to 211: "Exit 3 joins them: another process holds the command's
  root, with one line on standard error, `tod <word>: the service holds the root`, and nothing on standard output."
  Ended on the line's text: the lines of status 3 are this entry's two lines of no front named and of nothing sent.
- `305-a-root-has-one-owning-process.md`, line 216: "On contention it closes the directory descriptor, opens no store
  and converts `Exit::Held`." Narrowed: on contention it closes the directory descriptor, opens no store and calls
  `held`, which converts `Exit::Held` where no front is named or nothing was sent and the forwarded command's exit
  otherwise.
- `220-a-load-s-directory-under-tmpdir-or-var-tmp.md`, line 8: "`main` reads one name from the environment, `TMPDIR`,
  and `tod::load::parent` takes its value: an absolute path is the parent, and a value that is absent, empty or
  relative reads `/var/tmp` (`load::FALLBACK`)." Narrowed: `main` reads four names, `TMPDIR` for the load and the
  drill, and `TOD_FRONT_FOR`, `TOD_FRONT` and `TOD_FRONT_REGION` for a command on a held root alone.
- `221-the-command-drill-its-words-its-statuses-and-its-line.md`, lines 64 to 69: "The closed list of the case
  `the_sources_read_the_environment_by_the_closed_list_alone`, in `crates/tod/tests/serve.rs` and in
  `crates/tod/tests/serve_parts.rs`, names that read, `load::parent(std::env::var_os("TMPDIR"))`, in `src/main.rs`,
  where it named `load::run(name, &load::parent(std::env::var_os("TMPDIR")))`; each case still finds the read once in
  `src/main.rs` and reports every other read of the environment under `src`, and it finds `parent()` called on two
  lines of `src/main.rs` alone, the load arm's and then the drill arm's, with a planted third caller refused."
  Narrowed: the closed list holds four reads in `src/main.rs`, that read and then
  `std::env::var_os("TOD_FRONT_FOR")`, `std::env::var_os("TOD_FRONT")` and `std::env::var_os("TOD_FRONT_REGION")`,
  each found once.
- `218-the-reader-of-referenced-values-is-a-child-of-the-platform-s.md`, line 10: "The reader is one type, `Reader`,
  with one function, `Reader::read`." Narrowed: `Reader` holds two functions, `read` and `operate`, over one runner.
- `218-the-reader-of-referenced-values-is-a-child-of-the-platform-s.md`, lines 41 to 44: "Before each start of a child
  the reader refuses, with `Fault::Home` and no child started, a home that is itself a link, a home where an entry
  stands at either path, a component on the way to one that is not a directory of the home's owner with no write bit
  for a group or others, and a lookup that fails for a cause other than an absent entry." Narrowed: `operate` makes
  that check ahead of its own write of the model, so at the start of its child the one entry under `.aws/models` is
  its own.
- `218-the-reader-of-referenced-values-is-a-child-of-the-platform-s.md`, lines 48 to 51: "Ahead of each start of a
  child the reader resolves both paths in its own process: it canonicalizes the client's path and the home, checks
  the resolved home for the two entries, and gives the child the resolved program and the resolved home as `HOME` and
  as its working directory." Narrowed in the same way: `operate` checks the resolved home ahead of its write, and
  writes the model under it ahead of the start.
- `218-the-reader-of-referenced-values-is-a-child-of-the-platform-s.md`, lines 71 to 72: "The output's bound is 16 KiB
  (`tod_reference_reader::BOUND`); a child that writes more is killed and reads `Fault::Long`. A status other than 0
  reads `Fault::Status` and output that is no answer `Fault::Answer`." Narrowed to `read`: `operate` takes an output
  of up to `OPERATOR_BOUND`, 1,048,576 bytes, answers any exit status beside the output, and leaves the parse to its
  caller.
- `218-tod-reference-reader-joins-the-workspace-thirteen-crates.md`, lines 8 to 10: "`crates/tod-reference-reader`
  joins the table of "Four crates, each with its layer" with layer `adapter`, `publish = false`, and the role of
  reading referenced values. It starts the platform's command-line client as a child with a fixed environment and
  accepts an answer of at most 16 KiB." Narrowed: the crate's role is reading referenced values and making the
  operator's call through the client, whose output it accepts up to 1,048,576 bytes; it still depends on no workspace
  crate and forbids unsafe code.
- `71-the-command-line-its-exit-statuses-and-its-lines.md`, line 8: "Exit 1: the stores did not open, the task is
  absent or `Done`, a verb failed, or a write to standard output failed, with one line on standard error that names
  the command and a fixed reason, with the id's text where `cancel` fails at its task (an absent or `Done` task, a
  failed walk, the read after it); the line holds no path, payload byte or engine text." Narrowed: exit 1 also holds
  the two ends of a forwarded command, the refusal at 254 and every end with no answer read, each with its fixed
  line, and the endpoint's answer of exit 1.
- `219-the-four-endpoints-what-each-answer-promises-and-the-sender.md`, line 90: "`/v1/health` answers the loop's last
  pass and can lag a committed pause or resume." Narrowed: the loop is woken behind each operator command, so the
  document follows a command by one pass, where it could lag by the idle period of 5,000 ms; a caller that needs the
  state still confirms it by `status`.

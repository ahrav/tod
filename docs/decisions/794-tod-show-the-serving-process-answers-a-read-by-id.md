# tod show: the serving process answers a read by id
Area: Service

Ticket 794, under the specification #793. An operator of a serving root could not read whether one report was confirmed, or whether one wait is still open. `tod show` reads both, and each answer names the process that gave it.

## The rule

1. **The word.** `tod show <root>`, with nothing behind it or with `operation <64 hex>`, `wait <32 hex>` or `post <source> <key>`, is a line of its own in `cli.rs` and no `Command`. Any other form prints the usage at status 2. `<source>` is the name that `tod status` prints, and `<key>` the delivery key that the event stands under, which is the sender's own but for the bodies named under "The limits".
2. **Its road.** The arm asks no lease and opens nothing below the root. It hands the word, the root and the encoded request to `forward::held`, which the four commands of a held root take too. `held` in `main.rs` stays the one function that reads the front's three names.
3. **The unit.** The arm of `tod serve` reads `INVOCATION_ID` once. `start` hands it on in `Host`, and `Endpoints` holds it. It prints where it is 32 lower-case hex digits, and as `-` otherwise.
4. **The endpoint.** `show` has a closed request type of its own, in `serve/endpoints/show.rs`, and is tried ahead of the type of the four commands. A body outside the four forms and outside the requests of the four commands reads 400 ahead of any store call.
5. **The reads.** `now` comes first, then `get` or `records_with`. An answer makes at most five reads, which return at most 21 rows. A post prints at most two events, the first event's task, and a `found` line for at most eight operations and then at most eight waits, each kind in key order. The index is asked for nine, so `chain more=yes` stands exactly where the bound of eight cut an id off. No road stores a second event of one key, and a third would show nowhere. `version` is the store's count of puts of that row.
6. **The exits.** 0: the unit line and the record lines. 1: the unit line with `absent`, or the unit line alone with `tod show: the read failed` on standard error. An answer with a failed read prints no record line, also where an earlier read of it succeeded. 1 with no unit line: the landed lines of a refusal, of an unread answer and of a failed write of standard output. 2: the usage. 3: `no front is named for the root` or `the client sent nothing to the root's front`.

A reader finds a member by its key and passes over a line whose first word it does not know. A later build adds members behind the last one, and removes or redefines none without a decision file.

## What was weighed

- **A read of the store's files with no lease.** It would print from a stopped root too. It takes 280 to 450 more lines, narrows three landed decisions, and its answer names no process.
- **A path of its own beside `/v1/operator`.** The gate's table of paths, the front and the right of each host would change for a request that the operator's path already admits.

## The limits

- The reads of one answer are separate statements, so its lines can be of two committed states. `at_ms` and the versions order them. It touches no promise.
- A root that no process serves prints no record by this word. It touches no promise: `tod status` and `tod check` read a stopped root.
- A row that does not decode is damage to the service's handle, as on every other read. It touches no promise that this word adds.
- The answer wakes the loop once, as each operator request does, so the loop's next pass can come earlier and commit what it owed. The promise near it is R3 of #793, "For `show` the service makes no commit". It speaks of the answer: the same text has `show` join the requests that wake the loop, and the answer itself commits nothing.
- A receipt whose text is `-` would print as an absent one. The promise near it is K4 of #793, "`-` is the absent value". It holds for each receipt of this service, whose file destination gives `line-<n>`.
- A body that a project's path took and that is no bundle stands under the source `intake` and the key `<label>/<64 hex>`, by entry 606. For its sender's own key the word prints `absent`. So this does not keep K3 of #793, "`<key>` the sender's delivery key", for such a body. The event names no task, so no operation and no wait goes unseen. A second try under that key would be the sixth read of an answer, and the same specification bounds an answer at five.
- The source and the key stand in the client's command line while the call lasts, where other processes of the host can read them. It touches no promise: R1 of #793 speaks of what an answer prints.

## The landed sentences that end or narrow

Each is quoted whole, and each landed file keeps its bytes.

`219-the-four-endpoints-what-each-answer-promises-and-the-sender.md`: "`POST /v1/operator` takes a closed request: `{"v":1,"command":"status"|"pause"|"resume"}` or `{"v":1,"command":"cancel","task":"<32 hex>"}`, where `command` is a JSON string." It also takes the four forms of `show`, and the request stays closed.

| Landed sentence | What holds now |
|---|---|
| `219-the-four-endpoints-what-each-answer-promises-and-the-sender.md`: "The handler holds the command in a type with exactly the four operator commands and hands the binary's parser the words of that value with the root, so a form that the parser answers usage for reads 400, and a word that a later pull request adds to the parser is no route." | It stands for the four commands. `show` is a route by a type of its own, ahead of that one. |
| `381-a-command-on-a-held-root-goes-through-the-named-front.md`: "`main` reads `TOD_FRONT_FOR`, `TOD_FRONT` and `TOD_FRONT_REGION`, each once, on a held root alone, and hands them in that order to `tod::forward::held` with `Client::system()`." | `show` reads them too, on a root whose lease it never asked. |
| The same file: "Ahead of the forwarding the command asks the lease once, as before: one open of the root, one refused lock, one close." | It stands for the four commands. `show` asks no lease. |
| The same file: "The ruling admits the instance role, so the operator action is open to each process of the host that can read the role's credential, and the root's mode no longer bounds it; the command adds no way of its own, since it asks the lease first, which needs an open of the root." | `show` needs no open of the root. It changes nothing there, and the role's right at the front bounds it. |
| `305-a-root-has-one-owning-process.md`: "Status 3 is the binary's one status for "another process holds this root"; statuses 0, 1 and 2 keep their meanings." | `show` ends at status 3 also on a root that no process holds. |
| `429-a-word-finds-its-service-by-its-resolved-root-and-prints-the.md`: "Corrected: a script tries a command again at status 3 only on a root whose service is stopped, since beside a running service status 3 is a fault of the host or of the three names." It corrects the last clause of `381-a-command-on-a-held-root-goes-through-the-named-front.md`: "Status 3 keeps the meaning #305 gave it, another process holds the root and this command did nothing, in the rows of no front named and of nothing sent; a script runs a command again at status 3." | For `show` status 3 says that nothing was sent, and nothing on who holds the root. A second try on a stopped root prints no record either. |
| `381-a-command-on-a-held-root-goes-through-the-named-front.md`: "One text serves the four commands, and no status enters." | It stands. `show` has two lines of its own at status 3 and shares the two lines at status 1. |
| The same file: "Its metadata holds `protocol` `rest-json`, `signatureVersion` `v4`, `signingName` and `endpointPrefix` `execute-api` and `apiVersion` `2026-12-19`; the operation `Operator` is `POST /v1/operator` with the input `v`, `command` and `task` and the output `v`, `exit`, `out` and `err`." | The input also holds `kind`, `id` and `source`, each an optional string. |
| `219-the-four-endpoints-what-each-answer-promises-and-the-sender.md`: "The answer is 200 with `{"v":1,"exit":N,"out":[...],"err":[...]}`, written after the runner returned: 200 says that the command ran, `exit` (0 or 1) whether it succeeded, and the lines are the binary's lines for the same command on the same stores." | It stands for the four commands. For `show` the endpoint makes the lines, and the binary has none of its own. Its `exit` is 1 also where the read succeeded and the store holds no such row. |
| `223-the-binary-takes-the-word-serve.md`: "`main` hands the words, the root and the three values to `serve::start` and ends with its status." | It hands four values. The fourth is `INVOCATION_ID`. |
| `71-the-command-line-its-exit-statuses-and-its-lines.md`: "Output is one record a line, in field order:" | The order stands. A reader of `show` goes by the key of a member and not by its place. |
| The same file: "Exit 1: the stores did not open, the task is absent or `Done`, a verb failed, or a write to standard output failed, with one line on standard error that names the command and a fixed reason, with the id's text where `cancel` fails at its task (an absent or `Done` task, a failed walk, the read after it); the line holds no path, payload byte or engine text." | For `show` an absent row ends at status 1 with its line on standard output and none on standard error. |
| `605-a-project-is-a-scope-and-a-source-cursor-below-the-triage-ro.md`, of `the_sources_read_the_environment_by_the_closed_list_alone`: "in each file one row is added to `READS`, its length goes from 17 to 18, and the assertion over the planted counts gains one 0" | One more row, `INVOCATION_ID`: the length is 19, and the assertion gains one more 0. |
| `550-a-service-configured-for-the-agent-holds-two-sources-and-ano.md`, of `the_entry_takes_no_runner_and_no_peer`: "the entry's type gains the nine values, `Host` its member `on_launch`" | `Host` also has the member `invocation`. The entry's type stays. |

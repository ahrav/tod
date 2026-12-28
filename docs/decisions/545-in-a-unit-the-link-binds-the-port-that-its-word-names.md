# In a unit the link binds the port that its word names
Area: Sessions

`tod link` takes one more word, `--port <port>`, and binds `127.0.0.1` at that port. The peer's unit hosting writes it
from the constant `LINK_PORT` of `tod::peer::unit`, 8470, for every session. A line with no such word lets the system
choose the port, as before, and `{port}` in a pair or a word of the program reads as the bound port either way.

**Why a fixed port.** A placed program reads its provider's address from its own system configuration, which a
deployment writes once. So the address cannot change by session. Each unit has a loopback interface of its own, so the
same port stands in every unit and meets no listener of another. 8470 has no meaning beyond that: it needs no
privilege, and it stands below 32768, where Linux starts by default to hand out ports by itself.

| The live launch's words | What the link does behind the peer's empty answer |
|---|---|
| name a free port | binds it and starts the program |
| name no port | binds a port the system chooses and starts the program |
| name a port that is bound already | writes `tod link: the listener did not bind`, starts nothing and exits with the failed status |

The first two rows are read by
`a_live_link_reports_its_names_and_runs_its_session_behind_one_empty_answer`, the third by
`a_live_link_binds_behind_an_empty_answer_alone_and_starts_nothing_on_a_taken_port`, both in
`crates/tod/tests/link/live.rs`. The peer's unit hosting always names the port, so the second row has no caller in the
package.

**One bind call.** `link_listener` gains the parameter `port: Option<NonZeroU16>` and keeps the one call of
`TcpListener::bind` on `Ipv4Addr::LOCALHOST`. `None` binds at port 0. The word's value is 1 to 65535, so no word asks for
the system's choice, and no word widens the address.

**The sentences this decision narrows.** Each published text and each file keeps its bytes.

- #509, KTD14: "It binds `127.0.0.1` at a port the system chooses, reads a head with the listener crate's public
  `read_head` and `framing`, keeps the method, the target and the length, and drops every header." Narrowed on the
  port, to a link with no port word.
- `512-the-link-s-listener-has-one-path-three-statuses-and-no-calle.md`: "One call of `TcpListener::bind` on
  `Ipv4Addr::LOCALHOST` at port 0, in `crates/tod/src/link/http.rs`. The system chooses the port, and no setting widens
  the bind." The first two clauses hold for a link with no port word.
- The same file: "The function `link_listener` holds the call, and the word's run calls it on one line behind the test
  variable; the case `one_bind_call_stands_in_the_workspaces_sources` pins that line." A live link makes that call behind
  the peer's empty answer. The case still pins the line.
- The same file: "The binary opens the link's listener for the word `link` alone, on `127.0.0.1` alone, at a port the
  system chooses, under the test variable alone." The listener also stands at the word's port, in a live link that has
  read an empty answer; `tod peer` writes one to an admitted unit alone.

**The source checks that change,** by the lead's answer to this ticket's request `545-bind-lines`. Two cases hold the
bind as exact text. Two literals of each change by the parameter alone; every count they assert keeps its figure.

- `the_links_listener_names_its_socket_type_on_four_lines` in `crates/tod/tests/link.rs`: the function's first line and
  the bind's line.
- `one_bind_call_stands_in_the_workspaces_sources` in `crates/tod-listener-https/tests/listener.rs`: the function's
  first line and the one line that calls it.

Three set-ups of `crates/tod/tests/link.rs` pass `None` and assert what they did: `Listening::new`,
`an_answer_ahead_of_the_call_frames_flush_finds_the_call_marked` and
`two_listeners_stand_at_once_each_on_a_port_of_its_own`.

**What was weighed.** A second bind call for the named port would leave the four literals as they were and break the
count of the workspace's bind calls. A port drawn for each session would need the program's address to change with it.

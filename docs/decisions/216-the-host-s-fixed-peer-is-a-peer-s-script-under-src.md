# The host's fixed peer is a peer's script under src
Area: Service

#72 reads "No scratch run, no measurement output and no peer's script under a `src/` directory is committed".
That sentence ends here where it names a peer's script: `crates/tod/src/serve/peer.rs` holds the host's fixed
peer, a `ScriptedPeer` of the core's in-memory runner, which is no port trait. The peer asks for the wake context,
then commits one step that marks exactly the context's pending events handled and finishes, with no wait and no
effect, and exits on any other reply. It is the service's own code, and no run chooses its requests. The rest of
the sentence stands: no scratch run and no measurement output is committed under a `src/` directory.

`76-the-runner-polls-answers-and-stops-a-run-with-a-scripted-pee.md` reads "each script stands under `tests/`".
That clause ends here for the host's fixed peer, the one script under `crates/tod/src`; the scripts it lists
stand where it puts them. The rustdoc of `ScriptedPeer` in `crates/tod-core/src/ports/runner.rs` names the
interface as the one a test scripts, and it stays as it stands, since this ticket changes no source file of the
core; this file holds the service's use of it.

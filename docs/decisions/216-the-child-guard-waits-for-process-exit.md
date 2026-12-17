# The child guard waits for process exit
Area: Workspace

This replaces the exit rule in `216-the-service-s-cases-remove-their-case-directory-whole.md`:
"At the end of the child's last pipe the guard sends the kill signal and then reaps: a child that is exiting keeps its own status, since the kernel drops a signal sent to a process in its exit, and a child that closed its pipes and runs on reads as killed."

Closing an output pipe establishes that no more bytes will arrive on it. A child can still be doing work and
can return a status of its own. The guard observes that status on the normal completion path. An explicit kill,
an output limit or an expired watchdog still ends the child. Parked fixture children also stop when their
parent's input pipe closes, including when the parent exits without running its cleanup.

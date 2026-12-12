#!/bin/sh
# Judge launcher of the statement ledger: runs the lane of one row through the workspace's runner.
# Usage, from any directory: verification/judges/formal.sh <row-id>
# Exit status: 0 the row's lane passed; 1 it failed; 2 no verdict (a tool absent or off its pin, an
# incomplete run, a row no lane judges, a call without exactly one row id, or any other status of the runner).
[ "$#" -eq 1 ] && [ -n "$1" ] || exit 2
launcher_dir=$(dirname -- "$0") || exit 2
CDPATH= cd -- "$launcher_dir/../.." >/dev/null || exit 2
cargo xtask formal --row "$1"
status=$?
case "$status" in 0 | 1) exit "$status" ;; *) exit 2 ;; esac

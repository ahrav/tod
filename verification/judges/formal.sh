#!/bin/sh
# Judge launcher of the statement ledger: runs the lane of one row through the workspace's runner.
# Usage, from any directory: verification/judges/formal.sh <row-id>
# Exit status: 0 the row's lane passed; 1 it failed; 2 no verdict (a tool absent or off its pin, an
# incomplete run, or a row no lane judges).
cd "$(dirname "$0")/../.." || exit 2
exec cargo xtask formal --row "$1"

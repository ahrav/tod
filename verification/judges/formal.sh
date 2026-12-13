#!/bin/sh
# Judge launcher of the statement ledger: runs the lane of one row through the workspace's runner.
# Usage, from any directory: verification/judges/formal.sh <row-id>
# Exit status: 0 the row's lane passed; 1 it failed; 2 no verdict: every other end, among them a status of
# the runner that its one line for the row's lane does not bear out, and a line standard output does not take.
[ "$#" -eq 1 ] && [ -n "$1" ] || exit 2
case "$1" in -*) exit 2 ;; i2-operation-identity | i2-operation-state) lane=kani-i2 ;;
i3-wait-settles-once) lane=kani-i3 ;; i6-fencing) lane=kani-i6 ;; model-i2 | model-i3 | model-i6) lane=model ;;
*) lane= ;; esac
launcher_dir=$(dirname -- "$0") || exit 2
CDPATH= cd -P -- "$launcher_dir/../.." >/dev/null || exit 2
status=0; line=$(cargo xtask formal --row "$1" || status=$?; printf _; exit "$status") || status=$?
line=${line%_}; lf=$(printf '\n_'); line=${line%"${lf%_}"}
[ -z "$line" ] || printf '%s\n' "$line" || exit 2
case "${lane:+$line}" in *'
'*) exit 2 ;; "formal: $lane "?*' ['*'] '?*': '*) ;; *) exit 2 ;; esac
label=${line#"formal: $lane "}; label=${label%%' ['*}; verdict=${line#*'] '}
case $label in *']'*) exit 2 ;; *[![:space:]]*) ;; *) exit 2 ;; esac
case ${verdict%%': '*} in *[![:space:]]*) ;; *) exit 2 ;; esac
case "$status ${verdict#*': '}" in '0 pass') exit 0 ;; '1 FAIL' | '1 FAIL '*) exit 1 ;; *) exit 2 ;; esac

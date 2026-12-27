#!/bin/sh
set -eu
[ "$#" -eq 14 ] && [ "$1" = ssm ] && [ "$2" = get-parameter ] && [ "${13}" = --name ] || exit 2
case ${14} in scratch-key|scratch-chain|scratch-front) ;; *) exit 2;; esac
exec /usr/bin/cat "$HOME/../../../../fixture/${14}.json"

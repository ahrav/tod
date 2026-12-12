# `create`'s engine steps stand in a private function
Area: Intake spool

`lay` holds `create`'s steps from `synchronous=FULL` to the constructor and takes the connection and the sync
function as arguments. The unit tests hand it a connection whose commit hook refuses the commit of the switch
to the write-ahead log, and a sync function that records its calls or fails one: they hold the order of the
two directory syncs between the switch and the layout's commit, the last directory sync after it, and that a
failed step ahead of the layout's commit leaves a spool that `open` refuses. The sync of the empty file before
the engine opens it stays in `create` and has no test.

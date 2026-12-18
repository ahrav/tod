# Health reports producer failures
Area: Service

This replaces the source-state rule in `219-the-health-document-is-built-by-the-loop-from-its-last-pass.md`:
"`state` is the verdict of `Kernel::intake_health` at its own readings of the store's clock".
When the last append result reported by a listener worker is an error, the next health publication shows the
source as `unreadable`. The file's status and the count of accepted deliveries keep their existing meanings.
The next successful append clears the indication, and a new process starts with no observed append failure.
This distinguishes a producer that refuses writes from an idle source without adding a field or a store read.

Reports uses the device, inode and owner of the regular file opened during setup. On supported Linux targets
the destination opens through the setup descriptor in `/proc/self/fd` before setup releases it. A pathname
change during listener initialization cannot select a different report file. Each reports request still checks
the pathname and the opened file before reading.

# Body validation and the in-memory store lock
Area: SQLite record store

This refines "The record store refuses a body past `MAX_BODY_LEN` on both adapters". The in-memory
store checks transaction shape and counts each body's encoded bytes before taking the shared lock.
The counter uses the same serializer, schema-version check and size bound as the byte-producing
encoder. It needs no body buffer. These checks depend only on the caller's transaction, so readers
can proceed while they run. Under the lock, an unavailable handle still takes precedence over invalid
input, and all guards, put expectations and row changes see one state. A killed handle can therefore
count the bytes of up to 64 puts before refusing them. Doing that work outside the lock keeps it off
other handles' read paths and avoids a second lock acquisition for a successful commit.

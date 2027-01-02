# The child-process runner's frame, its faults and its strict decode
Area: Ports

A frame of `tod-runner-child`'s `wire` is five header bytes and a body. Byte 0 is the kind: 1 for a request,
which the child sends, and 2 for a reply, which the host sends. Bytes 1 to 4 are the body's length, unsigned,
least significant byte first. The body is the `postcard` form of one `RunRequest` or one `RunReply`, at most
`run::MAX_FRAME_BODY_LEN` bytes, the core's frame bound. The child sends the first frame.

The reader takes a frame in five steps. It reads five bytes: an end of stream before the first is the peer's
end, and one after one to four bytes is a fault. It judges the kind, and any kind but the one it takes is a
fault. It judges the length before it reads a body byte or makes a buffer of that length: a length above the
bound is a fault, and a length equal to it is legal. It reads exactly that many bytes, and an end of stream
before the last is a fault. It decodes one value with `postcard::take_from_bytes` and requires an empty
remainder, so a decode error, a byte left over and a length of 0 are faults; a value that its type refuses at
decode, such as a question whose text is empty or longer than 4,096 bytes, is a decode error. The core exports
no decode, so this rule stands in the adapter. After a fault the reader reads nothing further and hands no byte
of that frame to a `poll`; the run ends as `Broken`. A read error counts as the end of the stream at the byte
where it stands. For a reply, `answer` encodes the value into a buffer that holds the header and refuses a
body byte past the bound before it reserves room for that byte, so a reply over the bound is refused before a
byte reaches the writer and its buffer never grows past one frame.

A frame holds no version, request number, run or task, by decision 16 of issue #72: one pipe is one run and
keeps order, so the host numbers the requests it reads and binds the run and the task from the run it
supervises, and the one wire form is the core's. A version byte, a request id or a run tag returns with a
second wire form, with replies that can arrive out of order, or with one channel that carries more than one
run.

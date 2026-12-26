# A body's new parts are put as one batch
Area: Kernel verbs

This replaces three sentences of `241-a-provider-body-is-stored-as-parts-of-8-192-bytes.md`: "The verb puts each part by
a call of its own, as the specification counts them", "One call makes 2n + 2 blob calls for n parts" and "On the local
blob store in its full mode each part that is new to the compartment pays its own sync, so a new body at the frame's
bound pays 129". The parts of a body go through one `BlobStore::put_batch`, ahead of their read-back. On the local blob
store in its full mode the parts of a new body then take one synced commit together, where each part took its own.

It narrows one more sentence of that file: "A put of a part that already stands takes no write transaction, so the two
bodies make the same puts and different commits." That holds for the public verb. A relayed call that repeats the run's
last body puts the manifest alone.

It also ends one sentence of `226-a-chunk-s-new-payloads-are-stored-by-one-batch-put.md`: "The chunk's step is the port's
only caller of the method, and its bound of 30 deliveries a chunk bounds a batch at 30 payloads." The bound of 30 stays
with intake. `Turn::record_body` is a second caller, and its batch holds the body's new parts and the manifest. A body at
the frame's bound of 1,048,577 bytes has 129 parts, so a relayed call hands over at most 130 payloads. The public verb
sets no frame bound. `manifest_fits` admits 31,773 parts, so that verb hands over at most 31,774 payloads. The same counts
stand in place of "the 30 payloads of one batch that no sync covered" in that file where the batch is a provider body's.
They count what is handed to `put_batch` and say nothing of a log's size or a lock's time.

- **A relayed call leaves out the parts that stand.** `KeptRun::stored_parts` holds, in the worker's memory, the part
  hashes of the run's last body whose parts passed their read-back: 32 bytes a part and at most 4,128 bytes at the frame's
  bound. A part whose own hash stands there at the same index is not put again, also behind a part that changed. A relayed
  call hashes the parts from the first that differs on, as `242-the-worker-keeps-a-run-s-last-provider-body.md` says. The
  public verb starts with nothing kept and hashes every part.
- **Why a batch of the new parts alone.** The local store's batch that holds one new payload probes each payload of the
  call twice. Bodies of one run share their leading parts, so a batch of all parts would pay for the shared ones.
- **Every part is still read back** ahead of the send, in the manifest's order. The verb holds the body, so it compares
  the stored bytes with the body's and takes no second hash of them: equal bytes have the hash that the kernel took of
  the part. Other bytes are `PartMismatch` at the same index, as before.
- **A part that was left out and does not stand.** Where its read-back finds it absent, with other bytes, at another
  length, or refused as damaged, the verb puts it and reads it once more. The call is then answered, as it is where every
  part is put first. Any other failed read refuses the call at once. A store that refuses one read of a sound part and
  serves the next one is answered too, where a put of every part would have read once and refused. The local store
  refuses a read for the bytes that stand, so it gives that answer on neither way.
- **A damaged cell that the repair passes by.** Limit 7 of
  `313-the-blob-store-port-reads-within-a-bound-and-the-trace-path.md` says that a null cell, or a text or integer cell
  within the bound, answers `Unavailable` to a bounded read. The table's `STRICT` text keeps such a cell out of every
  write of the store, so it takes damage to the file or an edit from outside. A relayed call that shares the part is then
  refused, and so is each later call of the run that shares it. A put of every part repairs the row first. The next run
  puts every part and repairs it.
- **The public verb** starts with nothing kept, so it puts every part.
- **What a kill leaves.** The local store keeps all of a batch's new payloads or none. Another store may keep the first
  few. Either way they are blobs that no entry names, as before.

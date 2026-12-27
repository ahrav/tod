# A body's new parts are put as one batch
Area: Kernel verbs

This replaces three sentences of `241-a-provider-body-is-stored-as-parts-of-8-192-bytes.md`: "The verb puts each part by
a call of its own, as the specification counts them", "One call makes 2n + 2 blob calls for n parts" and "On the local
blob store in its full mode each part that is new to the compartment pays its own sync, so a new body at the frame's
bound pays 129". The parts of a body go through one `BlobStore::put_batch`, ahead of their read-back. On the local blob
store in its full mode the parts of a new body then take one synced commit together, where each part took its own.

It narrows one more sentence of that file: "A put of a part that already stands takes no write transaction, so the two
bodies make the same puts and different commits." That holds for the public verb. A relayed call that repeats the run's
last body puts the manifest alone, where that body's parts passed their read-back and still stand.

It narrows one sentence of `313-the-blob-store-port-reads-within-a-bound-and-the-trace-path.md` for the recording of a
provider body: "A part within what is left is checked against its hash and joined or counted as before." The verb
compares such a part with the body's own bytes. A longer part is counted by its length, as that file says, except where
the call left it out of its batch: the verb puts that part once and reads it again. The recording of `model_call` and the
rebuild check each part's hash as before.

It narrows one sentence of `243-model-call-provider-call-and-run-tool-refuse-under-the-store.md` too: "a call again with
the same body takes the same position and stores them under the same hashes." The relay keeps the body ahead of the
`request` commit that answers `Paused`. So its next call with that body puts the manifest, and a part only where the
read-back shows that it does not stand.

It also ends one sentence of `226-a-chunk-s-new-payloads-are-stored-by-one-batch-put.md`: "The chunk's step is the port's
only caller of the method, and its bound of 30 deliveries a chunk bounds a batch at 30 payloads." The bound of 30 stays
with intake. `Turn::record_body` is a second caller, and its batch holds the body's new parts and the manifest. A body at
the frame's bound of 1,048,577 bytes has 129 parts, so a relayed call hands over at most 130 payloads. The public verb
sets no frame bound. `manifest_fits` admits 31,773 parts, so that verb hands over at most 31,774 payloads. The same counts
stand in place of "the 30 payloads of one batch that no sync covered" in that file where the batch is a provider body's.
They count what is handed to `put_batch` and say nothing of a log's size or a lock's time. The local store writes a batch
in one transaction and holds its lock for all of it, where each part took a transaction of its own before. How long a
batch of the public verb's greatest body holds that lock was not measured.

- **A relayed call leaves out the parts that stand.** `KeptRun::stored_parts` holds, in the worker's memory, the part
  hashes of the run's last body whose parts passed their read-back: 32 bytes a part and at most 4,128 bytes at the frame's
  bound. A part whose own hash stands there at the same index is not put again, also behind a part that changed. A relayed
  call hashes the parts from the first that differs on, as `242-the-worker-keeps-a-run-s-last-provider-body.md` says. The
  public verb starts with nothing kept and hashes every part. A put that is no longer made cannot fail, so the failed put
  of a shared part no longer refuses a call whose read-back finds that part equal.
- **Why a batch of the new parts alone.** The local store's batch that holds one new payload probes each payload of the
  call twice. Bodies of one run share their leading parts, so a batch of all parts would pay for the shared ones.
- **Every part is still read back** ahead of the send, in the manifest's order. The verb holds the body, so it compares
  the stored bytes with the body's and takes no second hash of them: equal bytes have the hash that the kernel took of
  the part. Other bytes within the read's bound are `PartMismatch` at the same index, as before.
- **A part that was left out and does not stand.** Where its read-back finds it absent, with other bytes, at another
  length, or refused as damaged, the verb puts it once and reads it once more. The call goes on where that read finds the
  part equal. It is refused ahead of its send where the put fails, where the second read fails or finds the part absent or
  with other bytes, and where the summed length differs from the body's. Whether a put repairs a damaged row is the
  adapter's matter. Any other failed read refuses the call at once. A store that refuses one read of a sound part and
  serves the next one passes too, where a put of every part would have read once and refused. The local store refuses a
  read for the bytes that stand, for a file that its checks refuse, or by the engine's code 18 for a row over the
  connection's length limit, so a call behind a refused read ends the same on both ways there. A row whose cell is no blob
  is refused too, as `242-a-bounded-read-refuses-a-row-whose-cell-is-no-blob.md` says. A part that is put again behind a
  refused read leaves no alert, no entry and no line.
- **The public verb** starts with nothing kept, so it puts every part.
- **What a kill leaves.** The local store keeps all of a batch's new payloads or none. Another store may keep the first
  few. Either way they are blobs that no entry names, as before.

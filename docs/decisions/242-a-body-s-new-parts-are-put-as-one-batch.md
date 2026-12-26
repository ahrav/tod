# A body's new parts are put as one batch
Area: Kernel verbs

This replaces two sentences of `241-a-provider-body-is-stored-as-parts-of-8-192-bytes.md`: "The verb puts each part by a
call of its own, as the specification counts them" and "One call makes 2n + 2 blob calls for n parts". The parts of a
body go through one `BlobStore::put_batch`, ahead of their read-back. On the local blob store in its full mode the
parts of a new body then take one synced commit together, where each part took its own.

- **A relayed call leaves out the parts that stand.** `Kept::stored_parts` holds the part hashes of the run's last
  recorded body in the worker's memory, 32 bytes a part and at most 4,128 bytes at the frame's bound. A part whose own
  hash stands there at the same index is not put again. A relayed call hashes the parts from the first that differs on,
  as `242-the-worker-keeps-a-run-s-last-provider-body.md` says. The public verb starts with nothing kept and hashes every
  part.
- **Why a batch of the new parts alone.** The local store's batch that holds one new payload probes each payload of the
  call twice. Bodies of one run share their leading parts, so a batch of all parts would pay for the shared ones.
- **Every part is still read back** ahead of the send, in the manifest's order. The verb holds the body, so it compares
  the stored bytes with the body's and takes no second hash of them: equal bytes have the hash that the kernel took of
  the part. Other bytes are `PartMismatch` at the same index, as before.
- **A part that was left out and does not stand.** Where its read-back finds it absent, with other bytes, at another
  length, or refused as damaged, the verb puts it and reads it once more. The call is then answered, as it is where every
  part is put first. Any other failed read refuses the call at once. A store that refuses one read of a sound part and
  serves the next one is answered too, where a put of every part would have read once and refused. The local store
  refuses a read for the bytes that stand, so its answers are the same on both ways.
- **The public verb** starts with nothing kept, so it puts every part.
- **What a kill leaves.** The local store keeps all of a batch's new payloads or none. Another store may keep the first
  few. Either way they are blobs that no entry names, as before.

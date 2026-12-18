//! The comparison: one sequence run over an adapter on a directory and over the in-memory adapter, call by
//! call, with every answer of the two compared whole.

use tod_core::port_error::PortError;
use tod_core::ports::blob_store::{BlobStore, BoundedBlob, InMemoryBlobStore};
use tod_core::records::ContentHash;

use crate::hex;
use crate::sequence::{Call, Sequence};

/// What a run of sequences counted, and each answer that differed, as one line.
#[derive(Debug, Default)]
pub struct Tally {
    pub sequences: u64,
    pub puts: u64,
    pub batches: u64,
    pub gets: u64,
    pub withins: u64,
    pub reopens: u64,
    pub differing: Vec<String>,
}

impl Tally {
    pub fn add(&mut self, other: Self) {
        self.sequences += other.sequences;
        self.puts += other.puts;
        self.batches += other.batches;
        self.gets += other.gets;
        self.withins += other.withins;
        self.reopens += other.reopens;
        self.differing.extend(other.differing);
    }
}

fn short(hash: &ContentHash) -> String {
    hex(&hash.as_bytes()[..6])
}

fn put_text(answer: &Result<ContentHash, PortError>) -> String {
    match answer {
        Ok(hash) => format!("Ok({})", short(hash)),
        Err(error) => format!("Err({error})"),
    }
}

fn get_text(answer: &Result<Option<Vec<u8>>, PortError>) -> String {
    match answer {
        Ok(None) => "Ok(None)".to_owned(),
        Ok(Some(bytes)) => {
            let hash = short(&ContentHash::of(bytes));
            format!("Ok(Some({} bytes that hash to {hash}))", bytes.len())
        }
        Err(error) => format!("Err({error})"),
    }
}

fn batch_text(answer: &Result<Vec<ContentHash>, PortError>) -> String {
    match answer {
        Ok(hashes) => {
            let hashes: Vec<String> = hashes.iter().map(short).collect();
            format!("Ok([{}])", hashes.join(", "))
        }
        Err(error) => format!("Err({error})"),
    }
}

fn within_text(answer: &Result<BoundedBlob, PortError>) -> String {
    match answer {
        Ok(BoundedBlob::Absent) => "Ok(Absent)".to_owned(),
        Ok(BoundedBlob::Within(bytes)) => {
            let hash = short(&ContentHash::of(bytes));
            format!("Ok(Within({} bytes that hash to {hash}))", bytes.len())
        }
        Ok(BoundedBlob::Longer(len)) => format!("Ok(Longer({len}))"),
        Err(error) => format!("Err({error})"),
    }
}

/// Runs the sequence `sequence`, the one at `index`, over the adapter that `open` gives and over a new
/// in-memory adapter. `open` gives a handle on one root at every call; `Call::Reopen` drops the handle and
/// takes a new one, and the in-memory adapter stays as it is.
pub fn run<S: BlobStore>(index: u64, sequence: &Sequence, open: &dyn Fn() -> S) -> Tally {
    let mut tally = Tally {
        sequences: 1,
        ..Tally::default()
    };
    let memory = InMemoryBlobStore::new();
    let mut store = open();
    for (number, call) in sequence.calls.iter().enumerate() {
        let differs = |call: String, memory: String, adapter: String| {
            format!("sequence {index} call {number}: {call}: in-memory {memory}, adapter {adapter}")
        };
        match call {
            Call::Put {
                compartment,
                payload,
            } => {
                tally.puts += 1;
                let bytes = &sequence.payloads[*payload];
                let compartment = sequence.compartments[*compartment];
                let answers = (
                    memory.put(compartment, bytes),
                    store.put(compartment, bytes),
                );
                if answers.0 != answers.1 {
                    let call = format!("put({compartment:?}, {} bytes)", bytes.len());
                    let line = differs(call, put_text(&answers.0), put_text(&answers.1));
                    tally.differing.push(line);
                }
            }
            Call::Get { .. } | Call::GetUnknown { .. } => {
                tally.gets += 1;
                let (compartment, hash) = match call {
                    Call::Get {
                        compartment,
                        payload,
                    } => (compartment, ContentHash::of(&sequence.payloads[*payload])),
                    Call::GetUnknown { compartment, hash } => (compartment, *hash),
                    _ => unreachable!("the outer arm holds the gets"),
                };
                let compartment = sequence.compartments[*compartment];
                let answers = (
                    memory.get(compartment, &hash),
                    store.get(compartment, &hash),
                );
                if answers.0 != answers.1 {
                    let call = format!("get({compartment:?}, {})", short(&hash));
                    let line = differs(call, get_text(&answers.0), get_text(&answers.1));
                    tally.differing.push(line);
                }
            }
            Call::PutBatch {
                compartment,
                payloads,
            } => {
                tally.batches += 1;
                let batch: Vec<&[u8]> = payloads
                    .iter()
                    .map(|payload| sequence.payloads[*payload].as_slice())
                    .collect();
                let compartment = sequence.compartments[*compartment];
                let answers = (
                    memory.put_batch(compartment, &batch),
                    store.put_batch(compartment, &batch),
                );
                if answers.0 != answers.1 {
                    let call = format!("put_batch({compartment:?}, payloads {payloads:?})");
                    let line = differs(call, batch_text(&answers.0), batch_text(&answers.1));
                    tally.differing.push(line);
                }
            }
            Call::GetWithin { .. } | Call::GetWithinUnknown { .. } => {
                tally.withins += 1;
                let (compartment, hash, bound) = match call {
                    Call::GetWithin {
                        compartment,
                        payload,
                        bound,
                    } => {
                        let hash = ContentHash::of(&sequence.payloads[*payload]);
                        (compartment, hash, *bound)
                    }
                    Call::GetWithinUnknown {
                        compartment,
                        hash,
                        bound,
                    } => (compartment, *hash, *bound),
                    _ => unreachable!("the outer arm holds the bounded reads"),
                };
                let compartment = sequence.compartments[*compartment];
                let answers = (
                    memory.get_within(compartment, &hash, bound),
                    store.get_within(compartment, &hash, bound),
                );
                if answers.0 != answers.1 {
                    let call = format!("get_within({compartment:?}, {}, {bound})", short(&hash));
                    let line = differs(call, within_text(&answers.0), within_text(&answers.1));
                    tally.differing.push(line);
                }
            }
            Call::Reopen => {
                tally.reopens += 1;
                store = open();
            }
        }
    }
    tally
}

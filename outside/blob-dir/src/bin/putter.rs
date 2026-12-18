//! Puts blobs into a root without end, for the kill case: `putter ROOT LOG full|none`. Behind each put that
//! returned, it appends one line to the file LOG: the name of the compartment's directory, a space and the
//! name of the blob's file.

use std::env;
use std::fs::OpenOptions;
use std::io::Write;
use std::process::ExitCode;

use blob_dir::sequence::universe;
use blob_dir::{DirBlobStore, Durability, blob_name, compartment_name};
use tod_core::ports::blob_store::BlobStore;
use tod_core::records::{CompartmentId, ContentHash};

fn main() -> ExitCode {
    let words: Vec<String> = env::args().skip(1).collect();
    let [root, log, mode] = words.as_slice() else {
        eprintln!("putter ROOT LOG full|none");
        return ExitCode::from(2);
    };
    let durability = match mode.as_str() {
        "full" => Durability::Full,
        "none" => Durability::NoSync,
        _ => {
            eprintln!("putter: the mode is full or none");
            return ExitCode::from(2);
        }
    };
    let store = DirBlobStore::new(root, durability);
    let Ok(mut log) = OpenOptions::new().create(true).append(true).open(log) else {
        eprintln!("putter: the log cannot be opened");
        return ExitCode::from(2);
    };
    let line = |hash: &ContentHash, compartment: CompartmentId| {
        format!("{} {}\n", compartment_name(compartment), blob_name(hash))
    };
    for number in 0_usize.. {
        let compartment = universe()[number % 2];
        let blob = |salt: usize| {
            let mut blob = format!("blob {number} {salt} ").into_bytes();
            blob.resize(
                blob.len() + (number + salt) * 7_919 % 200_000,
                number.to_le_bytes()[0],
            );
            blob
        };
        // For the kill test, each logged blob identifies a put or put_batch call that returned Ok.
        let blobs: Vec<Vec<u8>> = if number % 4 == 3 {
            (0..3).map(blob).collect()
        } else {
            vec![blob(0)]
        };
        let answer = match blobs.as_slice() {
            [one] => store.put(compartment, one).map(|hash| vec![hash]),
            several => {
                let batch: Vec<&[u8]> = several.iter().map(Vec::as_slice).collect();
                store.put_batch(compartment, &batch)
            }
        };
        match answer {
            Ok(hashes) => {
                let lines: String = hashes.iter().map(|hash| line(hash, compartment)).collect();
                if log.write_all(lines.as_bytes()).is_err() {
                    return ExitCode::from(3);
                }
            }
            Err(error) => {
                eprintln!("putter: round {number} answered {error}");
                return ExitCode::from(3);
            }
        }
    }
    ExitCode::SUCCESS
}

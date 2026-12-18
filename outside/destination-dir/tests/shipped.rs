use std::path::{Path, PathBuf};

use destination_dir::compare::{Counts, Subject, run};
use destination_dir::scratch::Scratch;
use destination_dir::sequence::Sequence;
use destination_dir::{further, hex};
use tod_core::ports::destination::Destination;
use tod_core::records::{DestinationId, OperationId};
use tod_destination_file::FileDestination;

fn open(path: &Path) -> FileDestination {
    FileDestination::open(path).expect("the file opens")
}

fn field<'a>(line: &'a str, name: &str) -> &'a str {
    let label = format!("\"{name}\":\"");
    let start = line.find(&label).expect("a line holds each field") + label.len();
    let length = line[start..].find('"').expect("a field's text ends");
    &line[start..start + length]
}

fn unhex(text: &str) -> Vec<u8> {
    let digits = text.as_bytes().chunks(2);
    digits
        .map(|pair| u8::from_str_radix(std::str::from_utf8(pair).expect("hex"), 16).expect("hex"))
        .collect()
}

/// The payload of each line of the file whose key is `id`.
fn held(path: &Path, id: OperationId) -> Vec<Vec<u8>> {
    let text = std::fs::read_to_string(path).expect("the file reads");
    let key = hex(id.as_bytes());
    let lines = text.lines().filter(|line| field(line, "key") == key);
    lines.map(|line| unhex(field(line, "payload"))).collect()
}

struct Shipped {
    path: PathBuf,
    handles: Vec<FileDestination>,
}

impl Shipped {
    fn new(path: &Path) -> Self {
        std::fs::write(path, b"").expect("a new file");
        Self {
            path: path.to_owned(),
            handles: vec![open(path), open(path)],
        }
    }
}

impl Subject for Shipped {
    fn handle(&self, index: usize) -> &dyn Destination {
        &self.handles[index]
    }

    fn reopen(&mut self) {
        self.handles = vec![open(&self.path), open(&self.path)];
    }

    fn held(&self, id: OperationId) -> Vec<Vec<u8>> {
        held(&self.path, id)
    }
}

#[test]
fn the_file_destination_passes_the_further_cases() {
    let scratch = Scratch::new("shipped");
    let path = scratch.path().join("sink.jsonl");
    let shipped = Shipped::new(&path);
    let to = DestinationId::new("tracker").expect("a valid destination");
    let observe = |id: OperationId| held(&path, id);
    further::all(shipped.handle(0), shipped.handle(1), &to, &observe, 1);
    let reopen = || -> Box<dyn Destination> { Box::new(open(&path)) };
    further::across_opens(&reopen, &to, &observe, 2);
}

/// `SHIPPED_SEQUENCES` sets the count of sequences of seed 1; 300 where it is unset.
#[test]
fn the_file_destination_answers_as_the_in_memory_adapter() {
    let sequences =
        std::env::var("SHIPPED_SEQUENCES").map_or(300, |text| text.parse().expect("a count"));
    let mut total = Counts::default();
    let mut lines = Vec::new();
    for index in 0..sequences {
        let scratch = Scratch::new("shipped");
        let mut shipped = Shipped::new(&scratch.path().join("sink.jsonl"));
        let (counts, differences) = run(&Sequence::new(1, index), &mut shipped);
        total.add(counts);
        lines.extend(
            differences
                .into_iter()
                .map(|line| format!("sequence {index}: {line}")),
        );
    }
    println!("seed 1: {sequences} sequences, {total:?}");
    assert!(lines.is_empty(), "{}", lines.join("\n"));
}

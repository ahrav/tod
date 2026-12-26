use std::fs::{self, File};
use std::path::{Path, PathBuf};

use tod_core::records::{
    CompartmentId, ContentHash, DestinationId, EffectKind, Operation, OperationId, ScopeId, Serves,
    TaskId, Timestamp,
};

use crate::common::scratch_dir;

pub struct Scratch {
    dir: PathBuf,
    pub file: PathBuf,
}

impl Scratch {
    pub fn under(parent: &Path, case: &str) -> Self {
        let dir = scratch_dir(parent, case);
        let file = dir.join("destination.jsonl");
        File::create_new(&file).expect("make the case's new file");
        Self { dir, file }
    }

    pub fn finish(self) {
        fs::remove_file(&self.file).expect("remove the case's file");
        fs::remove_dir(&self.dir).expect("remove the case's directory");
    }
}

pub fn operation(kind: &str, payload: &[u8]) -> Operation {
    let at = Timestamp::from_millis(0);
    let mint = "time 0 lies inside the id range";
    let scope = ScopeId::mint(at, 1).expect(mint);
    let compartment = CompartmentId::of(scope);
    let task = TaskId::mint(at, 2).expect(mint);
    let kind = EffectKind::new(kind).expect("a valid label");
    let file = DestinationId::new("file").expect("a valid destination");
    let id = OperationId::derive(compartment, task, Serves::Goal, &kind, &file);
    let hash = ContentHash::of(payload);
    Operation::new(id, task, hash, file, scope, compartment, at)
}

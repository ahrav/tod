use std::sync::Arc;

use blob_dir::defaults::DefaultBodies;
use blob_dir::scratch::Scratch;
use blob_dir::{DirBlobStore, Durability};
use tod_core::ports::blob_store::{BlobStore, InMemoryBlobStore};
use tod_core::ports::record_store::{Expect, Record, RecordStore, Transaction};
use tod_core::ports::wiring::InMemoryPorts;
use tod_core::records::{
    Authority, Budget, CompartmentId, ContentHash, Cost, EvidenceRef, RunId, Scope, ScopeId,
    TaskId, Timestamp, WorkerId,
};
use tod_core::trace::{Manifest, TraceContext};
use tod_kernel::{Kernel, KernelError};

fn at() -> Timestamp {
    Timestamp::from_millis(1_000_000)
}

fn parts() -> Vec<Vec<u8>> {
    vec![
        b"the system's text".to_vec(),
        Vec::new(),
        vec![5; 5_000],
        "text with the characters \u{e9}, \u{20ac} and \u{1f600}"
            .as_bytes()
            .to_vec(),
        vec![7; 70_000],
        b"the last part".to_vec(),
    ]
}

#[derive(Debug, PartialEq, Eq)]
struct Seen {
    before_the_last_put: Result<(), KernelError>,
    prompt: Result<Vec<u8>, KernelError>,
    one_byte_less_stated: Result<(), KernelError>,
    first_part_alone_stated: Result<(), KernelError>,
}

fn requests(blobs: Arc<dyn BlobStore>) -> Seen {
    let ports = InMemoryPorts::new(7);
    ports.record_store().set(at());
    ports.clock().set(at());
    let scope = ScopeId::mint(at(), 1).expect("a time inside the id range");
    let home = CompartmentId::of(scope);
    let authority = Authority::empty().with_read(home);
    let budget = Budget::capped_at(Cost::from_billionths(1));
    let record = Record::Scope(Scope::new(scope, authority, budget, home, at()));
    let put = Transaction::new().put(record, Expect::Absent);
    assert_eq!(ports.record_store().commit(put), Ok(()));
    let mut wired = ports.ports();
    wired.blob_store = Arc::clone(&blobs);
    let worker = WorkerId::mint(at(), 2).expect("a time inside the id range");
    let kernel = Kernel::new(wired, worker);
    let task = TaskId::mint(at(), 3).expect("a time inside the id range");
    let run = RunId::mint(at(), 4).expect("a time inside the id range");
    let context = TraceContext::new(task, run, Cost::from_billionths(0), scope, home);

    let parts = parts();
    let whole = parts.concat();
    let total = whole.len() as u64;
    let manifest = |stated: u64| {
        let refs = parts
            .iter()
            .map(|part| EvidenceRef::Blob(ContentHash::of(part)))
            .collect();
        Manifest::new(refs, Vec::new(), stated, ContentHash::of(&whole)).expect("a manifest")
    };
    let recorded = |stated: u64| {
        kernel
            .record_model_request(&context, &manifest(stated))
            .map(|_| ())
    };

    let _ = blobs.put(home, &parts[0]);
    let _ = blobs.put(home, &parts[1]);
    let _ = blobs.put_batch(home, &[&parts[2], &parts[3], &parts[4]]);
    let before_the_last_put = recorded(total);
    let _ = blobs.put(home, &parts[5]);
    let prompt = kernel
        .record_model_request(&context, &manifest(total))
        .and_then(|request| kernel.rebuild_prompt(request))
        .map(|prompt| prompt.bytes().to_vec());
    Seen {
        before_the_last_put,
        prompt,
        one_byte_less_stated: recorded(total - 1),
        first_part_alone_stated: recorded(parts[0].len() as u64),
    }
}

#[test]
fn the_kernel_rebuilds_a_prompt_over_the_adapter_as_over_the_in_memory_adapter() {
    let reference = requests(Arc::new(InMemoryBlobStore::new()));
    println!("{:?}", reference.before_the_last_put);
    println!("{:?}", reference.one_byte_less_stated);
    println!("{:?}", reference.first_part_alone_stated);
    assert_eq!(reference.prompt, Ok(parts().concat()));
    assert!(reference.before_the_last_put.is_err());
    assert!(reference.one_byte_less_stated.is_err());
    assert!(reference.first_part_alone_stated.is_err());
    for durability in [Durability::Full, Durability::NoSync] {
        let scratch = Scratch::new("trace");
        let store = DirBlobStore::new(scratch.path().join("root"), durability);
        assert_eq!(requests(Arc::new(store)), reference);
    }
    let scratch = Scratch::new("trace");
    let store = DirBlobStore::new(scratch.path().join("root"), Durability::NoSync);
    assert_eq!(requests(Arc::new(DefaultBodies(store))), reference);
}

#[cfg(feature = "mutants")]
mod variants {
    use std::sync::Arc;

    use blob_dir::Durability;
    use blob_dir::broken::{Broken, Mutant};
    use blob_dir::scratch::Scratch;
    use tod_core::ports::blob_store::InMemoryBlobStore;

    use super::{Seen, requests};

    fn over(mutant: Mutant) -> Seen {
        let scratch = Scratch::new("trace");
        let root = scratch.path().join("root");
        requests(Arc::new(Broken::new(root, Durability::NoSync, mutant)))
    }

    #[test]
    fn the_kernels_requests_over_each_variant() {
        let reference = requests(Arc::new(InMemoryBlobStore::new()));
        let (mut refused, mut other_prompt, mut other_refusal) =
            (Vec::new(), Vec::new(), Vec::new());
        for mutant in Mutant::ALL {
            let seen = over(*mutant);
            if seen == reference {
                continue;
            }
            let prompt = match &seen.prompt {
                Ok(bytes) if seen.prompt == reference.prompt => {
                    format!("the {} bytes", bytes.len())
                }
                Ok(bytes) => format!("{} other bytes", bytes.len()),
                Err(error) => format!("{error:?}"),
            };
            println!(
                "{:?} {}: before the last put {:?}; the prompt: {prompt}; one byte less stated {:?}; the first part alone stated {:?}",
                mutant.rule(),
                mutant.name(),
                seen.before_the_last_put,
                seen.one_byte_less_stated,
                seen.first_part_alone_stated
            );
            match &seen.prompt {
                Err(_) => refused.push(mutant.name()),
                Ok(_) if seen.prompt != reference.prompt => other_prompt.push(mutant.name()),
                Ok(_) => other_refusal.push(mutant.name()),
            }
        }
        println!(
            "{} variants refuse the sound request: {refused:?}",
            refused.len()
        );
        println!(
            "{} variants rebuild another prompt: {other_prompt:?}",
            other_prompt.len()
        );
        println!(
            "{} variants rebuild the prompt and answer another refusal or none for an unsound request: {other_refusal:?}",
            other_refusal.len()
        );
        assert_eq!(other_prompt, Vec::<&str>::new());
        for name in [
            "WithinAbsentAfterMiss",
            "WithinMissesBatchedBlobs",
            "WithinFirst4096",
            "EmptyBlobAbsentAboveZero",
        ] {
            assert!(refused.contains(&name), "{name} refuses the sound request");
        }
        for name in ["LongerCountsCharacters", "LongerWrapsAt16Bits"] {
            assert!(other_refusal.contains(&name), "{name} states another sum");
        }
    }
}

//! A process that puts blobs without end is killed, and the root it leaves is read: each blob it logged
//! behind a put that returned stands whole, and each file under a blob's name holds bytes of that hash.

use std::fs;
use std::path::Path;
use std::process::Command;
use std::thread;
use std::time::Duration;

use blob_dir::scratch::Scratch;
use blob_dir::{blob_name, hex};
use tod_core::records::ContentHash;

/// What one killed process left: the puts it logged, those of them whose file is absent or holds other
/// bytes, the files under a blob's name that hold other bytes, and the files under a private name.
#[derive(Debug, Default, PartialEq, Eq)]
struct Left {
    logged: usize,
    lost: usize,
    partial: usize,
    private: usize,
}

fn whole(path: &Path, name: &str) -> bool {
    fs::read(path).is_ok_and(|bytes| blob_name(&ContentHash::of(&bytes)) == name)
}

fn killed(mode: &str, millis: u64) -> Left {
    let scratch = Scratch::new("kill");
    let (root, log) = (scratch.path().join("root"), scratch.path().join("log"));
    let mut child = Command::new(env!("CARGO_BIN_EXE_putter"))
        .args([root.as_os_str(), log.as_os_str(), mode.as_ref()])
        .spawn()
        .expect("start the putter");
    thread::sleep(Duration::from_millis(millis));
    child.kill().expect("kill the putter");
    child.wait().expect("reap the putter");

    let mut left = Left::default();
    let logged = fs::read_to_string(&log).unwrap_or_default();
    for line in logged
        .split_inclusive('\n')
        .filter(|line| line.ends_with('\n'))
    {
        let (dir, name) = line
            .trim_end()
            .split_once(' ')
            .expect("a line of two names");
        left.logged += 1;
        left.lost += usize::from(!whole(&root.join(dir).join(name), name));
    }
    for dir in fs::read_dir(&root).into_iter().flatten().flatten() {
        for file in fs::read_dir(dir.path()).into_iter().flatten().flatten() {
            let name = file
                .file_name()
                .into_string()
                .expect("a name of hex digits");
            if name.starts_with('.') {
                left.private += 1;
            } else {
                left.partial += usize::from(!whole(&file.path(), &name));
            }
        }
    }
    left
}

fn rounds(mode: &str) -> Left {
    let mut sum = Left::default();
    for round in 0..30_u64 {
        let left = killed(mode, 10 + round * 13 % 200);
        sum.logged += left.logged;
        sum.lost += left.lost;
        sum.partial += left.partial;
        sum.private += left.private;
    }
    println!("{mode}: 30 kills: {sum:?}");
    sum
}

#[test]
fn a_kill_leaves_each_blob_whole_or_absent() {
    assert_eq!(hex(&[0x0f, 0xa0]), "0fa0");
    for mode in ["full", "none"] {
        let sum = rounds(mode);
        assert!(sum.logged > 0, "the putter logged a put before a kill");
        assert_eq!((sum.lost, sum.partial), (0, 0), "{mode}: {sum:?}");
    }
}

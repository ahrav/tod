use std::fs::File;
use std::os::unix::fs::FileExt;
use std::path::Path;

pub fn before_three_fillings(writer: &rusqlite::Connection, log: &Path) {
    let version: i32 = writer
        .pragma_query_value(None, "user_version", |r| r.get(0))
        .unwrap();
    for _ in 0..4 {
        writer.pragma_update(None, "user_version", version).unwrap();
        let (busy, frames, copied): (i32, i32, i32) = writer
            .query_row("PRAGMA wal_checkpoint(FULL)", [], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?))
            })
            .unwrap();
        assert!(busy == 0 && frames > 0 && copied == frames);
        let mut salt = [0; 4];
        File::open(log)
            .unwrap()
            .read_exact_at(&mut salt, 16)
            .unwrap();
        if u32::from_be_bytes(salt) <= u32::MAX - 3 {
            return;
        }
    }
    panic!("three successive nonzero salts must follow one of four checkpoints");
}

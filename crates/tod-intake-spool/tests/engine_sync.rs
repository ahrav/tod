use std::collections::BTreeSet;

#[test]
#[cfg_attr(
    not(all(
        target_os = "linux",
        target_env = "gnu",
        target_endian = "little",
        target_pointer_width = "64"
    )),
    ignore = "the test reads a little-endian 64-bit ELF executable linked against the GNU library"
)]
fn the_compiled_in_engine_imports_fdatasync_and_no_fsync() {
    let connection = rusqlite::Connection::open_in_memory().expect("open a connection in memory");
    let one: i64 = connection
        .query_row("SELECT 1", [], |row| row.get(0))
        .expect("run a statement");
    assert_eq!(one, 1);
    let path = std::env::current_exe().expect("the test's executable");
    let names = undefined(&std::fs::read(path).expect("read the test's executable"));
    let found = (
        names.contains("fcntl"),
        names.iter().any(|name| name.starts_with("sqlite3_")),
        names.contains("fdatasync"),
        names.contains("fsync"),
    );
    assert_eq!(
        found,
        (true, false, true, false),
        "fcntl, a system library's engine, fdatasync and fsync among the undefined names"
    );
}

fn undefined(elf: &[u8]) -> BTreeSet<String> {
    const DYNSYM: u32 = 11;
    let at = |offset: u64| usize::try_from(offset).expect("an offset inside the file");
    let bytes = |offset: usize, n: usize| &elf[offset..offset + n];
    let half = |offset| u16::from_le_bytes(bytes(offset, 2).try_into().expect("two bytes"));
    let word = |offset| u32::from_le_bytes(bytes(offset, 4).try_into().expect("four bytes"));
    let long = |offset| u64::from_le_bytes(bytes(offset, 8).try_into().expect("eight bytes"));
    assert_eq!(
        bytes(0, 6),
        b"\x7fELF\x02\x01",
        "a little-endian 64-bit ELF file"
    );
    let header = |index: usize| at(long(0x28)) + index * usize::from(half(0x3a));
    let mut names = BTreeSet::new();
    for section in (0..usize::from(half(0x3c))).map(header) {
        if word(section + 4) != DYNSYM {
            continue;
        }
        let strings = at(long(header(at(word(section + 0x28).into())) + 0x18));
        let (start, size, step) = (
            long(section + 0x18),
            long(section + 0x20),
            long(section + 0x38),
        );
        for symbol in (at(start)..at(start + size)).step_by(at(step)).skip(1) {
            if half(symbol + 6) == 0 {
                let name = strings + at(word(symbol).into());
                let end = elf[name..]
                    .iter()
                    .position(|&byte| byte == 0)
                    .expect("a name's end");
                names.insert(String::from_utf8_lossy(&elf[name..name + end]).into_owned());
            }
        }
    }
    names
}

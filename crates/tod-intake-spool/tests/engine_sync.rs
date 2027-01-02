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
    drop(connection);
    let image = std::fs::read("/proc/self/exe").expect("read the running executable");
    let names = undefined(&image);
    let found = (
        names.contains("fcntl") || names.contains("fcntl64"),
        names.iter().any(|name| name.starts_with("sqlite3_")),
        names.contains("fdatasync"),
        names.contains("fsync"),
    );
    assert_eq!(
        found,
        (true, false, true, false),
        "fcntl or fcntl64, a shared library's engine, fdatasync and fsync among the undefined names"
    );
}

fn undefined(elf: &[u8]) -> BTreeSet<String> {
    const E_SHOFF: usize = 0x28;
    const E_SHENTSIZE: usize = 0x3a;
    const E_SHNUM: usize = 0x3c;
    const SH_TYPE: usize = 0x04;
    const SH_OFFSET: usize = 0x18;
    const SH_SIZE: usize = 0x20;
    const SH_LINK: usize = 0x28;
    const SH_ENTSIZE: usize = 0x38;
    const ST_SHNDX: usize = 0x06;
    const SHT_DYNSYM: u32 = 11;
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
    let header = |index: usize| at(long(E_SHOFF)) + index * usize::from(half(E_SHENTSIZE));
    let mut names = BTreeSet::new();
    for section in (0..usize::from(half(E_SHNUM))).map(header) {
        if word(section + SH_TYPE) != SHT_DYNSYM {
            continue;
        }
        let linked = header(at(word(section + SH_LINK).into()));
        let strings = at(long(linked + SH_OFFSET));
        let (start, size, step) = (
            long(section + SH_OFFSET),
            long(section + SH_SIZE),
            long(section + SH_ENTSIZE),
        );
        for symbol in (at(start)..at(start + size)).step_by(at(step)).skip(1) {
            if half(symbol + ST_SHNDX) == 0 {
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

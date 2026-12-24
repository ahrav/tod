use std::io;
use std::path::Path;

/// On Linux, `names` atomically exchanges the directory entries at `first` and `second`.
///
/// # Errors
///
/// `names` returns `InvalidInput` for a path that holds a NUL byte, the OS error of a failed `renameat2`, and
/// `Unsupported` on every target other than Linux.
#[cfg(target_os = "linux")]
pub fn names(first: &Path, second: &Path) -> io::Result<()> {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;
    let first = CString::new(first.as_os_str().as_bytes())?;
    let second = CString::new(second.as_os_str().as_bytes())?;
    let (from, to) = (first.as_ptr(), second.as_ptr());
    let (cwd, flags) = (libc::AT_FDCWD, libc::RENAME_EXCHANGE);
    // SAFETY: Both C strings remain valid for the kernel's read-only path accesses.
    let answer = unsafe {
        #[cfg(target_env = "uclibc")]
        {
            libc::syscall(libc::SYS_renameat2, cwd, from, cwd, to, flags)
        }
        #[cfg(not(target_env = "uclibc"))]
        {
            libc::renameat2(cwd, from, cwd, to, flags)
        }
    };
    match answer {
        0 => Ok(()),
        _ => Err(io::Error::last_os_error()),
    }
}

#[cfg(not(target_os = "linux"))]
pub fn names(_: &Path, _: &Path) -> io::Result<()> {
    Err(io::ErrorKind::Unsupported.into())
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use std::fs;
    use std::io::ErrorKind;
    use std::os::unix::fs::MetadataExt;
    use std::path::{Path, PathBuf};
    use std::time::{SystemTime, UNIX_EPOCH};

    fn read(dir: &Path) -> (u64, Vec<String>) {
        let inode = fs::symlink_metadata(dir).expect("the name reads").ino();
        let entries = fs::read_dir(dir).expect("a listing");
        let name = |entry: std::io::Result<fs::DirEntry>| entry.expect("an entry").file_name();
        let names = entries.map(|entry| name(entry).into_string().expect("a UTF-8 name"));
        (inode, names.collect())
    }

    #[test]
    fn an_exchange_gives_each_name_the_others_directory_and_a_missing_name_changes_neither() {
        let since = SystemTime::now().duration_since(UNIX_EPOCH);
        let nanos = since.expect("a time behind the epoch").as_nanos();
        let name = format!("tod-exchange-{}-{nanos}", std::process::id());
        let binary = std::env::current_exe().expect("the test binary");
        let root = binary
            .parent()
            .expect("the test binary's directory")
            .join(name);
        fs::create_dir(&root).expect("a new scratch directory");
        let [first, second, missing] = ["first", "second", "missing"].map(|name| root.join(name));
        for (dir, file) in [(&first, "a"), (&second, "b")] {
            fs::create_dir(dir).expect("a directory");
            fs::write(dir.join(file), file).expect("a file");
        }
        let (a, b) = (read(&first), read(&second));
        super::names(&first, &second).expect("the exchange");
        assert_eq!((read(&first), read(&second)), (b.clone(), a.clone()));
        let refused = super::names(&first, &missing).map_err(|error| error.kind());
        assert_eq!(refused, Err(ErrorKind::NotFound));
        assert_eq!((read(&first), read(&second)), (b.clone(), a.clone()));
        let cut = |path: &Path| PathBuf::from(format!("{}\0x", path.display()));
        for (from, to) in [(cut(&first), second.clone()), (first.clone(), cut(&second))] {
            let refused = super::names(&from, &to);
            let refused = refused.map_err(|error| (error.kind(), error.raw_os_error()));
            assert_eq!(
                refused,
                Err((ErrorKind::InvalidInput, None)),
                "{from:?} {to:?}"
            );
            assert_eq!((read(&first), read(&second)), (b.clone(), a.clone()));
        }
        let mut left = read(&root).1;
        left.sort();
        assert_eq!(left, ["first", "second"], "the names behind the refusal");
        fs::remove_dir_all(&root).expect("the scratch directory is removed");
    }
}

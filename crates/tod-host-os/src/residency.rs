use std::fs::File;
use std::io;

pub(super) fn cached_pages(file: &File) -> io::Result<u64> {
    use std::os::fd::AsRawFd;
    if !cfg!(any(
        target_arch = "aarch64",
        target_arch = "arm",
        target_arch = "riscv64",
        target_arch = "x86",
        all(target_arch = "x86_64", target_pointer_width = "64"),
        target_arch = "powerpc",
        target_arch = "powerpc64",
        target_arch = "s390x",
        target_arch = "loongarch64"
    )) {
        return Err(io::ErrorKind::Unsupported.into());
    }
    const CACHESTAT: libc::c_long = 451;
    let range = [0_u64; 2];
    let mut counts = [0_u64; 5];
    // SAFETY: On these Linux ABIs syscall 451 takes an open fd, a cachestat_range
    // (offset and length in bytes), a writable cachestat (five u64 counters), and flags.
    // Both arrays live through the call. Zero offset and length cover the whole file.
    let result = unsafe {
        libc::syscall(
            CACHESTAT,
            file.as_raw_fd(),
            range.as_ptr(),
            counts.as_mut_ptr(),
            0_u32,
        )
    };
    if result == 0 {
        Ok(counts[0])
    } else {
        Err(io::Error::last_os_error())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn confirmation_for_a_synced_file_requires_a_working_census() {
        use std::os::unix::fs::FileExt;
        let path = std::env::current_exe()
            .expect("the test binary")
            .with_file_name(format!("tod-census-{}", std::process::id()));
        let file = File::create_new(&path).expect("a new file on the target filesystem");
        std::fs::remove_file(path).expect("the descriptor holds the file");
        file.write_all_at(b"x", 0).expect("one cached page");
        file.sync_all().expect("the cached page starts clean");
        let expected = match cached_pages(&file) {
            Ok(count) => {
                assert_eq!(count, 1);
                true
            }
            Err(error)
                if error.kind() == io::ErrorKind::Unsupported
                    || matches!(
                        error.raw_os_error(),
                        Some(libc::ENOSYS | libc::EPERM | libc::EACCES)
                    ) =>
            {
                false
            }
            Err(error) => panic!("unexpected cachestat error: {error}"),
        };
        assert_eq!(
            crate::cache::drop_cached(&file).expect("the advice succeeds"),
            expected
        );
    }
}

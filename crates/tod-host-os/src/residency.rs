use std::fs::File;
use std::io;

/// Returns `Ok(true)` when the kernel accepts the advice and then reports zero cached pages for the whole file.
pub fn drop_and_check(file: &File) -> io::Result<bool> {
    Ok(crate::cache::drop_cached(file)? && cold(file))
}

#[cfg(target_os = "linux")]
fn cold(file: &File) -> bool {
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
        return false;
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
    result == 0 && counts[0] == 0
}

#[cfg(not(target_os = "linux"))]
fn cold(_: &File) -> bool {
    false
}

#[cfg(all(target_os = "linux", feature = "runner-child"))]
include!("whole/root.rs");

#[cfg(not(all(target_os = "linux", feature = "runner-child")))]
fn main() {}

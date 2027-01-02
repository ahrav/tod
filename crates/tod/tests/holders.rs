//! `cases::main` lists the cases, runs them, or plays one role on the first thread of its process.

#[cfg(target_os = "linux")]
#[path = "holders/cases.rs"]
mod cases;

fn main() {
    #[cfg(target_os = "linux")]
    cases::main();
}

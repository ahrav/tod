fn main() {
    let measure = env!("CARGO_CRATE_NAME");
    let line = tod::budget_line(measure)
        .expect("each bench target is named by a measure of the budget table");
    println!("{line}");
}

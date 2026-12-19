use std::process::Command;

fn sums() -> Vec<(String, usize)> {
    let out = Command::new(env!("CARGO_BIN_EXE_lines"))
        .output()
        .expect("the program `lines` runs");
    assert!(out.status.success());
    let text = String::from_utf8(out.stdout).expect("the program prints text");
    let sum = |line: &str| {
        let mut cells = line.split('\t');
        let (kind, name, count) = (cells.next()?, cells.next()?, cells.next()?);
        (kind == "sum").then(|| Some((name.to_owned(), count.parse().ok()?)))?
    };
    text.lines().filter_map(sum).collect()
}

fn of(sums: &[(String, usize)], name: &str) -> usize {
    let named = sums.iter().find(|entry| entry.0 == name);
    named.unwrap_or_else(|| panic!("no sum `{name}`")).1
}

#[test]
fn every_function_of_the_consumer_by_rule_holds_a_rule_of_the_table() {
    let sums = sums();
    assert_eq!(of(&sums, "lines in functions with no rule in the table"), 0);
    assert_eq!(of(&sums, "lines in functions that hold a rule"), 437);
}

#[test]
fn the_parts_of_the_table_add_up_to_the_six_files() {
    let sums = sums();
    let parts = [
        "lines in functions that hold a rule",
        "lines in functions with no rule in the table",
        "imports and module lines",
        "the consumer's own types",
        "impl frames",
        "blank lines",
    ];
    let added: usize = parts.iter().map(|name| of(&sums, name)).sum();
    assert_eq!(added, of(&sums, "all lines of the six files"));
    assert_eq!(added, 531);
}

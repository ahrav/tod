#[path = "lines/count.rs"]
mod count;

use count::{block, count};

const FILES: [(&str, &str); 6] = [
    ("ruled.rs", include_str!("../ruled.rs")),
    ("ruled/bind.rs", include_str!("../ruled/bind.rs")),
    ("ruled/find.rs", include_str!("../ruled/find.rs")),
    ("ruled/read.rs", include_str!("../ruled/read.rs")),
    ("ruled/step.rs", include_str!("../ruled/step.rs")),
    ("ruled/lacks.rs", include_str!("../ruled/lacks.rs")),
];

const RULES: [(&str, &str, &[&str]); 21] = [
    (
        "Bind",
        "the consumer supplies the workspace, the principal, the sources, the operations, a session and its version, and takes a binding, a refusal or no reply",
        &["bind"],
    ),
    (
        "Bind",
        "a binding is taken where it states the workspace and the principal asked for, inside the sources and operations asked",
        &["is_made_for"],
    ),
    (
        "Bind",
        "a binding for another party is passed over and one under another version is rejected",
        &["take"],
    ),
    (
        "ids and pairing",
        "a request id is minted from the clock port and one draw of the entropy port, as CorrelationId::mint packs it",
        &["mint"],
    ),
    (
        "ids and pairing",
        "a reply is paired by its request id and by its binding",
        &["is_reply_to"],
    ),
    (
        "ids and pairing",
        "a reply behind a deadline or a cancel, and a reply that is not paired, are passed over",
        &["await_reply"],
    ),
    (
        "Find",
        "the consumer supplies the binding, a request id, the query, the sources, the permitted candidates, the limit and a deadline",
        &["find"],
    ),
    (
        "Find",
        "hidden keys stay private: the own records offered are those the principal may see",
        &["candidates"],
    ),
    (
        "Find",
        "a reply over the limit, with a source that was not asked or with an own record that was not offered is rejected and recorded",
        &["misfit", "reject"],
    ),
    (
        "Find",
        "coverage, freshness and gaps are kept for the sources asked, and a source with no report is told",
        &["accept"],
    ),
    (
        "Find",
        "a complete search with no match is told from a partial, stale, denied or unavailable one, source by source",
        &["of_sources"],
    ),
    (
        "Read",
        "the consumer supplies the binding, a request id, the source, the key, the expected revision and a deadline",
        &["read"],
    ),
    (
        "Read",
        "a Read of an own record is served from the consumer's own store through its read gate",
        &["read_own"],
    ),
    (
        "Read",
        "content under another revision is rejected; changed and missing end the kept revision; denied, unavailable and ended are told apart",
        &["outcome"],
    ),
    (
        "what is kept",
        "between Find and Read each hit's source, key and revision are kept and no content; a Bind or an end drops them with the binding",
        &["keep", "forget", "new"],
    ),
    (
        "the step",
        "one try is a Find and a Read of each hit; a missing key leaves no trace",
        &["attempt"],
    ),
    (
        "the step",
        "a Find or a Read with no usable answer is a lack with its cause",
        &["every", "lack_of_find", "lack_of_read"],
    ),
    (
        "the step",
        "gaps are recorded, a step that needs missing evidence stops, and a denial of a needed source is asked once",
        &["gather", "conclude", "settled"],
    ),
    (
        "an ended binding",
        "an ended binding is told by a value of its own, and the consumer binds again once for the same principal, sources and session",
        &["states_end", "rebind"],
    ),
    (
        "an ended binding",
        "a second end inside one step stops it with a gap that states the cause and nothing kept",
        &["stop_at_an_end"],
    ),
    (
        "for a caller",
        "what a caller reads of the consumer's state",
        &["binding", "kept_keys"],
    ),
];

const SHARED: [(&str, &str, &[&str]); 5] = [
    (
        "consumer.rs",
        include_str!("../consumer.rs"),
        &["Config", "Why", "Lacking", "Lack", "Entry", "BindEnd"],
    ),
    (
        "consumer/find.rs",
        include_str!("../consumer/find.rs"),
        &["Found", "FindEnd"],
    ),
    (
        "consumer/read.rs",
        include_str!("../consumer/read.rs"),
        &["ReadEnd"],
    ),
    (
        "step.rs",
        include_str!("../step.rs"),
        &["Need", "Item", "Evidence", "Verdict"],
    ),
    ("host.rs", include_str!("../host.rs"), &["Ports"]),
];

fn main() {
    let counted: Vec<_> = FILES
        .iter()
        .map(|(name, text)| (*name, count(text)))
        .collect();
    let lines_of = |name: &str| -> Vec<(&str, usize)> {
        let of = |(file, counted): &(&'static str, count::Counted)| {
            let named = counted.items.iter().find(|item| item.name == name)?;
            Some((*file, named.lines))
        };
        counted.iter().filter_map(of).collect()
    };
    println!("lines\tgroup\trule\tfunctions\tfiles\tlines");
    let mut assigned = 0;
    let mut groups: Vec<(&str, usize)> = Vec::new();
    for (group, rule, functions) in RULES {
        let found: Vec<(&str, usize)> = functions.iter().flat_map(|name| lines_of(name)).collect();
        let lines: usize = found.iter().map(|entry| entry.1).sum();
        let mut files: Vec<&str> = found.iter().map(|entry| entry.0).collect();
        files.dedup();
        assigned += lines;
        match groups.iter_mut().find(|entry| entry.0 == group) {
            Some(entry) => entry.1 += lines,
            None => groups.push((group, lines)),
        }
        println!(
            "lines\t{group}\t{rule}\t{}\t{}\t{lines}",
            functions.join(", "),
            files.join(", ")
        );
    }
    for (group, lines) in &groups {
        println!("group\t{group}\t{lines}");
    }
    let sum =
        |of: fn(&count::Counted) -> usize| counted.iter().map(|entry| of(&entry.1)).sum::<usize>();
    let in_functions = sum(|counted| counted.items.iter().map(|item| item.lines).sum());
    let (imports, types) = (sum(|counted| counted.imports), sum(|counted| counted.types));
    let (frames, blank, total) = (
        sum(|counted| counted.frames),
        sum(|counted| counted.blank),
        sum(|counted| counted.total),
    );
    println!("sum\tlines in functions that hold a rule\t{assigned}");
    println!(
        "sum\tlines in functions with no rule in the table\t{}",
        in_functions - assigned
    );
    println!("sum\timports and module lines\t{imports}");
    println!("sum\tthe consumer's own types\t{types}");
    println!("sum\timpl frames\t{frames}");
    println!("sum\tblank lines\t{blank}");
    println!("sum\tall lines of the six files\t{total}");
    for (file, counted) in &counted {
        println!("file\t{file}\t{}", counted.total);
    }
    let mut shared = 0;
    for (file, text, names) in SHARED {
        for name in names {
            let lines = block(text, name);
            shared += lines;
            println!("shared\t{file}\t{name}\t{lines}");
        }
    }
    println!(
        "sum\tthe types handed to a step and the ports pair, shared with the flagged consumer\t{shared}"
    );
    let wire = count(include_str!("../wire.rs"));
    println!(
        "sum\tthe wire's types and two readers, shared with the provider, without blank lines\t{}",
        wire.total - wire.blank
    );
}

#[path = "lines/count.rs"]
mod count;

use count::count;

const FILES: [(&str, &str); 8] = [
    ("each.rs", include_str!("../each.rs")),
    ("each/bind.rs", include_str!("../each/bind.rs")),
    ("each/find.rs", include_str!("../each/find.rs")),
    ("each/reads.rs", include_str!("../each/reads.rs")),
    ("each/step.rs", include_str!("../each/step.rs")),
    ("each/lacks.rs", include_str!("../each/lacks.rs")),
    ("each/companion.rs", include_str!("../each/companion.rs")),
    ("each/records.rs", include_str!("../each/records.rs")),
];

/// `each/records.rs` calls these functions from other modules.
const SHARED_BY_RECORDS: [&str; 21] = [
    "bind_id",
    "with_ids_on_bind",
    "is_made_for",
    "take",
    "mint",
    "is_reply_to",
    "misfit",
    "reject",
    "accept",
    "of_sources",
    "outcome",
    "step",
    "new",
    "lack_of_find",
    "lack_of_read",
    "conclude",
    "stop",
    "states_end",
    "binding",
    "put",
    "repeats",
];

/// In `both` rows, `EARLIER` names the functions counted only toward the forms with Reads two at a time and one Read at a time.
const EARLIER: [&str; 4] = ["attempt", "call", "settled", "lost"];

const RULES: [(&str, &str, &[&str], &str); 45] = [
    (
        "Bind",
        "the consumer supplies the workspace, the principal, the sources, the operations, a session and its version, and takes a binding, a refusal or no reply",
        &["bind"],
        "both",
    ),
    (
        "Bind",
        "a Bind carries a request id minted as every request id is, where the consumer is made to send one",
        &["bind_id", "with_ids_on_bind"],
        "both",
    ),
    (
        "Bind",
        "a binding is taken where it states the workspace and the principal asked for, inside the sources and operations asked",
        &["is_made_for"],
        "both",
    ),
    (
        "Bind",
        "a binding for another party or for another Bind is passed over, and one under another version is rejected",
        &["take"],
        "both",
    ),
    (
        "ids and pairing",
        "a request id is minted from the clock port and one draw of the entropy port, as CorrelationId::mint packs it",
        &["mint"],
        "both",
    ),
    (
        "ids and pairing",
        "a reply is paired by its request id and by its binding",
        &["is_reply_to"],
        "both",
    ),
    (
        "ids and pairing",
        "a reply behind a deadline or a cancel, and a reply that is not paired, are passed over",
        &["await_reply"],
        "both",
    ),
    (
        "Find",
        "the consumer supplies the binding, a request id, the query, the sources, the permitted candidates, the limit and a deadline",
        &["find"],
        "both",
    ),
    (
        "Find",
        "hidden keys stay private: the own records offered are those the principal may see",
        &["candidates"],
        "both",
    ),
    (
        "Find",
        "a reply over the limit, with a source that was not asked or with an own record that was not offered is rejected and recorded",
        &["misfit", "reject"],
        "both",
    ),
    (
        "Find",
        "coverage, freshness and gaps are kept for the sources asked, and a source with no report is told",
        &["accept"],
        "both",
    ),
    (
        "Find",
        "a complete search with no match is told from a partial, stale, denied or unavailable one, source by source",
        &["of_sources"],
        "both",
    ),
    (
        "Read",
        "the consumer supplies the binding, a request id, the source, the key, the expected revision and a deadline",
        &["ask"],
        "two",
    ),
    (
        "Read",
        "the Reads of a step go out two at a time under one deadline, and each reply is paired with the Read it answers",
        &["read_all", "read_group", "pair"],
        "two",
    ),
    (
        "Read",
        "a Read of an own record is served from the consumer's own store through its read gate",
        &["read_own"],
        "both",
    ),
    (
        "Read",
        "content under another revision is rejected; changed, missing, denied, unavailable and ended are told apart",
        &["outcome"],
        "both",
    ),
    (
        "Read",
        "a Read that answers denied drops the items of its source, and no further Read names that source",
        &["lost"],
        "both",
    ),
    (
        "the step",
        "a step is a Bind, one call under its binding and the binding dropped; nothing is held between two steps",
        &["step", "new"],
        "both",
    ),
    (
        "the step",
        "one try is a Find and a Read of each hit; a missing key leaves no trace",
        &["attempt"],
        "both",
    ),
    (
        "the step",
        "a Bind, a Find or a Read with no usable answer is a lack with its cause",
        &["every", "lack_of_bind", "lack_of_find", "lack_of_read"],
        "both",
    ),
    (
        "the step",
        "gaps are recorded, a step that needs missing evidence stops, and a denial of a needed source is asked once",
        &["call", "conclude", "settled", "stop"],
        "both",
    ),
    (
        "an ended binding",
        "an ended binding is told by a value of its own and stops the step with a gap on each asked source",
        &["states_end"],
        "both",
    ),
    (
        "for a caller",
        "what a caller reads of the consumer's state",
        &["binding"],
        "both",
    ),
    (
        "Read",
        "with one Read at a time, a Read is sent and its reply awaited before the next is sent",
        &["read_each", "read_one"],
        "one",
    ),
    (
        "for a caller",
        "the switch between Reads two at a time and one Read at a time",
        &["reads", "one_read_at_a_time"],
        "switch",
    ),
    (
        "the companion",
        "the one Find names the sources that the binding granted, and an asked source that it did not grant holds denied with no request",
        &["granted"],
        "companion",
    ),
    (
        "the companion",
        "one try is a Find and a use of each hit in rank order; no key of a cover that is behind, denied, unavailable or unreported is used; the gaps are a set by source and kind and name no key",
        &["gather", "gathered", "put"],
        "companion",
    ),
    (
        "the companion",
        "one Read at a time; behind an ended binding no request is sent and the evidence built before it stays; a denied Read ends the Reads of its source and drops its items; a missing key is a gap; a cancel while a Read is out ends the Reads, the provider's items read before it are dropped and each of its granted sources holds the gap",
        &["used"],
        "companion",
    ),
    (
        "the companion",
        "changed takes one refresh that expects the revision the answer names, and a refresh that answers changed again is stale",
        &["read_key", "refresh"],
        "companion",
    ),
    (
        "the companion",
        "a Find reply that holds one hit twice, the same source and key, is dropped whole",
        &["repeats"],
        "companion",
    ),
    (
        "for a caller",
        "the switches of the companion's form",
        &["by_the_companion", "keeping_at_denied", "keeping_at_off"],
        "switch",
    ),
    (
        "the records",
        "one call: the candidate walk, one deadline set behind it, the provider's part, the fallback and one result",
        &["recorded", "fails"],
        "records",
    ),
    (
        "the records",
        "a candidate is a claim that the gate served in this call and whose state is verified; at most 64 are kept and a sixty-fifth gives a part",
        &["walked"],
        "records",
    ),
    (
        "the records",
        "ahead of the Bind: the switch, the home rule, the list and the class of each source; the Bind names what is left, and a source that it does not grant holds denied",
        &["provided", "asks"],
        "records",
    ),
    (
        "the records",
        "the Bind waits to the call's one deadline",
        &["bind_under"],
        "records",
    ),
    (
        "the records",
        "the switch is read ahead of each provider call and behind each return, and a reply is awaited to the call's one deadline",
        &["off", "heard"],
        "records",
    ),
    (
        "the records",
        "the Find names the granted sources and the kept candidates; each cover gives its gap, and a hit of a reference-only source is withheld",
        &["found", "find_under"],
        "records",
    ),
    (
        "the records",
        "use in rank order: a denied Read ends the Reads of its source and drops its items; an end, the switch, a failed check and a late reply end the Reads of the call",
        &["consumed"],
        "records",
    ),
    (
        "the records",
        "ahead of every Read, the refresh included: the switch, the identity and the home rule; changed takes one refresh",
        &["one"],
        "records",
    ),
    (
        "the records",
        "a Read carries the expected revision and the call's one deadline",
        &["read_under"],
        "records",
    ),
    (
        "the records",
        "every own key of the result passes the gate again: a denial drops it with denied, another version or state with stale",
        &["reread"],
        "records",
    ),
    (
        "the records",
        "with no usable cover of the own source, the kept candidates follow in key order up to the limit, each through the reread",
        &["fallback"],
        "records",
    ),
    (
        "the records",
        "where a Read gave content, the identity and the home rule are judged once more ahead of the result",
        &["last_check"],
        "records",
    ),
    (
        "the records",
        "the lease is judged at the call's start, behind each provider call's return and ahead of each Read, and its error ends the call",
        &["lease_lost"],
        "records",
    ),
    (
        "for a caller",
        "the switches of the form by the records",
        &[
            "by_the_records",
            "skipping_the_reread",
            "keeping_at_moved",
            "filling_to_the_limit",
            "reading_when_late",
            "keeping_memories_at_off",
            "with_no_last_check",
            "checking_the_lease",
            "checking_the_lease_last",
            "checking_the_lease_ahead_of_the_bind",
            "is_on",
        ],
        "switch",
    ),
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
    println!("lines\tgroup\trule\tfunctions\tfiles\tlines\tform");
    let (mut assigned, mut two, mut one, mut companion) = (0, 0, 0, 0);
    let mut records = 0;
    let mut groups: Vec<(&str, usize)> = Vec::new();
    for (group, rule, functions, form) in RULES {
        let found: Vec<(&str, usize)> = functions.iter().flat_map(|name| lines_of(name)).collect();
        let lines: usize = found.iter().map(|entry| entry.1).sum();
        let mut files: Vec<&str> = found.iter().map(|entry| entry.0).collect();
        files.dedup();
        assigned += lines;
        let called = |name: &&str| match form {
            "companion" => true,
            "both" => !EARLIER.contains(name),
            _ => *name == "read_one",
        };
        let called = functions.iter().copied().filter(called);
        companion += called
            .flat_map(&lines_of)
            .map(|entry| entry.1)
            .sum::<usize>();
        let by_records = |name: &&str| form == "records" || SHARED_BY_RECORDS.contains(name);
        let by_records = functions.iter().copied().filter(by_records);
        records += by_records
            .flat_map(&lines_of)
            .map(|entry| entry.1)
            .sum::<usize>();
        two += if matches!(form, "both" | "two") {
            lines
        } else {
            0
        };
        one += if matches!(form, "both" | "one") {
            lines
        } else {
            0
        };
        match groups.iter_mut().find(|entry| entry.0 == group) {
            Some(entry) => entry.1 += lines,
            None => groups.push((group, lines)),
        }
        println!(
            "lines\t{group}\t{rule}\t{}\t{}\t{lines}\t{form}",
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
    println!("sum\tlines in functions that hold a rule\t{assigned}");
    println!("sum\tthe form with Reads two at a time\t{two}");
    println!("sum\tthe form with one Read at a time\t{one}");
    println!("sum\tthe form by the companion, with one Read at a time\t{companion}");
    println!("sum\tthe form by the records, over a gate\t{records}");
    println!(
        "sum\tlines in functions with no rule in the table\t{}",
        in_functions - assigned
    );
    println!(
        "sum\timports and module lines\t{}",
        sum(|counted| counted.imports)
    );
    println!(
        "sum\tthe consumer's own types\t{}",
        sum(|counted| counted.types)
    );
    println!("sum\timpl frames\t{}", sum(|counted| counted.frames));
    println!("sum\tblank lines\t{}", sum(|counted| counted.blank));
    println!(
        "sum\tall lines of the eight files\t{}",
        sum(|counted| counted.total)
    );
    for (file, counted) in &counted {
        println!("file\t{file}\t{}", counted.total);
    }
    shared();
}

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

fn shared() {
    let mut shared = 0;
    for (file, text, names) in SHARED {
        for name in names {
            let lines = count::block(text, name);
            shared += lines;
            println!("shared\t{file}\t{name}\t{lines}");
        }
    }
    println!(
        "sum\tthe types handed to a step and the ports pair, shared with the other consumers\t{shared}"
    );
}

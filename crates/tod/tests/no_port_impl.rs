use std::fs;
use std::path::PathBuf;

const PORTS: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../tod-core/src/ports");
const SRC: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/src");
const DECISION: &str =
    "docs/decisions/655-no-text-under-the-package-tod-s-src-implements-a-port-of-the.md";

/// Each finding pairs a one-based line number with the text the rule reports.
type Finds = Vec<(usize, String)>;

fn files(root: &str) -> Vec<(String, String)> {
    let (mut dirs, mut files) = (vec![PathBuf::from(root)], Vec::new());
    while let Some(dir) = dirs.pop() {
        for entry in fs::read_dir(&dir).expect("a directory of the source tree lists") {
            let path = entry.expect("an entry of the source tree reads").path();
            if path.is_dir() {
                dirs.push(path);
                continue;
            }
            let text = fs::read(&path).unwrap_or_else(|error| panic!("{path:?}: {error}"));
            let below = path.strip_prefix(root).unwrap().display().to_string();
            files.push((below, String::from_utf8_lossy(&text).into_owned()));
        }
    }
    files.sort();
    files
}

/// The second list gives the one-based line of each word. A word is a run of alphanumeric characters and `_`, or one
/// other non-whitespace character.
fn words(text: &str) -> (Vec<&str>, Vec<usize>) {
    let in_word = |sign: char| sign.is_alphanumeric() || sign == '_';
    let (mut words, mut lines) = (Vec::new(), Vec::new());
    for (number, line) in (1..).zip(text.lines()) {
        let mut rest = line.trim_start();
        while let Some(first) = rest.chars().next() {
            let end = if in_word(first) {
                rest.find(|sign| !in_word(sign)).unwrap_or(rest.len())
            } else {
                first.len_utf8()
            };
            words.push(&rest[..end]);
            lines.push(number);
            rest = rest[end..].trim_start();
        }
    }
    (words, lines)
}

fn declared(text: &str) -> Vec<String> {
    let port = |words: &[&str]| match words {
        ["pub", "trait", name, ":", "Send", "+", "Sync"] => Some((*name).to_owned()),
        _ => None,
    };
    words(text).0.windows(7).filter_map(port).collect()
}

fn ports() -> Vec<String> {
    let files = files(PORTS);
    files.iter().flat_map(|(_, text)| declared(text)).collect()
}

fn unread(root: &str, ports: &[String]) -> Vec<String> {
    let mut unread = Vec::new();
    for (path, text) in files(root) {
        let words = words(&text).0;
        for (at, head) in words.windows(3).enumerate() {
            let ["pub", "trait", name] = *head else {
                continue;
            };
            let mut bounds = words[at + 3..].split(|word| *word == "{");
            let bounds = bounds.next().unwrap_or_default();
            let shared = ["Send", "Sync"].iter().all(|bound| bounds.contains(bound));
            if shared && !ports.iter().any(|port| port == name) {
                unread.push(format!("{path}: {name}"));
            }
        }
    }
    unread
}

/// `past_generics` preserves generic nesting depth across `->`.
fn past_generics<'a, 'b>(words: &'b [&'a str]) -> &'b [&'a str] {
    if words.first() != Some(&"<") {
        return words;
    }
    let (mut depth, mut before) = (0, "");
    let end = words.iter().position(|word| {
        depth += match (before, *word) {
            (_, "<") => 1,
            ("-", ">") => 0,
            (_, ">") => -1,
            _ => 0,
        };
        before = word;
        depth == 0
    });
    end.map_or(&[], |end| &words[end + 1..])
}

fn past_path<'a, 'b>(mut words: &'b [&'a str]) -> &'b [&'a str] {
    while let ["$", rest @ ..] | [":", ":", rest @ ..] | [_, ":", ":", rest @ ..] = words {
        words = rest;
    }
    words
}

/// Rules 1 and 2: a text `impl <port> for`, and a trait whose name holds a port's name.
fn port_texts(ports: &[String], text: &str) -> Finds {
    let (words, lines) = words(text);
    let find = |at: usize| match &words[at..] {
        ["impl", rest @ ..] => match past_path(past_generics(rest)) {
            [name, "for", ..] if ports.iter().any(|port| port == name) => {
                Some(format!("impl {name} for"))
            }
            _ => None,
        },
        ["trait", name, ..] if ports.iter().any(|port| name.contains(port.as_str())) => {
            Some(format!("trait {name}"))
        }
        _ => None,
    };
    (lines.iter().enumerate())
        .filter_map(|(at, line)| Some((*line, find(at)?)))
        .collect()
}

/// `closing` returns the byte offset just past the first `]` that closes the outermost `[`, or `None` if none does.
/// Only brackets outside double quotes affect nesting.
fn closing(text: &str) -> Option<usize> {
    let (mut depth, mut quoted, mut escaped) = (0, false, false);
    for (at, sign) in text.char_indices() {
        match sign {
            _ if escaped => escaped = false,
            '\\' if quoted => escaped = true,
            '"' => quoted = !quoted,
            '[' if !quoted => depth += 1,
            ']' if !quoted && depth == 1 => return Some(at + 1),
            ']' if !quoted => depth -= 1,
            _ => {}
        }
    }
    None
}

fn paths_out(text: &str) -> Finds {
    let lines: Vec<&str> = text.lines().map(str::trim).collect();
    let attribute = |line: &&&str| line.starts_with("#[") && closing(line) == Some(line.len());
    let mut finds = Vec::new();
    for (at, key) in text.match_indices("path") {
        let (before, after) = (&text[..at], &text[at + key.len()..]);
        let value = after.trim_start().strip_prefix('=').unwrap_or_default();
        let value = value.trim_start().trim_start_matches(['r', '#']);
        let value = value.strip_prefix('"').unwrap_or_default();
        let value = value.split('"').next().unwrap_or_default();
        let open = |(from, _)| {
            let text: &str = &before[from..];
            !text.contains('\n') || closing(text).is_none()
        };
        let out = value.contains("..") || value.starts_with('/');
        if !out || !before.match_indices("#[").any(open) {
            continue;
        }
        let nth = before.matches('\n').count();
        let line = lines[nth];
        let mut beside = (lines[..nth].iter().rev().take_while(attribute))
            .chain(lines[nth + 1..].iter().take_while(attribute));
        let bare = line.starts_with(r##"#[path = ""##) && attribute(&&line);
        if !(bare && beside.any(|line| *line == "#[cfg(test)]")) {
            finds.push((nth + 1, line.to_owned()));
        }
    }
    finds
}

fn finds(ports: &[String], text: &str) -> Finds {
    let mut finds = port_texts(ports, text);
    finds.extend(paths_out(text));
    finds
}

fn scan(root: &str, ports: &[String]) -> Vec<String> {
    let mut found = Vec::new();
    for (path, text) in files(root) {
        let finds = finds(ports, &text).into_iter();
        found.extend(finds.map(|(line, find)| format!("crates/tod/src/{path}:{line}: {find}")));
    }
    found
}

#[test]
fn the_source_tree_passes_the_three_rules() {
    let found = scan(SRC, &ports()).join("\n");
    assert!(
        found.is_empty(),
        "crates/tod/src fails the rules of {DECISION}:\n{found}"
    );
}

#[test]
fn a_made_tree_names_each_find_and_each_unread_trait_by_its_file() {
    let (ports, id) = (ports(), std::process::id());
    let root = format!("{}/no-port-impl-made-{id}", env!("CARGO_TARGET_TMPDIR"));
    fs::create_dir_all(format!("{root}/a/b")).unwrap();
    let form = format!("impl {} for", ports[0]);
    let [up, top] = ["../d.rs", "/e.rs"].map(|out| format!("#[path = \"{out}\"]"));
    let made = "pub trait Made: Sync + Send {}\npub trait More<T>: Send + Sync {}";
    let text = format!("\n{form} A {{}}\n{up}\nmod d;\n{form} B {{}}\n{top}\nmod e;\n{made}");
    fs::write(format!("{root}/a/b/c.rs"), text).unwrap();
    let (mut found, unread) = (scan(&root, &ports), unread(&root, &ports));
    fs::remove_dir_all(&root).unwrap();
    found.sort();
    let expected = [(2, &form), (3, &up), (5, &form), (6, &top)];
    let expected = expected.map(|(line, find)| format!("crates/tod/src/a/b/c.rs:{line}: {find}"));
    assert_eq!(found, expected);
    assert_eq!(unread, ["a/b/c.rs: Made", "a/b/c.rs: More"]);
}

#[test]
fn the_form_is_found_for_each_port_of_the_core_and_another_use_of_its_name_is_none() {
    let ports = ports();
    for port in &ports {
        for (line, text) in [
            (1, format!("impl {port} for X {{}}")),
            (2, format!("fn a() {{}}\n// So `impl {port} for X` reads.")),
            (1, format!("const A: &str = \"impl {port} for X\";")),
            (1, format!("impl tod_core::ports::{port} for X {{}}")),
            (1, format!("impl ::a::{port} for X {{}}")),
            (
                1,
                format!("impl<'a, F: Fn(&'a u8) -> Vec<u8>> {port} for X<F> {{}}"),
            ),
            (
                2,
                format!("\nunsafe impl<T>\n    $crate::a::{port}\n    for X<T> {{}}"),
            ),
        ] {
            let expected = (line, format!("impl {port} for"));
            assert_eq!(finds(&ports, &text), [expected], "{text}");
        }
        for text in [
            format!("fn a(a: &dyn {port}, b: Arc<dyn {port}>, c: impl {port}) {{}}"),
            format!("use a::{{{port}, B}};"),
            format!("impl fmt::Debug for Os{port} {{}}"),
            format!("impl Os{port} for X {{}}"),
            format!("impl {port}Source for X {{}}"),
            format!("ximpl {port} for X, impl {port} forx"),
        ] {
            assert_eq!(finds(&ports, &text), Finds::new(), "{text}");
        }
    }
}

#[test]
fn a_declaration_is_a_port_in_the_form_of_decision_6_alone() {
    for text in [
        "pub trait Made: Send + Sync {}",
        "/// A port.\npub trait Made:\n    Send\n    + Sync\n{\n}",
    ] {
        assert_eq!(declared(text), ["Made"], "{text}");
    }
    let two = "pub trait Made: Send + Sync {}\npub trait More: Send + Sync {}";
    assert_eq!(declared(two), ["Made", "More"]);
    for text in [
        "trait Made: Send + Sync {}",
        "pub(crate) trait Made: Send + Sync {}",
        "pub trait Made: Send {}",
        "pub trait Made<T>: Send + Sync {}",
        "pub struct Made: Send + Sync {}",
    ] {
        assert_eq!(declared(text), [""; 0], "{text}");
    }
}

#[test]
fn each_public_trait_of_the_core_s_ports_with_both_bounds_is_read_as_a_port() {
    let unread = unread(PORTS, &ports()).join("\n");
    assert!(
        unread.is_empty(),
        "declare each as `pub trait <Name>: Send + Sync`, the form that {DECISION} reads:\n{unread}"
    );
}

#[test]
fn a_trait_whose_name_holds_a_port_s_name_is_found() {
    let ports = [["Entr", "opy"], ["Record", "Store"]].map(|halves| halves.concat());
    let [entropy, records] = &ports;
    for (name, found) in [
        (format!("{entropy}Source"), true),
        (format!("Os{entropy}"), true),
        (format!("Faulted{records}Ext"), true),
        ("Recorder".to_owned(), false),
        ("StoreRecord".to_owned(), false),
        ("RecordFileStore".to_owned(), false),
    ] {
        let expected = found.then(|| (2, format!("trait {name}")));
        let expected = Vec::from_iter(expected);
        for text in [
            format!("\npub trait {name}<T>: A {{}}"),
            format!("\n// The trait {name} of a comment."),
        ] {
            assert_eq!(finds(&ports, &text), expected, "{text}");
        }
        let text = format!("struct {name};");
        assert_eq!(finds(&ports, &text), Finds::new(), "{text}");
    }
}

#[test]
fn a_path_out_of_the_source_tree_is_found_outside_a_test_build() {
    let ports = ports();
    for (line, text) in [
        (1, "#[path = \"../a.rs\"]\nmod a;"),
        (1, "#[path = \"/a.rs\"]\nmod a;"),
        (1, "#[path = \"b/../../a.rs\"]\nmod a;"),
        (1, "#[path = r#\"../a.rs\"#]\nmod a;"),
        (1, "#[path=\"../a.rs\"]\nmod a;"),
        (1, "#[path\n    =  \"../a.rs\"]\nmod a;"),
        (1, "#[path = \"../a.rs\"] mod a;\n#[cfg(test)]\nmod b;"),
        (
            1,
            "#[path = \"../a.rs\"] mod a; // [1]\n#[cfg(test)]\nmod b;",
        ),
        (
            1,
            "#[cfg_attr(unix, doc = \"]\", path = \"../a.rs\")]\nmod a;",
        ),
        (
            1,
            "#[path = \"../a.rs\"]\n#[inline] mod a;\n#[cfg(test)]\nmod b;",
        ),
        (
            1,
            "#[path = \"../a.rs\"]\n#[inline] mod a; // [1]\n#[cfg(test)]\nmod b;",
        ),
        (
            3,
            "#[path = \"b.rs\"]\nmod b;\n#[path = \"../a.rs\"]\nmod a;",
        ),
        (1, "// #[path = \"../a.rs\"]"),
        (3, "#[cfg(test)]\nmod b;\n#[path = \"../a.rs\"]\nmod a;"),
        (2, "#[cfg(unix)]\n#[path = \"../a.rs\"]\nmod a;"),
        (2, "#[cfg(not(test))]\n#[path = \"../a.rs\"]\nmod a;"),
        (2, "#[cfg(any(test, unix))]\n#[path = \"../a.rs\"]\nmod a;"),
        (
            2,
            "#[cfg(test)]\n#[cfg_attr(unix, path = \"../a.rs\")]\nmod a;",
        ),
        (
            4,
            "#[cfg_attr(\n    unix,\n    doc = \"[a]\",\n    path = \"../a.rs\"\n)]\nmod a;",
        ),
        (
            4,
            "#[cfg_attr(\n    unix,\n    doc = \"\\\"] #[a]\",\n    path = \"../a.rs\"\n)]\nmod a;",
        ),
    ] {
        let expected = (line, text.lines().nth(line - 1).unwrap().trim().to_owned());
        assert_eq!(finds(&ports, text), [expected], "{text}");
    }
    for text in [
        "#[cfg(test)]\n#[path = \"../a.rs\"]\nmod a;",
        "#[path = \"../a.rs\"]\n#[allow(dead_code)]\n#[cfg(test)]\nmod a;",
        "#[path = \"b/a.rs\"]\nmod a;",
        "#[test] // A note.\nfn a() {\n    let path = \"../a.rs\";\n}",
        "#[test]\nfn a() {\n    let sign = '[';\n    let path = \"/a.rs\";\n}",
        "#[test]\nfn a() {\n    b([{\n        path = \"/a.rs\";\n    }]);\n}",
    ] {
        assert_eq!(finds(&ports, text), Finds::new(), "{text}");
    }
}

#[test]
fn the_files_read_hold_one_two_directories_down() {
    let files = files(SRC);
    let two_down = |(path, _): &(String, String)| path.matches('/').count() >= 2;
    assert!(
        files.iter().any(two_down),
        "{DECISION} has every depth read: none of {} files stands two directories down",
        files.len()
    );
}

#[test]
fn the_walk_reads_a_file_at_any_depth_by_any_name_and_behind_a_link() {
    let (tmp, id) = (env!("CARGO_TARGET_TMPDIR"), std::process::id());
    let root = PathBuf::from(format!("{tmp}/no-port-impl-{id}"));
    fs::create_dir_all(root.join("a/b/c")).unwrap();
    fs::write(root.join("a/b/c/d.rs"), "deep").unwrap();
    fs::write(root.join("no_ending"), b"\xff held").unwrap();
    std::os::unix::fs::symlink("a/b", root.join("linked")).unwrap();
    let read = files(root.to_str().unwrap());
    fs::remove_dir_all(&root).unwrap();
    let expected = [
        ("a/b/c/d.rs", "deep"),
        ("linked/c/d.rs", "deep"),
        ("no_ending", "\u{fffd} held"),
    ];
    assert_eq!(
        read,
        expected.map(|(path, text)| (path.to_owned(), text.to_owned()))
    );
}

#[test]
fn this_file_names_no_port_of_the_core() {
    let (own, ports) = (include_str!("no_port_impl.rs"), ports());
    let named: Vec<_> = ports.iter().filter(|port| own.contains(*port)).collect();
    assert!(
        named.is_empty(),
        "{DECISION} has the ports read from the core, so reword this file: {named:?}"
    );
}

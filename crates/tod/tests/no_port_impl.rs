use std::fs;
use std::path::PathBuf;

const PORTS: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../tod-core/src/ports");
const SRC: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/src");

/// Each finding pairs a one-based line number with the text the rule reports.
type Finds = Vec<(usize, String)>;

/// `files` returns the path below `root` and the text of each file under `root`, at every depth.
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

/// `words` returns each run of letters, digits and `_` and each other sign, with the number of its line.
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

/// The `>` of a `->` closes no list.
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

/// Rule 3 flags path attributes whose values contain `..` or start with `/`. It exempts a trimmed line that starts
/// with `#[path = "` and ends with `]` if consecutive trimmed lines starting with `#[` and ending with `]`
/// immediately before or after it include the exact line `#[cfg(test)]`.
fn paths_out(text: &str) -> Finds {
    let lines: Vec<&str> = text.lines().map(str::trim).collect();
    let attribute = |line: &&&str| line.starts_with("#[") && line.ends_with(']');
    let mut finds = Vec::new();
    for (at, key) in text.match_indices("path = ") {
        let (before, after) = (&text[..at], &text[at + key.len()..]);
        let open = before.rfind("#[").is_some_and(|from| {
            let text = &before[from..];
            let count = |sign: char| text.matches(sign).count();
            !text.contains('\n') || count('[') > count(']')
        });
        let quoted = after.trim_start_matches(['r', '#']).strip_prefix('"');
        let value = quoted
            .and_then(|rest| rest.split('"').next())
            .unwrap_or_default();
        if !open || !(value.contains("..") || value.starts_with('/')) {
            continue;
        }
        let nth = before.matches('\n').count();
        let line = lines[nth];
        let mut beside = (lines[..nth].iter().rev().take_while(attribute))
            .chain(lines[nth + 1..].iter().take_while(attribute));
        let bare = line.starts_with(r##"#[path = ""##) && line.ends_with(']');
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

#[test]
fn the_source_tree_passes_the_three_rules() {
    let ports = ports();
    let mut found = Vec::new();
    for (path, text) in files(SRC) {
        let finds = finds(&ports, &text).into_iter();
        found.extend(finds.map(|(line, find)| format!("crates/tod/src/{path}:{line}: {find}")));
    }
    assert!(
        found.is_empty(),
        "crates/tod/src fails the rules of docs/decisions/655-no-text-under-the-package-tod-s-src-implements-a-\
         port-of-the.md:\n{}",
        found.join("\n")
    );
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
fn each_file_of_the_core_s_ports_but_its_two_module_files_declares_a_port() {
    let ports = ports();
    for (path, text) in files(PORTS) {
        let module = ["mod.rs", "wiring.rs"].contains(&path.as_str());
        let held = declared(&text).iter().any(|port| ports.contains(port));
        assert!(
            module || held,
            "{path} declares no port that the rules read"
        );
    }
}

#[test]
fn a_trait_whose_name_holds_a_port_s_name_is_found() {
    let ports = ports();
    let [entropy, records] = ["entropy", "recordstore"].map(|name| {
        let mut ports = ports.iter();
        ports.find(|port| port.to_lowercase() == name).unwrap()
    });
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
        (1, "#[path = \"../a.rs\"] mod a;\n#[cfg(test)]\nmod b;"),
        (
            1,
            "#[cfg_attr(unix, doc = \"]\", path = \"../a.rs\")]\nmod a;",
        ),
        (
            1,
            "#[path = \"../a.rs\"]\n#[inline] mod a;\n#[cfg(test)]\nmod b;",
        ),
        (
            3,
            "#[path = \"b.rs\"]\nmod b;\n#[path = \"../a.rs\"]\nmod a;",
        ),
        (1, "// #[path = \"../a.rs\"]"),
        (3, "#[cfg(test)]\nmod b;\n#[path = \"../a.rs\"]\nmod a;"),
        (2, "#[cfg(unix)]\n#[path = \"../a.rs\"]\nmod a;"),
        (
            2,
            "#[cfg(test)]\n#[cfg_attr(unix, path = \"../a.rs\")]\nmod a;",
        ),
        (
            4,
            "#[cfg_attr(\n    unix,\n    doc = \"[a]\",\n    path = \"../a.rs\"\n)]\nmod a;",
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
    ] {
        assert_eq!(finds(&ports, text), Finds::new(), "{text}");
    }
}

#[test]
fn the_files_read_hold_one_two_directories_down() {
    let files = files(SRC);
    let two_down = |(path, _): &(String, String)| path == "serve/projects/tests.rs";
    assert!(files.iter().any(two_down), "{} files", files.len());
}

#[test]
fn this_file_names_no_port_of_the_core() {
    let (own, ports) = (include_str!("no_port_impl.rs"), ports());
    let named: Vec<_> = ports.iter().filter(|port| own.contains(*port)).collect();
    assert!(named.is_empty(), "{named:?}");
}

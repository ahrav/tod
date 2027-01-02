use std::collections::BTreeSet;
use std::fs;
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Deserializer, Serialize};
use tod_core::records::{ContentHash, DeliveryKey, DestinationId};

use super::envelope::{null_or_object, object};
use super::inputs::{Bundle, Found, JUDGMENT_BYTES_MAX};
use super::judgment::{Delivery, FORM, Observed};

pub const EVIDENCE: &str = "evidence.txt";
pub const KNOWN: &str = "known.json";
pub const EVIDENCE_MAX: usize = 65_536;
pub const KNOWN_MAX: usize = 65_536;
pub const KNOWN_ENTRIES: usize = 32;
/// The count of bytes at the end of the reports sink that the list of known findings is read from.
pub const WINDOW: u64 = 1_048_576;
/// The directory of `var/tod` where a deployment places each build, under the 64 digits of its binary's hash.
pub const BUILDS: &str = "builds";
const SOURCE: &str = "source";
const PROGRAM: &str = "tod-sim";
const FILE_MAX: usize = 256;
const FUNCTION_MAX: usize = 128;

/// What the launch of an investigation hands over.
#[derive(Debug)]
pub struct Hands {
    pub found: Found,
    pub known: Vec<u8>,
    pub source: PathBuf,
    pub program: PathBuf,
}

/// `digits` holds for the 64 lowercase hexadecimal digits of a hash.
#[must_use]
pub fn digits(text: &str) -> bool {
    text.len() == 64 && unhex(text).is_some()
}

fn unhex(text: &str) -> Option<Vec<u8>> {
    let nibble = |digit: &u8| match digit {
        b'0'..=b'9' => Some(digit - b'0'),
        b'a'..=b'f' => Some(digit - b'a' + 10),
        _ => None,
    };
    let (pairs, rest) = text.as_bytes().as_chunks();
    let byte = |[high, low]: &[u8; 2]| Some(nibble(high)? << 4 | nibble(low)?);
    let bytes: Option<_> = pairs.iter().map(byte).collect();
    bytes.filter(|_| rest.is_empty())
}

fn hash(text: &str) -> Option<ContentHash> {
    serde_json::from_value(unhex(text)?.into()).ok()
}

/// `placed` gives the source tree and the program of one build. It reads each path's own entry, a parent ahead of its
/// children, and ends at the first that is a link, absent or of another type.
pub fn placed(tod: &Path, binary: &str) -> io::Result<[PathBuf; 2]> {
    let builds = tod.join(BUILDS);
    let build = builds.join(binary);
    let [source, program] = [SOURCE, PROGRAM].map(|leaf| build.join(leaf));
    for path in [&builds, &build, &source, &program] {
        let found = fs::symlink_metadata(path)?;
        if !(found.is_file() && path == &program || found.is_dir() && path != &program) {
            return Err(ErrorKind::InvalidInput.into());
        }
    }
    Ok([source, program])
}

/// `tail` reads the last `WINDOW` bytes ahead of `end` and the one byte ahead of them by one call of `read`, and gives
/// them from the first line that begins inside the window.
pub fn tail(end: u64, read: impl FnOnce(&mut [u8], u64) -> io::Result<()>) -> io::Result<Vec<u8>> {
    let from = end.saturating_sub(WINDOW + 1);
    let mut bytes = vec![0; usize::try_from(end - from).map_err(io::Error::other)?];
    read(&mut bytes, from)?;
    if end > WINDOW {
        let first = bytes.iter().position(|byte| *byte == b'\n');
        bytes.drain(..first.map_or(bytes.len(), |at| at + 1));
    }
    Ok(bytes)
}

/// The line that `FileDestination` writes for one operation.
#[derive(Deserialize)]
struct Line {
    key: String,
    destination: String,
    payload: String,
    payload_hash: String,
    receipt: String,
}

#[derive(Deserialize)]
struct Report {
    verdict: String,
    v: u8,
    finding: String,
    #[serde(deserialize_with = "null_or_object")]
    observed: Option<Observed>,
    #[serde(default, deserialize_with = "null_or_object")]
    delivery: Option<Sent>,
    #[serde(default, deserialize_with = "null_or_object")]
    suspected_place: Option<Place>,
    #[serde(default, deserialize_with = "present")]
    home: Option<String>,
}

/// `present` refuses `null`, so `None` stands for an absent member alone.
fn present<'de, D: Deserializer<'de>>(member: D) -> Result<Option<String>, D::Error> {
    String::deserialize(member).map(Some)
}

#[derive(Deserialize)]
struct Sent {
    key: DeliveryKey,
    event: String,
    payload: String,
}

#[derive(Deserialize, Serialize)]
struct Place {
    tree: String,
    file: String,
    function: String,
}

impl Place {
    fn checked(&self) -> bool {
        let odd = |letter: char| letter.is_control() || letter == '\\';
        let plain = |part: &str| !matches!(part, "" | "." | "..") && !part.contains(odd);
        let word = |byte: u8| byte.is_ascii_alphanumeric() || byte == b'_';
        digits(&self.tree)
            && self.file.len() <= FILE_MAX
            && self.file.split('/').all(plain)
            && matches!(self.function.len(), 1..=FUNCTION_MAX)
            && self.function.bytes().all(word)
            && !self.function.as_bytes()[0].is_ascii_digit()
    }
}

/// `report` reads the payload of a report of the verdict `new` whose finding is that of its own observed values.
fn report(payload: &[u8]) -> Option<(Report, Bundle)> {
    let mut report = object::<Report>(payload)?;
    let bundle = Bundle {
        finding: report.finding.parse().ok()?,
        observed: report.observed.take()?,
    };
    let own = report.verdict == "new" && report.v == FORM && bundle.is_derived();
    own.then_some((report, bundle))
}

/// `reported` gives the delivery and the bundle that a stored report names.
pub(super) fn reported(payload: &[u8]) -> Option<(Delivery, Bundle)> {
    let (report, bundle) = report(payload)?;
    let sent = report.delivery?;
    let delivery = Delivery {
        key: sent.key,
        event: sent.event.parse().ok()?,
        payload: hash(&sent.payload)?,
    };
    Some((delivery, bundle))
}

#[derive(Serialize)]
struct Known {
    finding: String,
    build: String,
    seed: String,
    invariant: String,
    #[serde(flatten)]
    place: Place,
}

fn listed(line: &[u8], to: &DestinationId, home: Option<&str>) -> Option<Known> {
    let line = object::<Line>(line)?;
    let whole = digits(&line.key) && line.receipt.starts_with("line-");
    let bounded = line.payload.len() as u64 <= 2 * JUDGMENT_BYTES_MAX;
    if !whole || !bounded || unhex(&line.destination)? != to.as_str().as_bytes() {
        return None;
    }
    let payload = unhex(&line.payload)?;
    if hash(&line.payload_hash)? != ContentHash::of(&payload) {
        return None;
    }
    let (report, Bundle { observed, .. }) = report(&payload)?;
    let place = report.suspected_place.filter(Place::checked)?;
    (report.home.as_deref() == home).then_some(Known {
        finding: report.finding,
        build: observed.build,
        seed: observed.seed.to_string(),
        invariant: observed.invariant,
        place,
    })
}

/// `known` gives the bytes of `known.json` for the project `home` from the whole lines of `tail`. An entry is the newest
/// eligible line of its finding, which is not the task's own. Those of the handed tree stand first, then those of the
/// task's invariant, then the rest, the newest first in each of the three.
#[must_use]
pub fn known(tail: &[u8], to: &DestinationId, home: Option<&str>, found: &Found) -> Vec<u8> {
    let mut told = BTreeSet::from([found.bundle.finding.to_string()]);
    let lines = tail.split_inclusive(|byte| *byte == b'\n').rev();
    let listed = lines.filter_map(|line| listed(line.strip_suffix(b"\n")?, to, home));
    let mut listed: Vec<_> = listed
        .filter(|known| told.insert(known.finding.clone()))
        .collect();
    listed.sort_by_key(|known| match known {
        _ if known.place.tree == found.binary => 0,
        _ if known.invariant == found.bundle.observed.invariant => 1,
        _ => 2,
    });
    let (mut text, end) = (br#"{"v":1,"findings":["#.to_vec(), b"]}");
    for (at, known) in listed.iter().take(KNOWN_ENTRIES).enumerate() {
        let mut entry = if at > 0 { vec![b','] } else { Vec::new() };
        entry.extend(serde_json::to_vec(known).expect("each text has a JSON form"));
        if text.len() + entry.len() + end.len() > KNOWN_MAX {
            break;
        }
        text.extend(entry);
    }
    text.extend(end);
    text
}

#[cfg(test)]
mod tests {
    use std::io::ErrorKind;
    use std::os::unix::fs::symlink;

    use tod_core::ports::failure_bundles::finding;
    use tod_core::records::{EventId, Timestamp};

    use super::*;

    const BINARY: &str = "b1b1b1b1b1b1b1b1b1b1b1b1b1b1b1b1b1b1b1b1b1b1b1b1b1b1b1b1b1b1b1b1";
    const OTHER: &str = "0e0e0e0e0e0e0e0e0e0e0e0e0e0e0e0e0e0e0e0e0e0e0e0e0e0e0e0e0e0e0e0e";
    const CAUSE: &str = r#"\"suspected_place\":{} canary-of-a-cause"#;

    fn hex(bytes: &[u8]) -> String {
        bytes.iter().map(|byte| format!("{byte:02x}")).collect()
    }

    fn id(seed: u64, invariant: &str) -> String {
        finding("b", seed, invariant)
            .expect("a finding")
            .to_string()
    }

    fn task() -> Found {
        Found {
            delivery: Delivery {
                key: DeliveryKey::new("d").expect("a key"),
                event: EventId::mint(Timestamp::from_millis(5), 1).expect("an id"),
                payload: ContentHash::of(b""),
            },
            bundle: Bundle {
                finding: finding("b", 0, "own").expect("a finding"),
                observed: Observed {
                    build: "b".to_owned(),
                    seed: 0,
                    invariant: "own".to_owned(),
                },
            },
            evidence: "print".to_owned(),
            binary: BINARY.to_owned(),
        }
    }

    fn placed_in(tree: &str) -> String {
        format!(r#"{{"tree":"{tree}","file":"a/b.rs","function":"f_1"}}"#)
    }

    /// The payload of an investigation's line of a task below no project.
    fn payload(seed: u64, invariant: &str, tree: &str) -> String {
        format!(
            r#"{{"verdict":"new","v":1,"finding":"{}","observed":{{"build":"b","seed":{seed},"invariant":{}}},"suspected_cause":"{CAUSE}","suspected_place":{},"quote":"canary-of-a-quote"}}"#,
            id(seed, invariant),
            serde_json::to_string(invariant).expect("a text"),
            placed_in(tree),
        )
    }

    fn line(payload: &str) -> String {
        let (bytes, to) = (payload.as_bytes(), hex(b"private"));
        let hash = hex(ContentHash::of(bytes).as_bytes());
        format!(
            r#"{{"key":"{OTHER}","destination":"{to}","payload":"{}","payload_hash":"{hash}","receipt":"line-1"}}"#,
            hex(bytes)
        ) + "\n"
    }

    fn list(sink: &str, home: Option<&str>) -> String {
        let to = DestinationId::new("private").expect("a destination");
        let (sink, end) = (sink.as_bytes(), sink.len() as u64);
        let read = |bytes: &mut [u8], at: u64| {
            let at = usize::try_from(at).expect("a place");
            bytes.copy_from_slice(&sink[at..at + bytes.len()]);
            Ok(())
        };
        let tail = tail(end, read).expect("a read");
        String::from_utf8(known(&tail, &to, home, &task())).expect("a text")
    }

    fn seeds(list: &str) -> Vec<u64> {
        let list: serde_json::Value = serde_json::from_str(list).expect("the list's form");
        let entries = list["findings"].as_array().expect("the entries").iter();
        let seed = |entry: &serde_json::Value| entry["seed"].as_str()?.parse().ok();
        entries.map(|entry| seed(entry).expect("digits")).collect()
    }

    const EMPTY: &str = r#"{"v":1,"findings":[]}"#;

    #[test]
    fn an_entry_holds_the_checked_members_of_its_line_and_no_sentence_of_a_session() {
        let listed = list(&line(&payload(7, "i", OTHER)), None);
        let entry = format!(
            r#"{{"v":1,"findings":[{{"finding":"{}","build":"b","seed":"7","invariant":"i","tree":"{OTHER}","file":"a/b.rs","function":"f_1"}}]}}"#,
            id(7, "i")
        );
        assert_eq!(listed, entry);
        assert_eq!(list("", None), EMPTY, "an empty sink");
    }

    #[test]
    fn a_line_out_of_its_form_is_skipped_beside_an_eligible_one() {
        let whole = payload(7, "i", OTHER);
        let with = |from: &str, to: &str| {
            assert!(whole.contains(from), "{from}");
            line(&whole.replacen(from, to, 1))
        };
        let place = placed_in(OTHER);
        let moved = |from: &str, to: &str| with(&place, &place.replacen(from, to, 1));
        let own = line(&whole);
        let wide = format!(r#"{{"pad":"{}",{}"#, "x".repeat(32_768), &whole[1..]);
        let (hash, other) = (
            hex(ContentHash::of(whole.as_bytes()).as_bytes()),
            hex(b"public"),
        );
        let skipped = [
            whole.clone() + "\n",
            line(&payload(0, "own", OTHER)),
            line(&wide),
            own.replacen(&hash, OTHER, 1),
            own.replacen(&hex(b"private"), &other, 1),
            own.replacen(r#","receipt":"line-1""#, "", 1),
            own.replacen(OTHER, &OTHER.to_uppercase(), 1),
            own.replacen(r#""payload":"#, r#""payload":"","payload":"#, 1),
            with(r#""verdict":"new""#, r#""verdict":"repeat""#),
            with(r#""v":1"#, r#""v":2"#),
            with(r#""seed":7"#, r#""seed":8"#),
            with(r#""seed":7"#, r#""seed":7,"seed":7"#),
            with(
                r#"{"build":"b","seed":7,"invariant":"i"}"#,
                r#"["b",7,"i"]"#,
            ),
            with(&format!(r#","suspected_place":{place}"#), ""),
            with(&place, "null"),
            with(&place, &format!(r#"["{OTHER}","a/b.rs","f_1"]"#)),
            with(&place, &format!(r#"{place},"suspected_place":{place}"#)),
            with(r#""v":1"#, r#""v":1,"home":null"#),
            with(r#""v":1"#, r#""v":1,"home":"acme/alpha""#),
            moved(OTHER, &OTHER.to_uppercase()),
            moved(OTHER, &OTHER[1..]),
            moved(r#","function":"f_1""#, ""),
        ];
        let files = ["", "/a", "a//b", "./a", "a/..", "a\\\\b", "a\\n", "a/"];
        let files = files.map(|file| moved("a/b.rs", file)).into_iter();
        let names = ["", "1f", "a-b", "a::b", "\u{e9}"].map(|name| moved("f_1", name));
        let long = [
            moved("a/b.rs", &"a".repeat(257)),
            moved("f_1", &"f".repeat(129)),
        ];
        let skipped = skipped.into_iter().chain(files).chain(names).chain(long);
        for (at, skipped) in skipped.enumerate() {
            let sink = line(&payload(5, "i", OTHER)) + &skipped + &line(&payload(6, "i", OTHER));
            assert_eq!(
                seeds(&list(&sink, None)),
                [6, 5],
                "row {at}: {skipped:.400}"
            );
        }
        for longest in [
            moved("a/b.rs", &"a".repeat(256)),
            moved("f_1", &"_".repeat(128)),
        ] {
            assert_eq!(seeds(&list(&longest, None)), [7]);
        }
    }

    #[test]
    fn a_list_holds_the_task_s_own_project_alone() {
        let homed = |seed, home: &str| {
            let member = format!(r#""v":1,"home":"{home}""#);
            line(&payload(seed, "i", OTHER).replacen(r#""v":1"#, &member, 1))
        };
        let sink = homed(1, "acme/alpha") + &homed(2, "acme/beta") + &line(&payload(3, "i", OTHER));
        for (home, own) in [
            (Some("acme/alpha"), &[1][..]),
            (Some("acme/beta"), &[2]),
            (Some("acme/gamma"), &[]),
            (None, &[3]),
        ] {
            assert_eq!(seeds(&list(&sink, home)), own, "{home:?}");
        }
    }

    #[test]
    fn the_handed_tree_stands_first_then_the_invariant_then_the_rest_each_newest_first() {
        let rows = [
            (1, "i", OTHER),
            (2, "own", OTHER),
            (3, "own", BINARY),
            (4, "i", BINARY),
            (5, "own", OTHER),
            (6, "i", OTHER),
            (3, "own", OTHER),
        ];
        let sink = rows.map(|(seed, invariant, tree)| line(&payload(seed, invariant, tree)));
        assert_eq!(seeds(&list(&sink.concat(), None)), [4, 3, 5, 2, 6, 1]);
        let mut stale = line(&payload(3, "own", OTHER).replacen("f_1", "", 1));
        stale.insert_str(0, &sink[2]);
        assert_eq!(seeds(&list(&stale, None)), [3], "the newest eligible line");
    }

    #[test]
    fn a_list_ends_at_32_entries_and_ahead_of_the_entry_that_passes_65_536_bytes() {
        let short = |seed| line(&payload(seed, "i", OTHER));
        let sink = |count: u64| (10..10 + count).map(short).collect::<String>();
        let newest = |count: u64| (42 - count..42).rev().collect::<Vec<_>>();
        assert_eq!(seeds(&list(&sink(32), None)), newest(32));
        assert_eq!(
            seeds(&list(&sink(33), None))[..],
            (11..43).rev().collect::<Vec<_>>()
        );
        let (invariant, file) = ("\u{1}".repeat(256), "a".repeat(256));
        let long = |seed| {
            let payload = payload(seed, &invariant, OTHER).replacen("a/b.rs", &file, 1);
            line(&payload.replacen("f_1", &"f".repeat(128), 1))
        };
        let entry = list(&long(10), None).len() - EMPTY.len();
        let most = (KNOWN_MAX - EMPTY.len() + 1) / (entry + 1);
        assert!((2..32).contains(&most), "{most} entries of {entry} bytes");
        let listed = list(&(10..42).map(long).collect::<String>(), None);
        assert_eq!(seeds(&listed), newest(most as u64));
        assert!(listed.len() <= 65_536 && listed.len() + entry + 1 > 65_536);
    }

    #[test]
    fn a_tail_is_one_read_of_the_window_and_the_byte_ahead_and_begins_at_a_whole_line() {
        let end = 64 << 20;
        let mut reads = Vec::new();
        let read = tail(end, |bytes, at| {
            reads.push((bytes.len(), at));
            bytes.fill(b'x');
            bytes[7] = b'\n';
            Ok(())
        });
        assert_eq!(reads, [(1_048_577, end - 1_048_577)]);
        assert_eq!(read.expect("a read").len(), 1_048_577 - 8);
        let failed = tail(end, |_, _| Err(ErrorKind::UnexpectedEof.into()));
        assert_eq!(
            failed.map_err(|error| error.kind()),
            Err(ErrorKind::UnexpectedEof)
        );
        let newest = line(&payload(6, "i", OTHER));
        let window = usize::try_from(WINDOW).expect("a length");
        let edge = line(&payload(5, "i", OTHER));
        let pad = |len: usize| "p".repeat(len - 1) + "\n";
        let rest = pad(window - edge.len() - newest.len());
        let aligned = pad(9) + &edge + &rest + &newest;
        assert_eq!(seeds(&list(&aligned, None)), [6, 5], "a line at the edge");
        let begun = edge.clone() + &rest + &newest;
        assert_eq!(begun.len(), window);
        assert_eq!(seeds(&list(&begun, None)), [6, 5], "a sink of one window");
        let cut = pad(9) + &edge + &pad(rest.len() + 1) + &newest;
        assert_eq!(seeds(&list(&cut, None)), [6], "a line cut by the edge");
        let torn = newest.clone() + edge.trim_end();
        assert_eq!(seeds(&list(&torn, None)), [6], "a torn tail");
        let spanning = newest + &"p".repeat(window + 9);
        assert_eq!(list(&spanning, None), EMPTY, "a line over the window");
    }

    #[test]
    fn a_report_that_the_course_writes_gives_back_its_delivery_and_its_bundle() {
        use crate::triage::judgment::Judgment;
        let Found {
            delivery, bundle, ..
        } = task();
        let judgment = Judgment::New {
            v: FORM,
            delivery: delivery.clone(),
            finding: bundle.finding,
            observed: bundle.observed.clone(),
            reproduction: None,
            suspected_cause: None,
        };
        let read = Some((delivery, bundle));
        assert_eq!(reported(&judgment.payload()), read);
        assert_eq!(reported(&judgment.payload_of("acme/alpha", None)), read);
    }

    #[cfg(all(feature = "store-sqlite", feature = "blob-fs"))]
    #[test]
    fn a_build_is_placed_where_each_path_is_itself_a_directory_or_the_program_s_file() {
        let binary = std::env::current_exe().expect("the test binary");
        let root = binary.parent().expect("the test binary's directory");
        let case = crate::stores::Scratch::new(root, "hands-placed").expect("a directory");
        let tod = case.path().join("tod");
        let build = tod.join("builds").join(BINARY);
        let (source, program) = (build.join("source"), build.join("tod-sim"));
        let make = || {
            fs::create_dir_all(&source).expect("the tree");
            fs::write(&program, "").expect("the program");
        };
        let kind = || placed(&tod, BINARY).map_err(|error| error.kind());
        make();
        assert_eq!(kind(), Ok([source.clone(), program.clone()]));
        let aside = case.path().join("aside");
        for path in [&tod.join("builds"), &build, &source, &program] {
            fs::rename(path, &aside).expect("the entry leaves");
            assert_eq!(kind(), Err(ErrorKind::NotFound), "{}", path.display());
            symlink(&aside, path).expect("a link to the entry");
            assert_eq!(kind(), Err(ErrorKind::InvalidInput), "{}", path.display());
            fs::remove_file(path).expect("the link leaves");
            if path == &program {
                fs::create_dir(path).expect("a directory for the file");
            } else {
                fs::write(path, "").expect("a file for the directory");
            }
            assert_eq!(kind(), Err(ErrorKind::InvalidInput), "{}", path.display());
            fs::remove_dir_all(&tod).expect("the tree leaves");
            let _ = fs::remove_dir_all(&aside).or_else(|_| fs::remove_file(&aside));
            make();
        }
        fs::remove_dir_all(case.path()).expect("the case's names are removed");
    }
}

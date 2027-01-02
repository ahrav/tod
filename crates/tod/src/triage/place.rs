use std::fs::{self, File};
use std::io::{self, Read};
use std::path::Path;

use super::cause::NoCause;
use crate::peer::document::is_plain;

pub const SOURCE_BYTES_MAX: u64 = 1_048_576;

pub fn place(tree: &Path, file: &str, function: &str) -> Result<String, NoCause> {
    let source = source(tree, file)?;
    let defined = defines(&source, function).then_some(source);
    defined.ok_or(NoCause::NoPlace)
}

pub fn source(tree: &Path, file: &str) -> Result<String, NoCause> {
    read(tree, file, |path| File::open(path)).ok_or(NoCause::NoPlace)
}

/// `read` judges `file` with `is_plain` ahead of the join, and calls `open` once where `fs::symlink_metadata` finds
/// a directory at each component below `tree` but the last, and a regular file at the last.
fn read(tree: &Path, file: &str, open: impl FnOnce(&Path) -> io::Result<File>) -> Option<String> {
    let names = is_plain(file).then(|| file.split('/'))?;
    let (mut path, mut found) = (tree.to_path_buf(), fs::metadata(tree).ok()?);
    for name in names {
        found.is_dir().then_some(())?;
        path.push(name);
        found = fs::symlink_metadata(&path).ok()?;
    }
    found.is_file().then_some(())?;
    let source = io::read_to_string(open(&path).ok()?.take(SOURCE_BYTES_MAX + 1)).ok()?;
    (source.len() as u64 <= SOURCE_BYTES_MAX).then_some(source)
}

/// `defines` matches text alone: a definition inside a comment or a string counts.
fn defines(source: &str, function: &str) -> bool {
    let part = |byte: &u8| byte.is_ascii_alphanumeric() || *byte == b'_' || !byte.is_ascii();
    source.match_indices("fn").any(|(at, word)| {
        let rest = &source[at + word.len()..];
        let name = rest.trim_start();
        let behind = name.strip_prefix(function).map(str::as_bytes);
        let whole = behind.is_some_and(|behind| !behind.first().is_some_and(part));
        whole && name.len() < rest.len() && !source.as_bytes()[..at].last().is_some_and(part)
    })
}

#[cfg(test)]
pub(super) mod tests {
    use std::fs::{self, File};
    use std::io::{Error, Seek};
    use std::os::unix::fs::symlink;
    use std::path::PathBuf;

    use super::{NoCause, SOURCE_BYTES_MAX, defines, place, read, source};

    pub struct Tree(pub PathBuf);

    impl Tree {
        pub fn new(name: &str, files: &[(&str, &str)]) -> Self {
            let binary = std::env::current_exe().unwrap();
            let name = format!("place-{name}-{}", std::process::id());
            let tree = Self(binary.with_file_name(name));
            for (file, text) in files {
                let path = tree.0.join(file);
                fs::create_dir_all(path.parent().unwrap()).unwrap();
                fs::write(path, text).unwrap();
            }
            tree
        }
    }

    impl Drop for Tree {
        fn drop(&mut self) {
            fs::remove_dir_all(&self.0).unwrap();
        }
    }

    const TICK: &str = "mod x;\nfn tick() {}\n";

    #[test]
    fn a_place_is_a_regular_file_behind_no_link_that_defines_the_function() {
        let files = [("a/b.rs", TICK), ("c.rs", "fn tock() { tick(); }")];
        let tree = Tree::new("files", &files);
        symlink("a/b.rs", tree.0.join("leaf.rs")).unwrap();
        symlink("a", tree.0.join("way")).unwrap();
        fs::write(tree.0.join("bytes.rs"), b"fn tick() {}\xff").unwrap();
        assert_eq!(place(&tree.0, "a/b.rs", "tick"), Ok(TICK.to_owned()));
        assert!(place(&tree.0, "c.rs", "tock").is_ok());
        assert_eq!(place(&tree.0, "c.rs", "tick"), Err(NoCause::NoPlace));
        assert_eq!(source(&tree.0, "bytes.rs"), Err(NoCause::NoPlace));
        for file in ["leaf.rs", "way/b.rs", "a", "d.rs", "c.rs/b.rs"] {
            assert_eq!(source(&tree.0, file), Err(NoCause::NoPlace), "{file}");
            let opened = read(&tree.0, file, |_| panic!("{file} is opened"));
            assert_eq!(opened, None);
        }
    }

    #[test]
    fn a_path_out_of_its_form_is_refused_though_its_join_names_a_sound_file() {
        let tree = Tree::new("form", &[("a/b.rs", TICK), ("b.rs", TICK)]);
        let name = tree.0.file_name().unwrap().to_str().unwrap();
        let (above, whole) = (format!("../{name}/b.rs"), tree.0.join("b.rs"));
        let whole = whole.to_str().unwrap();
        for file in [&above, whole, "a//b.rs", "a/./b.rs", "a/../b.rs", "./b.rs"] {
            assert_eq!(fs::read(tree.0.join(file)).unwrap(), TICK.as_bytes());
            let found = place(&tree.0, file, "tick");
            assert_eq!(found, Err(NoCause::NoPlace), "{file}");
        }
    }

    #[test]
    fn a_source_is_read_to_its_bound_and_a_failed_open_or_read_gives_no_place() {
        let rest = usize::try_from(SOURCE_BYTES_MAX).unwrap() - TICK.len();
        let text = |more| format!("{TICK}{}", "x".repeat(rest + more));
        let [whole, over, long] = [0, 1, 9].map(text);
        let files = [("most.rs", &*whole), ("over.rs", &over), ("long.rs", &long)];
        let tree = Tree::new("bound", &files);
        assert!(place(&tree.0, "most.rs", "tick") == Ok(whole));
        assert!(place(&tree.0, "over.rs", "tick") == Err(NoCause::NoPlace));
        let mut handle = File::open(tree.0.join("long.rs")).unwrap();
        assert!(read(&tree.0, "long.rs", |_| handle.try_clone()).is_none());
        assert_eq!(handle.stream_position().unwrap(), SOURCE_BYTES_MAX + 1);
        let refused = |_: &_| Err(Error::other("no open"));
        assert!(read(&tree.0, "most.rs", refused).is_none());
        assert!(read(&tree.0, "most.rs", |_| File::open(&tree.0)).is_none());
    }

    #[test]
    fn a_definition_is_the_word_fn_white_space_and_the_whole_name() {
        let defined = "pub(crate) async fn\n\t tick<T>()|fn tick|fn ticks() {} fn tick() {}";
        for text in defined.split('|') {
            assert!(defines(text, "tick"), "{text}");
        }
        let other = "fn ticks()|fn tick_9()|fn tick\u{e9}()|fn untick()|xfn tick()|_fn tick()|\
            9fn tick()|\u{e9}fn tick()|fntick()|fn Tick()|Fn tick()|fn (tick)|tick()|";
        for text in other.split('|') {
            assert!(!defines(text, "tick"), "{text}");
        }
    }
}

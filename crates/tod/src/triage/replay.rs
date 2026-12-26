use tod_core::ports::failure_bundles::MAX_BUILD_LEN;
use tod_core::ports::sandbox::COMMAND_V1;

pub(super) const RESULT_LINE_MAX: u64 = 16;

pub(super) fn command(build: &str, seed: u64) -> Option<Vec<u8>> {
    let first = build.bytes().next()?;
    let named = |byte: u8| byte.is_ascii_alphanumeric() || b"._-".contains(&byte);
    if build.len() > MAX_BUILD_LEN || !first.is_ascii_alphanumeric() || !build.bytes().all(named) {
        return None;
    }
    let mut command = vec![COMMAND_V1];
    command.extend(format!("{build} {seed}").bytes());
    Some(command)
}

pub(super) fn exit(line: &[u8]) -> Option<u8> {
    let digits = std::str::from_utf8(line.strip_prefix(b"exited ")?).ok()?;
    let exit: u8 = digits.parse().ok()?;
    (exit.to_string() == digits).then_some(exit)
}

#[cfg(test)]
mod tests {
    use super::{command, exit};

    #[test]
    fn a_command_is_its_version_the_build_one_space_and_the_seed() {
        let long = format!("a{}", "b".repeat(255));
        for (build, seed, words) in [
            ("atlas-41", 7, "atlas-41 7".into()),
            ("4_b.C-", 0, "4_b.C- 0".into()),
            ("a", u64::MAX, "a 18446744073709551615".into()),
            (&*long, 7, format!("{long} 7")),
        ] {
            let expected = [b"\x01", words.as_bytes()].concat();
            assert_eq!(command(build, seed), Some(expected), "{build:?}");
        }
    }

    #[test]
    fn a_build_outside_the_grammar_gives_no_command() {
        let long = "a".repeat(257);
        for build in [
            &*long, "", "a b", "a\nb", "a\u{e9}", "a/b", "..", "-rf", "_a", "a;b", "a\0",
        ] {
            assert_eq!(command(build, 7), None, "{build:?}");
        }
    }

    #[test]
    fn a_result_types_only_as_an_exit_of_0_to_255() {
        for (line, code) in [("exited 0", 0), ("exited 1", 1), ("exited 255", 255)] {
            assert_eq!(exit(line.as_bytes()), Some(code), "{line}");
        }
        for line in [
            "exited 256",
            "exited 01",
            "exited 00",
            "exited +1",
            "exited -1",
            "exited 1\n",
            " exited 1",
            "exited  1",
            "exited ",
            "Exited 1",
            "timed out",
            "lost",
            "not started: no checkout",
            "exited 1         ",
            "",
        ] {
            assert_eq!(exit(line.as_bytes()), None, "{line:?}");
        }
        assert_eq!(exit(b"exited \xff"), None);
    }
}

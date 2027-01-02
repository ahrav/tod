pub fn two_arms(text: &str) -> bool {
    let kept: String = text.split_whitespace().collect();
    let helper = "fnparent()->PathBuf{load::parent(std::env::var_os(\"TMPDIR\"))}";
    let Some((_, body)) = text.split_once("fn main() -> ExitCode {") else {
        return false;
    };
    let main: String = body
        .lines()
        .take_while(|line| *line != "}")
        .flat_map(str::split_whitespace)
        .collect();
    kept.matches("parent").count() == 4
        && kept.matches(helper).count() == 1
        && main.contains("Ok(Line::Load(name))=>{letline=load::run(name,&parent());")
        && main.contains(
            "Ok(Line::Drill(name))=>{matchdrill::world::run(name,drill::seed(),&parent(),",
        )
}

pub fn check_relocations(main: &str, two_arms: fn(&str) -> bool) {
    for (callee, end, replacement, signature) in [
        (
            "load::run(",
            ';',
            "other(name)",
            "fn other(name: tod::load::Load) -> String",
        ),
        (
            "drill::world::run(",
            '{',
            "other(name, &mut out)",
            "fn other(name: drill::Drill, mut out: impl Write) -> io::Result<()>",
        ),
    ] {
        let at = main.find(callee).expect("the command's call");
        let (call, _) = main[at..].split_once(end).expect("the end of the call");
        let call = call.trim_end();
        assert_eq!(main.matches(call).count(), 1);
        let moved = format!(
            "{}\n{signature} {{ {call} }}\n",
            main.replace(call, replacement)
        );
        assert!(
            !two_arms(&moved),
            "the unchanged call moved to other: {call}"
        );
    }
}

/// `READS` pairs each permitted environment read outside test modules with its required file.
#[allow(dead_code, reason = "the target `drill` reads no list")]
pub const READS: [(&str, &str); 20] = [
    ("src/main.rs", "load::parent(std::env::var_os(\"TMPDIR\"))"),
    ("src/main.rs", "std::env::var_os(\"TOD_FRONT_FOR\")"),
    ("src/main.rs", "std::env::var_os(\"TOD_FRONT\")"),
    ("src/main.rs", "std::env::var_os(\"TOD_FRONT_REGION\")"),
    (
        "src/main.rs",
        "std::env::var_os(\"TOD_SESSION_TEST_NO_UNIT\")",
    ),
    ("src/main.rs", "std::env::var_os(\"TOD_TLS_KEY\")"),
    ("src/main.rs", "std::env::var_os(\"TOD_TLS_CERT\")"),
    ("src/main.rs", "std::env::var_os(\"TOD_FRONT_CERT\")"),
    ("src/main.rs", "std::env::var_os(\"TOD_AGENT\")"),
    ("src/main.rs", "std::env::var_os(\"TOD_AGENT_ENV\")"),
    ("src/main.rs", "std::env::var_os(\"TOD_UNIT_WRAP\")"),
    ("src/main.rs", "std::env::var_os(\"TOD_MODEL\")"),
    ("src/main.rs", "std::env::var_os(\"TOD_SPEND_CAP\")"),
    ("src/main.rs", "std::env::var_os(\"TOD_MODEL_REGIONS\")"),
    ("src/main.rs", "std::env::var_os(\"TOD_REGION_UNITS\")"),
    ("src/main.rs", "std::env::var_os(\"TOD_PRICE_IN\")"),
    ("src/main.rs", "std::env::var_os(\"TOD_PRICE_OUT\")"),
    ("src/main.rs", "std::env::var_os(\"TOD_PROJECTS\")"),
    ("src/main.rs", "std::env::var_os(\"TOD_TRIAGE\")"),
    ("src/main.rs", "std::env::var_os(\"TOD_REPLAY\")"),
];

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

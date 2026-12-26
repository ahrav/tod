use super::*;
use crate::link::read_names;

const EMPTY: &[u8] = b"\x03\x00\x00\x00\x00";

#[test]
fn a_link_under_an_outer_process_table_writes_nothing_and_one_under_its_own_writes_its_names_first()
{
    let act = |ids: &str, mut answers: &[u8]| {
        let status = format!("Name:\ttod\nNStgid:\t{ids}\nNSpid:\t{ids}\n");
        let mut written = Vec::new();
        let found = admitted(&status, &mut written, &mut answers);
        (found.map_err(Unstarted::line), written, answers.len())
    };
    let own = names::own().expect("the case's own names");
    let refused = "tod link: /proc did not read as the link's own process table";
    let outer = act("4711\t1", EMPTY);
    assert_eq!(outer, (Err(refused), Vec::new(), EMPTY.len()));
    for (answers, expected) in [
        (EMPTY, Ok(())),
        (b"", Err("tod link: the peer admitted no session")),
    ] {
        let (found, written, unread) = act("4711", answers);
        assert_eq!((found, unread), (expected, 0));
        let mut frames = &*written;
        assert_eq!(read_names(&mut frames), Ok(own.clone()));
        assert_eq!(frames, b"", "one frame alone");
    }
}

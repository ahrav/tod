use super::*;
use crate::link::read_names;

const EMPTY: &[u8] = b"\x03\x00\x00\x00\x00";
const NO_CAPABILITY: &str = "CapPrm:\t0000000000000000\nCapEff:\t0000000000000000\n";
const BOTH_SETS: &str = "CapPrm:\t000001ffffffffff\nCapEff:\t000001ffffffffff\n";

#[test]
fn a_link_under_an_outer_process_table_writes_nothing_and_one_under_its_own_writes_its_names_first()
{
    let act = |ids: &str, sets: &str, mut answers: &[u8]| {
        let status = format!("Name:\ttod\nNStgid:\t{ids}\nNSpid:\t{ids}\n{sets}");
        let mut written = Vec::new();
        let found = admitted(&status, &mut written, &mut answers);
        (found.map_err(Unstarted::line), written, answers.len())
    };
    let own = names::own().expect("the case's own names");
    let refused = "tod link: /proc did not read as the link's own process table";
    for sets in [NO_CAPABILITY, BOTH_SETS] {
        let outer = act("4711\t1", sets, EMPTY);
        assert_eq!(outer, (Err(refused), Vec::new(), EMPTY.len()), "{sets:?}");
    }
    let refused = "tod link: the link holds a capability";
    for sets in [
        "CapPrm:\t0000000000200000\nCapEff:\t0000000000000000\n",
        "CapPrm:\t0000000000000000\nCapEff:\t0000000000200000\n",
        "CapEff:\t0000000000000000\n",
        "CapPrm:\t0000000000000000\n",
        "CapPrm:\t000000000000000x\nCapEff:\t0000000000000000\n",
        "CapPrm:\t0000000000000000\nCapEff:\t000000000000000x\n",
    ] {
        let holding = act("4711", sets, EMPTY);
        assert_eq!(holding, (Err(refused), Vec::new(), EMPTY.len()), "{sets:?}");
    }
    for (answers, expected) in [
        (EMPTY, Ok(())),
        (b"", Err("tod link: the peer admitted no session")),
    ] {
        let (found, written, unread) = act("4711", NO_CAPABILITY, answers);
        assert_eq!((found, unread), (expected, 0));
        let mut frames = &*written;
        assert_eq!(read_names(&mut frames), Ok(own.clone()));
        assert_eq!(frames, b"", "one frame alone");
    }
}

use tod::link::names::{no_capability, own_table};
use tod::link::{FrameFault, read_names, write_answer, write_call, write_names};

const NAMES: &[u8] = b"user:[1]\nmnt:[2]\nnet:[3]\npid:[4]\nroot:[1:2]\n";

#[test]
fn a_process_table_is_the_readers_own_where_its_line_of_group_ids_holds_one_value() {
    let sets = "CapPrm:\t0000000000000000\nCapEff:\t0000000000000000\n";
    let status = |line: &str| format!("Name:\ttod\nTgid:\t7\n{line}NSpid:\t7\n{sets}");
    for line in ["NStgid:\t7\n", "NStgid:\t4711\n"] {
        assert!(own_table(&status(line)), "{line:?}");
    }
    for line in [
        "NStgid:\t4711\t7\n",
        "NStgid:\t7\t7\n",
        "NStgid:\t4711\t9\t7\n",
        "NStgid:\t7\tx\n",
        "NStgid:\tx\t7\n",
        "NStgid:\tx\n",
        "NStgid:\t7x\n",
        "NStgid:\t-7\n",
        "NStgid:\t0\n",
        "NStgid:\t\n",
        "NStgid:\n",
        "NStgid\t7\n",
        "",
    ] {
        assert!(!own_table(&status(line)), "{line:?}");
    }
    assert!(!own_table(""), "a status that did not read");
}

#[test]
fn a_link_holds_no_capability_where_both_of_its_sets_read_as_one_hexadecimal_zero() {
    const NONE: &str = "0000000000000000";
    let status = |permitted: &str, effective: &str| {
        let zero = NONE;
        format!("NStgid:\t7\nCapInh:\t{zero}\n{permitted}{effective}CapBnd:\t000001ffffffffff\n")
    };
    let line = |name: &str, value: &str| format!("{name}:\t{value}\n");
    let (permitted, effective) = (line("CapPrm", NONE), line("CapEff", NONE));
    assert!(no_capability(&status(&permitted, &effective)));
    assert!(no_capability("CapPrm:\t0\nCapEff:\t0\n"), "a short zero");
    for value in [
        "0000000000000001",
        "0000000000200000",
        "000001ffffffffff",
        "8000000000000000",
        "000000000000000a",
        "000000000000000F",
        "0000000000000000 0000000000000000",
        "0000000000000000\t0000000000200000",
        "000000000000000x",
        "0x0",
        "+0",
        "-0",
        "0,0",
        "none",
        "",
    ] {
        let (one, other) = (line("CapPrm", value), line("CapEff", value));
        assert!(!no_capability(&status(&one, &effective)), "{one:?}");
        assert!(!no_capability(&status(&permitted, &other)), "{other:?}");
    }
    for (one, other) in [("", &*effective), (&*permitted, ""), ("", "")] {
        assert!(!no_capability(&status(one, other)), "{one:?} {other:?}");
    }
    for name in ["CapPrm", "capprm:", " CapPrm:"] {
        let one = format!("{name}\t{NONE}\n");
        assert!(!no_capability(&status(&one, &effective)), "{one:?}");
    }
    assert!(!no_capability(""), "a status that did not read");
}

#[test]
fn a_names_frame_reads_back_whole_inside_its_bound_and_from_the_link_alone() {
    let mut frame = Vec::new();
    write_names(&mut frame, NAMES).expect("a names frame");
    assert_eq!(frame, [b"\x04\x2c\x00\x00\x00", NAMES].concat());
    assert_eq!(read_names(&mut &*frame), Ok(NAMES.to_vec()));
    for (length, admitted) in [(0, false), (1, true), (256, true), (257, false)] {
        let (names, mut frame) = (vec![b'n'; length], Vec::new());
        write_names(&mut frame, &names).expect("a names frame");
        let mut rest = &*frame;
        let found = read_names(&mut rest);
        if admitted {
            assert_eq!(found, Ok(names), "{length}");
        } else {
            assert_eq!(found, Err(FrameFault::Bound), "{length}");
            assert_eq!(rest, names, "no body byte is read");
        }
    }
    for write in [write_call, write_answer] {
        let mut frame = Vec::new();
        write(&mut frame, NAMES).expect("a frame of another kind");
        assert_eq!(read_names(&mut &*frame), Err(FrameFault::Kind));
    }
}

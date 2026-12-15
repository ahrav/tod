mod examples {
    use tod_sim::eval::case::{Case, CaseId, Label, Split, Verdict};

    pub const H0: &str = "af1349b9f5f9a1a6a0404dea36dcc9499bcb25c9adc112b7cc9a93cae41f3262";
    pub const H1: &str = "16f40bb4a20aad5ff7f803a69c7a53eb97e5f6b3dea89562db2e7d49d189f61c";
    pub const H2: &str = "aea17f7eb5ecf5d920b56499902fcec6b5ef2e92c00a93cd3f1a1e38d87a5383";
    pub const H3: &str = "830769eee6342a032a27ee66d06dfed7df956b07874e764340fc3f9bb5f4c73e";
    pub const H4: &str = "fe7eb1ce8549a9cb781ad47b6940c68ec93ac3a52180995cac709a3fda76b90c";
    pub const P1: &[u8] = b"build 41 of atlas failed: test login_times_out";
    pub const P2: &[u8] = &[0xff, 0x00, 0x62, 0x75, 0x69, 0x6c, 0x64];
    pub const P3: &[u8] = b"nightly run of cedar: test export_csv fails";
    pub const P4: &[u8] = &[
        0x63, 0x61, 0x66, 0xc3, 0xa9, 0x20, 0x62, 0x75, 0x69, 0x6c, 0x64, 0x20, 0xf0, 0x9f, 0x98,
        0x80,
    ];

    pub const A_WRITTEN: &str = r#"{"did":{"verdict":"new"},"id":"atlas-0001","inputs":[{"address":"16f40bb4a20aad5ff7f803a69c7a53eb97e5f6b3dea89562db2e7d49d189f61c","text":"build 41 of atlas failed: test login_times_out"},{"address":"aea17f7eb5ecf5d920b56499902fcec6b5ef2e92c00a93cd3f1a1e38d87a5383","hex":"ff006275696c64"}],"label":"distinct","project":"atlas","split":"dev","v":1}"#;
    pub const B_WRITTEN: &str = r#"{"did":{"verdict":"repeat"},"id":"cedar-0007","inputs":[{"address":"830769eee6342a032a27ee66d06dfed7df956b07874e764340fc3f9bb5f4c73e","text":"nightly run of cedar: test export_csv fails"},{"address":"fe7eb1ce8549a9cb781ad47b6940c68ec93ac3a52180995cac709a3fda76b90c"}],"label":"duplicate","project":"cedar","split":"holdout","v":1}"#;
    pub const A_REWRITTEN: &str = r#"{"did": {"verdict": "new"}, "id": "atlas-0001", "inputs": [{"address": "16f40bb4a20aad5ff7f803a69c7a53eb97e5f6b3dea89562db2e7d49d189f61c", "text": "build 41 of atlas failed: test login_times_out"}, {"address": "aea17f7eb5ecf5d920b56499902fcec6b5ef2e92c00a93cd3f1a1e38d87a5383", "hex": "ff006275696c64"}], "label": "distinct", "project": "atlas", "split": "dev", "v": 1}"#;
    pub const B_REWRITTEN: &str = r#"{"did": {"verdict": "repeat"}, "id": "cedar-0007", "inputs": [{"address": "830769eee6342a032a27ee66d06dfed7df956b07874e764340fc3f9bb5f4c73e", "text": "nightly run of cedar: test export_csv fails"}, {"address": "fe7eb1ce8549a9cb781ad47b6940c68ec93ac3a52180995cac709a3fda76b90c"}], "label": "duplicate", "project": "cedar", "split": "holdout", "v": 1}"#;
    pub const A_BY_HAND: &str = r#"{
  "v": 1,
  "id": "atlas-0001",
  "split": "dev",
  "label": "distinct",
  "project": "atlas",
  "inputs": [
    {
      "address": "16f40bb4a20aad5ff7f803a69c7a53eb97e5f6b3dea89562db2e7d49d189f61c",
      "text": "build 41 of atlas failed: test login_times_out"
    },
    {
      "hex": "ff006275696c64",
      "address": "aea17f7eb5ecf5d920b56499902fcec6b5ef2e92c00a93cd3f1a1e38d87a5383"
    }
  ],
  "did": {
    "verdict": "new"
  }
}
"#;
    pub const B_BY_HAND: &str = r#"{
  "id": "cedar-0007",
  "v": 1,
  "split": "holdout",
  "label": "duplicate",
  "project": "cedar",
  "inputs": [
    {"address": "830769eee6342a032a27ee66d06dfed7df956b07874e764340fc3f9bb5f4c73e", "text": "nightly run of cedar: test export_csv fails"},
    {"address": "fe7eb1ce8549a9cb781ad47b6940c68ec93ac3a52180995cac709a3fda76b90c"}
  ],
  "did": {"verdict": "repeat"}
}"#;

    pub fn case(
        id: &str,
        (split, label, project): (Split, Label, &str),
        inputs: &[(&str, Option<&[u8]>)],
        verdict: Option<Verdict>,
    ) -> Case {
        let id = CaseId::new(id).expect("a valid id");
        let inputs = inputs
            .iter()
            .map(|(address, bytes)| ((*address).to_owned(), bytes.map(<[u8]>::to_vec)));
        let built = Case::new(id, split, label, project, inputs.collect(), verdict);
        built.expect("a case of the examples")
    }

    pub fn example_a() -> Case {
        let about = (Split::Dev, Label::Distinct, "atlas");
        case(
            "atlas-0001",
            about,
            &[(H1, Some(P1)), (H2, Some(P2))],
            Some(Verdict::New),
        )
    }

    pub fn example_b() -> Case {
        let about = (Split::Holdout, Label::Duplicate, "cedar");
        case(
            "cedar-0007",
            about,
            &[(H3, Some(P3)), (H4, None)],
            Some(Verdict::Repeat),
        )
    }

    pub fn example_c() -> Case {
        case(
            "atlas-0002",
            (Split::Dev, Label::Quiet, "atlas"),
            &[(H0, Some(&[]))],
            None,
        )
    }
}

mod acceptance {
    mod p9 {
        mod case_file {
            use tod_sim::eval::case::{Pin, pin, read};

            use crate::examples::{
                A_BY_HAND, A_REWRITTEN, A_WRITTEN, B_BY_HAND, B_REWRITTEN, B_WRITTEN, H0, H4, P1,
                P2, P4, example_a, example_b,
            };

            #[track_caller]
            fn pinned(answer: Pin) -> Vec<Vec<u8>> {
                match answer {
                    Pin::Replayable(pinned) => pinned.inputs().to_vec(),
                    other => panic!("{other:?} where the case is replayable"),
                }
            }

            #[test]
            fn a_and_b_read_to_equal_cases_in_three_spellings_with_literal_pins() {
                for text in [A_BY_HAND, A_WRITTEN, A_REWRITTEN] {
                    let case = read(text).expect("a spelling of A");
                    assert_eq!(case, example_a(), "{text}");
                    assert_eq!(pinned(pin(&case)), [P1, P2], "{text}");
                }
                for text in [B_BY_HAND, B_WRITTEN, B_REWRITTEN] {
                    let case = read(text).expect("a spelling of B");
                    assert_eq!(case, example_b(), "{text}");
                    assert_eq!(pin(&case), Pin::Unreplayable(vec![H4.to_owned()]), "{text}");
                }
            }

            #[test]
            fn a_text_spelled_with_escapes_pins_its_decoded_bytes() {
                let text = format!(
                    r#"{{"did": {{}}, "id": "cedar-0008", "inputs": [{{"address": "{H4}", "text": "caf\u00e9 build \ud83d\ude00"}}, {{"address": "{H0}", "hex": ""}}], "label": "quiet", "project": "cedar", "split": "dev", "v": 1}}"#
                );
                let case = read(&text).expect("the escaped text under H4");
                assert_eq!(pinned(pin(&case)), [P4, &[]]);
            }
        }

        mod pin_check {
            use tod_sim::eval::case::{Label, Pin, Split, Verdict, pin};

            use crate::examples::{
                H0, H1, H2, H3, H4, P1, P2, case, example_a, example_b, example_c,
            };

            const A_ABOUT: (Split, Label, &str) = (Split::Dev, Label::Distinct, "atlas");
            const B_ABOUT: (Split, Label, &str) = (Split::Holdout, Label::Duplicate, "cedar");

            #[derive(Debug, PartialEq, Eq)]
            enum Answer {
                Replayable(Vec<Vec<u8>>),
                Refused(&'static str),
                Unreplayable(Vec<&'static str>),
            }

            fn answer(pin: Pin) -> Answer {
                match pin {
                    Pin::Replayable(pinned) => Answer::Replayable(pinned.inputs().to_vec()),
                    Pin::Refused(address) => Answer::Refused(literal(&address)),
                    Pin::Unreplayable(expired) => Answer::Unreplayable(
                        expired.iter().map(|address| literal(address)).collect(),
                    ),
                }
            }

            fn literal(address: &str) -> &'static str {
                let known = [H0, H1, H2, H3, H4]
                    .into_iter()
                    .find(|known| *known == address);
                known.unwrap_or_else(|| panic!("{address:?} is none of the five addresses"))
            }

            #[test]
            fn the_pin_check_answers_each_of_seven_rows_by_precedence() {
                let p1_changed: &[u8] = b"build 42 of atlas failed: test login_times_out";
                let p2_changed: &[u8] = &[0xff, 0x00, 0x62, 0x75, 0x69, 0x6c, 0x65];
                let p3_changed: &[u8] = b"nightly run of cedar: test export_csv failed";
                let (new, repeat) = (Some(Verdict::New), Some(Verdict::Repeat));
                let rows = [
                    (
                        example_a(),
                        Answer::Replayable(vec![P1.to_vec(), P2.to_vec()]),
                    ),
                    (
                        case(
                            "atlas-0001",
                            A_ABOUT,
                            &[(H1, Some(p1_changed)), (H2, Some(P2))],
                            new,
                        ),
                        Answer::Refused(H1),
                    ),
                    (
                        case(
                            "atlas-0001",
                            A_ABOUT,
                            &[(H1, Some(P1)), (H2, Some(p2_changed))],
                            new,
                        ),
                        Answer::Refused(H2),
                    ),
                    (example_b(), Answer::Unreplayable(vec![H4])),
                    (
                        case(
                            "cedar-0007",
                            B_ABOUT,
                            &[(H3, Some(p3_changed)), (H4, None)],
                            repeat,
                        ),
                        Answer::Refused(H3),
                    ),
                    (
                        case(
                            "cedar-0007",
                            B_ABOUT,
                            &[(H4, None), (H1, Some(p1_changed))],
                            repeat,
                        ),
                        Answer::Refused(H1),
                    ),
                    (example_c(), Answer::Replayable(vec![Vec::new()])),
                ];
                for (row, (case, expected)) in rows.into_iter().enumerate() {
                    assert_eq!(answer(pin(&case)), expected, "row {row}");
                }
            }
        }
    }
}

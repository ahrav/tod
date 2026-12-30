mod fixture {
    use tod_core::records::{ContentHash, ContentHasher};
    use tod_sim::eval::case::{Case, CaseId, CaseSet, Label, Split, Verdict, hex, render};

    pub type Inputs = Vec<(String, Option<Vec<u8>>)>;

    pub struct Spec {
        pub id: String,
        pub split: Split,
        pub label: Label,
        pub project: &'static str,
    }

    pub fn address(bytes: &[u8]) -> String {
        hex(ContentHash::of(bytes).as_bytes())
    }

    pub fn specs() -> Vec<Spec> {
        let placed: [(&str, u32, u32, Split, Label); 9] = [
            ("alder", 1, 10, Split::Dev, Label::Duplicate),
            ("alder", 11, 16, Split::Dev, Label::Distinct),
            ("alder", 17, 20, Split::Dev, Label::Quiet),
            ("alder", 21, 25, Split::Holdout, Label::Duplicate),
            ("alder", 26, 28, Split::Holdout, Label::Distinct),
            ("alder", 29, 30, Split::Holdout, Label::Quiet),
            ("birch", 1, 5, Split::Holdout, Label::Duplicate),
            ("birch", 6, 8, Split::Holdout, Label::Distinct),
            ("birch", 9, 10, Split::Holdout, Label::Quiet),
        ];
        let mut specs = Vec::new();
        for (project, first, last, split, label) in placed {
            for number in first..=last {
                let id = format!("{project}-{number:02}");
                specs.push(Spec {
                    id,
                    split,
                    label,
                    project,
                });
            }
        }
        specs
    }

    pub fn finding(spec: &Spec) -> Vec<u8> {
        let (project, number) = spec
            .id
            .split_once('-')
            .expect("an id of a project and a number");
        match spec.label {
            Label::Quiet => Vec::new(),
            Label::Duplicate | Label::Distinct => {
                format!("{project} finding {number}").into_bytes()
            }
        }
    }

    pub fn inputs(spec: &Spec, specs: &[Spec]) -> Inputs {
        let first = finding(spec);
        let known: Vec<Vec<u8>> = specs
            .iter()
            .filter(|other| other.project == spec.project && other.split == spec.split)
            .filter(|other| other.label == Label::Duplicate)
            .map(finding)
            .collect();
        let second = known.join(&b'\n');
        [first, second]
            .into_iter()
            .map(|bytes| (address(&bytes), Some(bytes)))
            .collect()
    }

    pub const fn word(label: Label) -> Verdict {
        match label {
            Label::Distinct => Verdict::New,
            Label::Duplicate => Verdict::Repeat,
            Label::Quiet => Verdict::Quiet,
        }
    }

    pub fn as_recorded(spec: &Spec) -> Option<Verdict> {
        match spec.label {
            Label::Duplicate => Some(Verdict::New),
            Label::Distinct => Some(Verdict::Quiet),
            Label::Quiet => ["alder-17", "alder-29"]
                .contains(&spec.id.as_str())
                .then_some(Verdict::Quiet),
        }
    }

    pub fn right(spec: &Spec) -> Option<Verdict> {
        Some(word(spec.label))
    }

    pub fn as_the_candidate_said(spec: &Spec) -> Option<Verdict> {
        match spec.label {
            Label::Duplicate | Label::Distinct => Some(Verdict::New),
            Label::Quiet => Some(Verdict::Quiet),
        }
    }

    pub fn case(spec: &Spec, inputs: Inputs, recorded: Option<Verdict>) -> Case {
        let id = CaseId::new(&spec.id).expect("a valid id");
        let built = Case::new(id, spec.split, spec.label, spec.project, inputs, recorded);
        built.expect("a case")
    }

    pub fn built(
        recorded: impl Fn(&Spec) -> Option<Verdict>,
        alter: impl Fn(&Spec, &mut Inputs),
    ) -> Vec<Case> {
        let specs = specs();
        let build = |spec: &Spec| {
            let mut held = inputs(spec, &specs);
            alter(spec, &mut held);
            case(spec, held, recorded(spec))
        };
        specs.iter().map(build).collect()
    }

    pub fn kept(_: &Spec, _: &mut Inputs) {}

    pub fn expire(_: &Spec, inputs: &mut Inputs) {
        for (_, bytes) in inputs {
            *bytes = None;
        }
    }

    pub fn expire_at(id: &str) -> impl Fn(&Spec, &mut Inputs) {
        move |spec, inputs| {
            if spec.id == id {
                inputs[1].1 = None;
            }
        }
    }

    pub fn set(cases: Vec<Case>) -> CaseSet {
        CaseSet::new(cases).expect("a set of distinct ids")
    }

    pub fn recorded() -> CaseSet {
        set(built(as_recorded, kept))
    }

    pub fn digest(cases: &[Case]) -> String {
        let mut in_id_order: Vec<&Case> = cases.iter().collect();
        in_id_order.sort_by(|one, other| one.id().cmp(other.id()));
        let mut hasher = ContentHasher::default();
        for case in in_id_order {
            hasher.update(render(case).as_bytes());
            hasher.update(b"\n");
        }
        hex(hasher.finish().as_bytes())
    }
}

mod versions {
    use std::cell::RefCell;

    use tod_sim::eval::case::{Pinned, Verdict};
    use tod_sim::eval::version::{Condition, Design, Scripted, Version};

    #[derive(Default)]
    pub struct Counting(RefCell<Vec<(Condition, Vec<u8>)>>);

    impl Counting {
        pub fn calls(&self) -> usize {
            self.0.borrow().len()
        }

        pub fn conditions(&self) -> Vec<Condition> {
            let attempts = self.0.borrow();
            attempts.iter().map(|(memory, _)| memory.clone()).collect()
        }

        pub fn last_inputs(&self) -> Vec<Vec<u8>> {
            let attempts = self.0.borrow();
            attempts.iter().map(|(_, last)| last.clone()).collect()
        }
    }

    impl Version for Counting {
        fn design(&self) -> Design {
            Design::default()
        }

        fn attempt(&self, pinned: &Pinned, memory: &Condition) -> Option<Verdict> {
            let last = pinned.inputs().last().cloned().unwrap_or_default();
            self.0.borrow_mut().push((memory.clone(), last));
            Some(Verdict::New)
        }
    }

    pub struct Designed(pub Design);

    impl Version for Designed {
        fn design(&self) -> Design {
            self.0.clone()
        }

        fn attempt(&self, pinned: &Pinned, memory: &Condition) -> Option<Verdict> {
            Scripted::IgnoreKnown.attempt(pinned, memory)
        }
    }

    pub struct WrongOnAlder11;

    impl Version for WrongOnAlder11 {
        fn design(&self) -> Design {
            let rule = Some("match-known-but-alder-11".to_owned());
            Design {
                rule,
                ..Design::default()
            }
        }

        fn attempt(&self, pinned: &Pinned, memory: &Condition) -> Option<Verdict> {
            match pinned.inputs() {
                [first, ..] if first.as_slice() == b"alder finding 11" => Some(Verdict::Repeat),
                _ => Scripted::MatchKnown.attempt(pinned, memory),
            }
        }
    }

    pub struct WrongOnAlder(pub &'static str, pub Vec<u32>);

    impl Version for WrongOnAlder {
        fn design(&self) -> Design {
            Design {
                rule: Some(self.0.to_owned()),
                ..Design::default()
            }
        }

        fn attempt(&self, pinned: &Pinned, memory: &Condition) -> Option<Verdict> {
            let said = Scripted::MatchKnown.attempt(pinned, memory)?;
            let mut findings = self.1.iter().map(|at| format!("alder finding {at:02}"));
            let wrong = findings.any(|finding| pinned.inputs()[0] == finding.as_bytes());
            Some(match said {
                Verdict::New if wrong => Verdict::Repeat,
                Verdict::Repeat if wrong => Verdict::New,
                said => said,
            })
        }
    }
}

mod hand {
    use tod_sim::eval::case::{CaseSet, Label, Split, Verdict};
    use tod_sim::eval::interval::RESAMPLES;
    use tod_sim::eval::report::{ATTEMPTS, Arm, Design, Outcomes, Report, SCORER, assemble};
    use tod_sim::eval::version::{Scripted, Version};

    use crate::fixture::{recorded, word};
    use crate::t9::{CURRENT, DEV_THRESHOLD};

    pub fn breached(edits: &[(&str, Arm, Option<Verdict>)]) -> (CaseSet, Report) {
        let set = recorded();
        let mut found = 0;
        let mut outcomes: Vec<Option<Outcomes>> = Vec::new();
        for case in set.cases() {
            let right = Some(word(case.label()));
            let wrong = case.split() == Split::Dev && case.label() == Label::Duplicate;
            let candidate = if wrong { Some(Verdict::New) } else { right };
            let mut stated = [right, candidate, None, right, case.verdict()];
            for (id, arm, said) in edits {
                if case.id().as_str() == *id {
                    stated[*arm as usize] = *said;
                    found += 1;
                }
            }
            outcomes.push(Some(stated));
        }
        assert_eq!(found, edits.len(), "each edit names a case of the fixture");
        let design = Design {
            cases: set.digest(),
            scorer: SCORER,
            attempts: ATTEMPTS,
            seed: 0,
            resamples: RESAMPLES,
            thresholds: DEV_THRESHOLD,
            current: CURRENT.design(),
            candidate: Scripted::IgnoreKnown.design(),
        };
        let made = assemble(&set, design, &outcomes);
        (set, made)
    }
}

mod t9 {
    use tod_sim::eval::case::CaseSet;
    use tod_sim::eval::render::text;
    use tod_sim::eval::report::report;
    use tod_sim::eval::version::{Scripted, Version};

    pub const DEV_THRESHOLD: [Option<u32>; 3] = [Some(250_000), None, None];

    pub const CURRENT: Scripted = Scripted::MatchKnown;

    pub const REGRESSED: [&str; 10] = [
        "regressed case=alder-01 expected=repeat current=repeat candidate=new",
        "regressed case=alder-02 expected=repeat current=repeat candidate=new",
        "regressed case=alder-03 expected=repeat current=repeat candidate=new",
        "regressed case=alder-04 expected=repeat current=repeat candidate=new",
        "regressed case=alder-05 expected=repeat current=repeat candidate=new",
        "regressed case=alder-06 expected=repeat current=repeat candidate=new",
        "regressed case=alder-07 expected=repeat current=repeat candidate=new",
        "regressed case=alder-08 expected=repeat current=repeat candidate=new",
        "regressed case=alder-09 expected=repeat current=repeat candidate=new",
        "regressed case=alder-10 expected=repeat current=repeat candidate=new",
    ];

    pub fn read(
        set: &CaseSet,
        seed: u64,
        thresholds: [Option<u32>; 3],
        candidate: &dyn Version,
    ) -> String {
        let made = report(set, seed, thresholds, &CURRENT, candidate);
        let rendered = text(&made.expect("a report"));
        assert!(!rendered.contains('\r'), "{rendered:?}");
        assert!(!rendered.contains("\n\n"), "{rendered:?}");
        assert!(!rendered.starts_with('\n'), "{rendered:?}");
        rendered
    }

    pub fn whole(cases: &str) -> String {
        let lines = [
            "report valid=yes usable=yes change=controlled",
            &format!("design cases={cases} scorer=label-map/1 attempts=1 seed=0 resamples=999"),
            "threshold split=dev least=0.250000",
            "version arm=current prompt= rule=match-known model=",
            "version arm=candidate prompt= rule=ignore-known model=",
            "change field=rule from=match-known to=ignore-known",
            "holdouts projects-held-out=1 cases-in-held-out-projects=10 cases-in-dev-projects=10",
            "paired split=dev wins=0 losses=10 pairs=20",
            "regressed case=alder-01 expected=repeat current=repeat candidate=new",
            "regressed case=alder-02 expected=repeat current=repeat candidate=new",
            "regressed case=alder-03 expected=repeat current=repeat candidate=new",
            "regressed case=alder-04 expected=repeat current=repeat candidate=new",
            "regressed case=alder-05 expected=repeat current=repeat candidate=new",
            "regressed case=alder-06 expected=repeat current=repeat candidate=new",
            "regressed case=alder-07 expected=repeat current=repeat candidate=new",
            "regressed case=alder-08 expected=repeat current=repeat candidate=new",
            "regressed case=alder-09 expected=repeat current=repeat candidate=new",
            "regressed case=alder-10 expected=repeat current=repeat candidate=new",
            "paired split=holdout wins=0 losses=10 pairs=20",
            "split name=dev cases=20 unreplayable=0 reading=differs",
            "row split=dev arm=current passes=20/20 interval=0.838869..1.000000 threshold=met",
            "row split=dev arm=candidate passes=10/20 interval=0.250000..0.750000 threshold=met",
            "row split=dev arm=do-nothing passes=0/20 interval=0.000000..0.161131",
            "row split=dev arm=reference passes=20/20 interval=0.838869..1.000000",
            "row split=dev arm=replay passes=1/20 interval=0.000000..0.236136",
            "split name=holdout cases=20 unreplayable=0 reading=differs",
            "row split=holdout arm=current passes=20/20 interval=0.838869..1.000000",
            "row split=holdout arm=candidate passes=10/20 interval=0.299294..0.700706",
            "row split=holdout arm=do-nothing passes=0/20 interval=0.000000..0.161131",
            "row split=holdout arm=reference passes=20/20 interval=0.838869..1.000000",
            "row split=holdout arm=replay passes=1/20 interval=0.000000..0.236136",
        ];
        assert_eq!(lines.len(), 31);
        lines.into_iter().map(|line| format!("{line}\n")).collect()
    }

    pub fn starting<'a>(text: &'a str, prefix: &str) -> Vec<&'a str> {
        assert!(!text.contains('\r'), "{text:?}");
        text.lines()
            .filter(|line| line.starts_with(prefix))
            .collect()
    }

    pub fn holdouts(cases: Vec<tod_sim::eval::case::Case>) -> String {
        let rendered = read(
            &crate::fixture::set(cases),
            0,
            [None; 3],
            &Scripted::IgnoreKnown,
        );
        starting(&rendered, "holdouts ").join("\n")
    }
}

mod acceptance {
    mod p9 {
        mod further {
            use tod_sim::eval::case::{Case, Label, Split, Verdict};
            use tod_sim::eval::render::text;
            use tod_sim::eval::report::{Change, Holdouts, report};
            use tod_sim::eval::version::{DoNothing, Scripted, Version};

            use crate::fixture::{
                Spec, address, as_recorded, built, case, digest, expire, expire_at, inputs, kept,
                recorded, set, specs,
            };
            use crate::t9::{CURRENT, REGRESSED, holdouts, read, starting};

            fn extra(id: &str, split: Split, project: &'static str) -> Case {
                let spec = Spec {
                    id: id.to_owned(),
                    split,
                    label: Label::Distinct,
                    project,
                };
                case(&spec, inputs(&spec, &specs()), None)
            }

            fn rendered(
                cases: Vec<Case>,
                current: &dyn Version,
                candidate: &dyn Version,
            ) -> String {
                let made = report(&set(cases), 0, [None; 3], current, candidate);
                text(&made.expect("a report"))
            }

            #[test]
            fn a_silent_version_leaves_its_word_empty_on_each_listed_case() {
                let silent = rendered(built(as_recorded, kept), &CURRENT, &DoNothing);
                let regressed = starting(&silent, "regressed ");
                assert_eq!(regressed.len(), 20);
                for line in [
                    "regressed case=alder-01 expected=repeat current=repeat candidate=",
                    "regressed case=alder-11 expected=new current=new candidate=",
                    "regressed case=alder-17 expected=quiet current=quiet candidate=",
                ] {
                    assert!(regressed.contains(&line), "{line}");
                }
                let paired = "paired split=dev wins=0 losses=20 pairs=20";
                assert_eq!(starting(&silent, "paired split=dev"), [paired]);
                let rows = [
                    "split name=dev cases=20 unreplayable=0 reading=not-usable",
                    "row split=dev arm=current passes=20/20 interval=0.838869..1.000000",
                    "row split=dev arm=candidate passes=0/20 interval=0.000000..0.161131",
                ];
                let split = silent
                    .lines()
                    .skip_while(|line| !line.starts_with("split "));
                assert_eq!(split.take(3).collect::<Vec<_>>(), rows);
                let spoken = rendered(built(as_recorded, kept), &DoNothing, &CURRENT);
                let recovered = starting(&spoken, "recovered ");
                assert_eq!(recovered.len(), 20);
                for line in [
                    "recovered case=alder-01 expected=repeat current= candidate=repeat",
                    "recovered case=alder-11 expected=new current= candidate=new",
                    "recovered case=alder-17 expected=quiet current= candidate=quiet",
                ] {
                    assert!(recovered.contains(&line), "{line}");
                }
                let paired = "paired split=dev wins=20 losses=0 pairs=20";
                assert_eq!(starting(&spoken, "paired split=dev"), [paired]);
            }

            #[test]
            fn the_mark_reads_the_replay_over_the_replayable_cases_of_its_split() {
                let five = |spec: &Spec| match spec.split {
                    Split::Dev => ["alder-11", "alder-12", "alder-13", "alder-14", "alder-15"]
                        .contains(&spec.id.as_str())
                        .then_some(Verdict::New),
                    Split::Holdout | Split::Probe => as_recorded(spec),
                };
                let cases = built(five, expire_at("alder-20"));
                let text = read(&set(cases), 0, [None; 3], &Scripted::IgnoreKnown);
                let first = "report valid=yes usable=no change=controlled";
                assert_eq!(text.lines().next(), Some(first));
                let splits = [
                    "split name=dev cases=20 unreplayable=1 reading=not-usable",
                    "split name=holdout cases=20 unreplayable=0 reading=differs",
                ];
                assert_eq!(starting(&text, "split "), splits);
                let candidate =
                    "row split=dev arm=candidate passes=9/19 interval=0.263157..0.684211";
                assert_eq!(starting(&text, "row split=dev arm=candidate"), [candidate]);
                let replay = starting(&text, "row split=dev arm=replay passes=5/19 ");
                assert_eq!(replay.len(), 1);
            }

            #[test]
            fn a_passing_recording_on_an_expired_case_stays_out_of_the_replay_s_count() {
                let four = |spec: &Spec| match spec.split {
                    Split::Dev => match spec.id.as_str() {
                        "alder-11" | "alder-12" | "alder-13" | "alder-14" => Some(Verdict::New),
                        "alder-20" => Some(Verdict::Quiet),
                        _ => None,
                    },
                    Split::Holdout | Split::Probe => as_recorded(spec),
                };
                let cases = built(four, expire_at("alder-20"));
                let text = read(&set(cases), 0, [None; 3], &Scripted::IgnoreKnown);
                let first = "report valid=yes usable=yes change=controlled";
                assert_eq!(text.lines().next(), Some(first));
                let splits = [
                    "split name=dev cases=20 unreplayable=1 reading=differs",
                    "split name=holdout cases=20 unreplayable=0 reading=differs",
                ];
                assert_eq!(starting(&text, "split "), splits);
                let replay = starting(&text, "row split=dev arm=replay passes=4/19 ");
                assert_eq!(replay.len(), 1);
            }

            #[test]
            fn an_expired_dev_case_ahead_of_listed_cases_keeps_each_name_on_its_case() {
                let mut cases = built(as_recorded, expire_at("alder-05"));
                cases.push(extra("acorn-01", Split::Holdout, "acorn"));
                let named = digest(&cases);
                let text = read(&set(cases), 0, [None; 3], &Scripted::IgnoreKnown);
                let design = format!(
                    "design cases={named} scorer=label-map/1 attempts=1 seed=0 resamples=999"
                );
                assert_eq!(starting(&text, "design "), [design.as_str()]);
                let regressed = [
                    "regressed case=alder-01 expected=repeat current=repeat candidate=new",
                    "regressed case=alder-02 expected=repeat current=repeat candidate=new",
                    "regressed case=alder-03 expected=repeat current=repeat candidate=new",
                    "regressed case=alder-04 expected=repeat current=repeat candidate=new",
                    "regressed case=alder-06 expected=repeat current=repeat candidate=new",
                    "regressed case=alder-07 expected=repeat current=repeat candidate=new",
                    "regressed case=alder-08 expected=repeat current=repeat candidate=new",
                    "regressed case=alder-09 expected=repeat current=repeat candidate=new",
                    "regressed case=alder-10 expected=repeat current=repeat candidate=new",
                ];
                assert_eq!(starting(&text, "regressed "), regressed);
                let paired = "paired split=dev wins=0 losses=9 pairs=19";
                assert_eq!(starting(&text, "paired split=dev"), [paired]);
            }
            #[test]
            fn a_dev_case_named_by_an_input_address_stands_on_neither_list() {
                let mut cases = built(as_recorded, kept);
                cases.push(extra("quince-01", Split::Probe, "birch"));
                let held = |id: &str, at: usize| {
                    let case = cases.iter().find(|case| case.id().as_str() == id);
                    let address = case.and_then(|case| case.addresses().nth(at));
                    address.expect("an input of a reserved case").to_owned()
                };
                let aliases = [
                    held("alder-01", 0),
                    held("birch-01", 0),
                    held("birch-01", 1),
                    held("quince-01", 0),
                ];
                let finding = b"cedar finding 01".to_vec();
                for alias in &aliases {
                    let spec = Spec {
                        id: alias.clone(),
                        split: Split::Dev,
                        label: Label::Duplicate,
                        project: "alder",
                    };
                    let inputs = [finding.clone(), finding.clone()]
                        .into_iter()
                        .map(|bytes| (address(&bytes), Some(bytes)))
                        .collect();
                    cases.push(case(&spec, inputs, None));
                }
                let set = set(cases);
                let named = |form: &str| aliases.iter().any(|alias| form.contains(alias));
                let forward = report(&set, 0, [None; 3], &CURRENT, &Scripted::IgnoreKnown);
                let forward = forward.expect("a report");
                let rendered = text(&forward);
                assert_eq!(starting(&rendered, "regressed "), REGRESSED);
                let paired = "paired split=dev wins=0 losses=14 pairs=24";
                assert_eq!(starting(&rendered, "paired split=dev"), [paired]);
                assert!(!named(&rendered) && !named(&format!("{forward:?}")));
                let reversed = report(&set, 0, [None; 3], &Scripted::IgnoreKnown, &CURRENT);
                let reversed = reversed.expect("a report");
                let rendered = text(&reversed);
                assert_eq!(starting(&rendered, "recovered ").len(), 10);
                let paired = "paired split=dev wins=14 losses=0 pairs=24";
                assert_eq!(starting(&rendered, "paired split=dev"), [paired]);
                assert!(!named(&rendered) && !named(&format!("{reversed:?}")));
            }

            #[test]
            fn a_dev_case_with_an_id_of_address_length_that_names_no_input_stands_on_its_list() {
                let long = "fedcba9876543210fedcba9876543210fedcba9876543210fedcba9876543210";
                let spec = Spec {
                    id: long.to_owned(),
                    split: Split::Dev,
                    label: Label::Duplicate,
                    project: "alder",
                };
                let finding = b"cedar finding 01".to_vec();
                let inputs = [finding.clone(), finding]
                    .into_iter()
                    .map(|bytes| (address(&bytes), Some(bytes)))
                    .collect();
                let mut cases = built(as_recorded, kept);
                cases.push(case(&spec, inputs, None));
                let set = set(cases);
                let mut addresses = set.cases().iter().flat_map(Case::addresses);
                assert!(addresses.all(|address| address != long));
                let forward = read(&set, 0, [None; 3], &Scripted::IgnoreKnown);
                let regressed = starting(&forward, "regressed ");
                assert_eq!(regressed[..10], REGRESSED);
                let line =
                    format!("regressed case={long} expected=repeat current=repeat candidate=new");
                assert_eq!(regressed[10..], [line.as_str()]);
                let paired = "paired split=dev wins=0 losses=11 pairs=21";
                assert_eq!(starting(&forward, "paired split=dev"), [paired]);
                let reversed = report(&set, 0, [None; 3], &Scripted::IgnoreKnown, &CURRENT);
                let reversed = text(&reversed.expect("a report"));
                let recovered = starting(&reversed, "recovered ");
                let line =
                    format!("recovered case={long} expected=repeat current=new candidate=repeat");
                assert_eq!(
                    (recovered.len(), recovered.last()),
                    (11, Some(&line.as_str()))
                );
                let paired = "paired split=dev wins=11 losses=0 pairs=21";
                assert_eq!(starting(&reversed, "paired split=dev"), [paired]);
            }

            #[test]
            fn two_splits_read_their_own_thresholds() {
                let rows = [
                    (
                        [Some(275_000), Some(850_000), None],
                        [
                            "threshold split=dev least=0.275000",
                            "threshold split=holdout least=0.850000",
                            "row split=dev arm=current passes=20/20 interval=0.838869..1.000000 threshold=met",
                            "row split=dev arm=candidate passes=10/20 interval=0.250000..0.750000 threshold=not-met",
                            "row split=holdout arm=current passes=20/20 interval=0.838869..1.000000 threshold=not-met",
                            "row split=holdout arm=candidate passes=10/20 interval=0.299294..0.700706 threshold=not-met",
                        ],
                    ),
                    (
                        [Some(250_000), Some(850_000), None],
                        [
                            "threshold split=dev least=0.250000",
                            "threshold split=holdout least=0.850000",
                            "row split=dev arm=current passes=20/20 interval=0.838869..1.000000 threshold=met",
                            "row split=dev arm=candidate passes=10/20 interval=0.250000..0.750000 threshold=met",
                            "row split=holdout arm=current passes=20/20 interval=0.838869..1.000000 threshold=not-met",
                            "row split=holdout arm=candidate passes=10/20 interval=0.299294..0.700706 threshold=not-met",
                        ],
                    ),
                ];
                for (thresholds, expected) in rows {
                    let text = read(&recorded(), 0, thresholds, &Scripted::IgnoreKnown);
                    let versions = |line: &&str| {
                        line.starts_with("threshold ")
                            || (line.starts_with("row ")
                                && (line.contains(" arm=current ")
                                    || line.contains(" arm=candidate ")))
                    };
                    let read: Vec<&str> = text.lines().filter(versions).collect();
                    assert_eq!(read, expected, "{thresholds:?}");
                    for row in expected {
                        assert!(text.contains(&format!("\n{row}\n")), "{row}");
                    }
                }
            }

            #[test]
            fn the_holdouts_line_over_an_expired_dev_case_and_a_probe_case() {
                let spec = Spec {
                    id: "chestnut-11".to_owned(),
                    split: Split::Dev,
                    label: Label::Distinct,
                    project: "birch",
                };
                let mut held = inputs(&spec, &specs());
                expire(&spec, &mut held);
                let mut expired_dev = built(as_recorded, kept);
                expired_dev.push(case(&spec, held, None));
                let mut probe_in_birch = built(as_recorded, kept);
                probe_in_birch.push(extra("quince-01", Split::Probe, "birch"));
                let rows = [
                    (
                        "the only dev case of birch expired",
                        expired_dev,
                        "holdouts projects-held-out=0 cases-in-held-out-projects=0 cases-in-dev-projects=20",
                    ),
                    (
                        "a probe case in birch",
                        probe_in_birch,
                        "holdouts projects-held-out=1 cases-in-held-out-projects=10 cases-in-dev-projects=10",
                    ),
                ];
                for (name, cases, line) in rows {
                    assert_eq!(holdouts(cases), line, "{name}");
                }
            }

            #[test]
            fn a_set_of_three_splits_counts_two_projects_held_out_and_orders_the_splits() {
                let mut cases = built(as_recorded, kept);
                cases.push(extra("quince-01", Split::Probe, "birch"));
                cases.push(extra("zelkova-01", Split::Probe, "zelkova"));
                cases.push(extra("birch-99", Split::Holdout, "elm"));
                let thresholds = [Some(500_000), Some(850_000), Some(250_000)];
                let made = report(&set(cases), 0, thresholds, &CURRENT, &Scripted::IgnoreKnown);
                let made = made.expect("a report");
                let counts =
                    |tally: Option<&tod_sim::eval::report::Tally>| tally.map(|tally| tally.cases);
                assert_eq!(
                    (counts(made.holdout()), counts(made.probe())),
                    (Some(21), Some(2))
                );
                let held = Holdouts {
                    projects: 2,
                    held_out: 11,
                    in_dev: 10,
                };
                assert_eq!(made.holdouts(), held);
                assert_eq!(made.design().thresholds, thresholds);
                let rule = |word: &str| word.to_owned();
                let change = Change::One("rule", rule("match-known"), rule("ignore-known"));
                assert_eq!(made.change(), &change);
                let text = text(&made);
                let declared = [
                    "threshold split=dev least=0.500000",
                    "threshold split=holdout least=0.850000",
                    "threshold split=probe least=0.250000",
                ];
                assert_eq!(starting(&text, "threshold "), declared);
                let probe: Vec<&str> = text
                    .lines()
                    .skip_while(|line| !line.starts_with("split name=probe "))
                    .collect();
                let block = [
                    "split name=probe cases=2 unreplayable=0 reading=not-different",
                    "row split=probe arm=current passes=2/2 interval=0.342371..1.000000 threshold=met",
                    "row split=probe arm=candidate passes=2/2 interval=0.342371..1.000000 threshold=met",
                    "row split=probe arm=do-nothing passes=0/2 interval=0.000000..0.657629",
                    "row split=probe arm=reference passes=2/2 interval=0.342371..1.000000",
                    "row split=probe arm=replay passes=0/2 interval=0.000000..0.657629",
                ];
                assert_eq!(probe, block);
                let line = "holdouts projects-held-out=2 cases-in-held-out-projects=11 cases-in-dev-projects=10";
                assert_eq!(starting(&text, "holdouts "), [line]);
                let paired = [
                    "paired split=dev wins=0 losses=10 pairs=20",
                    "paired split=holdout wins=0 losses=10 pairs=21",
                    "paired split=probe wins=0 losses=0 pairs=2",
                ];
                assert_eq!(starting(&text, "paired "), paired);
                let splits: Vec<&str> = starting(&text, "split ")
                    .into_iter()
                    .map(|line| line.split(" unreplayable=").next().unwrap_or(line))
                    .collect();
                let expected = [
                    "split name=dev cases=20",
                    "split name=holdout cases=21",
                    "split name=probe cases=2",
                ];
                assert_eq!(splits, expected);
                let arms: Vec<&str> = starting(&text, "row split=probe ")
                    .into_iter()
                    .map(|line| line.split(" passes=").next().unwrap_or(line))
                    .collect();
                let expected = [
                    "row split=probe arm=current",
                    "row split=probe arm=candidate",
                    "row split=probe arm=do-nothing",
                    "row split=probe arm=reference",
                    "row split=probe arm=replay",
                ];
                assert_eq!(arms, expected);
                for name in ["quince", "zelkova", "birch"] {
                    assert!(!text.contains(name), "{name}");
                }
            }
        }

        mod score {
            use tod_sim::eval::case::{Label, Verdict};
            use tod_sim::eval::render::text;
            use tod_sim::eval::report::{Arm, passes, report};
            use tod_sim::eval::version::Scripted;

            use crate::fixture::recorded;

            #[test]
            fn the_pass_rule_passes_three_of_twelve_cells() {
                let labels = [Label::Distinct, Label::Duplicate, Label::Quiet];
                let words = [Verdict::New, Verdict::Repeat, Verdict::Quiet];
                let outcomes = words.map(Some).into_iter().chain([None]);
                let cells = labels
                    .iter()
                    .flat_map(|label| outcomes.clone().map(move |said| (*label, said)));
                let passing: Vec<_> = cells
                    .filter(|(label, said)| passes(*label, *said))
                    .collect();
                let expected = labels.into_iter().zip(words.map(Some));
                assert_eq!(passing, expected.collect::<Vec<_>>());
            }

            #[test]
            fn each_arm_reads_its_count_on_each_split_of_the_fixture_as_recorded() {
                let made = report(
                    &recorded(),
                    0,
                    [None; 3],
                    &Scripted::MatchKnown,
                    &Scripted::IgnoreKnown,
                );
                let made = made.expect("a report");
                let expected = [
                    (Arm::Current, 20),
                    (Arm::Candidate, 10),
                    (Arm::DoNothing, 0),
                    (Arm::Reference, 20),
                    (Arm::Replay, 1),
                ];
                let dev = made.dev().map(|dev| &dev.tally);
                for tally in [dev, made.holdout()] {
                    let tally = tally.expect("a split of the fixture");
                    let read: Vec<_> = tally.rows.iter().map(|row| (row.arm, row.passes)).collect();
                    assert_eq!(
                        (tally.cases, tally.unreplayable, read),
                        (20, 0, expected.to_vec())
                    );
                }
                let rendered = text(&made);
                assert!(!rendered.contains('\r'), "{rendered:?}");
                let first = rendered.lines().next().map(str::to_owned);
                assert_eq!(
                    first.as_deref(),
                    Some("report valid=yes usable=yes change=controlled")
                );
            }
        }

        mod summary {
            use tod_sim::eval::case::{Split, Verdict};
            use tod_sim::eval::render::text;
            use tod_sim::eval::replay::{Outcome, replay};
            use tod_sim::eval::report::report;
            use tod_sim::eval::version::{Condition, Scripted};

            use crate::fixture::{
                Spec, as_recorded, as_the_candidate_said, built, case, digest, inputs, kept,
                recorded, set, specs,
            };
            use crate::t9::{CURRENT, DEV_THRESHOLD, REGRESSED, read, starting, whole};
            use crate::versions::WrongOnAlder11;

            fn t9(seed: u64, thresholds: [Option<u32>; 3]) -> String {
                read(&recorded(), seed, thresholds, &Scripted::IgnoreKnown)
            }

            #[test]
            fn the_whole_report_at_seed_0_reads_31_literal_lines() {
                let expected = whole(&digest(&built(as_recorded, kept)));
                assert_eq!(t9(0, DEV_THRESHOLD), expected);
            }

            #[test]
            fn the_summary_names_the_one_change_and_the_ten_regressions_of_dev() {
                let rendered = t9(0, [None; 3]);
                let summary: Vec<&str> = rendered.lines().take(19).collect();
                assert_eq!(summary[0], "report valid=yes usable=yes change=controlled");
                assert_eq!(
                    summary[4],
                    "change field=rule from=match-known to=ignore-known"
                );
                assert_eq!(summary[6], "paired split=dev wins=0 losses=10 pairs=20");
                assert_eq!(summary[7..17], REGRESSED);
                assert_eq!(
                    summary[17],
                    "paired split=holdout wins=0 losses=10 pairs=20"
                );
                assert!(
                    summary[18].starts_with("split name=dev "),
                    "{}",
                    summary[18]
                );
                assert!(starting(&rendered, "recovered ").is_empty());
                assert_eq!(
                    starting(&rendered, "split "),
                    [
                        "split name=dev cases=20 unreplayable=0 reading=differs",
                        "split name=holdout cases=20 unreplayable=0 reading=differs"
                    ]
                );
                assert_eq!(starting(&rendered, "row ").len(), 10);
            }

            #[test]
            fn the_test_replays_the_ten_regressed_cases_through_the_current_version() {
                let cases = built(as_recorded, kept);
                let ids = [
                    "alder-01", "alder-02", "alder-03", "alder-04", "alder-05", "alder-06",
                    "alder-07", "alder-08", "alder-09", "alder-10",
                ];
                let replayed = ids.map(|id| {
                    let case = cases.iter().find(|case| case.id().as_str() == id);
                    replay(
                        case.expect("a case of the fixture"),
                        &CURRENT,
                        &Condition::Reset,
                    )
                });
                assert_eq!(
                    replayed,
                    ids.map(|_| Outcome::Attempted(Some(Verdict::Repeat)))
                );
            }

            #[test]
            fn the_arms_reversed_give_ten_recoveries_and_no_regression() {
                let reversed = report(
                    &recorded(),
                    0,
                    [None; 3],
                    &Scripted::IgnoreKnown,
                    &Scripted::MatchKnown,
                );
                let rendered = text(&reversed.expect("a report"));
                let recovered = [
                    "recovered case=alder-01 expected=repeat current=new candidate=repeat",
                    "recovered case=alder-02 expected=repeat current=new candidate=repeat",
                    "recovered case=alder-03 expected=repeat current=new candidate=repeat",
                    "recovered case=alder-04 expected=repeat current=new candidate=repeat",
                    "recovered case=alder-05 expected=repeat current=new candidate=repeat",
                    "recovered case=alder-06 expected=repeat current=new candidate=repeat",
                    "recovered case=alder-07 expected=repeat current=new candidate=repeat",
                    "recovered case=alder-08 expected=repeat current=new candidate=repeat",
                    "recovered case=alder-09 expected=repeat current=new candidate=repeat",
                    "recovered case=alder-10 expected=repeat current=new candidate=repeat",
                ];
                assert_eq!(starting(&rendered, "recovered "), recovered);
                assert!(starting(&rendered, "regressed ").is_empty());
                assert_eq!(
                    starting(&rendered, "paired split=dev"),
                    ["paired split=dev wins=10 losses=0 pairs=20"]
                );
                let splits = [
                    "split name=dev cases=20 unreplayable=0 reading=differs",
                    "split name=holdout cases=20 unreplayable=0 reading=differs",
                ];
                assert_eq!(starting(&rendered, "split "), splits);
            }

            #[test]
            fn a_recovery_stands_ahead_of_the_regressions_behind_the_paired_line_of_dev() {
                let current = WrongOnAlder11;
                let made = report(&recorded(), 0, [None; 3], &current, &Scripted::IgnoreKnown);
                let rendered = text(&made.expect("a report"));
                assert!(!rendered.contains('\r'), "{rendered:?}");
                let lists: Vec<&str> = rendered
                    .lines()
                    .skip_while(|line| !line.starts_with("paired split=dev "))
                    .take(13)
                    .collect();
                let head = [
                    "paired split=dev wins=1 losses=10 pairs=20",
                    "recovered case=alder-11 expected=new current=repeat candidate=new",
                ];
                assert_eq!(lists[..2], head);
                assert_eq!(lists[2..12], REGRESSED);
                assert_eq!(lists[12], "paired split=holdout wins=0 losses=10 pairs=20");
            }

            #[test]
            fn the_candidate_s_dev_row_meets_0_250000_and_misses_0_250001() {
                let candidate =
                    "row split=dev arm=candidate passes=10/20 interval=0.250000..0.750000";
                for (least, reading) in [(250_000, "met"), (250_001, "not-met")] {
                    let row = format!("{candidate} threshold={reading}");
                    assert_eq!(
                        starting(&t9(0, [Some(least), None, None]), candidate),
                        [row.as_str()]
                    );
                }
            }

            #[test]
            fn at_seed_7_the_design_and_the_candidate_s_dev_row_move() {
                let rendered = t9(7, [None; 3]);
                let design = starting(&rendered, "design ");
                assert!(
                    design.len() == 1 && design[0].ends_with(" seed=7 resamples=999"),
                    "{design:?}"
                );
                assert_eq!(
                    starting(&rendered, "row split=dev arm=candidate"),
                    ["row split=dev arm=candidate passes=10/20 interval=0.299294..0.700706"]
                );
            }

            #[test]
            fn at_seed_7_the_current_s_and_the_replay_s_dev_rows_move() {
                let said = set(built(as_the_candidate_said, kept));
                for (seed, interval) in [(0, "0.250000..0.750000"), (7, "0.299294..0.700706")] {
                    let reversed = report(
                        &recorded(),
                        seed,
                        [None; 3],
                        &Scripted::IgnoreKnown,
                        &CURRENT,
                    );
                    let rendered = text(&reversed.expect("a report"));
                    let current = "row split=dev arm=current passes=10/20 ";
                    let row = format!("{current}interval={interval}");
                    assert_eq!(starting(&rendered, current), [row.as_str()], "{seed}");
                    let rendered = read(&said, seed, [None; 3], &Scripted::IgnoreKnown);
                    let replay = "row split=dev arm=replay passes=10/20 ";
                    let row = format!("{replay}interval={interval}");
                    assert_eq!(starting(&rendered, replay), [row.as_str()], "{seed}");
                }
            }

            #[test]
            fn with_the_splits_exchanged_a_reserved_split_s_candidate_row_moves_with_the_seed() {
                for reserved in [Split::Holdout, Split::Probe] {
                    let exchange = |spec: Spec| {
                        let split = if spec.split == Split::Dev {
                            reserved
                        } else {
                            Split::Dev
                        };
                        Spec { split, ..spec }
                    };
                    let exchanged: Vec<Spec> = specs().into_iter().map(exchange).collect();
                    let build =
                        |spec: &Spec| case(spec, inputs(spec, &exchanged), as_recorded(spec));
                    let set = set(exchanged.iter().map(build).collect());
                    let name = reserved.word();
                    for (seed, interval) in [(0, "0.250000..0.750000"), (7, "0.299294..0.700706")] {
                        let rendered = read(&set, seed, [None; 3], &Scripted::IgnoreKnown);
                        let candidate = format!("row split={name} arm=candidate passes=10/20 ");
                        let row = format!("{candidate}interval={interval}");
                        assert_eq!(starting(&rendered, &candidate), [row.as_str()], "{seed}");
                    }
                }
            }
        }

        mod denominator {
            use tod_core::ports::entropy::InMemoryEntropy;
            use tod_sim::eval::case::Case;
            use tod_sim::eval::report::report;
            use tod_sim::eval::version::{Condition, Scripted};
            use tod_sim::seed::{below, read_seed};

            use crate::fixture::{address, as_recorded, built, digest, expire_at, kept, set};
            use crate::t9::{DEV_THRESHOLD, REGRESSED, read, starting, whole};
            use crate::versions::Counting;

            #[test]
            fn an_expired_input_of_alder_20_leaves_one_denominator_of_19_replayable_cases() {
                let rendered = read(
                    &set(built(as_recorded, expire_at("alder-20"))),
                    0,
                    [None; 3],
                    &Scripted::IgnoreKnown,
                );
                assert!(rendered.starts_with("report valid=yes usable=yes change=controlled\n"));
                assert_eq!(
                    starting(&rendered, "split name=dev"),
                    ["split name=dev cases=20 unreplayable=1 reading=differs"]
                );
                assert_eq!(
                    starting(&rendered, "row split=dev"),
                    [
                        "row split=dev arm=current passes=19/19 interval=0.831815..1.000000",
                        "row split=dev arm=candidate passes=9/19 interval=0.263157..0.684211",
                        "row split=dev arm=do-nothing passes=0/19 interval=0.000000..0.168185",
                        "row split=dev arm=reference passes=19/19 interval=0.831815..1.000000",
                        "row split=dev arm=replay passes=1/19 interval=0.000000..0.246393",
                    ]
                );
                assert_eq!(
                    starting(&rendered, "paired split=dev"),
                    ["paired split=dev wins=0 losses=10 pairs=19"]
                );
            }

            #[test]
            fn each_version_runs_once_on_each_of_39_replayable_cases_under_reset() {
                let expired = expire_at("alder-20");
                let mut handed = built(as_recorded, |spec, held| {
                    expired(spec, held);
                    let mark = spec.id.clone().into_bytes();
                    held.push((address(&mark), Some(mark)));
                });
                handed.reverse();
                let (current, candidate) = (Counting::default(), Counting::default());
                let made = report(&set(handed), 0, [None; 3], &current, &candidate);
                assert!(made.is_ok(), "a report");
                let blocks = [("alder", 1, 19), ("alder", 21, 30), ("birch", 1, 10)];
                let marks: Vec<Vec<u8>> = blocks
                    .iter()
                    .flat_map(|&(project, first, last)| {
                        (first..=last).map(move |number| format!("{project}-{number:02}"))
                    })
                    .map(String::into_bytes)
                    .collect();
                for version in [current, candidate] {
                    assert_eq!(
                        (version.calls(), version.conditions()),
                        (39, vec![Condition::Reset; 39])
                    );
                    assert_eq!(version.last_inputs(), marks);
                }
            }

            #[test]
            fn the_fixed_hand_over_order_at_seed_0_gives_the_whole_report() {
                let cases = built(as_recorded, kept);
                let blocks = [
                    ("alder", 1, 5),
                    ("alder", 11, 15),
                    ("alder", 6, 10),
                    ("alder", 16, 20),
                    ("alder", 21, 25),
                    ("birch", 1, 5),
                    ("alder", 26, 30),
                    ("birch", 6, 10),
                ];
                let ids = blocks.iter().flat_map(|&(project, first, last)| {
                    (first..=last).map(move |number| format!("{project}-{number:02}"))
                });
                let pick = |id: String| cases.iter().find(|case| case.id().as_str() == id).cloned();
                let handed: Vec<Case> = ids
                    .map(|id| pick(id).expect("a case of the fixture"))
                    .collect();
                assert_eq!(handed.len(), 40);
                assert_ne!(handed, cases, "a hand-over order apart from id order");
                let rendered = read(&set(handed), 0, DEV_THRESHOLD, &Scripted::IgnoreKnown);
                assert_eq!(rendered, whole(&digest(&cases)));
            }

            #[test]
            fn a_drawn_hand_over_order_at_the_grader_s_seed_gives_the_text_of_id_order() {
                let seed = read_seed().expect("TOD_SEED reads as a seed");
                let cases = built(as_recorded, kept);
                let mut handed: Vec<Case> = cases.iter().rev().cloned().collect();
                let count = below(&InMemoryEntropy::new(seed), 40);
                handed.rotate_left(usize::try_from(count).expect("a count below 40"));
                assert_ne!(handed, cases, "a hand-over order apart from id order");
                let rendered = read(&set(handed), seed, [None; 3], &Scripted::IgnoreKnown);
                assert_eq!(
                    rendered,
                    read(&set(cases), seed, [None; 3], &Scripted::IgnoreKnown)
                );
                assert_eq!(starting(&rendered, "regressed "), REGRESSED);
                assert!(starting(&rendered, "recovered ").is_empty());
                let paired = [
                    "paired split=dev wins=0 losses=10 pairs=20",
                    "paired split=holdout wins=0 losses=10 pairs=20",
                ];
                assert_eq!(starting(&rendered, "paired "), paired);
                for split in ["dev", "holdout"] {
                    let fixed = [
                        "arm=current passes=20/20 interval=0.838869..1.000000",
                        "arm=do-nothing passes=0/20 interval=0.000000..0.161131",
                        "arm=reference passes=20/20 interval=0.838869..1.000000",
                    ];
                    for row in fixed.map(|row| format!("row split={split} {row}")) {
                        assert_eq!(starting(&rendered, &row), [row.as_str()]);
                    }
                    let counted = [
                        format!("split name={split} cases=20 unreplayable=0 reading="),
                        format!("row split={split} arm=candidate passes=10/20 interval="),
                        format!("row split={split} arm=replay passes=1/20 interval="),
                    ];
                    for prefix in counted {
                        assert_eq!(starting(&rendered, &prefix).len(), 1, "{prefix}");
                    }
                }
            }
        }

        mod refusal {
            use tod_sim::eval::report::{Refused, report};

            use crate::fixture::{address, as_recorded, built, inputs, set, specs};
            use crate::versions::Counting;

            #[test]
            fn a_changed_input_late_in_id_order_is_the_refusal_with_its_address_alone() {
                let specs = specs();
                let late = specs
                    .iter()
                    .find(|spec| spec.id == "birch-09")
                    .expect("a late case");
                let (known, bytes) = inputs(late, &specs).remove(1);
                assert_eq!(known, address(&bytes.expect("the known findings")));
                let cases = built(as_recorded, |spec, held| match spec.id.as_str() {
                    "birch-09" => held[1].1.as_mut().expect("the known findings")[0] ^= 0x20,
                    "birch-10" => held[0].1.as_mut().expect("the empty finding").push(b'x'),
                    _ => {}
                });
                let (current, candidate) = (Counting::default(), Counting::default());
                let made = report(&set(cases), 0, [None; 3], &current, &candidate);
                let refused = made.expect_err("the refusal of a changed input");
                assert_eq!(refused, Refused { address: known });
                assert!(!format!("{refused:?}").contains("birch"));
                assert_eq!((current.calls(), candidate.calls()), (0, 0));
            }
        }

        mod breaches {
            use tod_sim::eval::case::{CaseSet, Split, Verdict, hex};
            use tod_sim::eval::render::text;
            use tod_sim::eval::report::{Arm, Breach, Breached, Report, Validity};

            use crate::hand::breached;
            use crate::t9::{REGRESSED, starting};

            #[track_caller]
            fn withheld(set: &CaseSet, made: &Report, invalid: &str, row: &str) {
                let rendered = text(made);
                let cases = hex(set.digest().as_bytes());
                let kept = [
                    "report valid=no change=controlled",
                    &format!(
                        "design cases={cases} scorer=label-map/1 attempts=1 seed=0 resamples=999"
                    ),
                    "threshold split=dev least=0.250000",
                    "version arm=current prompt= rule=match-known model=",
                    "version arm=candidate prompt= rule=ignore-known model=",
                    "change field=rule from=match-known to=ignore-known",
                    "holdouts projects-held-out=1 cases-in-held-out-projects=10 cases-in-dev-projects=10",
                    invalid,
                    "split name=dev cases=20 unreplayable=0",
                ];
                assert!(!rendered.contains('\r'), "{rendered:?}");
                assert_eq!(rendered.lines().take(9).collect::<Vec<_>>(), kept);
                let mut rows = [
                    "split name=dev cases=20 unreplayable=0",
                    "row split=dev arm=do-nothing passes=0/20 interval=0.000000..0.161131",
                    "row split=dev arm=reference passes=20/20 interval=0.838869..1.000000",
                    "row split=dev arm=replay passes=1/20 interval=0.000000..0.236136",
                    "split name=holdout cases=20 unreplayable=0",
                    "row split=holdout arm=do-nothing passes=0/20 interval=0.000000..0.161131",
                    "row split=holdout arm=reference passes=20/20 interval=0.838869..1.000000",
                    "row split=holdout arm=replay passes=1/20 interval=0.000000..0.236136",
                ];
                let arm = |line: &str| line.split(" passes=").next().map(str::to_owned);
                let edited = rows.iter().position(|line| arm(line) == arm(row));
                rows[edited.expect("a row of a baseline")] = row;
                assert_eq!(rendered.lines().skip(8).collect::<Vec<_>>(), rows);
                let bytes: String = kept[..8]
                    .iter()
                    .chain(&rows)
                    .map(|line| format!("{line}\n"))
                    .collect();
                assert_eq!(rendered, bytes);
                for case in set.cases() {
                    assert!(!rendered.contains(case.id().as_str()), "{:?}", case.id());
                }
                let dev = made.dev().expect("the dev split");
                assert_eq!(dev.lists, None);
                for tally in [&dev.tally, made.holdout().expect("the holdout split")] {
                    assert_eq!((tally.reading, tally.paired), (None, None));
                    let arms: Vec<Arm> = tally.rows.iter().map(|row| row.arm).collect();
                    assert_eq!(arms, [Arm::DoNothing, Arm::Reference, Arm::Replay]);
                }
            }

            #[test]
            fn a_do_nothing_pass_on_dev_makes_the_set_invalid_and_withholds_the_versions() {
                let (set, made) = breached(&[("alder-17", Arm::DoNothing, Some(Verdict::Quiet))]);
                let (kind, split) = (Breached::DoNothingPassed, Split::Dev);
                assert_eq!(
                    made.validity(),
                    &Validity::Invalid(vec![Breach {
                        kind,
                        split,
                        count: 1
                    }])
                );
                let invalid = "invalid kind=do-nothing-passed split=dev count=1";
                let row = "row split=dev arm=do-nothing passes=1/20 interval=0.000000..0.236136";
                withheld(&set, &made, invalid, row);
            }

            #[test]
            fn a_reference_failure_on_holdout_makes_the_set_invalid_and_withholds_the_versions() {
                for said in [Some(Verdict::New), None] {
                    let (set, made) = breached(&[("birch-01", Arm::Reference, said)]);
                    let (kind, split) = (Breached::ReferenceFailed, Split::Holdout);
                    assert_eq!(
                        made.validity(),
                        &Validity::Invalid(vec![Breach {
                            kind,
                            split,
                            count: 1
                        }])
                    );
                    let invalid = "invalid kind=reference-failed split=holdout count=1";
                    let row =
                        "row split=holdout arm=reference passes=19/20 interval=0.763864..1.000000";
                    withheld(&set, &made, invalid, row);
                }
            }

            #[test]
            fn the_hand_made_outcomes_with_no_breach_read_valid_with_ten_regressions() {
                let (_, made) = breached(&[]);
                assert_eq!(made.validity(), &Validity::Valid { usable: true });
                let rendered = text(&made);
                assert!(rendered.starts_with("report valid=yes usable=yes change=controlled\n"));
                let paired = [
                    "paired split=dev wins=0 losses=10 pairs=20",
                    "paired split=holdout wins=0 losses=0 pairs=20",
                ];
                assert_eq!(starting(&rendered, "paired "), paired);
                assert_eq!(starting(&rendered, "regressed "), REGRESSED);
                assert_eq!(starting(&rendered, "row ").len(), 10);
                let (_, wrong) = breached(&[("alder-17", Arm::DoNothing, Some(Verdict::Repeat))]);
                assert_eq!(wrong.validity(), &Validity::Valid { usable: true });
            }

            #[test]
            fn two_breaches_stand_in_the_order_of_the_kinds_and_then_of_the_splits() {
                let (_, made) = breached(&[
                    ("alder-01", Arm::Reference, Some(Verdict::New)),
                    ("alder-17", Arm::DoNothing, Some(Verdict::Quiet)),
                    ("alder-29", Arm::DoNothing, Some(Verdict::Quiet)),
                    ("alder-30", Arm::DoNothing, Some(Verdict::Quiet)),
                ]);
                let invalid = [
                    "invalid kind=do-nothing-passed split=dev count=1\n",
                    "invalid kind=do-nothing-passed split=holdout count=2\n",
                    "invalid kind=reference-failed split=dev count=1\n",
                ];
                let rendered = text(&made);
                let records: Vec<&str> = rendered
                    .split_inclusive('\n')
                    .filter(|line| line.starts_with("invalid "))
                    .collect();
                assert_eq!(records, invalid);
            }
        }

        mod states {
            use tod_sim::eval::case::{Case, Split};
            use tod_sim::eval::report::{Lists, report};
            use tod_sim::eval::version::{DoNothing, Scripted, Version};

            use crate::fixture::{
                Spec, as_recorded, as_the_candidate_said, built, expire, kept, right, set,
            };
            use crate::t9::{REGRESSED, read, starting};
            use crate::versions::WrongOnAlder11;

            const BOTH: [Option<u32>; 3] = [Some(250_000), Some(250_000), None];

            #[track_caller]
            fn states(
                cases: Vec<Case>,
                candidate: &dyn Version,
                first: &str,
                splits: [&str; 2],
            ) -> String {
                let rendered = read(&set(cases), 0, BOTH, candidate);
                assert_eq!(rendered.lines().next(), Some(first));
                let splits = ["dev", "holdout"].into_iter().zip(splits);
                let splits: Vec<String> = splits
                    .map(|(name, rest)| format!("split name={name} {rest}"))
                    .collect();
                assert_eq!(starting(&rendered, "split "), splits);
                rendered
            }

            const USABLE: &str = "report valid=yes usable=yes change=controlled";
            const MARKED: &str = "report valid=yes usable=no change=controlled";
            const DIFFERS: &str = "cases=20 unreplayable=0 reading=differs";
            const NOT_USABLE: &str = "cases=20 unreplayable=0 reading=not-usable";
            const RIGHT_DEV: [&str; 5] = [
                "row split=dev arm=current passes=20/20 interval=0.838869..1.000000",
                "row split=dev arm=candidate passes=10/20 interval=0.250000..0.750000",
                "row split=dev arm=do-nothing passes=0/20 interval=0.000000..0.161131",
                "row split=dev arm=reference passes=20/20 interval=0.838869..1.000000",
                "row split=dev arm=replay passes=20/20 interval=0.838869..1.000000",
            ];
            const RIGHT_HOLDOUT: [&str; 5] = [
                "row split=holdout arm=current passes=20/20 interval=0.838869..1.000000",
                "row split=holdout arm=candidate passes=10/20 interval=0.299294..0.700706",
                "row split=holdout arm=do-nothing passes=0/20 interval=0.000000..0.161131",
                "row split=holdout arm=reference passes=20/20 interval=0.838869..1.000000",
                "row split=holdout arm=replay passes=20/20 interval=0.838869..1.000000",
            ];

            #[test]
            fn the_fixture_as_recorded_differs_on_both_splits() {
                let rendered = states(
                    built(as_recorded, kept),
                    &Scripted::IgnoreKnown,
                    USABLE,
                    [DIFFERS; 2],
                );
                assert_eq!(starting(&rendered, "row ").len(), 10);
                assert_eq!(rendered.matches(" threshold=met\n").count(), 4);
                let thresholds = [
                    "threshold split=dev least=0.250000",
                    "threshold split=holdout least=0.250000",
                ];
                assert_eq!(starting(&rendered, "threshold "), thresholds);
            }

            #[test]
            fn every_recording_right_marks_both_splits_on_the_current_s_upper_end() {
                let rendered = states(
                    built(right, kept),
                    &Scripted::IgnoreKnown,
                    MARKED,
                    [NOT_USABLE; 2],
                );
                for split in ["dev", "holdout"] {
                    let replay = format!(
                        "row split={split} arm=replay passes=20/20 interval=0.838869..1.000000"
                    );
                    assert_eq!(starting(&rendered, &replay), [replay.as_str()]);
                    assert_eq!(starting(&rendered, &format!("row split={split} ")).len(), 5);
                }
                assert_eq!(
                    starting(&rendered, "row "),
                    [RIGHT_DEV, RIGHT_HOLDOUT].concat()
                );
                let paired = [
                    "paired split=dev wins=0 losses=10 pairs=20",
                    "paired split=holdout wins=0 losses=10 pairs=20",
                ];
                assert_eq!(starting(&rendered, "paired "), paired);
                assert_eq!(starting(&rendered, "regressed "), REGRESSED);
                assert!(!rendered.contains("threshold="));
            }

            #[test]
            fn a_replay_on_a_silent_candidate_s_lower_end_marks_both_splits() {
                let rendered = states(built(|_| None, kept), &DoNothing, MARKED, [NOT_USABLE; 2]);
                for split in ["dev", "holdout"] {
                    for arm in ["candidate", "replay"] {
                        let row = format!(
                            "row split={split} arm={arm} passes=0/20 interval=0.000000..0.161131"
                        );
                        assert_eq!(starting(&rendered, &row), [row.as_str()]);
                    }
                }
            }

            #[test]
            fn recordings_equal_to_the_candidate_s_verdicts_mark_both_splits() {
                let rendered = states(
                    built(as_the_candidate_said, kept),
                    &Scripted::IgnoreKnown,
                    MARKED,
                    [NOT_USABLE; 2],
                );
                for split in ["dev", "holdout"] {
                    let replay = format!("row split={split} arm=replay passes=10/20 interval=");
                    assert_eq!(starting(&rendered, &replay).len(), 1, "{split}");
                }
                assert!(!rendered.contains("threshold="));
            }

            #[test]
            fn recordings_right_in_holdout_alone_mark_holdout_alone() {
                let in_holdout = |spec: &Spec| {
                    if spec.split == Split::Holdout {
                        right(spec)
                    } else {
                        as_recorded(spec)
                    }
                };
                let rendered = states(
                    built(in_holdout, kept),
                    &Scripted::IgnoreKnown,
                    MARKED,
                    [DIFFERS, NOT_USABLE],
                );
                assert_eq!(
                    starting(&rendered, "row split=dev arm=c"),
                    [
                        "row split=dev arm=current passes=20/20 interval=0.838869..1.000000 threshold=met",
                        "row split=dev arm=candidate passes=10/20 interval=0.250000..0.750000 threshold=met",
                    ]
                );
                let holdout = starting(&rendered, "row split=holdout ");
                assert!(
                    holdout.len() == 5 && holdout.iter().all(|row| !row.contains("threshold=")),
                    "{holdout:?}"
                );
                assert_eq!(holdout, RIGHT_HOLDOUT);
            }

            #[test]
            fn recordings_right_in_dev_alone_mark_dev_alone() {
                let in_dev = |spec: &Spec| {
                    if spec.split == Split::Dev {
                        right(spec)
                    } else {
                        as_recorded(spec)
                    }
                };
                let rendered = states(
                    built(in_dev, kept),
                    &Scripted::IgnoreKnown,
                    MARKED,
                    [NOT_USABLE, DIFFERS],
                );
                assert_eq!(
                    starting(&rendered, "row split=holdout arm=c"),
                    [
                        "row split=holdout arm=current passes=20/20 interval=0.838869..1.000000 threshold=met",
                        "row split=holdout arm=candidate passes=10/20 interval=0.299294..0.700706 threshold=met",
                    ]
                );
                let dev = starting(&rendered, "row split=dev ");
                assert!(
                    dev.len() == 5 && dev.iter().all(|row| !row.contains("threshold=")),
                    "{dev:?}"
                );
                assert_eq!(dev, RIGHT_DEV);
            }

            #[test]
            fn every_input_expired_marks_both_splits_and_keeps_the_set_valid() {
                let expired = "cases=20 unreplayable=20 reading=not-usable";
                let rendered = states(
                    built(as_recorded, expire),
                    &Scripted::IgnoreKnown,
                    MARKED,
                    [expired; 2],
                );
                assert!(starting(&rendered, "row ").is_empty());
                let paired = [
                    "paired split=dev wins=0 losses=0 pairs=0",
                    "paired split=holdout wins=0 losses=0 pairs=0",
                ];
                assert_eq!(starting(&rendered, "paired "), paired);
                let set = set(built(as_recorded, expire));
                let made = report(&set, 0, BOTH, &Scripted::MatchKnown, &Scripted::IgnoreKnown);
                let made = made.expect("a report");
                let lists = made.dev().and_then(|dev| dev.lists.clone());
                let empty = Lists {
                    recovered: Vec::new(),
                    regressed: Vec::new(),
                };
                assert_eq!(lists, Some(empty));
            }

            #[test]
            fn a_candidate_wrong_on_alder_11_alone_reads_not_different() {
                let same = "cases=20 unreplayable=0 reading=not-different";
                let rendered = states(built(as_recorded, kept), &WrongOnAlder11, USABLE, [same; 2]);
                assert_eq!(
                    starting(&rendered, "row split=dev arm=candidate"),
                    [
                        "row split=dev arm=candidate passes=19/20 interval=0.763864..1.000000 threshold=met"
                    ]
                );
                let paired = [
                    "paired split=dev wins=0 losses=1 pairs=20",
                    "paired split=holdout wins=0 losses=0 pairs=20",
                ];
                assert_eq!(starting(&rendered, "paired "), paired);
                let regressed = "regressed case=alder-11 expected=new current=new candidate=repeat";
                assert_eq!(starting(&rendered, "regressed "), [regressed]);
                assert!(starting(&rendered, "recovered ").is_empty());
            }
        }

        mod change {
            use tod_sim::eval::case::CaseSet;
            use tod_sim::eval::render::text;
            use tod_sim::eval::report::report;
            use tod_sim::eval::version::{Design, Scripted, Version};

            use crate::fixture::{built, kept, recorded, right, set};
            use crate::t9::{CURRENT, DEV_THRESHOLD, read, starting};
            use crate::versions::Designed;

            fn two_fields() -> Designed {
                let (rule, model) = (Some("ignore-known".to_owned()), Some("model-2".to_owned()));
                Designed(Design {
                    prompt: None,
                    rule,
                    model,
                })
            }

            #[track_caller]
            fn no_difference(
                set: &CaseSet,
                version: &dyn Version,
                first: &str,
                candidate: &str,
            ) -> String {
                let made = report(set, 0, DEV_THRESHOLD, &CURRENT, version).expect("a report");
                let dev = made.dev().expect("the dev split");
                assert_eq!(dev.lists, None);
                let holdout = made.holdout().expect("the holdout split");
                assert_eq!((dev.tally.paired, holdout.paired), (None, None));
                let rendered = text(&made);
                assert!(!rendered.contains('\r'), "{rendered:?}");
                assert_eq!(rendered.lines().next(), Some(first));
                assert_eq!(starting(&rendered, "version arm=candidate"), [candidate]);
                for prefix in ["change ", "paired", "recovered", "regressed"] {
                    assert!(starting(&rendered, prefix).is_empty(), "{prefix}");
                }
                let splits = starting(&rendered, "split ");
                let reading = " reading=no-controlled-comparison";
                assert!(
                    splits.len() == 2 && splits.iter().all(|split| split.ends_with(reading)),
                    "{splits:?}"
                );
                rendered
            }

            #[test]
            fn two_changed_fields_state_no_difference_and_keep_every_row() {
                let set = recorded();
                let candidate = "version arm=candidate prompt= rule=ignore-known model=model-2";
                let first = "report valid=yes usable=yes change=uncontrolled";
                let rendered = no_difference(&set, &two_fields(), first, candidate);
                let controlled = read(&set, 0, DEV_THRESHOLD, &Scripted::IgnoreKnown);
                assert_eq!(starting(&rendered, "row "), starting(&controlled, "row "));
                assert_eq!(starting(&rendered, "row ").len(), 10);
            }

            #[test]
            fn equal_designs_with_unequal_outcomes_state_no_difference() {
                let set = recorded();
                let equal = Designed(CURRENT.design());
                let candidate = "version arm=candidate prompt= rule=match-known model=";
                let first = "report valid=yes usable=yes change=none";
                let rendered = no_difference(&set, &equal, first, candidate);
                let controlled = read(&set, 0, DEV_THRESHOLD, &Scripted::IgnoreKnown);
                assert_eq!(starting(&rendered, "row "), starting(&controlled, "row "));
                assert_eq!(
                    starting(&rendered, "row split=dev arm=candidate passes=10/20").len(),
                    1
                );
            }

            #[test]
            fn two_changed_fields_over_right_recordings_read_no_threshold() {
                let candidate = "version arm=candidate prompt= rule=ignore-known model=model-2";
                let first = "report valid=yes usable=no change=uncontrolled";
                let rendered =
                    no_difference(&set(built(right, kept)), &two_fields(), first, candidate);
                let rows = starting(&rendered, "row ");
                assert!(
                    rows.len() == 10 && rows.iter().all(|row| !row.contains("threshold=")),
                    "{rows:?}"
                );
            }
        }

        mod reserved {
            use tod_sim::eval::case::{Split, Verdict, render};
            use tod_sim::eval::render::text;
            use tod_sim::eval::report::{Arm, report};
            use tod_sim::eval::version::Scripted;

            use crate::fixture::recorded;
            use crate::hand::breached;
            use crate::t9::DEV_THRESHOLD;

            #[test]
            fn no_reserved_id_address_or_held_out_project_stands_in_two_reports() {
                let set = recorded();
                let controlled = report(
                    &set,
                    0,
                    DEV_THRESHOLD,
                    &Scripted::MatchKnown,
                    &Scripted::IgnoreKnown,
                );
                let controlled = controlled.expect("a report");
                let (_, invalid) = breached(&[("birch-01", Arm::Reference, Some(Verdict::New))]);
                let first = text(&controlled);
                assert!(first.contains("alder-01"));
                let forms = [
                    first,
                    format!("{controlled:?}"),
                    text(&invalid),
                    format!("{invalid:?}"),
                ];
                let reserved: Vec<_> = set
                    .cases()
                    .iter()
                    .filter(|case| case.split() != Split::Dev)
                    .collect();
                assert_eq!(reserved.len(), 20);
                for case in reserved {
                    let written = render(case);
                    let mut needles = vec![case.id().as_str()];
                    for address in case.addresses() {
                        assert!(written.contains(address), "{address}");
                        needles.push(address);
                    }
                    for (needle, form) in needles
                        .iter()
                        .flat_map(|needle| forms.iter().map(move |form| (needle, form)))
                    {
                        assert!(!form.contains(needle), "{needle}");
                    }
                }
                assert!(forms.iter().all(|form| !form.contains("birch")));
            }
        }

        mod projects {
            use tod_sim::eval::case::{Label, Split};

            use crate::fixture::{Spec, as_recorded, built, case, expire, inputs, kept, specs};
            use crate::t9::holdouts;

            #[test]
            fn the_holdouts_line_counts_projects_held_out_whole_over_four_sets() {
                let (id, split, label) = ("birch-11".to_owned(), Split::Dev, Label::Distinct);
                let extra = Spec {
                    id,
                    split,
                    label,
                    project: "birch",
                };
                let mut with_birch_in_dev = built(as_recorded, kept);
                with_birch_in_dev.push(case(&extra, inputs(&extra, &specs()), None));
                let mut without_alder_s_holdout = built(as_recorded, kept);
                without_alder_s_holdout
                    .retain(|case| case.project() != "alder" || case.split() != Split::Holdout);
                assert_eq!(without_alder_s_holdout.len(), 30);
                let birch_expired = built(as_recorded, |spec, held| {
                    if spec.project == "birch" {
                        expire(spec, held);
                    }
                });
                let rows = [
                    ("the fixture", built(as_recorded, kept), (1, 10, 10)),
                    ("a dev case in birch", with_birch_in_dev, (0, 0, 20)),
                    (
                        "no holdout case of alder",
                        without_alder_s_holdout,
                        (1, 10, 0),
                    ),
                    ("every input of birch expired", birch_expired, (1, 10, 10)),
                ];
                for (set, cases, (held, in_held, in_dev)) in rows {
                    let line = format!(
                        "holdouts projects-held-out={held} cases-in-held-out-projects={in_held} cases-in-dev-projects={in_dev}"
                    );
                    assert_eq!(holdouts(cases), line, "{set}");
                }
            }
        }

        mod fields {
            use tod_sim::eval::case::{CaseSet, Label, Split};
            use tod_sim::eval::render::text;
            use tod_sim::eval::report::report;
            use tod_sim::eval::version::Design;

            use crate::fixture::{
                Spec, as_the_candidate_said, built, case, inputs, kept, recorded, set, specs,
            };
            use crate::t9::starting;
            use crate::versions::Designed;

            #[track_caller]
            fn unnamed(set: &CaseSet, current: Design, candidate: Design) -> String {
                let made = report(set, 0, [None; 3], &Designed(current), &Designed(candidate));
                let made = made.expect("a report");
                let forms = [text(&made), format!("{made:?}")];
                let reserved = set.cases().iter().filter(|case| case.split() != Split::Dev);
                for id in reserved.map(|case| case.id().as_str()) {
                    assert!(forms.iter().all(|form| !form.contains(id)), "{id}");
                }
                let [rendered, _] = forms;
                rendered
            }

            #[test]
            fn two_prompts_that_hold_holdout_ids_are_withheld_and_stay_one_change() {
                let design = |prompt: &str| Design {
                    prompt: Some(prompt.to_owned()),
                    rule: Some("match-known".to_owned()),
                    model: None,
                };
                let (current, candidate) =
                    (design("shots-of-birch-07"), design("shots-of-birch-08"));
                let rendered = unnamed(&recorded(), current, candidate);
                let first = "report valid=yes usable=yes change=controlled";
                assert_eq!(rendered.lines().next(), Some(first));
                let versions = [
                    "version arm=current prompt=[withheld] rule=match-known model=",
                    "version arm=candidate prompt=[withheld] rule=match-known model=",
                ];
                assert_eq!(starting(&rendered, "version "), versions);
                let change = "change field=prompt from=[withheld] to=[withheld]";
                assert_eq!(starting(&rendered, "change "), [change]);
                let paired = "paired split=dev wins=0 losses=0 pairs=20";
                assert_eq!(starting(&rendered, "paired split=dev"), [paired]);
            }

            #[test]
            fn an_unchanged_model_that_is_a_probe_id_is_withheld_where_a_split_is_marked() {
                let spec = Spec {
                    id: "quince-01".to_owned(),
                    split: Split::Probe,
                    label: Label::Distinct,
                    project: "birch",
                };
                let mut cases = built(as_the_candidate_said, kept);
                let said = as_the_candidate_said(&spec);
                cases.push(case(&spec, inputs(&spec, &specs()), said));
                let design = Design {
                    prompt: None,
                    rule: Some("match-known".to_owned()),
                    model: Some("quince-01".to_owned()),
                };
                let rendered = unnamed(&set(cases), design.clone(), design);
                let first = "report valid=yes usable=no change=none";
                assert_eq!(rendered.lines().next(), Some(first));
                let versions = [
                    "version arm=current prompt= rule=match-known model=[withheld]",
                    "version arm=candidate prompt= rule=match-known model=[withheld]",
                ];
                assert_eq!(starting(&rendered, "version "), versions);
            }
        }

        mod touching {
            use tod_sim::eval::render::text;
            use tod_sim::eval::report::report;

            use crate::fixture::recorded;
            use crate::t9::starting;
            use crate::versions::WrongOnAlder;

            #[test]
            fn two_dev_intervals_that_share_one_end_read_not_different_at_seed_0() {
                let current = WrongOnAlder("wrong-on-four", vec![3, 10, 11, 16]);
                let candidate = WrongOnAlder("wrong-on-fourteen", (1..=14).collect());
                let made = report(&recorded(), 0, [None; 3], &current, &candidate);
                let rendered = text(&made.expect("a report"));
                let split = "split name=dev cases=20 unreplayable=0 reading=not-different";
                assert_eq!(starting(&rendered, "split name=dev "), [split]);
                let versions = [
                    "row split=dev arm=current passes=16/20 interval=0.550000..0.950000",
                    "row split=dev arm=candidate passes=6/20 interval=0.100000..0.550000",
                ];
                assert_eq!(starting(&rendered, "row split=dev arm=c"), versions);
            }
        }

        mod thresholds {
            use std::panic::{AssertUnwindSafe, catch_unwind};

            use tod_sim::eval::report::report;

            use crate::fixture::recorded;
            use crate::versions::Counting;

            #[test]
            fn a_holdout_threshold_above_one_million_parts_panics_ahead_of_both_versions() {
                let (current, candidate) = (Counting::default(), Counting::default());
                let thresholds = [None, Some(1_000_001), None];
                let run = catch_unwind(AssertUnwindSafe(|| {
                    report(&recorded(), 0, thresholds, &current, &candidate)
                }));
                let payload = run.expect_err("a panic of the report");
                let message = payload.downcast_ref::<String>().map(String::as_str);
                assert_eq!(message, Some("the threshold of holdout is 1000001 parts"));
                assert_eq!((current.calls(), candidate.calls()), (0, 0));
            }
        }
    }
}

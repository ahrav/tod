//! The source-scan checks live in `tests/` because their literals would violate C6 in `src/`. `mod records` puts
//! them under the filter `records::`. The `IdTextError` message test lives in `tests/` because
//! `verification/digests.json` holds the hash of `src/records/ids.rs`.

mod records {
    use std::path::{Path, PathBuf};

    /// The nine texts of C6: a line of the core's `src/` that holds one, in code, a comment or a doc line,
    /// fails the check.
    const FORBIDDEN: [&str; 9] = [
        "std::net",
        "std::fs",
        "std::process",
        "std::env",
        "std::thread::sleep",
        "SystemTime::now",
        "Instant::now",
        "thread_rng",
        "OsRng",
    ];

    const DAY_ONE_FIELDS: [(&str, &str); 9] = [
        (
            "Scope",
            "id: ScopeId; parent: Option<ScopeId>; goal_version: GoalVersion; authority: Authority; budget: Budget; \
             name: ScopeName; aliases: AliasSet; purpose: Option<Purpose>; state: ScopeState; \
             paused_at: Option<Timestamp>",
        ),
        (
            "Event",
            "id: EventId; delivery_id: DeliveryId; subjects: Vec<SubjectId>; kind: EventKind; \
             payload_hash: ContentHash; status: EventStatus; task: Option<TaskId>; \
             correlation_id: Option<CorrelationId>",
        ),
        (
            "Task",
            "id: TaskId; parent_task: Option<TaskId>; serves: Serves; lease_holder: Option<WorkerId>; \
             fencing_token: FencingToken; state: TaskState; lease_expires_at: Option<Timestamp>; \
             exposed: bool; read_private: bool; woken: bool; grants_since_step: u32",
        ),
        (
            "Wait",
            "correlation_id: CorrelationId; task: TaskId; trigger: Trigger; deadline: Timestamp; \
             cancel_rule: CancelRule; state: WaitState",
        ),
        (
            "Operation",
            "id: OperationId; task: TaskId; payload_hash: ContentHash; receipt: Option<Receipt>; \
             state: OperationState; destination: DestinationId",
        ),
        (
            "TraceEntry",
            "id: TraceId; task: TaskId; run: RunId; kind: TraceKind; model_version: Option<ModelVersion>; \
             instruction_version: Option<InstructionVersion>; payload_ref: PayloadRef; cost: Cost",
        ),
        (
            "Subject",
            "id: SubjectId; aliases: Vec<Alias>; kind: SubjectKind",
        ),
        (
            "Link",
            "id: LinkId; from: SubjectId; to: SubjectId; kind: LinkKind; origin: Origin; \
             evidence: Vec<EvidenceRef>; checked_commit: Option<CommitId>",
        ),
        (
            "Claim",
            "id: ClaimId; subject: SubjectId; statement: Statement; origin_run: RunId; \
             evidence: Vec<EvidenceRef>; untrusted_origin: bool; state: ClaimState",
        ),
    ];

    const LATER_FIELDS: [(&str, &str); 2] = [
        ("Event", "delivered_by: DeliveredBy"),
        (
            "TraceEntry",
            "trace: Option<TraceId>; cause: Cause; inputs: Vec<Key>; started_at: Option<Timestamp>; \
             ended_at: Option<Timestamp>; component: Option<Component>; outcome: Option<Outcome>",
        ),
    ];

    fn core_sources() -> Vec<(PathBuf, String)> {
        let mut found = Vec::new();
        let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut waiting = vec![src.clone()];
        while let Some(path) = waiting.pop() {
            let kind = std::fs::symlink_metadata(&path)
                .unwrap_or_else(|error| panic!("the kind of {path:?} is not read: {error}"))
                .file_type();
            assert!(
                kind.is_dir() || (kind.is_file() && path != src),
                "{path:?} is neither a directory nor a file below src/: {kind:?}"
            );
            if kind.is_dir() {
                let entries = std::fs::read_dir(&path)
                    .unwrap_or_else(|error| panic!("{path:?} is not listed: {error}"));
                for entry in entries {
                    let entry =
                        entry.unwrap_or_else(|error| panic!("{path:?} is not listed: {error}"));
                    waiting.push(entry.path());
                }
            } else if path.extension().is_some_and(|ext| ext == "rs") {
                let text = std::fs::read_to_string(&path)
                    .unwrap_or_else(|error| panic!("{path:?} is not read: {error}"));
                found.push((path, text));
            }
        }
        found
    }

    #[test]
    fn core_source_spells_no_forbidden_text() {
        let sources = core_sources();
        assert!(
            sources
                .iter()
                .any(|(path, _)| path.ends_with("records/record_tests.rs")),
            "the walk reads the test files under src/ too"
        );
        for (path, text) in &sources {
            for (number, line) in text.lines().enumerate() {
                for forbidden in FORBIDDEN {
                    assert!(
                        !line.contains(forbidden),
                        "{path:?}:{} spells {forbidden}",
                        number + 1
                    );
                }
            }
        }
    }

    #[test]
    fn nine_records_keep_the_plain_form() {
        let sources = core_sources();
        let source = include_str!("../src/records/day_one.rs");
        let day_one = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/records/day_one.rs");
        assert!(
            sources
                .iter()
                .any(|(path, text)| *path == day_one && text == source),
            "the walk reads the embedded text at {day_one:?}"
        );
        let common = "scope: ScopeId; compartment: CompartmentId; created_at: Timestamp; schema_version: SchemaVersion";
        for (name, own) in DAY_ONE_FIELDS {
            let declaration = format!("pub struct {name}");
            let declarations: usize = sources
                .iter()
                .map(|(_, text)| {
                    text.match_indices(&declaration)
                        .filter(|(at, _)| {
                            text[at + declaration.len()..]
                                .chars()
                                .next()
                                .is_none_or(|next| !(next.is_alphanumeric() || next == '_'))
                        })
                        .count()
                })
                .sum();
            assert_eq!(
                declarations, 1,
                "{name} is declared once in the core's src/"
            );
            let head = format!("\n#[derive(Debug, Clone, PartialEq, Eq)]\n{declaration} {{\n");
            let start = source.find(&head).expect("derive line above a plain head") + head.len();
            let body = &source[start..start + source[start..].find("\n}\n").unwrap()];
            let later = LATER_FIELDS
                .iter()
                .filter(|(of, _)| *of == name)
                .flat_map(|(_, fields)| fields.split("; "));
            let expected: Vec<String> = own
                .split("; ")
                .chain(common.split("; "))
                .chain(later)
                .map(|field| format!("    pub {field},"))
                .collect();
            assert_eq!(body.lines().collect::<Vec<_>>(), expected, "{name}");
        }
        let named = LATER_FIELDS.map(|(name, _)| name);
        assert!(
            named
                .iter()
                .all(|name| DAY_ONE_FIELDS.iter().any(|(day_one, _)| day_one == name)),
            "each record with fields behind schema_version is a day-one record"
        );
    }

    #[test]
    fn an_id_errors_text_states_the_form_of_an_id() {
        assert_eq!(
            tod_core::records::IdTextError.to_string(),
            "an id's text is 32 lowercase hexadecimal digits"
        );
    }
}

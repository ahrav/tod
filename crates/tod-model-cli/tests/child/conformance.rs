mod model_access {
    use tod_core::ports::model_access::{
        ModelRequest, ProviderRequest, conformance, conformance_calls, conformance_forward,
        conformance_offsets,
    };
    use tod_core::records::InstructionVersion;
    use tod_model_cli::ModelCli;

    use crate::home::{Home, LONG, started};
    use crate::support::{LIMIT, NEEDED, REGIONS, model, values};

    #[test]
    fn the_ports_suites_pass_over_a_child_for_each_call() {
        let home = Home::new("suites");
        let (client, _) = home.client("/bin/cat > /dev/null\n/bin/cat answer", LONG);
        let adapter = ModelCli::new(values(&REGIONS), Box::new(client));
        let instructions = InstructionVersion::new("instructions-1").expect("a valid label");
        let model = model();
        let first = ModelRequest {
            prompt: b"first",
            breakpoints: &[],
            model: &model,
            instructions: &instructions,
            max_output: LIMIT,
        };
        let second = ModelRequest {
            prompt: b"second",
            ..first
        };
        let needed = ProviderRequest {
            body: NEEDED.as_bytes(),
            model: &model,
            max_output: LIMIT,
        };
        let spaced = format!(" {NEEDED}\n");
        let spaced = ProviderRequest {
            body: spaced.as_bytes(),
            ..needed
        };
        conformance(&adapter, [b"first", b"second"], 1);
        assert_eq!(home.starts(), 0, "submit starts no child");
        conformance_calls(&adapter, [&first, &second], 1);
        conformance_offsets(&adapter, &first, 1);
        conformance_forward(&adapter, [&spaced, &needed], &first, 1);
        assert_eq!(home.starts(), 13);
    }

    #[test]
    fn a_child_gets_the_fixed_words_the_fixed_environment_and_the_bodys_bytes() {
        const MARKER: &str = "marker-7f3a";
        const WORDS: &str = "bedrock-runtime invoke-model --body fileb:///dev/stdin --content-type application/json --accept application/json --output off --no-cli-pager --cli-error-format json --cli-read-timeout 0 --region region-a --model-id model-1 /dev/stdout";
        let own = std::env::var_os("CARGO_PKG_NAME");
        assert!(own.is_some(), "the case's own environment holds a marker");
        let body = NEEDED.replace("hi", &format!("{MARKER}{}", "x".repeat(200_000)));
        let home = started("words", &body);
        let words = home.read("words");
        assert!(
            !words.contains(MARKER),
            "no byte of the body in an argument"
        );
        assert_eq!(
            words.lines().collect::<Vec<_>>(),
            WORDS.split(' ').collect::<Vec<_>>()
        );
        let directory = home.0.to_str().expect("a UTF-8 path");
        let mut environment = home.environment();
        environment.sort();
        let want = [
            "AWS_CLI_SESSION_ID_DISABLED=true",
            "AWS_CONFIG_FILE=/dev/null",
            "AWS_MAX_ATTEMPTS=1",
            "AWS_METADATA_SERVICE_NUM_ATTEMPTS=1",
            "AWS_METADATA_SERVICE_TIMEOUT=1",
            "AWS_SHARED_CREDENTIALS_FILE=/dev/null",
            "BOTO_CONFIG=/dev/null",
            &format!("HOME={directory}"),
        ];
        assert_eq!(environment, want);
        assert_eq!(home.read("directory"), format!("{directory}\n"));
        assert!(home.read("body") == body, "the body's bytes as received");
    }
}

//! `tod` requires the feature closure seeded by `default` and the kept targets' `required-features` to be
//! disjoint from the child-process runner's feature and crate names, and the test `start` to be the one target
//! whose `required-features` reach them.
//!
//! The `test-no-unit` feature is an independent opt-in switch.

use std::collections::BTreeSet;

fn list(text: &str) -> Option<Vec<String>> {
    let inner = text.trim().strip_prefix('[')?.strip_suffix(']')?;
    let items = inner
        .split(',')
        .map(str::trim)
        .filter(|item| !item.is_empty());
    items.map(unquoted).collect()
}

fn unquoted(text: &str) -> Option<String> {
    let text = text.trim();
    ['"', '\''].into_iter().find_map(|quote| {
        let inner = text.strip_prefix(quote)?.strip_suffix(quote)?;
        (!inner.contains(['"', '\''])).then(|| inner.to_owned())
    })
}

type Named = Vec<(String, Vec<String>)>;

fn unread(line: &str) -> String {
    format!("an unread line: {line}")
}

fn features(manifest: &str) -> Result<Named, String> {
    let section = manifest
        .split("\n[features]\n")
        .nth(1)
        .ok_or("no features table")?;
    let mut features = Vec::new();
    for line in section.lines().take_while(|line| !line.starts_with('[')) {
        if line.trim().is_empty() {
            continue;
        }
        let (name, items) = line.split_once('=').ok_or_else(|| unread(line))?;
        let name = name.trim();
        let bare = |name: &str| {
            let word = |c: char| c.is_ascii_alphanumeric() || c == '-' || c == '_';
            !name.is_empty() && name.chars().all(word)
        };
        let name = match unquoted(name) {
            Some(name) => name,
            None if bare(name) => name.to_owned(),
            None => return Err(unread(line)),
        };
        features.push((name, list(items).ok_or_else(|| unread(line))?));
    }
    Ok(features)
}

/// A target table runs from its `[[bin]]`, `[[test]]`, `[[bench]]` or `[[example]]` line to the next line whose
/// first non-whitespace character is `[`.
fn targets(manifest: &str) -> Result<Named, String> {
    let kinds = ["[[bin]]", "[[test]]", "[[bench]]", "[[example]]"];
    let mut targets: Vec<(Option<String>, Vec<String>)> = Vec::new();
    let mut inside = false;
    for line in manifest.lines() {
        let head = line.trim_start();
        if head.starts_with('[') {
            inside = kinds.iter().any(|kind| head.starts_with(kind));
            if inside {
                targets.push((None, Vec::new()));
            }
            continue;
        }
        let Some((name, items)) = targets.last_mut().filter(|_| inside) else {
            continue;
        };
        if let Some(text) = line.strip_prefix("name =").filter(|_| name.is_none()) {
            *name = Some(unquoted(text).ok_or_else(|| unread(line))?);
        } else if line.contains("required-features") {
            let text = line.strip_prefix("required-features =");
            let text = text.ok_or_else(|| unread(line))?;
            items.extend(list(text).ok_or_else(|| unread(line))?);
        }
    }
    let named = |(name, items): (Option<String>, _)| Some((name?, items));
    let named: Option<Named> = targets.into_iter().map(named).collect();
    named.ok_or_else(|| "a target table with no name".to_owned())
}

fn closure(features: &Named, mut open: Vec<String>) -> Result<BTreeSet<String>, String> {
    let named = |feature: &str| features.iter().find(|(name, _)| name == feature);
    let mut reached = BTreeSet::new();
    while let Some(feature) = open.pop() {
        if reached.insert(feature.clone()) {
            let plain = !feature.starts_with("dep:") && !feature.contains('/');
            match named(&feature) {
                Some((_, items)) => open.extend(items.clone()),
                None if plain => return Err(format!("an undefined feature: {feature}")),
                None => {}
            }
        }
    }
    Ok(reached)
}

fn reached(manifest: &str, kept: &[&str]) -> Result<BTreeSet<String>, String> {
    let features = features(manifest)?;
    let default = features.iter().find(|(name, _)| name == "default");
    let mut open = default.ok_or("no default features")?.1.clone();
    let mut found = 0;
    for (name, items) in targets(manifest)? {
        if kept.contains(&name.as_str()) {
            found += 1;
            open.extend(items);
        }
    }
    if found != kept.len() {
        return Err(format!("{found} of the {} kept tables", kept.len()));
    }
    closure(&features, open)
}

fn gated(manifest: &str) -> Result<Vec<String>, String> {
    let features = features(manifest)?;
    let mut gated = Vec::new();
    for (name, items) in targets(manifest)? {
        if !runner(&closure(&features, items)?).is_empty() {
            gated.push(name);
        }
    }
    Ok(gated)
}

fn runner_entries(manifest: &str) -> Vec<(String, String)> {
    let mut section = String::new();
    let mut entries = Vec::new();
    for line in manifest.lines() {
        if line.starts_with('[') {
            line.trim().clone_into(&mut section);
        } else if section != "[features]" && line.contains("tod-runner-child") {
            entries.push((section.clone(), line.trim().to_owned()));
        }
    }
    entries
}

fn optional_alone(manifest: &str) -> bool {
    matches!(
        runner_entries(manifest).as_slice(),
        [(section, line)] if section == "[dependencies]"
            && line.starts_with("tod-runner-child = {")
            && line.contains("optional = true")
    )
}

fn runner(reached: &BTreeSet<String>) -> Vec<&String> {
    let names = ["runner-child", "dep:tod-runner-child", "tod-runner-child"];
    let names_runner = |item: &&String| {
        let feature = item.split('/').next().unwrap_or(item).trim_end_matches('?');
        names.contains(&feature)
    };
    reached.iter().filter(names_runner).collect()
}

const KEPT: [&str; 7] = [
    "tod",
    "acceptance_p8",
    "load",
    "serve_parts",
    "serve",
    "serve_kill",
    "shadow",
];

#[test]
fn no_default_build_and_no_kept_table_reaches_the_child_process_runner() {
    let manifest = include_str!("../Cargo.toml");
    let reached = reached(manifest, &KEPT).expect("the manifest reads");
    assert!(
        reached.contains("intake-spool") && reached.contains("dep:tod-host-os"),
        "{reached:?}"
    );
    assert_eq!(runner(&reached), Vec::<&String>::new(), "{reached:?}");
    assert_eq!(
        gated(manifest),
        Ok(vec!["start".to_owned()]),
        "the descriptor check's test is the one target that requires the runner"
    );
    assert!(optional_alone(manifest), "{:?}", runner_entries(manifest));
}

#[test]
fn the_test_switch_is_a_feature_of_its_own() {
    const SWITCH: &str = "test-no-unit";
    let output = std::process::Command::new(env!("CARGO"))
        .args(["metadata", "--format-version=1", "--no-deps", "--frozen"])
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .output()
        .expect("cargo metadata runs");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let metadata: serde_json::Value =
        serde_json::from_slice(&output.stdout).expect("metadata JSON");
    let packages = metadata["packages"].as_array().expect("packages");
    let tod = packages.iter().find(|p| p["name"] == "tod").expect("tod");
    let features = tod["features"].as_object().expect("features");
    assert_eq!(features[SWITCH], serde_json::json!([]));
    for (name, items) in features {
        assert!(
            !items
                .as_array()
                .expect("feature list")
                .iter()
                .any(|item| item == SWITCH),
            "{name}: {items}"
        );
    }
    for dep in tod["dependencies"].as_array().expect("dependencies") {
        if dep["name"] == "tod" {
            assert!(
                !dep["features"]
                    .as_array()
                    .expect("dependency features")
                    .iter()
                    .any(|item| item == SWITCH),
                "{dep}"
            );
        }
    }
}

#[test]
fn no_test_target_requires_the_test_switch() {
    let mut targets = targets(include_str!("../Cargo.toml")).expect("the manifest reads");
    targets.retain(|(_, items)| items.iter().any(|item| item == "test-no-unit"));
    let requiring: Vec<_> = targets.iter().map(|(name, _)| &**name).collect();
    assert_eq!(requiring, Vec::<&str>::new());
}

#[test]
fn the_librarys_source_holds_the_refusal_of_the_test_switch_without_debug_assertions() {
    let refusal = "\n#[cfg(all(feature = \"test-no-unit\", not(debug_assertions)))]\ncompile_error!(\"the feature test-no-unit builds with debug assertions alone\");\n";
    assert!(include_str!("../src/lib.rs").contains(refusal));
}

#[test]
fn the_dependency_entry_stays_one_optional_line() {
    let base = "[dependencies]\ntod-core = { path = \"../tod-core\" }\ntod-runner-child = { path = \"../tod-runner-child\", optional = true }\n\n[features]\nrunner-child = [\"dep:tod-runner-child\"]\n";
    assert!(optional_alone(base));
    let entry = "tod-runner-child = { path = \"../tod-runner-child\", optional = true }";
    for planted in [
        base.replace(entry, "tod-runner-child = { path = \"../tod-runner-child\" }"),
        base.replace(
            "\n\n[features]",
            "\n\n[target.'cfg(unix)'.dependencies]\ntod-runner-child = { path = \"../tod-runner-child\" }\n\n[features]",
        ),
        base.replace(
            "tod-core = { path = \"../tod-core\" }",
            "runner = { package = \"tod-runner-child\", path = \"../tod-runner-child\" }",
        ),
    ] {
        assert!(!optional_alone(&planted), "{planted}");
    }
}

#[test]
fn the_reader_refuses_a_runner_edge_in_each_form_and_a_line_it_cannot_read() {
    let base = "[[bin]]\nname = \"tod\"\nrequired-features = [\"host-os\"]\n\n[[test]]\nname = 'serve'\nrequired-features = ['host-os']\n\n[features]\ndefault = [\"host-os\"]\nhost-os = [\"dep:tod-host-os\"]\nrunner-child = [\"dep:tod-runner-child\"]\n\n[dependencies]\n";
    let kept = ["tod", "serve"];
    let clean = reached(base, &kept).expect("the planted manifest reads");
    assert_eq!(runner(&clean), Vec::<&String>::new(), "{clean:?}");
    let unlinked = base.replace(
        "runner-child = [\"dep:tod-runner-child\"]",
        "runner-child = []",
    );
    for (manifest, from, to, named) in [
        (
            base,
            "host-os = [\"dep:tod-host-os\"]",
            "host-os = ['dep:tod-host-os', 'dep:tod-runner-child']",
            "dep:tod-runner-child",
        ),
        (
            base,
            "default = [\"host-os\"]",
            "default = [\"host-os\", \"tod-runner-child/x\"]",
            "tod-runner-child/x",
        ),
        (
            base,
            "default = [\"host-os\"]",
            "default = [\"host-os\", \"tod-runner-child?/x\"]",
            "tod-runner-child?/x",
        ),
        (
            unlinked.as_str(),
            "required-features = ['host-os']",
            "required-features = ['host-os', 'runner-child']",
            "runner-child",
        ),
        (
            unlinked.as_str(),
            "host-os = [\"dep:tod-host-os\"]",
            "'host-os' = [\"dep:tod-host-os\", \"runner-child\"]",
            "runner-child",
        ),
        (
            unlinked.as_str(),
            "host-os = [\"dep:tod-host-os\"]",
            "\"host-os\" = ['dep:tod-host-os', 'runner-child']",
            "runner-child",
        ),
        (
            unlinked.as_str(),
            "name = 'serve'\nrequired-features = ['host-os']",
            "name = 'serve'\n# [[\nrequired-features = ['host-os', 'runner-child']",
            "runner-child",
        ),
        (
            unlinked.as_str(),
            "name = 'serve'\nrequired-features = ['host-os']",
            "name = 'serve'\n# as [[bench]] does\nrequired-features = ['host-os', 'runner-child']",
            "runner-child",
        ),
    ] {
        let planted = manifest.replace(from, to);
        assert_ne!(planted, manifest, "{from}");
        let found = reached(&planted, &kept).expect("the planted manifest reads");
        assert_eq!(runner(&found), [named], "{to}: {found:?}");
    }
    for (from, to) in [
        (
            "host-os = [\"dep:tod-host-os\"]",
            "host-os = [\n  \"dep:tod-host-os\",\n  \"runner-child\",\n]",
        ),
        (
            "host-os = [\"dep:tod-host-os\"]",
            "host-os = [\"dep:tod-host-os\"] # runner-child",
        ),
        (
            "required-features = ['host-os']",
            "required-features = [\n  'runner-child',\n]",
        ),
        ("name = 'serve'", "name = serve"),
        (
            "host-os = [\"dep:tod-host-os\"]",
            "host os = [\"dep:tod-host-os\"]",
        ),
        (
            "default = [\"host-os\"]",
            "default = [\"host-os\", \"absent\"]",
        ),
    ] {
        let planted = base.replace(from, to);
        assert_ne!(planted, base, "{from}");
        assert!(reached(&planted, &kept).is_err(), "{to}");
    }
    assert!(reached(base, &["tod", "serve", "load"]).is_err());
}

#[test]
fn the_reader_names_each_target_that_requires_the_runner() {
    let base = "[[bin]]\nname = \"tod\"\nrequired-features = [\"host-os\"]\n\n[[test]]\nname = 'serve'\nrequired-features = ['host-os']\n\n[features]\ndefault = [\"host-os\"]\nhost-os = [\"dep:tod-host-os\"]\nchild = [\"runner-child\"]\nrunner-child = [\"dep:tod-runner-child\"]\n\n[dependencies]\n";
    let kept = ["tod", "serve"];
    assert_eq!(gated(base), Ok(Vec::new()));
    for (table, named) in [
        (
            "[[test]]\nname = \"serve_child\"\nrequired-features = [\"host-os\", \"runner-child\"]\n\n",
            "serve_child",
        ),
        (
            "[[test]]\nname = 'load_child'\nrequired-features = ['child']\n\n",
            "load_child",
        ),
        (
            "[[bench]]\nname = \"serve_bench\"\nharness = false\nrequired-features = [\"dep:tod-runner-child\"]\n\n",
            "serve_bench",
        ),
        (
            "  [[example]] # one more\nname = \"serve\"\n# [[\nrequired-features = [\"tod-runner-child/x\"]\n\n",
            "serve",
        ),
    ] {
        let planted = base.replace("[features]", &format!("{table}[features]"));
        assert_ne!(planted, base, "{table}");
        assert_eq!(gated(&planted), Ok(vec![named.to_owned()]), "{table}");
    }
    let extra = "[[test]]\nname = \"serve_child\"\nrequired-features = [\"runner-child\"]\n\n";
    let planted = base.replace("[features]", &format!("{extra}[features]"));
    let unseen = reached(&planted, &kept).expect("the planted manifest reads");
    assert_eq!(
        runner(&unseen),
        Vec::<&String>::new(),
        "the kept tables' closure leaves a table outside them unread: {unseen:?}"
    );
    let clean = "[[test]]\nname = \"serve_more\"\nrequired-features = [\"host-os\"]\n\n";
    let planted = base.replace("[features]", &format!("{clean}[features]"));
    assert_eq!(gated(&planted), Ok(Vec::new()), "{clean}");
    for unread in [
        "[[test]]\nrequired-features = [\"runner-child\"]\n\n",
        "[[test]]\nname = \"x\"\nrequired-features = [\n  \"runner-child\",\n]\n\n",
        "[[test]]\nname = \"x\"\nrequired-features = [\"absent\"]\n\n",
    ] {
        let planted = base.replace("[features]", &format!("{unread}[features]"));
        assert!(gated(&planted).is_err(), "{unread}");
    }
}

fn sources(dir: &std::path::Path, found: &mut Vec<(String, String)>) {
    for entry in std::fs::read_dir(dir).expect("a directory of the package") {
        let path = entry.expect("an entry").path();
        if path.is_dir() {
            sources(&path, found);
        } else if path.extension().is_some_and(|end| end == "rs") {
            let text = std::fs::read_to_string(&path).expect("a source file");
            found.push((path.display().to_string(), text));
        }
    }
}

#[test]
fn one_default_build_target_holds_the_case_of_each_measure_of_the_projects() {
    let manifest = include_str!("../Cargo.toml");
    let features = features(manifest).expect("the features read");
    let targets = targets(manifest).expect("the targets read");
    let own = targets.iter().find(|(name, _)| name == "measures");
    let (_, required) = own.expect("the target's table");
    let default = closure(&features, vec!["default".to_owned()]).expect("the default features");
    let held = required.iter().all(|item| default.contains(item));
    assert!(held, "a default build holds it: {required:?}");
    assert!(!manifest.contains("measures.rs"), "no table names the file");
    let (package, mut files) = (std::path::Path::new(env!("CARGO_MANIFEST_DIR")), Vec::new());
    for dir in ["src", "tests", "benches", "examples"] {
        sources(&package.join(dir), &mut files);
    }
    let holding = |text: &str| -> Vec<&String> {
        let holds = files.iter().filter(|(_, own)| own.contains(text));
        holds.map(|(path, _)| path).collect()
    };
    let target = package.join("tests/measures.rs").display().to_string();
    let text = include_str!("measures.rs");
    let (_, inside) = text.split_once("\nmod measure {\n").expect("the module");
    let (inside, _) = inside.split_once("\n}\n").expect("the module's end");
    for name in [
        "projects_onboarded",
        "projects_spanned",
        "cross_project_changes",
        "relationship_rediscoveries",
        "contention_delay_s",
        "hot_bytes_over_limit",
        "runs_over_host",
    ] {
        assert_eq!(holding(&format!("fn {name}(")), [&target], "{name}");
        assert!(
            inside.contains(&format!("    #[test]\n    fn {name}()")),
            "{name}"
        );
    }
    let cases = inside.matches("    #[test]\n    fn ").count();
    let hidden = ["[cfg", "#[ignore"].map(|word| text.matches(word).count());
    assert_eq!((cases, hidden), (7, [0, 0]));
}

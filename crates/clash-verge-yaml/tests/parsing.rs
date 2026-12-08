//! Parser and emitter invariants, independent of the retired `serde_yaml_ng`.

#![allow(clippy::expect_used, reason = "tests assert by panicking")]
#![allow(clippy::panic, reason = "tests assert by panicking")]

use clash_verge_yaml::{Number, Value};
use std::path::{Path, PathBuf};

fn parse(document: &str) -> Value {
    clash_verge_yaml::from_str(document).expect("document should parse")
}

fn assert_roundtrip(document: &str) {
    let value = parse(document);
    let emitted = clash_verge_yaml::to_string(&value).expect("value should emit");
    let reparsed: Value = clash_verge_yaml::from_str(&emitted).expect("emitted document should parse");
    assert_eq!(reparsed, value, "round trip changed the tree for {document:?}");
    let emitted_again = clash_verge_yaml::to_string(&reparsed).expect("value should emit");
    assert_eq!(emitted_again, emitted, "emission is not idempotent for {document:?}");
}

#[test]
fn scalar_resolution_keeps_serde_yaml_ng_compatibility() {
    let value = parse("leading: 001\nhex: 0x1F\nexp: 1e3\ninf: .inf\nnan: .nan\nbool_11: on\nbool: true\n");
    let mapping = value.as_mapping().expect("mapping");

    // Redundant leading zeros stay text, so proxy names are not rewritten.
    assert_eq!(mapping.get("leading"), Some(&Value::String("001".into())));
    assert_eq!(mapping.get("hex").and_then(Value::as_i64), Some(31));
    assert!(matches!(
        mapping.get("exp"),
        Some(Value::Number(Number::Float(value))) if *value == 1000.0
    ));
    assert!(matches!(
        mapping.get("inf"),
        Some(Value::Number(Number::Float(value))) if value.is_infinite()
    ));
    assert!(matches!(
        mapping.get("nan"),
        Some(Value::Number(Number::Float(value))) if value.is_nan()
    ));
    // Only `true`/`false` are booleans; YAML 1.1 spellings stay strings.
    assert_eq!(mapping.get("bool_11"), Some(&Value::String("on".into())));
    assert_eq!(mapping.get("bool"), Some(&Value::Bool(true)));
}

#[test]
fn tags_are_preserved() {
    let value = parse("explicit: !custom 2026-9-14\nitems: !Thing [1, 2]\n");
    let mapping = value.as_mapping().expect("mapping");

    let Some(Value::Tagged(tagged)) = mapping.get("explicit") else {
        panic!("expected a tagged scalar");
    };
    assert_eq!(tagged.tag.to_string(), "!custom");
    assert_eq!(tagged.value.as_str(), Some("2026-9-14"));

    let Some(Value::Tagged(tagged)) = mapping.get("items") else {
        panic!("expected a tagged sequence");
    };
    assert_eq!(tagged.tag.to_string(), "!Thing");
    assert!(tagged.value.is_sequence());
}

#[test]
fn merge_keys_stay_ordinary_keys() {
    let value = parse("base: &b {a: 1}\nchild: {<<: *b, b: 2}\n");
    let child = value["child"].as_mapping().expect("child mapping");
    assert!(child.contains_key("<<"));
}

#[test]
fn curated_documents_round_trip() {
    for document in [
        "a: null\nb: ~\nc: true\nd: false\n",
        "ints: [0, -1, 1e3]\nfloats: [1.5, .inf, -.inf, .nan]\n",
        "strings: [plain, 'single', \"double\", \"tab\\there\"]\n",
        "literal: |\n  line one\n  line two\nfolded: >\n  one\n  two\n",
        "flow: [1, 2, {a: b}]\nmap: {a: 1, b: [2]}\n",
        "text: héllo 世界 🎉\n",
        "defaults: &d\n  a: 1\n  b: 2\ncopy:\n  <<: *d\n  b: 3\n",
        "base: &b [1, 2]\ncopy: *b\n",
        "explicit: !custom 2026-9-14\nitems: !Thing [1, 2]\n",
        "mixed-port: 7897\nproxies:\n  - {name: p1, type: ss, port: 8388}\nrules:\n  - DOMAIN-SUFFIX,example.com,p1\n",
        "leading: 001\nquote: '001'\n",
    ] {
        assert_roundtrip(document);
    }
}

#[test]
fn repository_documents_round_trip() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("workspace root");
    let mut documents = Vec::new();
    collect_yaml(root, &mut documents);
    assert!(!documents.is_empty(), "no YAML documents found under {root:?}");

    for path in documents {
        let Ok(document) = std::fs::read_to_string(&path) else {
            continue;
        };
        assert_roundtrip(&document);
    }
}

fn collect_yaml(directory: &Path, found: &mut Vec<PathBuf>) {
    const SKIP: &[&str] = &[
        "node_modules",
        "target",
        ".cargo-home",
        ".worktrees",
        ".bun-cache",
        ".git",
        "dist",
    ];
    let Ok(entries) = std::fs::read_dir(directory) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let file_type = entry.file_type();
        if file_type.is_ok_and(|kind| kind.is_dir()) {
            if path
                .file_name()
                .and_then(|name| name.to_str())
                .is_none_or(|name| !SKIP.contains(&name))
            {
                collect_yaml(&path, found);
            }
        } else if path
            .extension()
            .and_then(|extension| extension.to_str())
            .is_some_and(|extension| extension == "yaml" || extension == "yml")
        {
            found.push(path);
        }
    }
}

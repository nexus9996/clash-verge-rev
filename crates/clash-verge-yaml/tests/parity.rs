//! Parity harness: `serde_yaml_ng` and `clash-verge-yaml` must parse the same
//! documents into the same tree, including scalar kinds and mapping order.

#![allow(clippy::panic, reason = "parity assertions fail by panicking")]

use std::path::{Path, PathBuf};

/// Engine-independent view of a parsed document.
#[derive(Debug)]
enum Canon {
    Null,
    Bool(bool),
    Int(i128),
    Float(f64),
    String(String),
    Sequence(Vec<Self>),
    Mapping(Vec<(Self, Self)>),
    Tagged(String, Box<Self>),
}

impl PartialEq for Canon {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Null, Self::Null) => true,
            (Self::Bool(left), Self::Bool(right)) => left == right,
            (Self::Int(left), Self::Int(right)) => left == right,
            // `f64::NAN != f64::NAN`; YAML `.nan` must still compare equal to itself.
            (Self::Float(left), Self::Float(right)) => left.to_bits() == right.to_bits(),
            (Self::String(left), Self::String(right)) => left == right,
            (Self::Sequence(left), Self::Sequence(right)) => left == right,
            (Self::Mapping(left), Self::Mapping(right)) => left == right,
            (Self::Tagged(left_tag, left), Self::Tagged(right_tag, right)) => left_tag == right_tag && left == right,
            _ => false,
        }
    }
}

impl From<&serde_yaml_ng::Value> for Canon {
    fn from(value: &serde_yaml_ng::Value) -> Self {
        match value {
            serde_yaml_ng::Value::Null => Self::Null,
            serde_yaml_ng::Value::Bool(value) => Self::Bool(*value),
            serde_yaml_ng::Value::Number(value) => {
                if value.is_u64() {
                    Self::Int(i128::from(value.as_u64().unwrap_or_default()))
                } else if value.is_i64() {
                    Self::Int(i128::from(value.as_i64().unwrap_or_default()))
                } else {
                    Self::Float(value.as_f64().unwrap_or_default())
                }
            }
            serde_yaml_ng::Value::String(value) => Self::String(value.clone()),
            serde_yaml_ng::Value::Sequence(value) => Self::Sequence(value.iter().map(Self::from).collect()),
            serde_yaml_ng::Value::Mapping(value) => Self::Mapping(
                value
                    .iter()
                    .map(|(key, value)| (Self::from(key), Self::from(value)))
                    .collect(),
            ),
            serde_yaml_ng::Value::Tagged(tagged) => {
                Self::Tagged(tagged.tag.to_string(), Box::new(Self::from(&tagged.value)))
            }
        }
    }
}

impl From<&clash_verge_yaml::Value> for Canon {
    fn from(value: &clash_verge_yaml::Value) -> Self {
        use clash_verge_yaml::{Number, Value};
        match value {
            Value::Null => Self::Null,
            Value::Bool(value) => Self::Bool(*value),
            Value::Number(value) => match value {
                Number::PosInt(value) => Self::Int(i128::from(*value)),
                Number::NegInt(value) => Self::Int(i128::from(*value)),
                Number::Float(value) => Self::Float(*value),
            },
            Value::String(value) => Self::String(value.clone()),
            Value::Sequence(value) => Self::Sequence(value.iter().map(Self::from).collect()),
            Value::Mapping(value) => Self::Mapping(
                value
                    .iter()
                    .map(|(key, value)| (Self::from(key), Self::from(value)))
                    .collect(),
            ),
            Value::Tagged(tagged) => Self::Tagged(tagged.tag.to_string(), Box::new(Self::from(&tagged.value))),
        }
    }
}

fn canon_ng(document: &str) -> Result<Canon, String> {
    serde_yaml_ng::from_str::<serde_yaml_ng::Value>(document)
        .map(|value| Canon::from(&value))
        .map_err(|error| error.to_string())
}

fn canon_new(document: &str) -> Result<Canon, String> {
    clash_verge_yaml::from_str::<clash_verge_yaml::Value>(document)
        .map(|value| Canon::from(&value))
        .map_err(|error| error.to_string())
}

fn assert_parity(name: &str, document: &str) {
    let left = canon_ng(document);
    let right = canon_new(document);
    match (left, right) {
        (Ok(left), Ok(right)) => assert_eq!(left, right, "trees differ for {name}"),
        (Err(left), Err(_)) => panic!("both engines rejected {name}: {left}"),
        (Ok(_), Err(error)) => panic!("clash-verge-yaml rejected {name}: {error}"),
        (Err(error), Ok(_)) => panic!("serde_yaml_ng rejected {name}: {error}"),
    }
}

fn assert_both_reject(name: &str, document: &str) {
    assert!(canon_ng(document).is_err(), "serde_yaml_ng accepted {name}");
    assert!(canon_new(document).is_err(), "clash-verge-yaml accepted {name}");
}

#[test]
fn core_documents_agree() {
    let fixtures = [
        ("nulls", "a: null\nb: ~\nc: Null\n"),
        ("bools", "a: true\nb: false\nc: True\nd: FALSE\n"),
        ("numbers", "a: 0\nb: -1\nc: 1.5\nd: 1e3\ne: 18446744073709551615\n"),
        ("strings", "a: plain\nb: 'single'\nc: \"double\"\nd: \"tab\\there\"\n"),
        (
            "block_scalars",
            "literal: |\n  line one\n  line two\nfolded: >\n  one\n  two\n",
        ),
        ("flow", "list: [1, 2, three]\nmap: {a: 1, b: [2]}\n"),
        ("comments", "# leading\na: 1 # trailing\n"),
        ("unicode", "text: héllo 世界 🎉\n"),
        ("anchors", "defaults: &d\n  a: 1\n  b: 2\ncopy:\n  <<: *d\n  b: 3\n"),
        ("aliases", "base: &b [1, 2]\ncopy: *b\n"),
        ("empty_collections", "seq: []\nmap: {}\n"),
        ("document_start", "---\na: 1\n"),
        (
            "nested_config",
            "mixed-port: 7897\nproxies:\n  - {name: p1, type: ss, port: 8388}\nrules:\n  - DOMAIN-SUFFIX,example.com,p1\n",
        ),
        ("quoted_keys", "'key with spaces': 1\n\"other key\": 2\n"),
        ("null_mapping_value", "a:\nb: 1\n"),
    ];

    for (name, document) in fixtures {
        assert_parity(name, document);
    }
}

#[test]
fn invalid_documents_fail_in_both() {
    for (name, document) in [
        ("unclosed_sequence", "a: [1\n"),
        ("tab_indent", "a:\n\tb: 1\n"),
        ("bad_mapping", "a: {b: 1\n"),
    ] {
        assert_both_reject(name, document);
    }
}

#[test]
fn repository_documents_agree() {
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
        let name = path.strip_prefix(root).unwrap_or(&path).display().to_string();
        let left = canon_ng(&document);
        let right = canon_new(&document);
        match (left, right) {
            (Ok(left), Ok(right)) => assert_eq!(left, right, "trees differ for {name}"),
            (Err(left), Err(_)) => panic!("both engines rejected {name}: {left}"),
            (Ok(_), Err(error)) => panic!("clash-verge-yaml rejected {name}: {error}"),
            (Err(error), Ok(_)) => panic!("serde_yaml_ng rejected {name}: {error}"),
        }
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

/// Cases where the engines deliberately disagree. Each assertion pins the exact
/// difference so a future `serde-saphyr` change makes us revisit the migration.
#[test]
fn documented_divergences() {
    let ng = canon_ng("a: .inf\nb: -.inf\nc: .nan\n").unwrap();
    let ours = canon_new("a: .inf\nb: -.inf\nc: .nan\n").unwrap();
    assert!(matches!(
        mapping_value(&ng, "a"),
        Canon::Float(value) if value.is_infinite() && value.is_sign_positive()
    ));
    assert!(matches!(
        mapping_value(&ng, "b"),
        Canon::Float(value) if value.is_infinite() && value.is_sign_negative()
    ));
    assert!(matches!(
        mapping_value(&ng, "c"),
        Canon::Float(value) if value.is_nan()
    ));
    // Typeless targets cannot carry non-finite floats, so they round-trip as strings.
    assert_eq!(mapping_value(&ours, "a"), &Canon::String(".inf".into()));
    assert_eq!(mapping_value(&ours, "b"), &Canon::String("-.inf".into()));
    assert_eq!(mapping_value(&ours, "c"), &Canon::String(".nan".into()));

    // Integers beyond `u64` fail in `serde_yaml_ng`; `serde-saphyr` falls back to a lossy f64.
    let huge = "a: 123456789012345678901234567890\n";
    assert!(canon_ng(huge).is_err());
    let ours = canon_new(huge).unwrap();
    assert!(matches!(
        mapping_value(&ours, "a"),
        Canon::Float(value) if *value > 1.0e29
    ));
}

fn mapping_value<'a>(canon: &'a Canon, key: &str) -> &'a Canon {
    let Canon::Mapping(entries) = canon else {
        panic!("expected a mapping");
    };
    entries
        .iter()
        .find_map(|(candidate, value)| match candidate {
            Canon::String(name) if name == key => Some(value),
            _ => None,
        })
        .unwrap_or_else(|| panic!("missing key {key}"))
}

#[test]
fn merge_expansion_agrees() {
    let fixtures = [
        ("mapping", "base: &b\n  a: 1\n  b: 2\nchild:\n  <<: *b\n  b: 3\n"),
        (
            "sequence",
            "one: &one {a: 1, b: 1}\ntwo: &two {b: 2, c: 2}\nmerged:\n  <<: [*one, *two]\n  c: 3\n",
        ),
        (
            "nested",
            "outer:\n  inner:\n    base: &b {x: 1}\n    child:\n      <<: *b\n      y: 2\n",
        ),
    ];
    for (name, document) in fixtures {
        let mut ng: serde_yaml_ng::Value = serde_yaml_ng::from_str(document).unwrap();
        let mut ours: clash_verge_yaml::Value = clash_verge_yaml::from_str(document).unwrap();
        ng.apply_merge().unwrap();
        ours.apply_merge().unwrap();
        assert_eq!(Canon::from(&ng), Canon::from(&ours), "merged trees differ for {name}");
    }
}

#[test]
fn merge_errors_agree() {
    for (name, document) in [("scalar", "a:\n  <<: 5\n"), ("sequence_element", "a:\n  <<: [1]\n")] {
        let mut ng: serde_yaml_ng::Value = serde_yaml_ng::from_str(document).unwrap();
        let mut ours: clash_verge_yaml::Value = clash_verge_yaml::from_str(document).unwrap();
        assert!(ng.apply_merge().is_err(), "serde_yaml_ng accepted {name}");
        assert!(ours.apply_merge().is_err(), "clash-verge-yaml accepted {name}");
    }
}

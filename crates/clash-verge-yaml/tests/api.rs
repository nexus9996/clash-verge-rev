#![allow(clippy::expect_used, reason = "tests assert by panicking")]

//! Consumer-facing API parity checks.

use clash_verge_yaml::{Mapping, Number, Sequence, Tag, TaggedValue, Value};

#[test]
fn indexing_semantics() {
    let value: Value = clash_verge_yaml::from_str("a:\n  b: [1, 2]\n").unwrap();
    assert_eq!(value["a"]["b"][0].as_i64(), Some(1));
    assert_eq!(value["a"]["b"][2], Value::Null);
    assert_eq!(value["missing"], Value::Null);
    assert!(value.get("missing").is_none());
    assert!(value.get(String::from("a")).is_some());
    assert!(value.get(Value::from("a")).is_some());
    assert!(value.get(0_usize).is_none());
}

#[test]
fn index_mut_builds_nested_mappings() {
    let mut value = Value::Null;
    value["a"]["b"] = Value::from(1);
    assert_eq!(value["a"]["b"].as_i64(), Some(1));
}

#[test]
fn mapping_operations() {
    let mut mapping = Mapping::new();
    mapping.insert(Value::from("a"), Value::from(1));
    mapping.insert(Value::from("b"), Value::from(2));

    assert_eq!(mapping.get("a").and_then(Value::as_i64), Some(1));
    assert_eq!(mapping.get(String::from("a")).and_then(Value::as_i64), Some(1));
    assert_eq!(mapping.get(Value::from("a")).and_then(Value::as_i64), Some(1));
    assert!(mapping.contains_key("b"));

    mapping.retain(|_, value| value.as_i64() == Some(1));
    assert_eq!(mapping.len(), 1);
    assert_eq!(
        mapping.shift_remove_entry("a"),
        Some((Value::from("a"), Value::from(1)))
    );
    assert!(mapping.is_empty());
}

#[test]
fn into_iterators_own_their_values() {
    let mut mapping = Mapping::new();
    mapping.insert(Value::from("a"), Value::from(1));
    let keys: Vec<_> = mapping.clone().into_keys().collect();
    assert_eq!(keys, vec![Value::from("a")]);
    let values: Vec<_> = mapping.into_values().collect();
    assert_eq!(values, vec![Value::from(1)]);
}

#[test]
fn number_and_value_conversions() {
    assert_eq!(Value::from(1_usize).as_u64(), Some(1));
    assert_eq!(Value::from(-1_isize).as_i64(), Some(-1));
    assert_eq!(Number::from(-1_i8).as_i64(), Some(-1));
    assert_eq!(Number::from(2.5_f64).as_f64(), Some(2.5));
    assert!(Value::from(vec!["a", "b"])["1"].is_null());
}

#[test]
fn tag_equality_and_display() {
    let tag = Tag::new("Thing");
    assert_eq!(tag.to_string(), "!Thing");
    assert_eq!(tag, Tag::new("!Thing"));
    assert_eq!(tag, "!Thing");
}

#[test]
fn tagged_values_roundtrip() {
    let tagged = Value::Tagged(Box::new(TaggedValue {
        tag: Tag::new("Thing"),
        value: Value::from(1),
    }));
    let rendered = clash_verge_yaml::to_string(&tagged).unwrap();
    assert!(rendered.contains("!Thing"), "{rendered}");
    let reparsed: Value = clash_verge_yaml::from_str(&rendered).unwrap();
    assert_eq!(reparsed, tagged);
}

#[test]
fn sequence_alias_is_exported() {
    let sequence: Sequence = vec![Value::from(1)];
    assert_eq!(sequence.as_slice(), &[Value::from(1)]);
}

#[test]
fn from_value_restores_trees() {
    let value: Value = clash_verge_yaml::from_str("a: 1\nb: [true, '001']\nc: !Thing x\n").unwrap();
    let restored: Value = clash_verge_yaml::from_value(value.clone()).unwrap();
    assert_eq!(restored, value);

    let simple: Value = clash_verge_yaml::from_str("a: 1\nb: 2\n").unwrap();
    let typed: std::collections::BTreeMap<String, i64> = clash_verge_yaml::from_value(simple).unwrap();
    assert_eq!(typed.get("a"), Some(&1));
    assert_eq!(typed.get("b"), Some(&2));
}

#[test]
fn tagged_values_deserialize() {
    let tagged: TaggedValue = clash_verge_yaml::from_str("!Thing 1").unwrap();
    assert_eq!(tagged.tag, Tag::new("Thing"));
    assert_eq!(tagged.value.as_u64(), Some(1));
}

#[test]
fn to_value_preserves_scalar_kinds() {
    let nan = clash_verge_yaml::to_value(f64::NAN).unwrap();
    assert!(matches!(nan, Value::Number(Number::Float(value)) if value.is_nan()));

    let inf = clash_verge_yaml::to_value(f64::NEG_INFINITY).unwrap();
    assert!(matches!(
        inf,
        Value::Number(Number::Float(value)) if value.is_infinite() && value.is_sign_negative()
    ));

    let big = clash_verge_yaml::to_value(u128::MAX).unwrap();
    assert_eq!(big, Value::String("340282366920938463463374607431768211455".into()));
}

#[test]
fn enums_round_trip_through_value() {
    let ok = clash_verge_yaml::to_value(Result::<u8, String>::Ok(7)).unwrap();
    let restored: Result<u8, String> = clash_verge_yaml::from_value(ok).unwrap();
    assert_eq!(restored, Result::Ok(7));

    let err = clash_verge_yaml::to_value(Result::<u8, String>::Err("boom".into())).unwrap();
    let restored: Result<u8, String> = clash_verge_yaml::from_value(err).unwrap();
    assert_eq!(restored, Result::Err("boom".to_string()));

    let unit = clash_verge_yaml::to_value(Result::<(), ()>::Err(())).unwrap();
    let restored: Result<(), ()> = clash_verge_yaml::from_value(unit).unwrap();
    assert_eq!(restored, Result::Err(()));
}

#[test]
fn errors_carry_a_location() {
    let error = clash_verge_yaml::from_str::<std::collections::BTreeMap<String, Vec<u8>>>("a: 1\n")
        .expect_err("integer is not a byte sequence");
    let location = error.location().expect("type mismatch should carry a location");
    assert_eq!(location.line(), 1);
    assert!(location.column() >= 1);
    assert!(location.index() > 0);
}

#[test]
fn number_and_value_ordering() {
    assert!(Number::from(1) < Number::from(2.0));
    assert_eq!(
        Number::Float(f64::NAN).partial_cmp(&Number::Float(f64::NAN)),
        Some(std::cmp::Ordering::Equal)
    );
    assert_eq!(Number::Float(f64::NAN).partial_cmp(&Number::from(1.0)), None);
    assert!(Value::Null < Value::Bool(false));
    assert!(Value::String("a".into()) < Value::String("b".into()));
}

#[test]
fn mappings_compare_order_independently() {
    let mut left = Mapping::new();
    left.insert(Value::from("a"), Value::from(1));
    left.insert(Value::from("b"), Value::from(2));

    let mut right = Mapping::new();
    right.insert(Value::from("b"), Value::from(2));
    right.insert(Value::from("a"), Value::from(1));
    assert_eq!(left.partial_cmp(&right), Some(std::cmp::Ordering::Equal));

    right.insert(Value::from("c"), Value::from(3));
    assert_eq!(left.partial_cmp(&right), Some(std::cmp::Ordering::Less));
}

#[test]
fn named_mapping_iterators() {
    let mut mapping = Mapping::new();
    mapping.insert(Value::from("a"), Value::from(1));

    let entries: clash_verge_yaml::mapping::Iter<'_> = mapping.iter();
    assert_eq!(entries.count(), 1);
    let keys: clash_verge_yaml::mapping::Keys<'_> = mapping.keys();
    assert_eq!(keys.count(), 1);
    let values: clash_verge_yaml::mapping::Values<'_> = mapping.values();
    assert_eq!(values.count(), 1);
    let into_keys: clash_verge_yaml::mapping::IntoKeys = mapping.clone().into_keys();
    assert_eq!(into_keys.count(), 1);
}

#[test]
fn mapping_index_trait_path_is_available() {
    fn lookup<K: clash_verge_yaml::mapping::Index>(mapping: &Mapping, key: K) -> Option<&Value> {
        mapping.get(key)
    }

    let mut mapping = Mapping::new();
    mapping.insert(Value::from("a"), Value::from(1));
    assert_eq!(lookup(&mapping, "a").and_then(Value::as_u64), Some(1));
}

#[test]
fn number_parses_from_text() {
    let hex: Number = "0x1F".parse().unwrap();
    assert_eq!(hex.as_u64(), Some(31));

    let float: Number = "1.5".parse().unwrap();
    assert_eq!(float.as_f64(), Some(1.5));

    let inf: Number = ".inf".parse().unwrap();
    assert!(matches!(inf, Number::Float(value) if value.is_infinite()));

    assert!("001".parse::<Number>().is_err());
    assert!("not a number".parse::<Number>().is_err());
}

#[test]
fn value_module_reexports() {
    let value: clash_verge_yaml::value::Value = Value::Null;
    assert!(value.is_null());
    let _: clash_verge_yaml::value::Number = Number::from(1);
    let _: clash_verge_yaml::value::Sequence = Vec::new();
    let _: clash_verge_yaml::value::Tag = Tag::new("Thing");
    let converted = clash_verge_yaml::value::to_value(7u8).unwrap();
    assert_eq!(converted.as_u64(), Some(7));
}

#[test]
fn number_predicates_match_bounds() {
    assert!(Number::from(1).is_i64());
    assert!(!Number::PosInt(u64::MAX).is_i64());
    assert!(Number::NegInt(i64::MIN).is_i64());

    assert!(Number::Float(f64::NAN).is_nan());
    assert!(!Number::Float(f64::NAN).is_finite());
    assert!(Number::Float(f64::INFINITY).is_infinite());
    assert!(Number::PosInt(1).is_finite());
}

#[test]
fn value_collects_into_sequence() {
    let numbers: Value = [1_u8, 2].into_iter().collect();
    assert_eq!(numbers, Value::Sequence(vec![Value::from(1), Value::from(2)]));

    let values: Value = vec![Value::from("a")].into_iter().collect();
    assert_eq!(values, Value::Sequence(vec![Value::String("a".into())]));
}

#[test]
fn value_serializer_path_is_available() {
    use serde::Serialize as _;

    let value = 7_u8.serialize(clash_verge_yaml::value::Serializer).unwrap();
    assert_eq!(value.as_u64(), Some(7));
}

#[test]
fn reader_and_writer_entry_points() {
    use std::collections::BTreeMap;

    let mapping: BTreeMap<String, u64> = clash_verge_yaml::from_reader(b"a: 1\n".as_slice()).unwrap();
    assert_eq!(mapping.get("a"), Some(&1));

    let mut buffer = Vec::new();
    clash_verge_yaml::to_writer(&mut buffer, &mapping).unwrap();
    let reparsed: BTreeMap<String, u64> = clash_verge_yaml::from_str(std::str::from_utf8(&buffer).unwrap()).unwrap();
    assert_eq!(reparsed, mapping);

    struct Failing;
    impl std::io::Write for Failing {
        fn write(&mut self, _: &[u8]) -> std::io::Result<usize> {
            Err(std::io::Error::other("boom"))
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    let error = clash_verge_yaml::to_writer(Failing, &mapping).unwrap_err();
    assert!(matches!(error, clash_verge_yaml::Error::Io(_)));
    assert!(error.location().is_none());
}

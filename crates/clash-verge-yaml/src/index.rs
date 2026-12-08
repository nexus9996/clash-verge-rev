//! Sealed indexing traits mirroring `serde_yaml_ng::value::Index` and
//! `serde_yaml_ng::mapping::Index`.
//!
//! The panicking branches only run from `IndexMut`, matching upstream semantics:
//! immutable indexing falls back to `Value::Null` instead.

#![allow(clippy::panic, reason = "IndexMut mirrors serde_yaml_ng's panicking semantics")]

use crate::{Mapping, Number, Value};
use std::hash::{Hash, Hasher};

mod sealed {
    pub trait Sealed {}
}

/// A type usable to index into a [`Value`].
pub trait Index: sealed::Sealed {
    #[doc(hidden)]
    fn index_into<'v>(&self, value: &'v Value) -> Option<&'v Value>;

    #[doc(hidden)]
    fn index_into_mut<'v>(&self, value: &'v mut Value) -> Option<&'v mut Value>;

    #[doc(hidden)]
    fn index_or_insert<'v>(&self, value: &'v mut Value) -> &'v mut Value;
}

/// A type usable as a key into a [`Mapping`].
pub trait MappingIndex: sealed::Sealed {
    #[doc(hidden)]
    fn is_key_into(&self, mapping: &Mapping) -> bool;

    #[doc(hidden)]
    fn index_into<'a>(&self, mapping: &'a Mapping) -> Option<&'a Value>;

    #[doc(hidden)]
    fn index_into_mut<'a>(&self, mapping: &'a mut Mapping) -> Option<&'a mut Value>;

    #[doc(hidden)]
    fn swap_remove_from(&self, mapping: &mut Mapping) -> Option<Value>;

    #[doc(hidden)]
    fn swap_remove_entry_from(&self, mapping: &mut Mapping) -> Option<(Value, Value)>;

    #[doc(hidden)]
    fn shift_remove_from(&self, mapping: &mut Mapping) -> Option<Value>;

    #[doc(hidden)]
    fn shift_remove_entry_from(&self, mapping: &mut Mapping) -> Option<(Value, Value)>;
}

/// Query key for `&str` lookups whose hash matches `Value::String`'s hash.
struct StrKey<'a>(&'a str);

impl Hash for StrKey<'_> {
    fn hash<H: Hasher>(&self, state: &mut H) {
        3u8.hash(state);
        self.0.hash(state);
    }
}

impl indexmap::Equivalent<Value> for StrKey<'_> {
    fn equivalent(&self, key: &Value) -> bool {
        matches!(key, Value::String(value) if value == self.0)
    }
}

const fn number_key(index: usize) -> Value {
    Value::Number(Number::PosInt(index as u64))
}

const fn describe(value: &Value) -> &'static str {
    match value {
        Value::Null => "null",
        Value::Bool(_) => "boolean",
        Value::Number(_) => "number",
        Value::String(_) => "string",
        Value::Sequence(_) => "sequence",
        Value::Mapping(_) => "mapping",
        Value::Tagged(_) => "tagged value",
    }
}

impl Index for usize {
    fn index_into<'v>(&self, value: &'v Value) -> Option<&'v Value> {
        match value.untag_ref() {
            Value::Sequence(values) => values.get(*self),
            Value::Mapping(mapping) => mapping.get(number_key(*self)),
            _ => None,
        }
    }

    fn index_into_mut<'v>(&self, value: &'v mut Value) -> Option<&'v mut Value> {
        match value.untag_mut() {
            Value::Sequence(values) => values.get_mut(*self),
            Value::Mapping(mapping) => mapping.get_mut(number_key(*self)),
            _ => None,
        }
    }

    fn index_or_insert<'v>(&self, mut value: &'v mut Value) -> &'v mut Value {
        loop {
            match value {
                Value::Sequence(values) => {
                    let len = values.len();
                    return values
                        .get_mut(*self)
                        .unwrap_or_else(|| panic!("cannot access index {self} of YAML sequence of length {len}"));
                }
                Value::Mapping(mapping) => {
                    return mapping.entry(number_key(*self)).or_insert(Value::Null);
                }
                Value::Tagged(tagged) => value = &mut tagged.value,
                other => panic!("cannot access index {self} of YAML {}", describe(other)),
            }
        }
    }
}

impl Index for Value {
    fn index_into<'v>(&self, value: &'v Value) -> Option<&'v Value> {
        value.untag_ref().as_mapping()?.get(self)
    }

    fn index_into_mut<'v>(&self, value: &'v mut Value) -> Option<&'v mut Value> {
        value.untag_mut().as_mapping_mut()?.get_mut(self)
    }

    fn index_or_insert<'v>(&self, mut value: &'v mut Value) -> &'v mut Value {
        if value.is_null() {
            *value = Self::Mapping(Mapping::new());
        }
        loop {
            match value {
                Self::Mapping(mapping) => {
                    return mapping.entry(self.clone()).or_insert(Self::Null);
                }
                Self::Tagged(tagged) => value = &mut tagged.value,
                other => panic!("cannot access key {self:?} in YAML {}", describe(other)),
            }
        }
    }
}

impl Index for str {
    fn index_into<'v>(&self, value: &'v Value) -> Option<&'v Value> {
        value.untag_ref().as_mapping()?.get(self)
    }

    fn index_into_mut<'v>(&self, value: &'v mut Value) -> Option<&'v mut Value> {
        value.untag_mut().as_mapping_mut()?.get_mut(self)
    }

    fn index_or_insert<'v>(&self, mut value: &'v mut Value) -> &'v mut Value {
        if value.is_null() {
            *value = Value::Mapping(Mapping::new());
        }
        loop {
            match value {
                Value::Mapping(mapping) => {
                    return mapping.entry(Value::String(self.to_owned())).or_insert(Value::Null);
                }
                Value::Tagged(tagged) => value = &mut tagged.value,
                other => panic!("cannot access key {self:?} in YAML {}", describe(other)),
            }
        }
    }
}

impl Index for String {
    fn index_into<'v>(&self, value: &'v Value) -> Option<&'v Value> {
        <str as Index>::index_into(self.as_str(), value)
    }

    fn index_into_mut<'v>(&self, value: &'v mut Value) -> Option<&'v mut Value> {
        <str as Index>::index_into_mut(self.as_str(), value)
    }

    fn index_or_insert<'v>(&self, value: &'v mut Value) -> &'v mut Value {
        <str as Index>::index_or_insert(self.as_str(), value)
    }
}

impl Index for &Value {
    fn index_into<'v>(&self, value: &'v Value) -> Option<&'v Value> {
        <Value as Index>::index_into(*self, value)
    }

    fn index_into_mut<'v>(&self, value: &'v mut Value) -> Option<&'v mut Value> {
        <Value as Index>::index_into_mut(*self, value)
    }

    fn index_or_insert<'v>(&self, value: &'v mut Value) -> &'v mut Value {
        <Value as Index>::index_or_insert(*self, value)
    }
}

impl Index for &str {
    fn index_into<'v>(&self, value: &'v Value) -> Option<&'v Value> {
        <str as Index>::index_into(*self, value)
    }

    fn index_into_mut<'v>(&self, value: &'v mut Value) -> Option<&'v mut Value> {
        <str as Index>::index_into_mut(*self, value)
    }

    fn index_or_insert<'v>(&self, value: &'v mut Value) -> &'v mut Value {
        <str as Index>::index_or_insert(*self, value)
    }
}

impl Index for &String {
    fn index_into<'v>(&self, value: &'v Value) -> Option<&'v Value> {
        <String as Index>::index_into(*self, value)
    }

    fn index_into_mut<'v>(&self, value: &'v mut Value) -> Option<&'v mut Value> {
        <String as Index>::index_into_mut(*self, value)
    }

    fn index_or_insert<'v>(&self, value: &'v mut Value) -> &'v mut Value {
        <String as Index>::index_or_insert(*self, value)
    }
}

impl MappingIndex for Value {
    fn is_key_into(&self, mapping: &Mapping) -> bool {
        mapping.0.contains_key(self)
    }

    fn index_into<'a>(&self, mapping: &'a Mapping) -> Option<&'a Value> {
        mapping.0.get(self)
    }

    fn index_into_mut<'a>(&self, mapping: &'a mut Mapping) -> Option<&'a mut Value> {
        mapping.0.get_mut(self)
    }

    fn swap_remove_from(&self, mapping: &mut Mapping) -> Option<Value> {
        mapping.0.swap_remove(self)
    }

    fn swap_remove_entry_from(&self, mapping: &mut Mapping) -> Option<(Value, Value)> {
        mapping.0.swap_remove_entry(self)
    }

    fn shift_remove_from(&self, mapping: &mut Mapping) -> Option<Value> {
        mapping.0.shift_remove(self)
    }

    fn shift_remove_entry_from(&self, mapping: &mut Mapping) -> Option<(Value, Value)> {
        mapping.0.shift_remove_entry(self)
    }
}

impl MappingIndex for str {
    fn is_key_into(&self, mapping: &Mapping) -> bool {
        mapping.0.contains_key(&StrKey(self))
    }

    fn index_into<'a>(&self, mapping: &'a Mapping) -> Option<&'a Value> {
        mapping.0.get(&StrKey(self))
    }

    fn index_into_mut<'a>(&self, mapping: &'a mut Mapping) -> Option<&'a mut Value> {
        mapping.0.get_mut(&StrKey(self))
    }

    fn swap_remove_from(&self, mapping: &mut Mapping) -> Option<Value> {
        mapping.0.swap_remove(&StrKey(self))
    }

    fn swap_remove_entry_from(&self, mapping: &mut Mapping) -> Option<(Value, Value)> {
        mapping.0.swap_remove_entry(&StrKey(self))
    }

    fn shift_remove_from(&self, mapping: &mut Mapping) -> Option<Value> {
        mapping.0.shift_remove(&StrKey(self))
    }

    fn shift_remove_entry_from(&self, mapping: &mut Mapping) -> Option<(Value, Value)> {
        mapping.0.shift_remove_entry(&StrKey(self))
    }
}

impl MappingIndex for String {
    fn is_key_into(&self, mapping: &Mapping) -> bool {
        <str as MappingIndex>::is_key_into(self.as_str(), mapping)
    }

    fn index_into<'a>(&self, mapping: &'a Mapping) -> Option<&'a Value> {
        <str as MappingIndex>::index_into(self.as_str(), mapping)
    }

    fn index_into_mut<'a>(&self, mapping: &'a mut Mapping) -> Option<&'a mut Value> {
        <str as MappingIndex>::index_into_mut(self.as_str(), mapping)
    }

    fn swap_remove_from(&self, mapping: &mut Mapping) -> Option<Value> {
        <str as MappingIndex>::swap_remove_from(self.as_str(), mapping)
    }

    fn swap_remove_entry_from(&self, mapping: &mut Mapping) -> Option<(Value, Value)> {
        <str as MappingIndex>::swap_remove_entry_from(self.as_str(), mapping)
    }

    fn shift_remove_from(&self, mapping: &mut Mapping) -> Option<Value> {
        <str as MappingIndex>::shift_remove_from(self.as_str(), mapping)
    }

    fn shift_remove_entry_from(&self, mapping: &mut Mapping) -> Option<(Value, Value)> {
        <str as MappingIndex>::shift_remove_entry_from(self.as_str(), mapping)
    }
}

impl MappingIndex for &Value {
    fn is_key_into(&self, mapping: &Mapping) -> bool {
        <Value as MappingIndex>::is_key_into(*self, mapping)
    }

    fn index_into<'a>(&self, mapping: &'a Mapping) -> Option<&'a Value> {
        <Value as MappingIndex>::index_into(*self, mapping)
    }

    fn index_into_mut<'a>(&self, mapping: &'a mut Mapping) -> Option<&'a mut Value> {
        <Value as MappingIndex>::index_into_mut(*self, mapping)
    }

    fn swap_remove_from(&self, mapping: &mut Mapping) -> Option<Value> {
        <Value as MappingIndex>::swap_remove_from(*self, mapping)
    }

    fn swap_remove_entry_from(&self, mapping: &mut Mapping) -> Option<(Value, Value)> {
        <Value as MappingIndex>::swap_remove_entry_from(*self, mapping)
    }

    fn shift_remove_from(&self, mapping: &mut Mapping) -> Option<Value> {
        <Value as MappingIndex>::shift_remove_from(*self, mapping)
    }

    fn shift_remove_entry_from(&self, mapping: &mut Mapping) -> Option<(Value, Value)> {
        <Value as MappingIndex>::shift_remove_entry_from(*self, mapping)
    }
}

impl MappingIndex for &str {
    fn is_key_into(&self, mapping: &Mapping) -> bool {
        <str as MappingIndex>::is_key_into(*self, mapping)
    }

    fn index_into<'a>(&self, mapping: &'a Mapping) -> Option<&'a Value> {
        <str as MappingIndex>::index_into(*self, mapping)
    }

    fn index_into_mut<'a>(&self, mapping: &'a mut Mapping) -> Option<&'a mut Value> {
        <str as MappingIndex>::index_into_mut(*self, mapping)
    }

    fn swap_remove_from(&self, mapping: &mut Mapping) -> Option<Value> {
        <str as MappingIndex>::swap_remove_from(*self, mapping)
    }

    fn swap_remove_entry_from(&self, mapping: &mut Mapping) -> Option<(Value, Value)> {
        <str as MappingIndex>::swap_remove_entry_from(*self, mapping)
    }

    fn shift_remove_from(&self, mapping: &mut Mapping) -> Option<Value> {
        <str as MappingIndex>::shift_remove_from(*self, mapping)
    }

    fn shift_remove_entry_from(&self, mapping: &mut Mapping) -> Option<(Value, Value)> {
        <str as MappingIndex>::shift_remove_entry_from(*self, mapping)
    }
}

impl MappingIndex for &String {
    fn is_key_into(&self, mapping: &Mapping) -> bool {
        <String as MappingIndex>::is_key_into(*self, mapping)
    }

    fn index_into<'a>(&self, mapping: &'a Mapping) -> Option<&'a Value> {
        <String as MappingIndex>::index_into(*self, mapping)
    }

    fn index_into_mut<'a>(&self, mapping: &'a mut Mapping) -> Option<&'a mut Value> {
        <String as MappingIndex>::index_into_mut(*self, mapping)
    }

    fn swap_remove_from(&self, mapping: &mut Mapping) -> Option<Value> {
        <String as MappingIndex>::swap_remove_from(*self, mapping)
    }

    fn swap_remove_entry_from(&self, mapping: &mut Mapping) -> Option<(Value, Value)> {
        <String as MappingIndex>::swap_remove_entry_from(*self, mapping)
    }

    fn shift_remove_from(&self, mapping: &mut Mapping) -> Option<Value> {
        <String as MappingIndex>::shift_remove_from(*self, mapping)
    }

    fn shift_remove_entry_from(&self, mapping: &mut Mapping) -> Option<(Value, Value)> {
        <String as MappingIndex>::shift_remove_entry_from(*self, mapping)
    }
}

impl sealed::Sealed for usize {}
impl sealed::Sealed for Value {}
impl sealed::Sealed for str {}
impl sealed::Sealed for String {}
impl sealed::Sealed for &Value {}
impl sealed::Sealed for &str {}
impl sealed::Sealed for &String {}

impl<I: MappingIndex> std::ops::Index<I> for Mapping {
    type Output = Value;

    fn index(&self, index: I) -> &Self::Output {
        match index.index_into(self) {
            Some(value) => value,
            None => panic!("no entry found for key"),
        }
    }
}

impl<I: MappingIndex> std::ops::IndexMut<I> for Mapping {
    fn index_mut(&mut self, index: I) -> &mut Self::Output {
        match index.index_into_mut(self) {
            Some(value) => value,
            None => panic!("no entry found for key"),
        }
    }
}

impl Index for &&str {
    fn index_into<'v>(&self, value: &'v Value) -> Option<&'v Value> {
        <&str as Index>::index_into(*self, value)
    }

    fn index_into_mut<'v>(&self, value: &'v mut Value) -> Option<&'v mut Value> {
        <&str as Index>::index_into_mut(*self, value)
    }

    fn index_or_insert<'v>(&self, value: &'v mut Value) -> &'v mut Value {
        <&str as Index>::index_or_insert(*self, value)
    }
}

impl MappingIndex for &&str {
    fn is_key_into(&self, mapping: &Mapping) -> bool {
        <&str as MappingIndex>::is_key_into(*self, mapping)
    }

    fn index_into<'a>(&self, mapping: &'a Mapping) -> Option<&'a Value> {
        <&str as MappingIndex>::index_into(*self, mapping)
    }

    fn index_into_mut<'a>(&self, mapping: &'a mut Mapping) -> Option<&'a mut Value> {
        <&str as MappingIndex>::index_into_mut(*self, mapping)
    }

    fn swap_remove_from(&self, mapping: &mut Mapping) -> Option<Value> {
        <&str as MappingIndex>::swap_remove_from(*self, mapping)
    }

    fn swap_remove_entry_from(&self, mapping: &mut Mapping) -> Option<(Value, Value)> {
        <&str as MappingIndex>::swap_remove_entry_from(*self, mapping)
    }

    fn shift_remove_from(&self, mapping: &mut Mapping) -> Option<Value> {
        <&str as MappingIndex>::shift_remove_from(*self, mapping)
    }

    fn shift_remove_entry_from(&self, mapping: &mut Mapping) -> Option<(Value, Value)> {
        <&str as MappingIndex>::shift_remove_entry_from(*self, mapping)
    }
}

impl sealed::Sealed for &&str {}

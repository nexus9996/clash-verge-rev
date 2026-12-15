//! Ordered YAML value model.

pub use crate::index::Index;
use crate::index::MappingIndex;
pub use crate::tagged::{Tag, TaggedValue};
use crate::{Error, MergeError};
use indexmap::IndexMap;
use serde::de::{MapAccess, SeqAccess, Visitor};
use serde::{Deserialize, Deserializer, Serialize, Serializer as SerdeSerializer};
use std::cmp::Ordering;
use std::collections::hash_map::DefaultHasher;
use std::fmt;
use std::hash::{Hash, Hasher};

pub use crate::Sequence;
pub use crate::value_ser::ValueSerializer as Serializer;
pub use crate::{from_value, to_value};

/// Numeric scalar.
#[derive(Clone, Copy, Debug)]
pub enum Number {
    PosInt(u64),
    NegInt(i64),
    Float(f64),
}

impl Number {
    #[must_use]
    pub const fn as_u64(self) -> Option<u64> {
        match self {
            Self::PosInt(value) => Some(value),
            Self::NegInt(_) | Self::Float(_) => None,
        }
    }

    #[must_use]
    pub const fn as_i64(self) -> Option<i64> {
        match self {
            Self::PosInt(value) => {
                if value <= i64::MAX as u64 {
                    Some(value as i64)
                } else {
                    None
                }
            }
            Self::NegInt(value) => Some(value),
            Self::Float(_) => None,
        }
    }

    #[must_use]
    pub const fn as_f64(self) -> Option<f64> {
        match self {
            Self::PosInt(value) => Some(value as f64),
            Self::NegInt(value) => Some(value as f64),
            Self::Float(value) => Some(value),
        }
    }

    #[must_use]
    pub const fn is_u64(self) -> bool {
        matches!(self, Self::PosInt(_))
    }

    #[must_use]
    pub const fn is_i64(self) -> bool {
        match self {
            Self::PosInt(value) => value <= i64::MAX as u64,
            Self::NegInt(_) => true,
            Self::Float(_) => false,
        }
    }

    #[must_use]
    pub const fn is_f64(self) -> bool {
        matches!(self, Self::Float(_))
    }

    #[must_use]
    pub const fn is_nan(self) -> bool {
        matches!(self, Self::Float(value) if value.is_nan())
    }

    #[must_use]
    pub const fn is_infinite(self) -> bool {
        matches!(self, Self::Float(value) if value.is_infinite())
    }

    #[must_use]
    pub const fn is_finite(self) -> bool {
        match self {
            Self::PosInt(_) | Self::NegInt(_) => true,
            Self::Float(value) => value.is_finite(),
        }
    }

    pub(crate) fn total_cmp(self, other: Self) -> Ordering {
        match (self, other) {
            (Self::PosInt(left), Self::PosInt(right)) => left.cmp(&right),
            (Self::NegInt(left), Self::NegInt(right)) => left.cmp(&right),
            (Self::NegInt(_), Self::PosInt(_)) => Ordering::Less,
            (Self::PosInt(_), Self::NegInt(_)) => Ordering::Greater,
            (Self::Float(left), Self::Float(right)) => left.partial_cmp(&right).unwrap_or_else(|| {
                if !left.is_nan() {
                    Ordering::Less
                } else if !right.is_nan() {
                    Ordering::Greater
                } else {
                    Ordering::Equal
                }
            }),
            (_, Self::Float(_)) => Ordering::Less,
            (Self::Float(_), _) => Ordering::Greater,
        }
    }
}

impl PartialOrd for Number {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        match (self, other) {
            (Self::Float(left), Self::Float(right)) => {
                if left.is_nan() && right.is_nan() {
                    Some(Ordering::Equal)
                } else {
                    left.partial_cmp(right)
                }
            }
            _ => Some(self.total_cmp(*other)),
        }
    }
}

impl PartialEq for Number {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::PosInt(left), Self::PosInt(right)) => left == right,
            (Self::NegInt(left), Self::NegInt(right)) => left == right,
            (Self::Float(left), Self::Float(right)) => left.to_bits() == right.to_bits(),
            _ => false,
        }
    }
}

impl Eq for Number {}

impl Hash for Number {
    fn hash<H: Hasher>(&self, state: &mut H) {
        match self {
            Self::PosInt(value) => {
                0u8.hash(state);
                value.hash(state);
            }
            Self::NegInt(value) => {
                1u8.hash(state);
                value.hash(state);
            }
            Self::Float(value) => {
                2u8.hash(state);
                value.to_bits().hash(state);
            }
        }
    }
}

impl fmt::Display for Number {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::PosInt(value) => write!(formatter, "{value}"),
            Self::NegInt(value) => write!(formatter, "{value}"),
            Self::Float(value) if value.is_nan() => formatter.write_str(".nan"),
            Self::Float(value) if value.is_infinite() => {
                formatter.write_str(if value.is_sign_negative() { "-.inf" } else { ".inf" })
            }
            Self::Float(value) => formatter.write_str(ryu::Buffer::new().format_finite(*value)),
        }
    }
}

impl Serialize for Number {
    fn serialize<S: SerdeSerializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            Self::PosInt(value) => serializer.serialize_u64(*value),
            Self::NegInt(value) => serializer.serialize_i64(*value),
            Self::Float(value) => serializer.serialize_f64(*value),
        }
    }
}

impl<'de> Deserialize<'de> for Number {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct NumberVisitor;

        impl Visitor<'_> for NumberVisitor {
            type Value = Number;

            fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.write_str("a YAML number")
            }

            fn visit_u64<E>(self, value: u64) -> Result<Self::Value, E> {
                Ok(Number::PosInt(value))
            }

            fn visit_i64<E>(self, value: i64) -> Result<Self::Value, E> {
                Ok(if value < 0 {
                    Number::NegInt(value)
                } else {
                    Number::PosInt(value as u64)
                })
            }

            fn visit_f64<E>(self, value: f64) -> Result<Self::Value, E> {
                Ok(Number::Float(value))
            }
        }

        deserializer.deserialize_any(NumberVisitor)
    }
}

macro_rules! number_from_unsigned {
    ($($ty:ty),+ $(,)?) => {
        $(
            impl From<$ty> for Number {
                fn from(value: $ty) -> Self {
                    Self::PosInt(value as u64)
                }
            }
        )+
    };
}

number_from_unsigned!(u8, u16, u32, u64, usize);

macro_rules! number_from_signed {
    ($($ty:ty),+ $(,)?) => {
        $(
            impl From<$ty> for Number {
                fn from(value: $ty) -> Self {
                    let value = value as i64;
                    if value < 0 {
                        Self::NegInt(value)
                    } else {
                        Self::PosInt(value as u64)
                    }
                }
            }
        )+
    };
}

number_from_signed!(i8, i16, i32, i64, isize);

impl From<f32> for Number {
    fn from(value: f32) -> Self {
        Self::Float(f64::from(value))
    }
}

impl From<f64> for Number {
    fn from(value: f64) -> Self {
        Self::Float(value)
    }
}

impl std::str::FromStr for Number {
    type Err = Error;

    fn from_str(repr: &str) -> Result<Self, Self::Err> {
        match crate::from_str::<Value>(repr)? {
            Value::Number(number) => Ok(number),
            _ => Err(Error::Message("failed to parse number".into())),
        }
    }
}

/// Any YAML value.
#[derive(Clone, Debug, Default, PartialEq, Eq, PartialOrd)]
pub enum Value {
    #[default]
    Null,
    Bool(bool),
    Number(Number),
    String(String),
    Sequence(Vec<Self>),
    Mapping(Mapping),
    /// A tagged value. The parser never builds this variant; see
    /// [`crate::TaggedValue`].
    Tagged(Box<TaggedValue>),
}

impl Hash for Value {
    fn hash<H: Hasher>(&self, state: &mut H) {
        match self {
            Self::Null => 0u8.hash(state),
            Self::Bool(value) => {
                1u8.hash(state);
                value.hash(state);
            }
            Self::Number(value) => {
                2u8.hash(state);
                value.hash(state);
            }
            Self::String(value) => {
                3u8.hash(state);
                value.hash(state);
            }
            Self::Sequence(value) => {
                4u8.hash(state);
                value.hash(state);
            }
            Self::Mapping(value) => {
                5u8.hash(state);
                value.hash(state);
            }
            Self::Tagged(value) => {
                6u8.hash(state);
                value.hash(state);
            }
        }
    }
}

impl Value {
    #[must_use]
    pub const fn is_null(&self) -> bool {
        matches!(self, Self::Null)
    }

    #[must_use]
    pub const fn as_null(&self) -> Option<()> {
        match self {
            Self::Null => Some(()),
            _ => None,
        }
    }

    #[must_use]
    pub const fn is_bool(&self) -> bool {
        matches!(self, Self::Bool(_))
    }

    #[must_use]
    pub const fn is_number(&self) -> bool {
        matches!(self, Self::Number(_))
    }

    #[must_use]
    pub const fn is_string(&self) -> bool {
        matches!(self, Self::String(_))
    }

    #[must_use]
    pub const fn is_sequence(&self) -> bool {
        matches!(self, Self::Sequence(_))
    }

    #[must_use]
    pub const fn is_mapping(&self) -> bool {
        matches!(self, Self::Mapping(_))
    }

    #[must_use]
    pub const fn as_bool(&self) -> Option<bool> {
        match self {
            Self::Bool(value) => Some(*value),
            _ => None,
        }
    }

    #[must_use]
    pub const fn as_number(&self) -> Option<Number> {
        match self {
            Self::Number(value) => Some(*value),
            _ => None,
        }
    }

    #[must_use]
    pub const fn as_u64(&self) -> Option<u64> {
        match self.as_number() {
            Some(number) => number.as_u64(),
            None => None,
        }
    }

    #[must_use]
    pub const fn as_i64(&self) -> Option<i64> {
        match self.as_number() {
            Some(number) => number.as_i64(),
            None => None,
        }
    }

    #[must_use]
    pub const fn as_f64(&self) -> Option<f64> {
        match self.as_number() {
            Some(number) => number.as_f64(),
            None => None,
        }
    }

    #[must_use]
    pub const fn is_i64(&self) -> bool {
        self.as_i64().is_some()
    }

    #[must_use]
    pub const fn is_u64(&self) -> bool {
        self.as_u64().is_some()
    }

    #[must_use]
    pub const fn is_f64(&self) -> bool {
        matches!(self, Self::Number(Number::Float(_)))
    }

    #[must_use]
    pub const fn as_str(&self) -> Option<&str> {
        match self {
            Self::String(value) => Some(value.as_str()),
            _ => None,
        }
    }

    #[must_use]
    pub const fn as_sequence(&self) -> Option<&Vec<Self>> {
        match self {
            Self::Sequence(value) => Some(value),
            _ => None,
        }
    }

    pub const fn as_sequence_mut(&mut self) -> Option<&mut Vec<Self>> {
        match self {
            Self::Sequence(value) => Some(value),
            _ => None,
        }
    }

    #[must_use]
    pub const fn as_mapping(&self) -> Option<&Mapping> {
        match self {
            Self::Mapping(value) => Some(value),
            _ => None,
        }
    }

    pub const fn as_mapping_mut(&mut self) -> Option<&mut Mapping> {
        match self {
            Self::Mapping(value) => Some(value),
            _ => None,
        }
    }

    #[must_use]
    pub fn get<I: Index>(&self, index: I) -> Option<&Self> {
        index.index_into(self)
    }

    pub fn get_mut<I: Index>(&mut self, index: I) -> Option<&mut Self> {
        index.index_into_mut(self)
    }

    /// Replaces the value with [`Value::Null`] and returns the old one.
    pub fn take(&mut self) -> Self {
        std::mem::take(self)
    }

    /// Strips any wrapper tags.
    #[must_use]
    pub(crate) fn untag_ref(&self) -> &Self {
        let mut current = self;
        while let Self::Tagged(tagged) = current {
            current = &tagged.value;
        }
        current
    }

    /// Strips any wrapper tags, mutably.
    pub(crate) fn untag_mut(&mut self) -> &mut Self {
        let mut current = self;
        loop {
            match current {
                Self::Tagged(tagged) => current = &mut tagged.value,
                _ => return current,
            }
        }
    }

    /// Expands `<<` merge keys in this value and its descendants.
    ///
    /// Explicit keys win over merged ones; merge sources are applied in order.
    ///
    /// # Errors
    ///
    /// Returns an error when a merge source is not a mapping or sequence of
    /// mappings, mirroring `serde_yaml_ng`.
    pub fn apply_merge(&mut self) -> Result<(), Error> {
        let mut stack = vec![self];
        while let Some(node) = stack.pop() {
            match node {
                Self::Mapping(mapping) => {
                    // A merge source can itself carry `<<`; expand inserted merges too so no
                    // literal merge key remains in the result.
                    while let Some(merge) = mapping.remove("<<") {
                        Self::merge_value(mapping, merge)?;
                    }
                    stack.extend(mapping.values_mut());
                }
                Self::Sequence(sequence) => stack.extend(sequence),
                Self::Tagged(tagged) => stack.push(&mut tagged.value),
                _ => {}
            }
        }
        Ok(())
    }

    fn merge_value(mapping: &mut Mapping, merge: Self) -> Result<(), Error> {
        match merge {
            Self::Mapping(merge) => Self::merge_mapping(mapping, merge),
            Self::Sequence(sequence) => Self::merge_sequence(mapping, sequence)?,
            Self::Tagged(_) => return Err(Error::Merge(MergeError::TaggedInMerge)),
            _ => return Err(Error::Merge(MergeError::ScalarInMerge)),
        }
        Ok(())
    }

    fn merge_mapping(mapping: &mut Mapping, merge: Mapping) {
        for (key, value) in merge {
            mapping.entry(key).or_insert(value);
        }
    }

    fn merge_sequence(mapping: &mut Mapping, sequence: Vec<Self>) -> Result<(), Error> {
        for value in sequence {
            match value {
                Self::Mapping(merge) => Self::merge_mapping(mapping, merge),
                Self::Sequence(_) => return Err(Error::Merge(MergeError::SequenceInMergeElement)),
                Self::Tagged(_) => return Err(Error::Merge(MergeError::TaggedInMerge)),
                _ => return Err(Error::Merge(MergeError::ScalarInMergeElement)),
            }
        }
        Ok(())
    }
}

impl<I: Index> std::ops::Index<I> for Value {
    type Output = Self;

    fn index(&self, index: I) -> &Self::Output {
        static NULL: Value = Value::Null;
        index.index_into(self).unwrap_or(&NULL)
    }
}

impl<I: Index> std::ops::IndexMut<I> for Value {
    fn index_mut(&mut self, index: I) -> &mut Self::Output {
        index.index_or_insert(self)
    }
}

impl Serialize for Value {
    fn serialize<S: SerdeSerializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            Self::Null => serializer.serialize_unit(),
            Self::Bool(value) => serializer.serialize_bool(*value),
            Self::Number(value) => value.serialize(serializer),
            Self::String(value) => serializer.serialize_str(value),
            Self::Sequence(value) => value.serialize(serializer),
            Self::Mapping(value) => value.serialize(serializer),
            Self::Tagged(value) => value.serialize(serializer),
        }
    }
}

/// Parses the plain body of a node, ignoring any tag.
struct ValueVisitor;

impl<'de> Visitor<'de> for ValueVisitor {
    type Value = Value;

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("any YAML value")
    }

    fn visit_unit<E>(self) -> Result<Self::Value, E> {
        Ok(Value::Null)
    }

    fn visit_none<E>(self) -> Result<Self::Value, E> {
        Ok(Value::Null)
    }

    fn visit_some<D: Deserializer<'de>>(self, deserializer: D) -> Result<Self::Value, D::Error> {
        Value::deserialize(deserializer)
    }

    fn visit_bool<E>(self, value: bool) -> Result<Self::Value, E> {
        Ok(Value::Bool(value))
    }

    fn visit_i64<E>(self, value: i64) -> Result<Self::Value, E> {
        Ok(Value::Number(if value < 0 {
            Number::NegInt(value)
        } else {
            Number::PosInt(value as u64)
        }))
    }

    fn visit_u64<E>(self, value: u64) -> Result<Self::Value, E> {
        Ok(Value::Number(Number::PosInt(value)))
    }

    fn visit_f64<E>(self, value: f64) -> Result<Self::Value, E> {
        Ok(Value::Number(Number::Float(value)))
    }

    fn visit_str<E>(self, value: &str) -> Result<Self::Value, E> {
        Ok(Value::String(value.to_owned()))
    }

    fn visit_string<E>(self, value: String) -> Result<Self::Value, E> {
        Ok(Value::String(value))
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut sequence: A) -> Result<Self::Value, A::Error> {
        let mut values = Vec::new();
        while let Some(value) = sequence.next_element()? {
            values.push(value);
        }
        Ok(Value::Sequence(values))
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
        let mut mapping = Mapping::new();
        while let Some((key, value)) = map.next_entry()? {
            mapping.insert(key, value);
        }
        Ok(Value::Mapping(mapping))
    }
}

struct PlainValue(Value);

impl<'de> Deserialize<'de> for PlainValue {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_any(ValueVisitor).map(Self)
    }
}

/// `serde-saphyr` exposes tags through the `__yaml_tagged` newtype protocol.
struct TaggedVisitor;

impl<'de> Visitor<'de> for TaggedVisitor {
    type Value = Value;

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("any YAML value")
    }

    fn visit_newtype_struct<D: Deserializer<'de>>(self, deserializer: D) -> Result<Self::Value, D::Error> {
        deserializer.deserialize_any(ValueVisitor)
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut sequence: A) -> Result<Self::Value, A::Error> {
        let PlainValue(value) = sequence
            .next_element()?
            .ok_or_else(|| serde::de::Error::custom("missing tagged value"))?;
        let tag: Option<String> = sequence.next_element()?;
        Ok(match tag {
            Some(tag) => Value::Tagged(Box::new(TaggedValue {
                tag: Tag::new(tag),
                value,
            })),
            None => value,
        })
    }
}

impl<'de> Deserialize<'de> for Value {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_newtype_struct("__yaml_tagged", TaggedVisitor)
    }
}

macro_rules! from_int {
    ($($ty:ty),+ $(,)?) => {
        $(
            impl From<$ty> for Value {
                fn from(value: $ty) -> Self {
                    Self::Number(Number::PosInt(value as u64))
                }
            }
        )+
    };
}

from_int!(u8, u16, u32, u64, usize);

macro_rules! from_negative_int {
    ($($ty:ty),+ $(,)?) => {
        $(
            impl From<$ty> for Value {
                fn from(value: $ty) -> Self {
                    let value = value as i64;
                    Self::Number(if value < 0 {
                        Number::NegInt(value)
                    } else {
                        Number::PosInt(value as u64)
                    })
                }
            }
        )+
    };
}

from_negative_int!(i8, i16, i32, i64, isize);

impl From<f32> for Value {
    fn from(value: f32) -> Self {
        Self::Number(Number::Float(f64::from(value)))
    }
}

impl From<f64> for Value {
    fn from(value: f64) -> Self {
        Self::Number(Number::Float(value))
    }
}

impl From<bool> for Value {
    fn from(value: bool) -> Self {
        Self::Bool(value)
    }
}

impl From<&str> for Value {
    fn from(value: &str) -> Self {
        Self::String(value.to_owned())
    }
}

impl From<String> for Value {
    fn from(value: String) -> Self {
        Self::String(value)
    }
}

impl From<Number> for Value {
    fn from(value: Number) -> Self {
        Self::Number(value)
    }
}

impl From<Mapping> for Value {
    fn from(value: Mapping) -> Self {
        Self::Mapping(value)
    }
}

impl<T: Into<Self>> From<Vec<T>> for Value {
    fn from(value: Vec<T>) -> Self {
        Self::Sequence(value.into_iter().map(Into::into).collect())
    }
}

impl<T: Into<Self> + Clone> From<&[T]> for Value {
    fn from(value: &[T]) -> Self {
        Self::Sequence(value.iter().cloned().map(Into::into).collect())
    }
}

impl From<std::borrow::Cow<'_, str>> for Value {
    fn from(value: std::borrow::Cow<'_, str>) -> Self {
        Self::String(value.into_owned())
    }
}

impl<T: Into<Self>> From<Option<T>> for Value {
    fn from(value: Option<T>) -> Self {
        value.map_or(Self::Null, Into::into)
    }
}

impl<T: Into<Self>> FromIterator<T> for Value {
    fn from_iter<I: IntoIterator<Item = T>>(iter: I) -> Self {
        Self::Sequence(iter.into_iter().map(Into::into).collect())
    }
}

/// Ordered YAML mapping.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Mapping(pub(crate) IndexMap<Value, Value>);

impl Mapping {
    #[must_use]
    pub fn new() -> Self {
        Self(IndexMap::new())
    }

    #[must_use]
    pub fn with_capacity(capacity: usize) -> Self {
        Self(IndexMap::with_capacity(capacity))
    }

    pub fn reserve(&mut self, additional: usize) {
        self.0.reserve(additional);
    }

    pub fn shrink_to_fit(&mut self) {
        self.0.shrink_to_fit();
    }

    pub fn insert(&mut self, key: Value, value: Value) -> Option<Value> {
        self.0.insert(key, value)
    }

    #[must_use]
    pub fn contains_key<I: MappingIndex>(&self, key: I) -> bool {
        key.is_key_into(self)
    }

    #[must_use]
    pub fn get<I: MappingIndex>(&self, key: I) -> Option<&Value> {
        key.index_into(self)
    }

    pub fn get_mut<I: MappingIndex>(&mut self, key: I) -> Option<&mut Value> {
        key.index_into_mut(self)
    }

    pub fn entry(&mut self, key: Value) -> indexmap::map::Entry<'_, Value, Value> {
        self.0.entry(key)
    }

    pub fn remove<I: MappingIndex>(&mut self, key: I) -> Option<Value> {
        key.shift_remove_from(self)
    }

    pub fn remove_entry<I: MappingIndex>(&mut self, key: I) -> Option<(Value, Value)> {
        key.shift_remove_entry_from(self)
    }

    pub fn swap_remove<I: MappingIndex>(&mut self, key: I) -> Option<Value> {
        key.swap_remove_from(self)
    }

    pub fn swap_remove_entry<I: MappingIndex>(&mut self, key: I) -> Option<(Value, Value)> {
        key.swap_remove_entry_from(self)
    }

    pub fn shift_remove<I: MappingIndex>(&mut self, key: I) -> Option<Value> {
        key.shift_remove_from(self)
    }

    pub fn shift_remove_entry<I: MappingIndex>(&mut self, key: I) -> Option<(Value, Value)> {
        key.shift_remove_entry_from(self)
    }

    pub fn retain<F>(&mut self, keep: F)
    where
        F: FnMut(&Value, &mut Value) -> bool,
    {
        self.0.retain(keep);
    }

    #[must_use]
    pub fn capacity(&self) -> usize {
        self.0.capacity()
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.0.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn clear(&mut self) {
        self.0.clear();
    }

    pub fn iter(&self) -> crate::mapping::Iter<'_> {
        self.0.iter()
    }

    pub fn iter_mut(&mut self) -> crate::mapping::IterMut<'_> {
        self.0.iter_mut()
    }

    pub fn keys(&self) -> crate::mapping::Keys<'_> {
        self.0.keys()
    }

    pub fn into_keys(self) -> crate::mapping::IntoKeys {
        self.0.into_keys()
    }

    pub fn values(&self) -> crate::mapping::Values<'_> {
        self.0.values()
    }

    pub fn values_mut(&mut self) -> crate::mapping::ValuesMut<'_> {
        self.0.values_mut()
    }

    pub fn into_values(self) -> crate::mapping::IntoValues {
        self.0.into_values()
    }
}

impl PartialOrd for Mapping {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        let mut self_entries: Vec<_> = self.iter().collect();
        let mut other_entries: Vec<_> = other.iter().collect();

        // Keys are unique, so sorting by key gives a canonical entry order.
        let by_key = |left: &(&Value, &Value), right: &(&Value, &Value)| total_cmp(left.0, right.0);
        self_entries.sort_by(by_key);
        other_entries.sort_by(by_key);
        self_entries.partial_cmp(&other_entries)
    }
}

fn total_cmp(left: &Value, right: &Value) -> Ordering {
    match (left, right) {
        (Value::Null, Value::Null) => Ordering::Equal,
        (Value::Null, _) => Ordering::Less,
        (_, Value::Null) => Ordering::Greater,
        (Value::Bool(left), Value::Bool(right)) => left.cmp(right),
        (Value::Bool(_), _) => Ordering::Less,
        (_, Value::Bool(_)) => Ordering::Greater,
        (Value::Number(left), Value::Number(right)) => left.total_cmp(*right),
        (Value::Number(_), _) => Ordering::Less,
        (_, Value::Number(_)) => Ordering::Greater,
        (Value::String(left), Value::String(right)) => left.cmp(right),
        (Value::String(_), _) => Ordering::Less,
        (_, Value::String(_)) => Ordering::Greater,
        (Value::Sequence(left), Value::Sequence(right)) => iter_cmp_by(left.iter(), right.iter(), total_cmp),
        (Value::Sequence(_), _) => Ordering::Less,
        (_, Value::Sequence(_)) => Ordering::Greater,
        (Value::Mapping(left), Value::Mapping(right)) => iter_cmp_by(
            left.iter(),
            right.iter(),
            |(left_key, left_value), (right_key, right_value)| {
                total_cmp(left_key, right_key).then_with(|| total_cmp(left_value, right_value))
            },
        ),
        (Value::Mapping(_), _) => Ordering::Less,
        (_, Value::Mapping(_)) => Ordering::Greater,
        (Value::Tagged(left), Value::Tagged(right)) => left
            .tag
            .cmp(&right.tag)
            .then_with(|| total_cmp(&left.value, &right.value)),
    }
}

fn iter_cmp_by<I, F>(left: I, right: I, mut compare: F) -> Ordering
where
    I: IntoIterator,
    F: FnMut(I::Item, I::Item) -> Ordering,
{
    let mut left = left.into_iter();
    let mut right = right.into_iter();
    loop {
        match (left.next(), right.next()) {
            (None, None) => return Ordering::Equal,
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (Some(left), Some(right)) => match compare(left, right) {
                Ordering::Equal => {}
                ordering => return ordering,
            },
        }
    }
}

impl Hash for Mapping {
    fn hash<H: Hasher>(&self, state: &mut H) {
        // `IndexMap` equality ignores order, so the hash must as well.
        let mut combined = 0u64;
        for (key, value) in &self.0 {
            let mut entry = DefaultHasher::new();
            key.hash(&mut entry);
            value.hash(&mut entry);
            combined ^= entry.finish();
        }
        self.0.len().hash(state);
        combined.hash(state);
    }
}

impl Serialize for Mapping {
    fn serialize<S: SerdeSerializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeMap as _;

        let mut map = serializer.serialize_map(Some(self.0.len()))?;
        for (key, value) in &self.0 {
            map.serialize_entry(key, value)?;
        }
        map.end()
    }
}

impl<'de> Deserialize<'de> for Mapping {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct MappingVisitor;

        impl<'de> Visitor<'de> for MappingVisitor {
            type Value = Mapping;

            fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.write_str("a YAML mapping")
            }

            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
                let mut mapping = Mapping::new();
                while let Some((key, value)) = map.next_entry()? {
                    mapping.insert(key, value);
                }
                Ok(mapping)
            }
        }

        deserializer.deserialize_map(MappingVisitor)
    }
}

impl FromIterator<(Value, Value)> for Mapping {
    fn from_iter<T: IntoIterator<Item = (Value, Value)>>(iter: T) -> Self {
        Self(iter.into_iter().collect())
    }
}

impl Extend<(Value, Value)> for Mapping {
    fn extend<T: IntoIterator<Item = (Value, Value)>>(&mut self, iter: T) {
        self.0.extend(iter);
    }
}

impl IntoIterator for Mapping {
    type Item = (Value, Value);
    type IntoIter = indexmap::map::IntoIter<Value, Value>;

    fn into_iter(self) -> Self::IntoIter {
        self.0.into_iter()
    }
}

impl<'a> IntoIterator for &'a Mapping {
    type Item = (&'a Value, &'a Value);
    type IntoIter = indexmap::map::Iter<'a, Value, Value>;

    fn into_iter(self) -> Self::IntoIter {
        self.0.iter()
    }
}

impl<'a> IntoIterator for &'a mut Mapping {
    type Item = (&'a Value, &'a mut Value);
    type IntoIter = indexmap::map::IterMut<'a, Value, Value>;

    fn into_iter(self) -> Self::IntoIter {
        self.0.iter_mut()
    }
}

#[cfg(test)]
#[allow(clippy::expect_used, reason = "tests assert by panicking")]
mod tests {
    use super::{Mapping, Number, Value};
    use crate::{from_str, to_string, to_value};

    #[test]
    fn scalars_round_trip() {
        let parsed: Value = from_str("- 1\n- true\n- name\n- null\n").expect("parse sequence");
        assert_eq!(
            parsed,
            Value::Sequence(vec![
                Value::Number(Number::PosInt(1)),
                Value::Bool(true),
                Value::String("name".into()),
                Value::Null,
            ])
        );
        let emitted = to_string(&parsed).expect("emit sequence");
        let reparsed: Value = from_str(&emitted).expect("reparse sequence");
        assert_eq!(reparsed, parsed);
    }

    #[test]
    fn mapping_keeps_insertion_order() {
        let mut mapping = Mapping::new();
        mapping.insert("b".into(), 2.into());
        mapping.insert("a".into(), 1.into());
        let keys: Vec<_> = mapping.keys().filter_map(Value::as_str).collect();
        assert_eq!(keys, ["b", "a"]);
    }

    #[test]
    fn lookups_by_str_do_not_allocate_a_key() {
        let mut mapping = Mapping::new();
        mapping.insert("key".into(), "value".into());
        assert_eq!(mapping.get("key").and_then(Value::as_str), Some("value"));
        assert!(mapping.contains_key("key"));
        let value = Value::Mapping(mapping);
        assert_eq!(value["key"].as_str(), Some("value"));
        assert!(value["missing"].is_null());
    }

    #[test]
    fn take_replaces_with_null() {
        let mut value = Value::from(5);
        assert_eq!(value.take(), Value::Number(Number::PosInt(5)));
        assert!(value.is_null());
    }

    #[test]
    fn to_value_uses_the_same_scalar_model() {
        let value = to_value(["one", "two"]).expect("convert array");
        assert_eq!(value.as_sequence().map(Vec::len), Some(2));
    }

    #[test]
    fn nan_eq_is_bitwise_and_hash_consistent() {
        let nan = Number::Float(f64::NAN);
        assert_eq!(nan, Number::Float(f64::NAN));
        assert_ne!(Number::Float(0.0), Number::Float(-0.0));
    }

    #[test]
    fn apply_merge_expands_nested_merge_sources() -> Result<(), crate::Error> {
        let mut inner = Mapping::new();
        inner.insert("y".into(), 1.into());
        let mut outer = Mapping::new();
        outer.insert("<<".into(), Value::Mapping(inner));
        outer.insert("x".into(), 2.into());
        let mut root = Mapping::new();
        root.insert("<<".into(), Value::Mapping(outer));
        root.insert("z".into(), 3.into());

        let mut value = Value::Mapping(root);
        value.apply_merge()?;

        assert!(!value.as_mapping().expect("mapping").contains_key("<<"));
        assert_eq!(value["x"].as_i64(), Some(2));
        assert_eq!(value["y"].as_i64(), Some(1));
        assert_eq!(value["z"].as_i64(), Some(3));
        Ok(())
    }
}

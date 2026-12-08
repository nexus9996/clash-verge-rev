//! Tag support mirroring `serde_yaml_ng::value::{Tag, TaggedValue}`.
//!
//! `serde-saphyr` does not expose YAML tags to typeless visitors, so the parser
//! never builds [`Value::Tagged`]; the type exists so downstream matches and
//! constructed values stay source-compatible.

#![allow(clippy::panic, reason = "Tag::new mirrors serde_yaml_ng's empty-tag panic")]

use crate::Value;
use serde::ser::SerializeTupleStruct as _;
use serde::ser::{Serialize, Serializer};
use serde::{Deserialize, Deserializer};
use std::cmp::Ordering;
use std::fmt;
use std::hash::{Hash, Hasher};

/// A representation of YAML's `!Tag` syntax.
#[derive(Clone)]
pub struct Tag {
    pub(crate) string: String,
}

impl Tag {
    /// Creates a tag. The leading `!` is optional and not significant.
    ///
    /// # Panics
    ///
    /// Panics if the tag is empty, matching `serde_yaml_ng`.
    #[must_use]
    pub fn new(string: impl Into<String>) -> Self {
        let string = string.into();
        assert!(!string.is_empty(), "empty YAML tag is not allowed");
        Self { string }
    }

    fn without_bang(&self) -> &str {
        self.string.strip_prefix('!').unwrap_or(&self.string)
    }
}

impl fmt::Display for Tag {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "!{}", self.without_bang())
    }
}

impl fmt::Debug for Tag {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(self, formatter)
    }
}

impl PartialEq for Tag {
    fn eq(&self, other: &Self) -> bool {
        self.without_bang() == other.without_bang()
    }
}

impl Eq for Tag {}

impl PartialOrd for Tag {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Tag {
    fn cmp(&self, other: &Self) -> Ordering {
        self.without_bang().cmp(other.without_bang())
    }
}

impl Hash for Tag {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.without_bang().hash(state);
    }
}

macro_rules! tag_eq_str {
    ($($ty:ty),+ $(,)?) => {
        $(
            impl PartialEq<$ty> for Tag {
                fn eq(&self, other: &$ty) -> bool {
                    self.without_bang() == other.trim_start_matches('!')
                }
            }

            impl PartialEq<Tag> for $ty {
                fn eq(&self, other: &Tag) -> bool {
                    other == self
                }
            }
        )+
    };
}

tag_eq_str!(str, &str, String);

/// A [`Tag`] plus the value it annotates.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Hash)]
pub struct TaggedValue {
    /// The tag.
    pub tag: Tag,
    /// The tagged value.
    pub value: Value,
}

impl<'de> Deserialize<'de> for TaggedValue {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        match Value::deserialize(deserializer)? {
            Value::Tagged(tagged) => Ok(*tagged),
            _ => Err(serde::de::Error::custom("expected a tagged YAML value")),
        }
    }
}

impl Serialize for TaggedValue {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut tuple = serializer.serialize_tuple_struct("__yaml_tagged", 2)?;
        tuple.serialize_field(&self.tag.to_string())?;
        tuple.serialize_field(&self.value)?;
        tuple.end()
    }
}

//! Mapping iterator types and key-indexing trait.

pub use crate::index::MappingIndex as Index;
pub use crate::value::Mapping;

use crate::Value;

/// Iterator over mapping entries.
pub type Iter<'a> = indexmap::map::Iter<'a, Value, Value>;
/// Mutable iterator over mapping entries.
pub type IterMut<'a> = indexmap::map::IterMut<'a, Value, Value>;
/// Owning iterator over mapping entries.
pub type IntoIter = indexmap::map::IntoIter<Value, Value>;
/// Iterator over mapping keys.
pub type Keys<'a> = indexmap::map::Keys<'a, Value, Value>;
/// Owning iterator over mapping keys.
pub type IntoKeys = indexmap::map::IntoKeys<Value, Value>;
/// Iterator over mapping values.
pub type Values<'a> = indexmap::map::Values<'a, Value, Value>;
/// Mutable iterator over mapping values.
pub type ValuesMut<'a> = indexmap::map::ValuesMut<'a, Value, Value>;
/// Owning iterator over mapping values.
pub type IntoValues = indexmap::map::IntoValues<Value, Value>;

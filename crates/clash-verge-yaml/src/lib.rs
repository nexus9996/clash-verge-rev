//! Ordered YAML value model backed by `serde-saphyr`.
//!
//! This crate is the replacement target for `serde_yaml_ng`: it keeps the
//! `Value`/`Mapping` model the workspace already writes against, while the
//! parsing and emission move to the pure-Rust `serde-saphyr` engine.
//!
//! Migration is incremental. A crate switches by replacing its `serde_yaml_ng`
//! dependency with this one; call sites keep using `Value` and `Mapping`.

mod error;
mod index;
pub mod mapping;
mod partial_eq;
mod tagged;
pub mod value;
mod value_de;
mod value_ser;

pub use error::{Error, Location, MergeError};
pub use index::{Index, MappingIndex};
pub use tagged::{Tag, TaggedValue};
pub use value::{Mapping, Number, Value};

/// A YAML sequence of values.
pub type Sequence = Vec<Value>;

/// Result alias matching `serde_yaml_ng`.
pub type Result<T, E = Error> = std::result::Result<T, E>;

/// Parser options chosen to keep `serde_yaml_ng` behavior at migrated call sites.
fn options() -> serde_saphyr::Options {
    let mut options = serde_saphyr::Options::default();
    // YAML 1.1 `yes`/`no`/`on`/`off` stay strings; only `true`/`false` are booleans.
    options.strict_booleans = true;
    // `.inf`/`.nan` reach the visitor as f64, matching serde_yaml_ng's Value.
    options.non_finite_float_policy = serde_saphyr::NonFiniteFloatPolicy::PassThrough;
    // Call sites merge `<<` explicitly (`Value::apply_merge`), so keep the key as data.
    options.merge_keys = serde_saphyr::MergeKeyPolicy::AsOrdinary;
    // `001` stays a string instead of degrading to a float, matching serde_yaml_ng.
    options.leading_zero_numbers_as_strings = true;
    options
}

/// Deserializes one YAML document from a string.
pub fn from_str<'de, T>(input: &'de str) -> Result<T, Error>
where
    T: serde::Deserialize<'de>,
{
    serde_saphyr::from_str_with_options(input, options()).map_err(Error::Deserialize)
}

/// Deserializes one YAML document from bytes.
pub fn from_slice<'de, T>(input: &'de [u8]) -> Result<T, Error>
where
    T: serde::Deserialize<'de>,
{
    serde_saphyr::from_slice_with_options(input, options()).map_err(Error::Deserialize)
}

/// Serializes a value as a YAML document.
pub fn to_string<T>(value: &T) -> Result<String, Error>
where
    T: serde::Serialize,
{
    serde_saphyr::to_string(value).map_err(Error::Serialize)
}

/// Deserializes a typed value from a [`Value`] tree.
///
/// The tree is emitted and re-parsed, so scalar and tag resolution share one
/// implementation; this is a cold path.
///
/// # Errors
///
/// Returns an error when the tree cannot be emitted or the target type
/// rejects the document.
pub fn from_value<T>(value: Value) -> Result<T, Error>
where
    T: for<'de> serde::Deserialize<'de>,
{
    value_de::deserialize_value(value)
}

/// Converts a serializable value into the [`Value`] tree.
///
/// The round trip through the emitter keeps one implementation of the scalar
/// mapping; `to_value` is only used on cold paths.
pub fn to_value<T>(value: T) -> Result<Value, Error>
where
    T: serde::Serialize,
{
    value_ser::serialize_value(&value)
}

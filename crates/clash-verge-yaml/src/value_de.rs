//! Native deserialization of a [`Value`] into any `Deserialize` type.

use crate::{Error, Number, Value};
use serde::de::Deserializer as _;
use serde::de::{
    self, DeserializeSeed, EnumAccess, IntoDeserializer as _, MapAccess, SeqAccess, VariantAccess, Visitor,
};
use serde::forward_to_deserialize_any;

impl<'de> de::Deserializer<'de> for Value {
    type Error = Error;

    fn deserialize_any<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Self::Error> {
        match self {
            Self::Null => visitor.visit_unit(),
            Self::Bool(value) => visitor.visit_bool(value),
            Self::Number(Number::PosInt(value)) => visitor.visit_u64(value),
            Self::Number(Number::NegInt(value)) => visitor.visit_i64(value),
            Self::Number(Number::Float(value)) => visitor.visit_f64(value),
            Self::String(value) => visitor.visit_string(value),
            Self::Sequence(sequence) => visitor.visit_seq(SequenceAccess {
                iter: sequence.into_iter(),
            }),
            Self::Mapping(mapping) => visitor.visit_map(MappingAccess {
                iter: mapping.into_iter(),
                value: None,
            }),
            // A tag annotates the node; typed targets read the inner value.
            Self::Tagged(tagged) => tagged.value.deserialize_any(visitor),
        }
    }

    fn deserialize_option<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Self::Error> {
        match self {
            Self::Null => visitor.visit_none(),
            other => visitor.visit_some(other),
        }
    }

    fn deserialize_newtype_struct<V: Visitor<'de>>(
        self,
        name: &'static str,
        visitor: V,
    ) -> Result<V::Value, Self::Error> {
        if name != "__yaml_tagged" {
            return visitor.visit_newtype_struct(self);
        }
        let (value, tag) = match self {
            Self::Tagged(tagged) => {
                let tagged = *tagged;
                (tagged.value, Some(tagged.tag.to_string()))
            }
            other => (other, None),
        };
        visitor.visit_seq(TaggedAccess {
            value: Some(value),
            tag,
            state: 0,
        })
    }

    fn deserialize_enum<V: Visitor<'de>>(
        self,
        _name: &'static str,
        _variants: &'static [&'static str],
        visitor: V,
    ) -> Result<V::Value, Self::Error> {
        visitor.visit_enum(EnumValue { value: self })
    }

    fn deserialize_bytes<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Self::Error> {
        self.deserialize_byte_buf(visitor)
    }

    fn deserialize_byte_buf<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Self::Error> {
        match self {
            Self::Sequence(sequence) => {
                let mut bytes = Vec::with_capacity(sequence.len());
                for value in sequence {
                    match value {
                        Self::Number(Number::PosInt(value)) if value <= u64::from(u8::MAX) => {
                            bytes.push(value as u8);
                        }
                        _ => {
                            return Err(Error::Message("expected a sequence of byte values".into()));
                        }
                    }
                }
                visitor.visit_byte_buf(bytes)
            }
            _ => Err(Error::Message("expected a byte sequence".into())),
        }
    }

    forward_to_deserialize_any! {
        bool i8 i16 i32 i64 i128 u8 u16 u32 u64 u128 f32 f64 char str string
        unit unit_struct seq tuple tuple_struct map struct identifier ignored_any
    }
}

pub(crate) fn deserialize_value<T>(value: Value) -> Result<T, Error>
where
    T: for<'de> de::Deserialize<'de>,
{
    T::deserialize(value)
}

struct SequenceAccess {
    iter: std::vec::IntoIter<Value>,
}

impl<'de> SeqAccess<'de> for SequenceAccess {
    type Error = Error;

    fn next_element_seed<T: DeserializeSeed<'de>>(&mut self, seed: T) -> Result<Option<T::Value>, Self::Error> {
        match self.iter.next() {
            Some(value) => seed.deserialize(value).map(Some),
            None => Ok(None),
        }
    }

    fn size_hint(&self) -> Option<usize> {
        Some(self.iter.len())
    }
}

struct MappingAccess {
    iter: indexmap::map::IntoIter<Value, Value>,
    value: Option<Value>,
}

impl<'de> MapAccess<'de> for MappingAccess {
    type Error = Error;

    fn next_key_seed<K: DeserializeSeed<'de>>(&mut self, seed: K) -> Result<Option<K::Value>, Self::Error> {
        match self.iter.next() {
            Some((key, value)) => {
                self.value = Some(value);
                seed.deserialize(key).map(Some)
            }
            None => Ok(None),
        }
    }

    fn next_value_seed<V: DeserializeSeed<'de>>(&mut self, seed: V) -> Result<V::Value, Self::Error> {
        let value = self
            .value
            .take()
            .ok_or_else(|| Error::Message("map value requested before its key".into()))?;
        seed.deserialize(value)
    }

    fn size_hint(&self) -> Option<usize> {
        Some(self.iter.len())
    }
}

struct EnumValue {
    value: Value,
}

impl<'de> EnumAccess<'de> for EnumValue {
    type Error = Error;
    type Variant = VariantValue;

    fn variant_seed<V: DeserializeSeed<'de>>(self, seed: V) -> Result<(V::Value, Self::Variant), Self::Error> {
        let (variant, value) = match self.value {
            Value::Tagged(tagged) => {
                let tagged = *tagged;
                let name = tagged.tag.to_string();
                let name = name.strip_prefix('!').unwrap_or(&name).to_owned();
                (Value::String(name), Some(tagged.value))
            }
            Value::String(variant) => (Value::String(variant), None),
            Value::Mapping(mapping) => {
                let mut iter = mapping.into_iter();
                match (iter.next(), iter.next()) {
                    (Some((key, value)), None) => (key, Some(value)),
                    _ => {
                        return Err(Error::Message(
                            "expected a single-entry mapping for an enum variant".into(),
                        ));
                    }
                }
            }
            _ => return Err(Error::Message("expected an enum variant".into())),
        };
        let variant = seed.deserialize(variant)?;
        Ok((variant, VariantValue { value }))
    }
}

struct VariantValue {
    value: Option<Value>,
}

impl<'de> VariantAccess<'de> for VariantValue {
    type Error = Error;

    fn unit_variant(self) -> Result<(), Self::Error> {
        match self.value {
            None | Some(Value::Null) => Ok(()),
            Some(_) => Err(Error::Message("expected a unit variant".into())),
        }
    }

    fn newtype_variant_seed<T: DeserializeSeed<'de>>(self, seed: T) -> Result<T::Value, Self::Error> {
        let value = self
            .value
            .ok_or_else(|| Error::Message("expected a newtype variant value".into()))?;
        seed.deserialize(value)
    }

    fn tuple_variant<V: Visitor<'de>>(self, _len: usize, visitor: V) -> Result<V::Value, Self::Error> {
        match self.value {
            Some(value) => value.deserialize_any(visitor),
            None => Err(Error::Message("expected a tuple variant value".into())),
        }
    }

    fn struct_variant<V: Visitor<'de>>(
        self,
        _fields: &'static [&'static str],
        visitor: V,
    ) -> Result<V::Value, Self::Error> {
        match self.value {
            Some(value) => value.deserialize_any(visitor),
            None => Err(Error::Message("expected a struct variant value".into())),
        }
    }
}

struct TaggedAccess {
    value: Option<Value>,
    tag: Option<String>,
    state: u8,
}

impl<'de> SeqAccess<'de> for TaggedAccess {
    type Error = Error;

    fn next_element_seed<T: DeserializeSeed<'de>>(&mut self, seed: T) -> Result<Option<T::Value>, Self::Error> {
        match self.state {
            0 => {
                self.state = 1;
                let value = self
                    .value
                    .take()
                    .ok_or_else(|| Error::Message("missing tagged value".into()))?;
                seed.deserialize(value).map(Some)
            }
            1 => {
                self.state = 2;
                match self.tag.take() {
                    Some(tag) => seed.deserialize(tag.into_deserializer()).map(Some),
                    None => Ok(None),
                }
            }
            _ => Ok(None),
        }
    }
}

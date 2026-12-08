//! Native serialization of any `Serialize` value into [`Value`].

use crate::tagged::{Tag, TaggedValue};
use crate::{Error, Mapping, Number, Value};
use serde::ser::{
    self, Serialize, SerializeMap, SerializeSeq, SerializeStruct, SerializeStructVariant, SerializeTuple,
    SerializeTupleStruct, SerializeTupleVariant,
};

fn tagged(variant: &str, value: Value) -> Result<Value, Error> {
    if variant.is_empty() {
        return Err(Error::Message("empty YAML tag is not allowed".into()));
    }
    Ok(Value::Tagged(Box::new(TaggedValue {
        tag: Tag::new(variant),
        value,
    })))
}

pub(crate) fn serialize_value<T: ?Sized + Serialize>(value: &T) -> Result<Value, Error> {
    value.serialize(ValueSerializer)
}

/// Serializer whose output is a [`Value`].
pub struct ValueSerializer;

impl ser::Serializer for ValueSerializer {
    type Ok = Value;
    type Error = Error;
    type SerializeSeq = SerializeArray;
    type SerializeTuple = SerializeArray;
    type SerializeTupleStruct = TupleStructState;
    type SerializeTupleVariant = SerializeTupleVariantState;
    type SerializeMap = SerializeMapState;
    type SerializeStruct = SerializeStructState;
    type SerializeStructVariant = SerializeStructVariantState;

    fn serialize_bool(self, value: bool) -> Result<Self::Ok, Self::Error> {
        Ok(Value::Bool(value))
    }

    fn serialize_i8(self, value: i8) -> Result<Self::Ok, Self::Error> {
        self.serialize_i64(i64::from(value))
    }

    fn serialize_i16(self, value: i16) -> Result<Self::Ok, Self::Error> {
        self.serialize_i64(i64::from(value))
    }

    fn serialize_i32(self, value: i32) -> Result<Self::Ok, Self::Error> {
        self.serialize_i64(i64::from(value))
    }

    fn serialize_i64(self, value: i64) -> Result<Self::Ok, Self::Error> {
        Ok(Value::Number(Number::from(value)))
    }

    fn serialize_i128(self, value: i128) -> Result<Self::Ok, Self::Error> {
        if let Ok(value) = u64::try_from(value) {
            self.serialize_u64(value)
        } else if let Ok(value) = i64::try_from(value) {
            self.serialize_i64(value)
        } else {
            Ok(Value::String(value.to_string()))
        }
    }

    fn serialize_u8(self, value: u8) -> Result<Self::Ok, Self::Error> {
        self.serialize_u64(u64::from(value))
    }

    fn serialize_u16(self, value: u16) -> Result<Self::Ok, Self::Error> {
        self.serialize_u64(u64::from(value))
    }

    fn serialize_u32(self, value: u32) -> Result<Self::Ok, Self::Error> {
        self.serialize_u64(u64::from(value))
    }

    fn serialize_u64(self, value: u64) -> Result<Self::Ok, Self::Error> {
        Ok(Value::Number(Number::from(value)))
    }

    fn serialize_u128(self, value: u128) -> Result<Self::Ok, Self::Error> {
        if let Ok(value) = u64::try_from(value) {
            self.serialize_u64(value)
        } else {
            Ok(Value::String(value.to_string()))
        }
    }

    fn serialize_f32(self, value: f32) -> Result<Self::Ok, Self::Error> {
        Ok(Value::Number(Number::from(value)))
    }

    fn serialize_f64(self, value: f64) -> Result<Self::Ok, Self::Error> {
        Ok(Value::Number(Number::from(value)))
    }

    fn serialize_char(self, value: char) -> Result<Self::Ok, Self::Error> {
        Ok(Value::String(value.to_string()))
    }

    fn serialize_str(self, value: &str) -> Result<Self::Ok, Self::Error> {
        Ok(Value::String(value.to_owned()))
    }

    fn serialize_bytes(self, value: &[u8]) -> Result<Self::Ok, Self::Error> {
        Ok(Value::Sequence(
            value.iter().map(|&byte| Value::Number(Number::from(byte))).collect(),
        ))
    }

    fn serialize_none(self) -> Result<Self::Ok, Self::Error> {
        Ok(Value::Null)
    }

    fn serialize_some<T: ?Sized + Serialize>(self, value: &T) -> Result<Self::Ok, Self::Error> {
        serialize_value(value)
    }

    fn serialize_unit(self) -> Result<Self::Ok, Self::Error> {
        Ok(Value::Null)
    }

    fn serialize_unit_struct(self, _name: &'static str) -> Result<Self::Ok, Self::Error> {
        Ok(Value::Null)
    }

    fn serialize_unit_variant(
        self,
        _name: &'static str,
        _variant_index: u32,
        variant: &'static str,
    ) -> Result<Self::Ok, Self::Error> {
        Ok(Value::String(variant.to_owned()))
    }

    fn serialize_newtype_struct<T: ?Sized + Serialize>(
        self,
        _name: &'static str,
        value: &T,
    ) -> Result<Self::Ok, Self::Error> {
        serialize_value(value)
    }

    fn serialize_newtype_variant<T: ?Sized + Serialize>(
        self,
        _name: &'static str,
        _variant_index: u32,
        variant: &'static str,
        value: &T,
    ) -> Result<Self::Ok, Self::Error> {
        tagged(variant, serialize_value(value)?)
    }

    fn serialize_seq(self, len: Option<usize>) -> Result<Self::SerializeSeq, Self::Error> {
        Ok(SerializeArray {
            sequence: Vec::with_capacity(len.unwrap_or(0)),
        })
    }

    fn serialize_tuple(self, len: usize) -> Result<Self::SerializeTuple, Self::Error> {
        Ok(SerializeArray {
            sequence: Vec::with_capacity(len),
        })
    }

    fn serialize_tuple_struct(self, name: &'static str, len: usize) -> Result<Self::SerializeTupleStruct, Self::Error> {
        if name == "__yaml_tagged" && len == 2 {
            return Ok(TupleStructState::Tagged(TaggedTupleState::default()));
        }
        Ok(TupleStructState::Array(SerializeArray {
            sequence: Vec::with_capacity(len),
        }))
    }

    fn serialize_tuple_variant(
        self,
        _name: &'static str,
        _variant_index: u32,
        variant: &'static str,
        len: usize,
    ) -> Result<Self::SerializeTupleVariant, Self::Error> {
        Ok(SerializeTupleVariantState {
            tag: variant,
            sequence: Vec::with_capacity(len),
        })
    }

    fn serialize_map(self, len: Option<usize>) -> Result<Self::SerializeMap, Self::Error> {
        Ok(SerializeMapState {
            mapping: Mapping::with_capacity(len.unwrap_or(0)),
            key: None,
        })
    }

    fn serialize_struct(self, _name: &'static str, len: usize) -> Result<Self::SerializeStruct, Self::Error> {
        Ok(SerializeStructState {
            mapping: Mapping::with_capacity(len),
        })
    }

    fn serialize_struct_variant(
        self,
        _name: &'static str,
        _variant_index: u32,
        variant: &'static str,
        len: usize,
    ) -> Result<Self::SerializeStructVariant, Self::Error> {
        Ok(SerializeStructVariantState {
            tag: variant,
            mapping: Mapping::with_capacity(len),
        })
    }
}

pub struct SerializeArray {
    sequence: Vec<Value>,
}

impl SerializeSeq for SerializeArray {
    type Ok = Value;
    type Error = Error;

    fn serialize_element<T: ?Sized + Serialize>(&mut self, value: &T) -> Result<(), Self::Error> {
        self.sequence.push(serialize_value(value)?);
        Ok(())
    }

    fn end(self) -> Result<Self::Ok, Self::Error> {
        Ok(Value::Sequence(self.sequence))
    }
}

impl SerializeTuple for SerializeArray {
    type Ok = Value;
    type Error = Error;

    fn serialize_element<T: ?Sized + Serialize>(&mut self, value: &T) -> Result<(), Self::Error> {
        SerializeSeq::serialize_element(self, value)
    }

    fn end(self) -> Result<Self::Ok, Self::Error> {
        SerializeSeq::end(self)
    }
}

pub enum TupleStructState {
    Array(SerializeArray),
    Tagged(TaggedTupleState),
}

impl SerializeTupleStruct for TupleStructState {
    type Ok = Value;
    type Error = Error;

    fn serialize_field<T: ?Sized + Serialize>(&mut self, value: &T) -> Result<(), Self::Error> {
        match self {
            Self::Array(array) => SerializeSeq::serialize_element(array, value),
            Self::Tagged(tagged) => tagged.push(serialize_value(value)?),
        }
    }

    fn end(self) -> Result<Self::Ok, Self::Error> {
        match self {
            Self::Array(array) => SerializeSeq::end(array),
            Self::Tagged(tagged) => tagged.finish(),
        }
    }
}

#[derive(Default)]
pub struct TaggedTupleState {
    tag: Option<String>,
    value: Option<Value>,
}

impl TaggedTupleState {
    fn push(&mut self, value: Value) -> Result<(), Error> {
        if self.tag.is_none() {
            let Value::String(tag) = value else {
                return Err(Error::Message("tagged tuple expects a string tag".into()));
            };
            self.tag = Some(tag);
        } else if self.value.is_none() {
            self.value = Some(value);
        } else {
            return Err(Error::Message("tagged tuple has too many fields".into()));
        }
        Ok(())
    }

    fn finish(self) -> Result<Value, Error> {
        let tag = self
            .tag
            .ok_or_else(|| Error::Message("tagged tuple is missing the tag".into()))?;
        let value = self
            .value
            .ok_or_else(|| Error::Message("tagged tuple is missing the value".into()))?;
        tagged(&tag, value)
    }
}

pub struct SerializeTupleVariantState {
    tag: &'static str,
    sequence: Vec<Value>,
}

impl SerializeTupleVariant for SerializeTupleVariantState {
    type Ok = Value;
    type Error = Error;

    fn serialize_field<T: ?Sized + Serialize>(&mut self, value: &T) -> Result<(), Self::Error> {
        self.sequence.push(serialize_value(value)?);
        Ok(())
    }

    fn end(self) -> Result<Self::Ok, Self::Error> {
        tagged(self.tag, Value::Sequence(self.sequence))
    }
}

pub struct SerializeMapState {
    mapping: Mapping,
    key: Option<Value>,
}

impl SerializeMap for SerializeMapState {
    type Ok = Value;
    type Error = Error;

    fn serialize_key<T: ?Sized + Serialize>(&mut self, key: &T) -> Result<(), Self::Error> {
        if self.key.is_some() {
            return Err(Error::Message("map key serialized twice".into()));
        }
        self.key = Some(serialize_value(key)?);
        Ok(())
    }

    fn serialize_value<T: ?Sized + Serialize>(&mut self, value: &T) -> Result<(), Self::Error> {
        let key = self
            .key
            .take()
            .ok_or_else(|| Error::Message("map value serialized before its key".into()))?;
        self.mapping.insert(key, serialize_value(value)?);
        Ok(())
    }

    fn end(self) -> Result<Self::Ok, Self::Error> {
        Ok(Value::Mapping(self.mapping))
    }
}

pub struct SerializeStructState {
    mapping: Mapping,
}

impl SerializeStruct for SerializeStructState {
    type Ok = Value;
    type Error = Error;

    fn serialize_field<T: ?Sized + Serialize>(&mut self, key: &'static str, value: &T) -> Result<(), Self::Error> {
        self.mapping
            .insert(Value::String(key.to_owned()), serialize_value(value)?);
        Ok(())
    }

    fn end(self) -> Result<Self::Ok, Self::Error> {
        Ok(Value::Mapping(self.mapping))
    }
}

pub struct SerializeStructVariantState {
    tag: &'static str,
    mapping: Mapping,
}

impl SerializeStructVariant for SerializeStructVariantState {
    type Ok = Value;
    type Error = Error;

    fn serialize_field<T: ?Sized + Serialize>(&mut self, key: &'static str, value: &T) -> Result<(), Self::Error> {
        self.mapping
            .insert(Value::String(key.to_owned()), serialize_value(value)?);
        Ok(())
    }

    fn end(self) -> Result<Self::Ok, Self::Error> {
        tagged(self.tag, Value::Mapping(self.mapping))
    }
}

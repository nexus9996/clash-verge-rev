//! Scalar comparisons against [`Value`], mirroring `serde_yaml_ng`.

use crate::Value;

impl PartialEq<str> for Value {
    fn eq(&self, other: &str) -> bool {
        self.as_str().is_some_and(|value| value == other)
    }
}

impl PartialEq<&str> for Value {
    fn eq(&self, other: &&str) -> bool {
        self.as_str().is_some_and(|value| value == *other)
    }
}

impl PartialEq<String> for Value {
    fn eq(&self, other: &String) -> bool {
        self.as_str().is_some_and(|value| value == other)
    }
}

impl PartialEq<bool> for Value {
    fn eq(&self, other: &bool) -> bool {
        self.as_bool().is_some_and(|value| value == *other)
    }
}

macro_rules! partial_eq_number {
    ($($ty:ty)*; $conversion:ident; $base:ty) => {
        $(
            impl PartialEq<$ty> for Value {
                fn eq(&self, other: &$ty) -> bool {
                    self.$conversion().is_some_and(|value| value == *other as $base)
                }
            }

            impl PartialEq<$ty> for &Value {
                fn eq(&self, other: &$ty) -> bool {
                    self.$conversion().is_some_and(|value| value == *other as $base)
                }
            }

            impl PartialEq<$ty> for &mut Value {
                fn eq(&self, other: &$ty) -> bool {
                    self.$conversion().is_some_and(|value| value == *other as $base)
                }
            }
        )*
    };
}

partial_eq_number!(i8 i16 i32 i64 isize; as_i64; i64);
partial_eq_number!(u8 u16 u32 u64 usize; as_u64; u64);
partial_eq_number!(f32 f64; as_f64; f64);

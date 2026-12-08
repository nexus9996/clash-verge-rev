//! Error shared by the parsing and emission entry points.

use std::error::Error as StdError;
use std::fmt;

/// Failure from either direction of the YAML conversion.
#[derive(Debug)]
pub enum Error {
    Deserialize(serde_saphyr::DeserializeError),
    Serialize(serde_saphyr::SerializeError),
}

impl fmt::Display for Error {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Deserialize(error) => write!(formatter, "{error}"),
            Self::Serialize(error) => write!(formatter, "{error}"),
        }
    }
}

impl StdError for Error {
    fn source(&self) -> Option<&(dyn StdError + 'static)> {
        match self {
            Self::Deserialize(error) => Some(error),
            Self::Serialize(error) => Some(error),
        }
    }
}

impl From<serde_saphyr::DeserializeError> for Error {
    fn from(error: serde_saphyr::DeserializeError) -> Self {
        Self::Deserialize(error)
    }
}

impl From<serde_saphyr::SerializeError> for Error {
    fn from(error: serde_saphyr::SerializeError) -> Self {
        Self::Serialize(error)
    }
}

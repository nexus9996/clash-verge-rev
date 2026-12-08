//! Error shared by the parsing and emission entry points.

use std::error::Error as StdError;
use std::fmt;

/// Failure from either direction of the YAML conversion.
#[derive(Debug)]
pub enum Error {
    Deserialize(serde_saphyr::DeserializeError),
    Serialize(serde_saphyr::SerializeError),
    Merge(MergeError),
}

/// Why a `<<` merge key could not be expanded.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MergeError {
    ScalarInMerge,
    SequenceInMergeElement,
    ScalarInMergeElement,
    TaggedInMerge,
}

impl fmt::Display for MergeError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::ScalarInMerge => "unexpected scalar in merge",
            Self::SequenceInMergeElement => "unexpected sequence in merge element",
            Self::ScalarInMergeElement => "unexpected scalar in merge element",
            Self::TaggedInMerge => "unexpected tagged value in merge",
        })
    }
}

impl StdError for MergeError {}

impl fmt::Display for Error {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Deserialize(error) => write!(formatter, "{error}"),
            Self::Serialize(error) => write!(formatter, "{error}"),
            Self::Merge(error) => write!(formatter, "{error}"),
        }
    }
}

impl StdError for Error {
    fn source(&self) -> Option<&(dyn StdError + 'static)> {
        match self {
            Self::Deserialize(error) => Some(error),
            Self::Serialize(error) => Some(error),
            Self::Merge(_) => None,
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

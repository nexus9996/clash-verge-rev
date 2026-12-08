//! Error shared by the parsing and emission entry points.

use std::error::Error as StdError;
use std::fmt;

/// Failure from either direction of the YAML conversion.
#[derive(Debug)]
pub enum Error {
    Deserialize(serde_saphyr::DeserializeError),
    Serialize(serde_saphyr::SerializeError),
    Merge(MergeError),
    Message(String),
    Io(std::io::Error),
}

/// Source position, mirroring `serde_yaml_ng::Location`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Location {
    index: usize,
    line: usize,
    column: usize,
}

impl Location {
    /// The byte index of the error.
    #[must_use]
    pub const fn index(&self) -> usize {
        self.index
    }

    /// The 1-indexed line of the error.
    #[must_use]
    pub const fn line(&self) -> usize {
        self.line
    }

    /// The 1-indexed column of the error.
    #[must_use]
    pub const fn column(&self) -> usize {
        self.column
    }

    fn from_saphyr(location: serde_saphyr::Location) -> Self {
        Self {
            index: location.span().byte_offset().map_or(0, |offset: u64| offset as usize),
            line: location.line() as usize,
            column: location.column() as usize,
        }
    }
}

impl Error {
    /// Returns the source position, when the error carries one.
    #[must_use]
    pub fn location(&self) -> Option<Location> {
        match self {
            Self::Deserialize(error) => error.location().map(Location::from_saphyr),
            Self::Serialize(_) | Self::Merge(_) | Self::Message(_) | Self::Io(_) => None,
        }
    }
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
            Self::Message(message) => formatter.write_str(message),
            Self::Io(error) => write!(formatter, "io error: {error}"),
        }
    }
}

impl StdError for Error {
    fn source(&self) -> Option<&(dyn StdError + 'static)> {
        match self {
            Self::Deserialize(error) => Some(error),
            Self::Serialize(error) => Some(error),
            Self::Merge(_) | Self::Message(_) => None,
            Self::Io(error) => Some(error),
        }
    }
}

impl From<std::io::Error> for Error {
    fn from(error: std::io::Error) -> Self {
        Self::Io(error)
    }
}

impl serde::ser::Error for Error {
    fn custom<T: fmt::Display>(message: T) -> Self {
        Self::Message(message.to_string())
    }
}

impl serde::de::Error for Error {
    fn custom<T: fmt::Display>(message: T) -> Self {
        Self::Message(message.to_string())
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

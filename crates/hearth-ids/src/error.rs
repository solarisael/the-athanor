//! Structured domain errors for edge-parsed House primitives.

use std::fmt;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DomainError {
    InvalidIdentifier { kind: &'static str, reason: &'static str },
    EmptyText,
    ControlCharInText,
    TextTooLong { max: usize, actual: usize },
    InvalidSha256,
    InvalidUuid,
    InvalidTimestamp,
    InvalidDate,
    NonPositiveId,
    InvalidUnitFraction,
    InvalidElevation,
}

impl fmt::Display for DomainError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidIdentifier { kind, reason } => write!(f, "invalid {kind}: {reason}"),
            Self::EmptyText => write!(f, "text must not be empty"),
            Self::ControlCharInText => write!(f, "text contains forbidden NUL or control characters"),
            Self::TextTooLong { max, actual } => {
                write!(f, "text exceeds max length {max} (got {actual})")
            }
            Self::InvalidSha256 => write!(f, "expected 64 lowercase hexadecimal characters"),
            Self::InvalidUuid => write!(f, "expected canonical lowercase UUID"),
            Self::InvalidTimestamp => write!(f, "expected valid RFC 3339 timestamp (year 0000..=9999)"),
            Self::InvalidDate => write!(f, "expected strict YYYY-MM-DD calendar date"),
            Self::NonPositiveId => write!(f, "id must be strictly positive"),
            Self::InvalidUnitFraction => write!(f, "fraction must be finite and within +0.0..=1.0"),
            Self::InvalidElevation => write!(f, "elevation must be within 0..=32767 (SQL SMALLINT)"),
        }
    }
}

impl std::error::Error for DomainError {}

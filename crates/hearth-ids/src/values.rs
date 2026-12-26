//! Edge-validated value types: digests, UUIDs, bounded text, timestamps, dates, elevation, and scope.

use crate::DomainError;
use chrono::{DateTime, Datelike, NaiveDate, SubsecRound, Utc};
use serde::{Deserialize, Serialize};
use std::fmt;
use uuid::Uuid;

/// Exact 64-character lowercase hexadecimal SHA-256 digest.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct Sha256Hex(String);

impl Sha256Hex {
    pub fn parse(raw: impl Into<String>) -> Result<Self, DomainError> {
        let s = raw.into();
        let valid = s.len() == 64 && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'));
        if !valid {
            return Err(DomainError::InvalidSha256);
        }
        Ok(Self(s))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl TryFrom<String> for Sha256Hex {
    type Error = DomainError;
    fn try_from(value: String) -> Result<Self, Self::Error> {
        Self::parse(value)
    }
}

impl From<Sha256Hex> for String {
    fn from(value: Sha256Hex) -> Self {
        value.0
    }
}

/// Canonical lowercase hyphenated UUID.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct UuidLower(Uuid);

impl UuidLower {
    pub fn parse(raw: &str) -> Result<Self, DomainError> {
        let parsed = Uuid::parse_str(raw).map_err(|_| DomainError::InvalidUuid)?;
        if parsed.hyphenated().to_string() != raw {
            return Err(DomainError::InvalidUuid);
        }
        Ok(Self(parsed))
    }

    pub fn into_inner(self) -> Uuid {
        self.0
    }
}

impl TryFrom<String> for UuidLower {
    type Error = DomainError;
    fn try_from(value: String) -> Result<Self, Self::Error> {
        Self::parse(&value)
    }
}

impl From<UuidLower> for String {
    fn from(value: UuidLower) -> Self {
        value.0.hyphenated().to_string()
    }
}

impl fmt::Display for UuidLower {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0.hyphenated())
    }
}

fn is_forbidden_control(c: char) -> bool {
    c.is_control() && !matches!(c, '\n' | '\r' | '\t')
}

fn is_zero_width(c: char) -> bool {
    matches!(c, '\u{200B}' | '\u{200C}' | '\u{200D}' | '\u{FEFF}')
}

/// Trimmed non-empty UTF-8 text bounded by `MAX` Unicode scalar values; forbids NUL & control chars.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct NonEmptyText<const MAX: usize>(String);

impl<const MAX: usize> NonEmptyText<MAX> {
    pub fn parse(raw: impl Into<String>) -> Result<Self, DomainError> {
        let trimmed = raw.into().trim().to_owned();
        if trimmed.chars().any(is_forbidden_control) {
            return Err(DomainError::ControlCharInText);
        }
        if trimmed.chars().all(|c| c.is_whitespace() || is_zero_width(c)) {
            return Err(DomainError::EmptyText);
        }
        let actual = trimmed.chars().count();
        if actual > MAX {
            return Err(DomainError::TextTooLong { max: MAX, actual });
        }
        Ok(Self(trimmed))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl<const MAX: usize> TryFrom<String> for NonEmptyText<MAX> {
    type Error = DomainError;
    fn try_from(value: String) -> Result<Self, Self::Error> {
        Self::parse(value)
    }
}

impl<const MAX: usize> From<NonEmptyText<MAX>> for String {
    fn from(value: NonEmptyText<MAX>) -> Self {
        value.0
    }
}

/// Strictly positive database row identifier (`>= 1`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(try_from = "i64", into = "i64")]
pub struct PositiveId(i64);

impl PositiveId {
    pub fn parse(raw: i64) -> Result<Self, DomainError> {
        if raw <= 0 {
            return Err(DomainError::NonPositiveId);
        }
        Ok(Self(raw))
    }

    pub const fn get(self) -> i64 {
        self.0
    }
}

impl TryFrom<i64> for PositiveId {
    type Error = DomainError;
    fn try_from(value: i64) -> Result<Self, Self::Error> {
        Self::parse(value)
    }
}

impl From<PositiveId> for i64 {
    fn from(value: PositiveId) -> Self {
        value.0
    }
}

/// Finite non-negative unit fraction within `+0.0..=1.0` (rejects `-0.0`, `NaN`, `Inf`).
#[derive(Clone, Copy, Debug, PartialEq, PartialOrd, Serialize, Deserialize)]
#[serde(try_from = "f64", into = "f64")]
pub struct UnitFraction(f64);

impl UnitFraction {
    pub fn parse(raw: f64) -> Result<Self, DomainError> {
        if !raw.is_finite() || raw.is_sign_negative() || raw > 1.0 {
            return Err(DomainError::InvalidUnitFraction);
        }
        Ok(Self(raw))
    }

    pub const fn get(self) -> f64 {
        self.0
    }
}

impl TryFrom<f64> for UnitFraction {
    type Error = DomainError;
    fn try_from(value: f64) -> Result<Self, Self::Error> {
        Self::parse(value)
    }
}

impl From<UnitFraction> for f64 {
    fn from(value: UnitFraction) -> Self {
        value.0
    }
}

/// Non-negative operator elevation bounded to PostgreSQL `SMALLINT` (`0..=32767`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(try_from = "i16", into = "i16")]
pub struct Elevation(i16);

impl Elevation {
    pub fn parse(raw: i16) -> Result<Self, DomainError> {
        if raw < 0 {
            return Err(DomainError::InvalidElevation);
        }
        Ok(Self(raw))
    }

    pub const fn get(self) -> i16 {
        self.0
    }
}

impl TryFrom<i16> for Elevation {
    type Error = DomainError;
    fn try_from(value: i16) -> Result<Self, Self::Error> {
        Self::parse(value)
    }
}

impl From<Elevation> for i16 {
    fn from(value: Elevation) -> Self {
        value.0
    }
}

/// Strict RFC 3339 UTC timestamp with 4-digit year (`0000..=9999`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct Rfc3339Timestamp(DateTime<Utc>);

impl Rfc3339Timestamp {
    pub fn parse(raw: &str) -> Result<Self, DomainError> {
        let dt = DateTime::parse_from_rfc3339(raw)
            .map(|d| d.with_timezone(&Utc))
            .map_err(|_| DomainError::InvalidTimestamp)?;
        Self::from_utc(dt)
    }

    pub fn from_utc(dt: DateTime<Utc>) -> Result<Self, DomainError> {
        if !(1..=9999).contains(&dt.year()) {
            return Err(DomainError::InvalidTimestamp);
        }
        Ok(Self(dt))
    }

    /// PostgreSQL rounds finer timestamps, which can carry the last instant of year 9999 into 10000.
    pub fn truncate_to_micros(self) -> Self {
        Self(self.0.trunc_subsecs(6))
    }

    pub const fn as_utc(self) -> DateTime<Utc> {
        self.0
    }
}

impl TryFrom<String> for Rfc3339Timestamp {
    type Error = DomainError;
    fn try_from(value: String) -> Result<Self, Self::Error> {
        Self::parse(&value)
    }
}

impl From<Rfc3339Timestamp> for String {
    fn from(value: Rfc3339Timestamp) -> Self {
        value.0.to_rfc3339()
    }
}

/// Strict ASCII `YYYY-MM-DD` calendar date (rejects signs, spaces, and 1-digit fields).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct CalendarDate(NaiveDate);

impl CalendarDate {
    pub fn parse(raw: &str) -> Result<Self, DomainError> {
        let b = raw.as_bytes();
        let shape_ok = b.len() == 10
            && b[4] == b'-'
            && b[7] == b'-'
            && [0, 1, 2, 3, 5, 6, 8, 9].into_iter().all(|i| b[i].is_ascii_digit());
        if !shape_ok {
            return Err(DomainError::InvalidDate);
        }
        let d = NaiveDate::parse_from_str(raw, "%Y-%m-%d").map_err(|_| DomainError::InvalidDate)?;
        if d.year() < 1 {
            return Err(DomainError::InvalidDate);
        }
        Ok(Self(d))
    }

    pub const fn as_naive(self) -> NaiveDate {
        self.0
    }
}

impl TryFrom<String> for CalendarDate {
    type Error = DomainError;
    fn try_from(value: String) -> Result<Self, Self::Error> {
        Self::parse(&value)
    }
}

impl From<CalendarDate> for String {
    fn from(value: CalendarDate) -> Self {
        value.0.format("%Y-%m-%d").to_string()
    }
}

/// Unified operator-axis visibility scope for both Memories and Canon.
/// Struct variants (`Private {}`, `Company {}`) guarantee `deny_unknown_fields` is never bypassed
/// by serde's `InternallyTaggedUnitVisitor`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "scope", rename_all = "snake_case", deny_unknown_fields)]
pub enum VisibilityScope {
    Private {},
    Up { min_elevation: Elevation },
    Company {},
}

impl VisibilityScope {
    pub const fn sql_scope(self) -> &'static str {
        match self {
            Self::Private {} => "private",
            Self::Up { .. } => "up",
            Self::Company {} => "company",
        }
    }

    pub const fn min_elevation(self) -> Option<Elevation> {
        match self {
            Self::Up { min_elevation } => Some(min_elevation),
            Self::Private {} | Self::Company {} => None,
        }
    }
}

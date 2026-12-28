//! Validated House identifiers: RoomKey, CommonsOrRoomKey, OperatorKey, and Slug.

use crate::DomainError;
use serde::{Deserialize, Serialize};
use std::fmt;

fn is_kebab_atom(raw: &str, max_len: usize, allow_underscore: bool) -> bool {
    let bytes = raw.as_bytes();
    let len_ok = !bytes.is_empty() && bytes.len() <= max_len;
    let edges_ok =
        len_ok && bytes[0].is_ascii_lowercase() && bytes[bytes.len() - 1].is_ascii_alphanumeric();
    let sep = |b: u8| b == b'-' || (allow_underscore && b == b'_');
    let body_ok = bytes
        .iter()
        .all(|&b| b.is_ascii_lowercase() || b.is_ascii_digit() || sep(b));
    let no_double_sep = !bytes.windows(2).any(|w| sep(w[0]) && sep(w[1]));
    edges_ok && body_ok && no_double_sep
}

/// Strictly validated lowercase room identifier (never `"house"` or `"all"`).
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct RoomKey(String);

impl RoomKey {
    pub const MAX_LEN: usize = 64;

    pub fn parse(raw: impl Into<String>) -> Result<Self, DomainError> {
        let s = raw.into();
        if s == "house" || s == "all" {
            return Err(DomainError::InvalidIdentifier {
                kind: "room_key",
                reason: "reserved keyword",
            });
        }
        if !is_kebab_atom(&s, Self::MAX_LEN, false) {
            return Err(DomainError::InvalidIdentifier {
                kind: "room_key",
                reason: "must be lowercase kebab-case starting with a letter (1..=64 chars)",
            });
        }
        Ok(Self(s))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl TryFrom<String> for RoomKey {
    type Error = DomainError;
    fn try_from(value: String) -> Result<Self, Self::Error> {
        Self::parse(value)
    }
}

impl From<RoomKey> for String {
    fn from(value: RoomKey) -> Self {
        value.0
    }
}

impl fmt::Display for RoomKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// Either the shared `"house"` commons or a specific room.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub enum CommonsOrRoomKey {
    Commons,
    Room(RoomKey),
}

impl CommonsOrRoomKey {
    pub fn parse(raw: impl Into<String>) -> Result<Self, DomainError> {
        let s = raw.into();
        if s == "house" {
            return Ok(Self::Commons);
        }
        RoomKey::parse(s).map(Self::Room)
    }

    pub fn as_str(&self) -> &str {
        match self {
            Self::Commons => "house",
            Self::Room(r) => r.as_str(),
        }
    }
}

impl TryFrom<String> for CommonsOrRoomKey {
    type Error = DomainError;
    fn try_from(value: String) -> Result<Self, Self::Error> {
        Self::parse(value)
    }
}

impl From<CommonsOrRoomKey> for String {
    fn from(value: CommonsOrRoomKey) -> Self {
        value.as_str().to_owned()
    }
}

/// Validated operator key (lowercase alphanumeric with `-` or `_`, 1..=64 chars).
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct OperatorKey(String);

impl OperatorKey {
    pub const MAX_LEN: usize = 64;

    pub fn parse(raw: impl Into<String>) -> Result<Self, DomainError> {
        let s = raw.into();
        if !is_kebab_atom(&s, Self::MAX_LEN, true) {
            return Err(DomainError::InvalidIdentifier {
                kind: "operator_key",
                reason: "must be lowercase alphanumeric with single - or _ separators (1..=64)",
            });
        }
        Ok(Self(s))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl TryFrom<String> for OperatorKey {
    type Error = DomainError;
    fn try_from(value: String) -> Result<Self, Self::Error> {
        Self::parse(value)
    }
}

impl From<OperatorKey> for String {
    fn from(value: OperatorKey) -> Self {
        value.0
    }
}

/// Validated lowercase kebab-case slug (spells, channels, lessons, quests; 1..=128 chars).
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct Slug(String);

impl Slug {
    pub const MAX_LEN: usize = 128;

    pub fn parse(raw: impl Into<String>) -> Result<Self, DomainError> {
        let s = raw.into();
        if !is_kebab_atom(&s, Self::MAX_LEN, false) {
            return Err(DomainError::InvalidIdentifier {
                kind: "slug",
                reason: "must be lowercase kebab-case starting with a letter (1..=128 chars)",
            });
        }
        Ok(Self(s))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl TryFrom<String> for Slug {
    type Error = DomainError;
    fn try_from(value: String) -> Result<Self, Self::Error> {
        Self::parse(value)
    }
}

impl From<Slug> for String {
    fn from(value: Slug) -> Self {
        value.0
    }
}

/// A harness tool name is not a slug: adjacent separators are valid.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String")]
pub struct ToolName(String);

impl ToolName {
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl TryFrom<String> for ToolName {
    type Error = DomainError;

    fn try_from(value: String) -> Result<Self, Self::Error> {
        let valid = value.len() <= 64
            && value.starts_with(|c: char| c.is_ascii_lowercase())
            && value
                .bytes()
                .all(|b| matches!(b, b'a'..=b'z' | b'0'..=b'9' | b'_' | b'-'));
        if !valid {
            return Err(DomainError::InvalidIdentifier {
                kind: "tool name",
                reason: "must match ^[a-z][a-z0-9_-]{0,63}$",
            });
        }
        Ok(Self(value))
    }
}

/// `specialty-3d` has a numeric suffix that is not a standalone House slug.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String")]
pub struct Specialty(String);

impl TryFrom<String> for Specialty {
    type Error = DomainError;

    fn try_from(name: String) -> Result<Self, Self::Error> {
        if name == "3d" {
            return Ok(Self(name));
        }
        Slug::parse(name).map(|slug| Self(slug.into()))
    }
}

impl Specialty {
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// Work stage hints are narrower than the registry's general stage field.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String")]
pub struct WorkStage(String);

impl TryFrom<String> for WorkStage {
    type Error = DomainError;

    fn try_from(name: String) -> Result<Self, Self::Error> {
        if !matches!(name.as_str(), "start" | "plan" | "build" | "prove" | "ship") {
            return Err(DomainError::InvalidIdentifier {
                kind: "work stage",
                reason: "expected start, plan, build, prove or ship",
            });
        }
        Ok(Self(name))
    }
}

impl WorkStage {
    pub fn as_str(&self) -> &str {
        &self.0
    }
}
/// Lesson tags alone admit the reserved familiar role namespace.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String")]
pub struct LessonTag(String);

impl LessonTag {
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl TryFrom<String> for LessonTag {
    type Error = DomainError;

    fn try_from(value: String) -> Result<Self, Self::Error> {
        if matches!(
            value.strip_prefix("familiar-role:"),
            Some("shared" | "scout" | "executor" | "tester" | "verifier" | "builder")
        ) {
            return Ok(Self(value));
        }
        Slug::parse(value).map(|slug| Self(slug.into()))
    }
}

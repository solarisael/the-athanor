//! Open-ended JSON objects at the wire boundary, bounded before any command holds one.
//! The adapter doorway enforces the same limits. Change both together.
use hearth_ids::NonEmptyText;
use serde::{Deserialize, Deserializer, Serialize, Serializer, de::Error as _};
use serde_json::{Map, Value};
use std::{collections::BTreeMap, fmt};

/// The root object is depth 0. Leaves count.
pub const MAX_DEPTH: usize = 8;
/// Every value counts, the root object included.
pub const MAX_NODES: usize = 256;
pub const MAX_ENTRIES: usize = 64;
pub const MAX_KEY_BYTES: usize = 128;
pub const MAX_STRING_BYTES: usize = 4096;

/// Messages never quote the refused input.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    Text,
    NotAnObject,
    Depth,
    Nodes,
    Entries,
    Key,
    StringLength,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Text => "JSON text must be non-empty and at most 65536 characters",
            Self::NotAnObject => "text must be one valid JSON object",
            Self::Depth => "JSON nests deeper than 8 levels",
            Self::Nodes => "JSON holds more than 256 values",
            Self::Entries => "a JSON object or array holds more than 64 entries",
            Self::Key => "JSON keys must be 1 to 128 bytes",
            Self::StringLength => "a JSON string exceeds 4096 bytes",
        })
    }
}

impl std::error::Error for Error {}

/// Text of one JSON object, parsed and bounded. The caller's spelling is kept for the wire.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct JsonObjectText {
    text: NonEmptyText<65_536>,
    // Boxed so commands that carry several schemas stay small.
    object: Box<Map<String, Value>>,
}

impl JsonObjectText {
    pub fn parse(raw: impl Into<String>) -> Result<Self, Error> {
        let text = NonEmptyText::parse(raw).map_err(|_| Error::Text)?;
        let object = serde_json::from_str(text.as_str()).map_err(|_| Error::NotAnObject)?;
        check(&object)?;

        Ok(Self {
            text,
            object: Box::new(object),
        })
    }

    pub fn object(&self) -> &Map<String, Value> {
        &self.object
    }

    pub fn into_object(self) -> Map<String, Value> {
        *self.object
    }
}

impl Serialize for JsonObjectText {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.text.as_str())
    }
}

impl<'de> Deserialize<'de> for JsonObjectText {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Self::parse(String::deserialize(deserializer)?).map_err(D::Error::custom)
    }
}

/// Design documents also arrive in replies and from storage. Apply the same
/// budget to a standalone value, not just to a write's top-level object.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(untagged)]
pub enum DesignValue {
    Empty,
    Flag(bool),
    Number(serde_json::Number),
    Text(String),
    List(Vec<DesignValue>),
    Fields(BTreeMap<String, DesignValue>),
}

impl<'de> Deserialize<'de> for DesignValue {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let node = Value::deserialize(deserializer)?;
        value(&node, 0, &mut 0).map_err(D::Error::custom)?;
        Ok(Self::checked(node))
    }
}

impl DesignValue {
    fn checked(node: Value) -> Self {
        match node {
            Value::Null => Self::Empty,
            Value::Bool(flag) => Self::Flag(flag),
            Value::Number(number) => Self::Number(number),
            Value::String(text) => Self::Text(text),
            Value::Array(items) => Self::List(items.into_iter().map(Self::checked).collect()),
            Value::Object(object) => Self::Fields(checked_fields(object)),
        }
    }
}

fn checked_fields(object: Map<String, Value>) -> BTreeMap<String, DesignValue> {
    object
        .into_iter()
        .map(|(key, item)| (key, DesignValue::checked(item)))
        .collect()
}

pub fn bounded_fields<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<BTreeMap<String, DesignValue>, D::Error> {
    let object = Map::<String, Value>::deserialize(deserializer)?;
    check(&object).map_err(D::Error::custom)?;
    Ok(checked_fields(object))
}

/// Numbers need no check: serde_json refuses a literal that overflows f64, and `Number`
/// cannot hold NaN or an infinity.
fn check(root: &Map<String, Value>) -> Result<(), Error> {
    let mut nodes = 1;
    fields(root, 0, &mut nodes)
}

// Recursion stops at MAX_DEPTH, because `value` refuses a node before it descends.
fn value(node: &Value, depth: usize, nodes: &mut usize) -> Result<(), Error> {
    within(depth, MAX_DEPTH, Error::Depth)?;
    *nodes += 1;
    within(*nodes, MAX_NODES, Error::Nodes)?;

    match node {
        Value::String(text) => within(text.len(), MAX_STRING_BYTES, Error::StringLength),
        Value::Array(items) => {
            within(items.len(), MAX_ENTRIES, Error::Entries)?;
            items
                .iter()
                .try_for_each(|item| value(item, depth + 1, nodes))
        }
        Value::Object(object) => fields(object, depth, nodes),
        Value::Null | Value::Bool(_) | Value::Number(_) => Ok(()),
    }
}

fn fields(object: &Map<String, Value>, depth: usize, nodes: &mut usize) -> Result<(), Error> {
    within(object.len(), MAX_ENTRIES, Error::Entries)?;

    for (key, item) in object {
        if key.is_empty() {
            return Err(Error::Key);
        }
        within(key.len(), MAX_KEY_BYTES, Error::Key)?;

        value(item, depth + 1, nodes)?;
    }
    Ok(())
}

fn within(actual: usize, limit: usize, error: Error) -> Result<(), Error> {
    if actual > limit {
        return Err(error);
    }
    Ok(())
}

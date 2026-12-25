//! Open-ended JSON objects at the wire boundary, bounded while they are read.
//! The adapter doorway enforces the same limits. Change both together.
use hearth_ids::NonEmptyText;
use serde::{
    Deserialize, Deserializer, Serialize, Serializer,
    de::{self, DeserializeSeed, Error as _, MapAccess, SeqAccess, Visitor},
};
use std::{collections::BTreeMap, fmt, sync::Arc};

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
    DuplicateKey,
    StringLength,
    Number,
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
            Self::DuplicateKey => "duplicate json key",
            Self::StringLength => "a JSON string exceeds 4096 bytes",
            Self::Number => "JSON numbers must be finite",
        })
    }
}

impl std::error::Error for Error {}

/// Text of one JSON object, parsed and bounded. The caller's spelling is kept for the wire.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct JsonObjectText(Arc<ParsedObject>);

// Projecting a borrowed spell into the registry clones its definition. Share
// both immutable representations instead of copying the text and every node.
#[derive(Debug, PartialEq, Eq)]
struct ParsedObject {
    text: NonEmptyText<65_536>,
    fields: BTreeMap<String, DesignValue>,
}

impl JsonObjectText {
    pub fn parse(raw: impl Into<String>) -> Result<Self, Error> {
        let text = NonEmptyText::parse(raw).map_err(|_| Error::Text)?;

        let mut budget = Budget::default();
        let mut json = serde_json::Deserializer::from_str(text.as_str());
        let fields = ObjectSeed(&mut budget)
            .deserialize(&mut json)
            .and_then(|fields| json.end().map(|()| fields))
            .map_err(|_| budget.refusal.unwrap_or(Error::NotAnObject))?;

        Ok(Self(Arc::new(ParsedObject { text, fields })))
    }

    pub fn fields(&self) -> &BTreeMap<String, DesignValue> {
        &self.0.fields
    }
}

impl Serialize for JsonObjectText {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.0.text.as_str())
    }
}

impl<'de> Deserialize<'de> for JsonObjectText {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Self::parse(String::deserialize(deserializer)?).map_err(D::Error::custom)
    }
}

/// Design documents also arrive in replies and from storage. Apply the same
/// budget to a standalone value, not just to a write's top-level object.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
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
        Budget::default().root().deserialize(deserializer)
    }
}

pub fn bounded_fields<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<BTreeMap<String, DesignValue>, D::Error> {
    ObjectSeed(&mut Budget::default()).deserialize(deserializer)
}

/// Schema text and design fields require an object at the root. Reject other
/// shapes without first constructing a list or scalar.
struct ObjectSeed<'b>(&'b mut Budget);

impl<'de> DeserializeSeed<'de> for ObjectSeed<'_> {
    type Value = BTreeMap<String, DesignValue>;

    fn deserialize<D: Deserializer<'de>>(self, deserializer: D) -> Result<Self::Value, D::Error> {
        self.0.admit(0, 0).map_err(D::Error::custom)?;
        deserializer.deserialize_map(self)
    }
}

impl<'de> Visitor<'de> for ObjectSeed<'_> {
    type Value = BTreeMap<String, DesignValue>;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a JSON object")
    }

    fn visit_map<A: MapAccess<'de>>(self, map: A) -> Result<Self::Value, A::Error> {
        self.0.root().fields(map)
    }
}

/// What one document has spent, and why it was refused. The parser's own error
/// flattens the reason to text, so the typed one is kept here.
#[derive(Default)]
struct Budget {
    nodes: usize,
    refusal: Option<Error>,
}

impl Budget {
    fn root(&mut self) -> Node<'_> {
        Node {
            depth: 0,
            siblings: 0,
            budget: self,
        }
    }

    fn refuse(&mut self, error: Error) -> Error {
        self.refusal = Some(error);
        error
    }

    fn within(&mut self, actual: usize, limit: usize, error: Error) -> Result<(), Error> {
        if actual > limit {
            return Err(self.refuse(error));
        }
        Ok(())
    }

    fn admit(&mut self, depth: usize, siblings: usize) -> Result<(), Error> {
        self.within(depth, MAX_DEPTH, Error::Depth)?;
        self.within(siblings + 1, MAX_ENTRIES, Error::Entries)?;

        self.nodes += 1;
        self.within(self.nodes, MAX_NODES, Error::Nodes)
    }
}

/// One value about to be read. `siblings` counts the entries already in its container.
struct Node<'b> {
    depth: usize,
    siblings: usize,
    budget: &'b mut Budget,
}

impl Node<'_> {
    fn child(&mut self, siblings: usize) -> Node<'_> {
        Node {
            depth: self.depth + 1,
            siblings,
            budget: self.budget,
        }
    }
}

impl<'de> DeserializeSeed<'de> for Node<'_> {
    type Value = DesignValue;

    // A parser calls the seed only when an entry exists, so an entry past the limit is
    // refused before its payload is read, and recursion stops at MAX_DEPTH.
    fn deserialize<D: Deserializer<'de>>(self, deserializer: D) -> Result<DesignValue, D::Error> {
        self.budget
            .admit(self.depth, self.siblings)
            .map_err(D::Error::custom)?;

        deserializer.deserialize_any(self)
    }
}

impl<'de> Visitor<'de> for Node<'_> {
    type Value = DesignValue;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a JSON value")
    }

    fn visit_unit<E>(self) -> Result<DesignValue, E> {
        Ok(DesignValue::Empty)
    }

    fn visit_bool<E>(self, flag: bool) -> Result<DesignValue, E> {
        Ok(DesignValue::Flag(flag))
    }

    fn visit_i64<E>(self, number: i64) -> Result<DesignValue, E> {
        Ok(DesignValue::Number(number.into()))
    }

    fn visit_u64<E>(self, number: u64) -> Result<DesignValue, E> {
        Ok(DesignValue::Number(number.into()))
    }

    fn visit_f64<E: de::Error>(self, number: f64) -> Result<DesignValue, E> {
        serde_json::Number::from_f64(number)
            .map(DesignValue::Number)
            .ok_or_else(|| E::custom(self.budget.refuse(Error::Number)))
    }

    fn visit_str<E: de::Error>(self, text: &str) -> Result<DesignValue, E> {
        self.budget
            .within(text.len(), MAX_STRING_BYTES, Error::StringLength)
            .map_err(E::custom)?;

        Ok(DesignValue::Text(text.to_owned()))
    }

    fn visit_string<E: de::Error>(self, text: String) -> Result<DesignValue, E> {
        self.budget
            .within(text.len(), MAX_STRING_BYTES, Error::StringLength)
            .map_err(E::custom)?;

        Ok(DesignValue::Text(text))
    }

    // Size hints are ignored: the sender does not choose an allocation.
    fn visit_seq<A: SeqAccess<'de>>(mut self, mut seq: A) -> Result<DesignValue, A::Error> {
        let mut items = Vec::new();

        while let Some(item) = seq.next_element_seed(self.child(items.len()))? {
            items.push(item);
        }

        Ok(DesignValue::List(items))
    }

    fn visit_map<A: MapAccess<'de>>(self, map: A) -> Result<DesignValue, A::Error> {
        self.fields(map).map(DesignValue::Fields)
    }
}

impl Node<'_> {
    fn fields<'de, A: MapAccess<'de>>(
        mut self,
        mut map: A,
    ) -> Result<BTreeMap<String, DesignValue>, A::Error> {
        let mut fields = BTreeMap::new();

        while let Some(key) = map.next_key_seed(Key {
            fields: &fields,
            budget: self.budget,
        })? {
            let item = map.next_value_seed(self.child(fields.len()))?;
            fields.insert(key, item);
        }

        Ok(fields)
    }
}

/// A key is judged before its value is read. A repeated key is refused because the
/// original text goes back on the wire, shadowed value included.
struct Key<'b> {
    fields: &'b BTreeMap<String, DesignValue>,
    budget: &'b mut Budget,
}

impl<'de> DeserializeSeed<'de> for Key<'_> {
    type Value = String;

    fn deserialize<D: Deserializer<'de>>(self, deserializer: D) -> Result<String, D::Error> {
        deserializer.deserialize_str(self)
    }
}

impl Visitor<'_> for Key<'_> {
    type Value = String;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a JSON key")
    }

    fn visit_str<E: de::Error>(self, key: &str) -> Result<String, E> {
        if self.fields.len() == MAX_ENTRIES {
            return Err(E::custom(self.budget.refuse(Error::Entries)));
        }
        if key.is_empty() || key.len() > MAX_KEY_BYTES {
            return Err(E::custom(self.budget.refuse(Error::Key)));
        }
        if self.fields.contains_key(key) {
            return Err(E::custom(self.budget.refuse(Error::DuplicateKey)));
        }

        Ok(key.to_owned())
    }
}

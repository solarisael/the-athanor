//! Room-scoped append-only archives and fold coordinates.
mod file;
mod gate;
mod pg;
mod redaction;
mod tree;

pub use file::FileArchive;
pub use gate::{Admission, Gate};
pub use pg::PgArchive;
pub use tree::Span;

use anyhow::{Context, Result, bail, ensure};
use sha2::{Digest, Sha256};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Key {
    Unit(u64),
    Node(Span),
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Entry {
    key: Key,
    text: String,
    source: Option<String>,
    digest: String,
}

impl Entry {
    /// A unit has no derived sources. Use `leaf` or `branch` for summaries.
    pub fn new(key: Key, text: &str) -> Result<Self> {
        let Key::Unit(seq) = key else {
            bail!("Orihon nodes require their source entries");
        };
        i64::try_from(seq)?;

        Self::prepare(key, text, None)
    }

    pub fn leaf(unit: &Self, summary: &str) -> Result<Self> {
        let Key::Unit(seq) = unit.key else {
            bail!("an Orihon leaf needs a unit");
        };
        let span = Span::new(seq, 0).context("invalid unit coordinate")?;

        Self::prepare(Key::Node(span), summary, Some(unit.digest.clone()))
    }

    pub fn branch(left: &Self, right: &Self, summary: &str) -> Result<Self> {
        let Key::Node(first) = left.key else {
            bail!("an Orihon branch needs two nodes");
        };
        let span = first.parent().context("Orihon tree depth exceeded")?;
        let children = span
            .children()
            .context("missing Orihon child coordinates")?;

        ensure!(
            children.map(Key::Node) == [left.key, right.key],
            "expected ordered Orihon siblings"
        );

        Self::prepare(Key::Node(span), summary, Some(branch_source(left, right)))
    }

    fn prepare(key: Key, raw: &str, source: Option<String>) -> Result<Self> {
        let text = redaction::redact(raw)?;
        let digest = entry_digest(key, &text, source.as_deref())?;

        Ok(Self {
            key,
            text,
            source,
            digest,
        })
    }

    pub fn key(&self) -> Key {
        self.key
    }
    pub fn text(&self) -> &str {
        &self.text
    }

    fn verified(key: Key, text: String, source: Option<String>, digest: String) -> Result<Self> {
        let expected = entry_digest(key, &text, source.as_deref())?;

        ensure!(expected == digest, "Orihon content digest mismatch");
        ensure!(
            redaction::redact(&text)? == text,
            "Orihon stored text contains credentials"
        );
        Ok(Self {
            key,
            text,
            source,
            digest,
        })
    }
}

fn branch_source(left: &Entry, right: &Entry) -> String {
    sha256(&format!("{}:{}", left.digest, right.digest))
}

fn entry_digest(key: Key, text: &str, source: Option<&str>) -> Result<String> {
    ensure!(!text.contains('\0'), "Orihon text cannot contain NUL");

    let Key::Node(span) = key else {
        ensure!(source.is_none(), "unexpected source on Orihon unit");
        return Ok(sha256(text));
    };
    let source = source.context("missing Orihon sources")?;
    let level = span.level();
    let index = span.first() >> level;

    ensure!(
        (1..=16_384).contains(&text.len()),
        "invalid Orihon summary size"
    );

    Ok(sha256(&format!(
        "{level}:{index}:{source}:{}",
        sha256(text)
    )))
}

fn sha256(text: &str) -> String {
    format!("{:x}", Sha256::digest(text.as_bytes()))
}

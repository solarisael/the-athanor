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

use anyhow::{Result, ensure};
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
}

impl Entry {
    /// Redacts credentials before either archive can persist the text.
    pub fn new(key: Key, text: &str) -> Result<Self> {
        Ok(Self {
            key,
            text: redaction::redact(text)?,
        })
    }

    pub fn key(&self) -> Key {
        self.key
    }
    pub fn text(&self) -> &str {
        &self.text
    }

    fn verified(key: Key, text: String, digest: &str) -> Result<Self> {
        ensure!(sha256(&text) == digest, "Orihon content digest mismatch");
        ensure!(
            redaction::redact(&text)? == text,
            "Orihon stored text contains credentials"
        );
        Ok(Self { key, text })
    }
}

fn sha256(text: &str) -> String {
    format!("{:x}", Sha256::digest(text.as_bytes()))
}

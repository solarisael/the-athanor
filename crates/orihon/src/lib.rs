//! Room-scoped append-only archives and fold coordinates.
mod file;
mod gate;
mod pg;
mod tree;
mod view;
pub use view::View;
pub const MAX_BODY_BYTES: usize = 1024 * 1024;

pub use file::FileArchive;
pub use gate::{Admission, Gate};
pub use pg::{ORIGIN_COLUMNS, PgArchive, READ_ORIGIN, READ_RECORDED_AT, StoredRow, WRITE_ORIGIN};
pub use tree::Span;

use anyhow::{Context, Result, bail};
use chrono::{DateTime, Utc};
use hearth_ids::{NonEmptyText, Rfc3339Timestamp, Slug, TurnOrigin};
use sha2::{Digest, Sha256};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Key {
    Unit(u64),
    Node(Span),
}

impl Key {
    /// The first turn the entry covers.
    pub fn first(self) -> u64 {
        match self {
            Self::Unit(seq) => seq,
            Self::Node(span) => span.first(),
        }
    }
}

#[derive(Clone, Debug)]
pub struct Entry {
    key: Key,
    text: String,
    source: Option<String>,
    digest: String,
    origin: Option<TurnOrigin>,
    recorded_at: Option<DateTime<Utc>>,
}

/// The archive sets the time when it stores an entry, so a retry compares everything else.
impl PartialEq for Entry {
    fn eq(&self, other: &Self) -> bool {
        (
            self.key,
            &self.text,
            &self.source,
            &self.digest,
            &self.origin,
        ) == (
            other.key,
            &other.text,
            &other.source,
            &other.digest,
            &other.origin,
        )
    }
}

impl Eq for Entry {}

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

        if children.map(Key::Node) != [left.key, right.key] {
            bail!("expected ordered Orihon siblings");
        }

        Self::prepare(Key::Node(span), summary, Some(branch_source(left, right)))
    }

    fn prepare(key: Key, raw: &str, source: Option<String>) -> Result<Self> {
        if raw.len() > MAX_BODY_BYTES {
            bail!("Orihon body too large");
        }
        let text = orihon_redaction::redact(raw)?;
        let digest = entry_digest(key, &text, source.as_deref())?;

        Ok(Self {
            key,
            text,
            source,
            digest,
            origin: None,
            recorded_at: None,
        })
    }

    /// Provenance stays outside the digest: a fold binds only what was said.
    pub fn said_by(mut self, origin: Option<TurnOrigin>) -> Self {
        self.origin = origin.map(|mut origin| {
            origin.said_at = origin.said_at.map(Rfc3339Timestamp::truncate_to_micros);
            origin
        });
        self
    }

    pub fn recorded(mut self, at: Option<DateTime<Utc>>) -> Self {
        self.recorded_at = at.filter(|time| Rfc3339Timestamp::from_utc(*time).is_ok());
        self
    }

    pub fn origin(&self) -> Option<&TurnOrigin> {
        self.origin.as_ref()
    }

    pub fn recorded_at(&self) -> Option<DateTime<Utc>> {
        self.recorded_at
    }

    pub fn said_at(&self) -> Option<DateTime<Utc>> {
        self.origin
            .as_ref()
            .map_or(self.recorded_at, |origin| origin.time(self.recorded_at))
    }

    fn check_retry(&self, stored: &Self) -> Result<()> {
        if self != stored {
            bail!("Orihon key already holds different content");
        }
        Ok(())
    }

    pub fn key(&self) -> Key {
        self.key
    }
    pub fn digest(&self) -> &str {
        &self.digest
    }
    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn into_text(self) -> String {
        self.text
    }

    /// Verify a stored entry against its immediate source and persisted digest.
    pub fn verified(
        key: Key,
        text: String,
        source: Option<String>,
        digest: String,
    ) -> Result<Self> {
        // Rebuild using the same size, redaction and provenance checks as a write.
        let entry = Self::prepare(key, &text, source)?;

        if (entry.digest.as_str(), entry.text.as_str()) != (digest.as_str(), text.as_str()) {
            bail!("Orihon content digest mismatch or unredacted credentials");
        }

        Ok(entry)
    }
}

fn branch_source(left: &Entry, right: &Entry) -> String {
    sha256(&format!("{}:{}", left.digest, right.digest))
}

fn entry_digest(key: Key, text: &str, source: Option<&str>) -> Result<String> {
    if text.len() > MAX_BODY_BYTES {
        bail!("Orihon body too large");
    }
    if text.contains('\0') {
        bail!("Orihon text cannot contain NUL");
    }

    let (span, source) = match (key, source) {
        (Key::Unit(_), None) => return Ok(sha256(text)),
        (Key::Node(span), Some(source)) => (span, source),
        _ => bail!("invalid Orihon source for key"),
    };
    let level = span.level();
    let index = span.first() >> level;

    if !(1..=16_384).contains(&text.len()) {
        bail!("invalid Orihon summary size");
    }

    Ok(sha256(&format!(
        "{level}:{index}:{source}:{}",
        sha256(text)
    )))
}

fn sha256(text: &str) -> String {
    format!("{:x}", Sha256::digest(text.as_bytes()))
}

pub trait Archive: Sync {
    fn save(&self, entry: &Entry) -> impl Future<Output = Result<()>> + Send;
    fn load(&self, key: Key) -> impl Future<Output = Result<Entry>> + Send;
    fn next_seq(&self) -> impl Future<Output = Result<u64>> + Send;
    /// The unit that already holds this harness's turn.
    fn find_turn(
        &self,
        harness: &Slug,
        turn: &NonEmptyText<256>,
    ) -> impl Future<Output = Result<Option<u64>>> + Send;

    /// Read an exact half-open unit page. Missing units never shorten the result silently.
    fn load_range(
        &self,
        range: std::ops::Range<u64>,
    ) -> impl Future<Output = Result<Vec<Entry>>> + Send {
        async move {
            let count = range
                .end
                .checked_sub(range.start)
                .context("reversed Orihon range")?;
            if count > 64 {
                bail!("Orihon page exceeds 64 units");
            }

            let mut entries = Vec::with_capacity(count as usize);
            for seq in range {
                entries.push(self.load(Key::Unit(seq)).await?);
            }
            Ok(entries)
        }
    }
}

pub async fn install(pool: &sqlx::PgPool) -> sqlx::Result<()> {
    sqlx::raw_sql(include_str!("../sql/install.sql"))
        .execute(pool)
        .await?;
    Ok(())
}

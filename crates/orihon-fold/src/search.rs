//! Finds past turns that share words with a query, in one room.
use std::collections::BTreeSet;

use anyhow::Result;
use chrono::{DateTime, Utc};
use hearth_ids::TurnOrigin;
use orihon::{Archive, Key};
use vault_documents::text;

/// enough: each search reads the newest 256 turns one by one and ignores older ones. Add a
/// full-text index when rooms need to find older turns.
pub const SEARCH_WINDOW: u64 = 256;

const QUERY_TERMS: usize = 32;

/// The newest turn beats the oldest by this share of a full match.
const RECENCY: f64 = 0.2;

/// Prompts carry more filler than document queries, so this goes beyond the vault's
/// stopwords. Entries are in `text::normalized` form.
const FILLER: &[&str] = &[
    "about", "all", "also", "am", "an", "and", "any", "are", "as", "at", "be", "been", "but", "by",
    "can", "could", "did", "do", "does", "don", "for", "from", "get", "had", "has", "have", "he",
    "her", "him", "his", "how", "if", "in", "into", "is", "it", "its", "just", "know", "let",
    "like", "ll", "me", "my", "no", "not", "now", "of", "ok", "on", "or", "our", "please", "re",
    "say", "said", "she", "should", "so", "some", "tell", "than", "that", "the", "their", "them",
    "then", "there", "these", "they", "this", "those", "to", "us", "ve", "want", "was", "we",
    "were", "what", "when", "where", "which", "who", "why", "will", "with", "would", "yes", "you",
    "your", "ao", "aos", "as", "com", "como", "da", "das", "de", "dela", "dele", "disse", "do",
    "dos", "ela", "ele", "em", "essa", "esse", "esta", "este", "eu", "foi", "isso", "isto", "ja",
    "mais", "mas", "me", "meu", "minha", "muito", "na", "nao", "nas", "nos", "nossa", "nosso",
    "os", "ou", "para", "pela", "pelo", "por", "pra", "qual", "quando", "que", "quem", "se", "sem",
    "ser", "seu", "sim", "sobre", "sua", "tem", "ter", "um", "uma", "voce",
];

#[derive(Clone, Debug, PartialEq)]
pub struct Hit {
    pub seq: u64,
    /// At most 900 characters around the first query word, on one line.
    pub excerpt: String,
    /// The share of query words found, from 0 to 1, plus up to 0.2 for recency.
    pub score: f64,
    pub origin: Option<TurnOrigin>,
    pub recorded_at: Option<DateTime<Utc>>,
}

/// The best matches among the newest `SEARCH_WINDOW` turns, best first.
///
/// A query of nothing but filler finds nothing. Text was redacted when it was stored.
pub async fn search_units(archive: &impl Archive, query: &str, limit: usize) -> Result<Vec<Hit>> {
    search_through(archive, query, limit, archive.next_seq().await?).await
}

/// Search the same immutable range whose exclusive end the page reports.
pub async fn search_through(
    archive: &impl Archive,
    query: &str,
    limit: usize,
    end: u64,
) -> Result<Vec<Hit>> {
    let terms = subjects(query);

    if terms.is_empty() || limit == 0 {
        return Ok(Vec::new());
    }
    let start = end.saturating_sub(SEARCH_WINDOW);
    let mut hits = Vec::new();

    for seq in start..end {
        let unit = archive.load(Key::Unit(seq)).await?;
        let folded = text::normalized(unit.text());
        let shared = terms.iter().filter(|term| mentions(&folded, term)).count();

        if shared > 0 {
            let recency = (seq - start) as f64 / SEARCH_WINDOW as f64;
            hits.push(Hit {
                seq,
                excerpt: String::new(),
                score: shared as f64 / terms.len() as f64 + RECENCY * recency,
                origin: None,
                recorded_at: None,
            });
        }
    }
    hits.sort_unstable_by(|a, b| b.score.total_cmp(&a.score).then(b.seq.cmp(&a.seq)));
    hits.truncate(limit);

    // Read the winners again rather than hold every matching turn in memory.
    for hit in &mut hits {
        let unit = archive.load(Key::Unit(hit.seq)).await?;
        hit.excerpt = text::excerpt(unit.text(), &terms);
        hit.origin = unit.origin().cloned();
        hit.recorded_at = unit.recorded_at();
    }

    Ok(hits)
}

fn subjects(query: &str) -> Vec<String> {
    let mut terms = BTreeSet::new();
    text::tokens(&text::normalized(query), |word| {
        if word.len() > 1 && terms.len() < QUERY_TERMS && !FILLER.contains(&word) {
            terms.insert(word.to_owned());
        }
    });

    terms.into_iter().collect()
}

/// A term counts where a word starts, so "fold" finds "folding" and "art" skips "start".
/// Unspaced scripts have no such boundary.
fn mentions(folded: &str, term: &str) -> bool {
    folded
        .match_indices(term)
        .any(|(at, _)| !term.is_ascii() || !folded[..at].ends_with(char::is_alphanumeric))
}

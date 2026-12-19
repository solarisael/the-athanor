use super::memory_reference::MemoryReferences;
use crate::bm25f;
use crate::config::QUERY_DATE_RE;
use chrono::NaiveDate;
use std::collections::{BTreeSet, VecDeque};

pub(super) fn query_dates(query: &str) -> Vec<NaiveDate> {
    QUERY_DATE_RE
        .captures_iter(query)
        .filter_map(|c| {
            NaiveDate::from_ymd_opt(c[1].parse().ok()?, c[2].parse().ok()?, c[3].parse().ok()?)
        })
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect()
}
/// Canon lookup terms: every alphanumeric fragment and whitespace compound,
/// filler included, because a canonical name can be any word (`Like`).
pub(super) fn lookup_terms(query: &str) -> Vec<String> {
    words_to_terms(query.split_whitespace(), |_| true)
}

/// Ranking and coverage terms: the lookup terms of words that carry a subject.
pub(crate) fn query_terms(query: &str) -> Vec<String> {
    words_to_terms(bm25f::content_words(query), bm25f::is_content_term)
}

fn words_to_terms<'a>(words: impl Iterator<Item = &'a str>, keep: fn(&str) -> bool) -> Vec<String> {
    let mut terms = BTreeSet::new();
    for word in words {
        terms.extend(
            word.split(|c: char| !c.is_alphanumeric())
                .map(str::to_lowercase)
                .filter(|term| term.len() >= 2 && keep(term)),
        );
        // Compound tokens split only on whitespace so `-`, `/`, `.`, `_` survive
        // inside a token (pais/mais, queue-maintenance); edge punctuation that is
        // not part of a compound (quotes, commas, trailing periods) is trimmed.
        let compound = word
            .trim_matches(|c: char| !c.is_alphanumeric())
            .to_lowercase();
        if compound.len() >= 2 && keep(&compound) {
            terms.insert(compound);
        }
    }
    terms.into_iter().collect()
}

pub(super) fn like_patterns(terms: &[String]) -> Vec<String> {
    terms.iter().map(|term| format!("%{term}%")).collect()
}
/// The text of the one semantic retry: subject tokens in query order, first
/// occurrence kept, exact-reference tokens gone. `None` when the query is all
/// filler or holds no filler, because the retry would embed nothing or embed
/// the same meaning again.
pub(super) fn subject_retry_text(query: &str, references: &MemoryReferences) -> Option<String> {
    let is_reference = |token: &String| {
        references
            .terms
            .contains(token.trim_matches(|c: char| !c.is_alphanumeric()))
    };
    let tokens = bm25f::content_tokens(query);
    let mut seen = BTreeSet::new();
    let subject = tokens
        .iter()
        .filter(|token| !is_reference(token) && seen.insert(token.as_str()))
        .map(String::as_str)
        .collect::<Vec<_>>();
    let distinct_tokens = bm25f::tokens(query)
        .into_iter()
        .filter(|token| token.len() >= 2 && !is_reference(token))
        .collect::<BTreeSet<_>>();
    (!subject.is_empty() && subject.len() < distinct_tokens.len()).then(|| subject.join(" "))
}
pub(crate) fn term_evidence(terms: &[String], fields: &[&str]) -> (Vec<String>, Vec<String>) {
    let haystack = fields.join(" ").to_lowercase();
    let matched = terms
        .iter()
        .filter(|term| haystack.contains(term.as_str()))
        .cloned()
        .collect::<Vec<_>>();
    let missing = terms
        .iter()
        .filter(|term| !matched.contains(term))
        .cloned()
        .collect::<Vec<_>>();
    (matched, missing)
}

const EXCERPT_MAX_CHARS: usize = 1200;

pub(crate) fn exceeds_excerpt(body: &str) -> bool {
    body.chars().count() > EXCERPT_MAX_CHARS
}

fn snap_end_boundary(text: &str) -> &str {
    let trimmed = text.trim_end();
    let total_chars = trimmed.chars().count();
    if total_chars < 24 {
        return trimmed;
    }
    let min_sentence = (total_chars * 4) / 5;
    let min_word = (total_chars * 3) / 4;
    let mut sentence_cut: Option<usize> = None;
    let mut word_cut: Option<usize> = None;
    let chars: Vec<(usize, char)> = trimmed.char_indices().collect();
    for (idx, (byte, ch)) in chars.iter().enumerate() {
        if idx >= min_sentence
            && matches!(ch, '.' | '!' | '?')
            && chars
                .get(idx + 1)
                .is_none_or(|(_, next)| next.is_whitespace())
        {
            sentence_cut = Some(byte + ch.len_utf8());
        }
        if idx >= min_word && ch.is_whitespace() {
            word_cut = Some(*byte);
        }
    }
    let cut = sentence_cut.or(word_cut);
    match cut {
        Some(byte) if byte > 0 => trimmed[..byte].trim_end(),
        _ => trimmed,
    }
}

pub(crate) fn bounded_excerpt(body: &str) -> String {
    if !exceeds_excerpt(body) {
        return body.to_owned();
    }
    let raw: String = body.chars().take(EXCERPT_MAX_CHARS).collect();
    let snapped = snap_end_boundary(&raw);
    format!("{snapped}…")
}

pub(super) fn source_passage(
    body: &str,
    terms: &[String],
    chunk_index: Option<i64>,
) -> (String, protocol::RecallPassage) {
    const WINDOW: usize = 384;
    const LEADING_CONTEXT: usize = 96;
    if terms.is_empty() || body.chars().take(WINDOW + 1).count() <= WINDOW {
        let excerpt: String = body.chars().take(WINDOW).collect();
        let end = excerpt.chars().count() as u64;

        return (
            excerpt,
            protocol::RecallPassage {
                char_start: 0,
                char_end: end,
                chunk_index,
            },
        );
    }

    struct Pattern {
        characters: Vec<char>,
        prefix: Vec<usize>,
        matched: usize,
        last_start: Option<usize>,
    }
    let mut patterns = terms
        .iter()
        .filter(|term| !term.is_empty())
        .map(|term| {
            let characters: Vec<char> = term.chars().collect();
            let mut prefix = vec![0; characters.len()];
            let mut matched = 0;
            for index in 1..characters.len() {
                while matched > 0 && characters[index] != characters[matched] {
                    matched = prefix[matched - 1];
                }
                if characters[index] == characters[matched] {
                    matched += 1;
                }
                prefix[index] = matched;
            }
            Pattern {
                characters,
                prefix,
                matched: 0,
                last_start: None,
            }
        })
        .collect::<Vec<_>>();
    let longest = patterns
        .iter()
        .map(|pattern| pattern.characters.len())
        .max()
        .unwrap_or(1);
    // Prefix links keep matching linear per query term. Only the current
    // passage and the longest folded term need source-offset bookkeeping.
    let mut folded_offsets = VecDeque::with_capacity(longest);
    let mut source_offsets = VecDeque::with_capacity(WINDOW);
    let mut best_distinct = 0;
    let mut start = 0;
    let mut start_byte = 0;
    for (index, (byte, character)) in body.char_indices().enumerate() {
        source_offsets.push_back((index, byte));
        if source_offsets.len() > WINDOW {
            source_offsets.pop_front();
        }
        for folded in character.to_lowercase() {
            folded_offsets.push_back(index);
            if folded_offsets.len() > longest {
                folded_offsets.pop_front();
            }
            for pattern in &mut patterns {
                while pattern.matched > 0 && pattern.characters[pattern.matched] != folded {
                    pattern.matched = pattern.prefix[pattern.matched - 1];
                }
                if pattern.characters[pattern.matched] == folded {
                    pattern.matched += 1;
                }
                if pattern.matched == pattern.characters.len() {
                    pattern.last_start = folded_offsets
                        .get(folded_offsets.len() - pattern.characters.len())
                        .copied();
                    pattern.matched = pattern.prefix[pattern.matched - 1];
                }
            }
        }
        let window_start = (index + 1).saturating_sub(WINDOW);
        let mut distinct = 0;
        let mut earliest = index;
        for hit in patterns.iter().filter_map(|pattern| pattern.last_start) {
            if hit >= window_start {
                distinct += 1;
                earliest = earliest.min(hit);
            }
        }
        if distinct > best_distinct {
            best_distinct = distinct;
            start = window_start.max(earliest.saturating_sub(LEADING_CONTEXT));
            start_byte = source_offsets[start - window_start].1;
            if distinct == patterns.len() {
                break;
            }
        }
    }
    // Snap start forward off a split word when starting mid-body so excerpts
    // never open mid-word like `"er said"`.
    if start > 0 {
        let slice = &body[start_byte..];
        let prev_char = body[..start_byte].chars().next_back();
        let starts_mid_word = prev_char.is_some_and(|c| !c.is_whitespace())
            && slice.chars().next().is_some_and(|c| !c.is_whitespace());
        if starts_mid_word {
            if let Some((ws_byte, ws_ch)) = slice
                .char_indices()
                .take(48)
                .find(|(_, c)| c.is_whitespace())
            {
                let after_ws = &slice[ws_byte + ws_ch.len_utf8()..];
                let skip_ws = after_ws
                    .char_indices()
                    .find(|(_, c)| !c.is_whitespace())
                    .map(|(b, _)| b)
                    .unwrap_or(0);
                let advance_bytes = ws_byte + ws_ch.len_utf8() + skip_ws;
                let advance_chars = slice[..advance_bytes].chars().count();
                if advance_chars < WINDOW / 2 {
                    start += advance_chars;
                    start_byte += advance_bytes;
                }
            }
        }
    }

    let raw_slice = &body[start_byte..];
    let mut raw_chars = raw_slice.chars();
    let taken: String = raw_chars.by_ref().take(WINDOW).collect();
    let has_more = raw_chars.next().is_some();
    // Keep `excerpt` an exact substring of `body[char_start..char_end]` (preserving
    // RecallPassage offset provenance and <= WINDOW length), while snapping end
    // off a split word when whitespace exists near the boundary.
    let excerpt = if has_more {
        snap_end_boundary(&taken).to_owned()
    } else {
        taken
    };
    let end = start + excerpt.chars().count();

    (
        excerpt,
        protocol::RecallPassage {
            char_start: start as u64,
            char_end: end as u64,
            chunk_index,
        },
    )
}

pub(crate) fn candidate_terms(
    terms: &[String],
    fields: &[&str],
) -> (Vec<String>, Vec<String>, f64) {
    let (matched, missing) = term_evidence(terms, fields);
    let coverage = if terms.is_empty() {
        0.0
    } else {
        matched.len() as f64 / terms.len() as f64
    };
    (matched, missing, coverage)
}

/// Keep the reranking sidecar deliberately narrower than the regular recall
/// result. It receives only candidate cards with bounded excerpts; raw lane
/// arrays, record bodies, canon, taxonomy, and neighbors never enter it.
fn bounded_rerank_candidate(candidate: &serde_json::Value) -> Option<serde_json::Value> {
    let memory_id = candidate["memory_id"].as_i64()?;
    let excerpt = candidate
        .get("excerpt")
        .or_else(|| candidate.get("body"))
        .and_then(serde_json::Value::as_str)?;
    let mut projected = serde_json::Map::new();
    for key in [
        "memory_id",
        "source_path",
        "title",
        "heading_path",
        "sources",
        "term_coverage",
        "matched_terms",
        "missing_terms",
        "score",
        "semantic_score",
        "content_score",
        "bm25f_score",
        "bm25f_fields",
        "semantic_lexical_score",
        "semantic_lexical_fields",
        "durability",
        "temporal_weight",
        "reasons",
        "source",
        "chunk_index",
        "passage",
    ] {
        if let Some(value) = candidate.get(key) {
            projected.insert(key.to_owned(), value.clone());
        }
    }
    projected.insert("memory_id".to_owned(), serde_json::Value::from(memory_id));
    projected.insert(
        "excerpt".to_owned(),
        serde_json::Value::String(excerpt.chars().take(384).collect()),
    );
    if !projected.contains_key("score") {
        let score = candidate
            .get("bm25f_score")
            .and_then(serde_json::Value::as_f64)
            .unwrap_or_default();
        projected.insert("score".to_owned(), serde_json::Value::from(score));
    }
    Some(serde_json::Value::Object(projected))
}

pub(super) fn should_build_rerank_candidates(
    projection: hearth::RecallProjection,
    top_k: u32,
) -> bool {
    projection.is_auto() && top_k > 0
}

pub(super) fn build_rerank_candidates(
    baseline: &[serde_json::Value],
    broad: &[serde_json::Value],
    exact_memory_ids: &BTreeSet<i64>,
    top_k: usize,
) -> Vec<serde_json::Value> {
    let mut seen = BTreeSet::new();
    baseline
        .iter()
        .chain(broad)
        .filter_map(bounded_rerank_candidate)
        .filter(|candidate| {
            let Some(memory_id) = candidate["memory_id"].as_i64() else {
                return false;
            };
            !exact_memory_ids.contains(&memory_id) && seen.insert(memory_id)
        })
        .take(top_k)
        .collect()
}

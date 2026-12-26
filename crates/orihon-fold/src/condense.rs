//! One-line summaries of turns and of summary pairs.
use std::cmp::Reverse;

use anyhow::Result;
use vault_documents::text;

/// No stored summary exceeds this, whichever condenser wrote it.
pub const MAX_SUMMARY_BYTES: usize = 512;

/// Cutting through a mask makes redaction complete it, so a cut line needs room to grow.
pub(crate) const LINE_BYTES: usize = MAX_SUMMARY_BYTES - 32;

const JOIN: &str = " | ";
const PART_BYTES: usize = 160;
const PART_FLOOR: usize = 24;
const BRANCH_FLOOR: usize = 96;
const LONG_WORD: usize = 48;

/// Words that mark a decision, a rule or an outcome, in `text::normalized` form.
const DECISIONS: &[&str] = &[
    "agreed",
    "always",
    "because",
    "blocked",
    "bug",
    "decided",
    "decision",
    "error",
    "failed",
    "fixed",
    "instead",
    "must",
    "never",
    "next",
    "prefer",
    "remember",
    "shipped",
    "todo",
    "combinado",
    "corrigido",
    "decidido",
    "decidimos",
    "decisao",
    "erro",
    "falhou",
    "lembrar",
    "nunca",
    "porque",
    "prefiro",
    "proximo",
    "sempre",
];

/// Writes the summaries that `sync_folds` stores.
///
/// The fold tree flattens each result to one line and caps it at `MAX_SUMMARY_BYTES`.
/// A blank result is an error. Stored summaries never change, so a new condenser
/// affects only the folds that are still missing.
pub trait Condenser: Sync {
    fn leaf(&self, unit: &str) -> impl Future<Output = Result<String>> + Send;

    /// `left` is the older half.
    fn branch(&self, left: &str, right: &str) -> impl Future<Output = Result<String>> + Send;
}

/// Keeps the opening and the parts with decisions, identifiers and names, in source order.
/// It is deterministic and needs no model or network.
#[derive(Clone, Copy, Debug, Default)]
pub struct ExtractiveCondenser;

impl Condenser for ExtractiveCondenser {
    async fn leaf(&self, unit: &str) -> Result<String> {
        let summary = extract(unit, LINE_BYTES);

        // An archive accepts blank turns but refuses blank summaries.
        if summary.is_empty() {
            return Ok("(blank turn)".to_owned());
        }

        Ok(summary)
    }

    async fn branch(&self, left: &str, right: &str) -> Result<String> {
        // Half the children's size, so a merge always gives bytes back to the view.
        let limit = ((left.len() + right.len()) / 2).clamp(BRANCH_FLOOR, LINE_BYTES);
        let room = limit - JOIN.len();
        let newer = extract(right, room.saturating_sub(left.len()).max(room / 2));
        let older = extract(left, room - newer.len());

        Ok(format!("{older}{JOIN}{newer}"))
    }
}

fn extract(source: &str, limit: usize) -> String {
    if source.len() <= limit {
        return one_line(source, limit);
    }

    let mut parts: Vec<(usize, &str)> = source
        .lines()
        .flat_map(|line| line.split(JOIN))
        .flat_map(|part| part.split_inclusive(". "))
        .map(str::trim)
        .filter(|part| !part.is_empty())
        .enumerate()
        .collect();
    let share = (limit / parts.len().max(1)).max(PART_BYTES);
    // The opening names the subject, so it always stays.
    parts.sort_by_cached_key(|&(at, part)| (at > 0, Reverse(signal(part)), at));

    let mut room = limit;
    let mut kept = Vec::new();

    for (at, part) in parts {
        let line = one_line(part, room.min(share));
        room = room.saturating_sub(line.len() + JOIN.len());
        kept.push((at, line));

        if room < PART_FLOOR {
            break;
        }
    }
    kept.sort_unstable();

    let lines: Vec<String> = kept.into_iter().map(|(_, line)| line).collect();
    lines.join(JOIN)
}

fn signal(part: &str) -> usize {
    let mut weight = 0;
    text::tokens(&text::normalized(part), |word| {
        if DECISIONS.contains(&word) {
            weight += 4;
        } else if text::compound(word) || word.contains(|c: char| c.is_ascii_digit()) {
            weight += 1;
        }
    });
    let names = part
        .split_whitespace()
        .skip(1)
        .filter(|word| word.starts_with(char::is_uppercase))
        .count();

    // Capped, so a long paragraph cannot win on length alone.
    (weight + names).min(8)
}

/// Whitespace collapses to single spaces. The cut falls between words, except in long
/// tokens and unspaced scripts, where it falls between characters.
pub(crate) fn one_line(source: &str, limit: usize) -> String {
    let mut line = String::new();

    for word in source.split_whitespace() {
        if !line.is_empty() {
            line.push(' ');
        }
        line.push_str(word);

        if line.len() > limit {
            break;
        }
    }

    if line.len() > limit {
        let cut = line.floor_char_boundary(limit);
        let end = line[..cut]
            .rfind(' ')
            .filter(|space| cut - space <= LONG_WORD)
            .unwrap_or(cut);
        line.truncate(end);
    }

    line
}

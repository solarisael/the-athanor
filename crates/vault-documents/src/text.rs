use std::collections::BTreeSet;
use unicode_normalization::{UnicodeNormalization, char::is_combining_mark};

const SEPARATORS: [char; 7] = ['_', ':', '+', '#', '.', '/', '-'];
const STOPWORDS: &[&str] = &[
    "a", "an", "and", "are", "as", "at", "be", "by", "do", "for", "from", "how", "i", "in", "is",
    "it", "of", "on", "or", "that", "the", "this", "to", "was", "we", "what", "when", "where",
    "which", "with", "you", "ao", "aos", "com", "como", "da", "das", "de", "dos", "e", "em", "eu",
    "na", "nas", "no", "nos", "o", "os", "ou", "para", "por", "que", "se", "um", "uma",
];

pub fn normalized(input: &str) -> String {
    input
        .nfkd()
        .filter(|c| !is_combining_mark(*c))
        .flat_map(char::to_lowercase)
        .collect()
}

pub fn tokens(input: &str, mut visit: impl FnMut(&str)) {
    for raw in input.split(|c: char| !c.is_alphanumeric() && !SEPARATORS.contains(&c)) {
        let term = raw.trim_matches(SEPARATORS);

        if term.is_empty() {
            continue;
        }

        visit(term);
        if term.contains(SEPARATORS) {
            for part in term.split(SEPARATORS) {
                if !part.is_empty() {
                    visit(part);
                }
            }
        }
    }
}

pub fn compound(term: &str) -> bool {
    term.contains(SEPARATORS) && term.chars().count() >= 4
}

pub fn terms(query: &str) -> Vec<String> {
    let mut all = BTreeSet::new();
    tokens(query, |term| {
        all.insert(term.to_owned());
    });
    let significant =
        |term: &String| term.chars().count() > 1 && !STOPWORDS.contains(&term.as_str());

    if all.iter().any(significant) {
        all.retain(significant);
    }

    all.into_iter().collect()
}

pub fn phrases(query: &str) -> BTreeSet<String> {
    let mut phrases = BTreeSet::new();
    let mut add = |part: &str| {
        if part.trim().chars().count() >= 3 {
            phrases.insert(part.trim().to_owned());
        }
    };
    add(query);
    let mut rest = query;
    while let Some((_, opened)) = rest.split_once(['"', '“']) {
        let Some((phrase, tail)) = opened.split_once(['"', '”']) else {
            break;
        };
        add(phrase);
        rest = tail;
    }

    phrases
}

pub fn excerpt(body: &str, terms: &[String]) -> String {
    const WIDTH: usize = 900;
    let body = body.split_whitespace().collect::<Vec<_>>().join(" ");
    let count = body.chars().count();

    if count <= WIDTH {
        return body;
    }

    let folded = normalized(&body);
    let offset = terms
        .iter()
        .filter_map(|term| folded.find(term))
        .min()
        .unwrap_or(0);
    // A compatibility character can expand to several letters. Never slice source at a folded offset.
    let mut bytes = 0;
    let mut position: usize = 0;
    for c in body.chars() {
        if bytes >= offset {
            break;
        }
        bytes += std::iter::once(c)
            .nfkd()
            .filter(|c| !is_combining_mark(*c))
            .flat_map(char::to_lowercase)
            .map(char::len_utf8)
            .sum::<usize>();
        position += 1usize;
    }

    let width = WIDTH - 2;
    let start = position.saturating_sub(width / 3).min(count - width);
    let mut result = String::new();
    if start > 0 {
        result.push('…');
    }
    result.extend(body.chars().skip(start).take(width));
    if start + width < count {
        result.push('…');
    }

    result
}

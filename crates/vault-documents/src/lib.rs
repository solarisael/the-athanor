//! Split one text source into addressable passages without touching the filesystem.
mod json;
mod markdown;
pub mod text;

use std::path::Path;

pub const CHUNK_CHARS: usize = 6000;
pub const OVERLAP: usize = 400;

#[derive(Clone, Copy)]
pub enum Format {
    Markdown,
    Json,
    JsonLines,
    Text,
}

impl Format {
    pub fn detect(path: &Path) -> Option<Self> {
        match path.extension()?.to_str()?.to_ascii_lowercase().as_str() {
            "md" | "markdown" => Some(Self::Markdown),
            "json" => Some(Self::Json),
            "jsonl" => Some(Self::JsonLines),
            "txt" => Some(Self::Text),
            _ => None,
        }
    }
}

#[derive(Default, Clone, Copy)]
pub struct Passage<'a> {
    pub title: &'a str,
    pub heading: &'a str,
    pub tags: &'a str,
    pub keys: &'a str,
    pub metadata: &'a str,
    pub body: &'a str,
}

/// Visit passages in source order. Diagnostics never include unparsed source text.
pub fn parse(format: Format, text: &str, mut visit: impl FnMut(Passage<'_>)) -> Vec<String> {
    let mut warnings = Vec::new();
    // Repeated headings and JSON keys must not turn a small file into gigabytes of scoring work.
    let mut remaining = 16 * 1024 * 1024usize;
    let mut emit = |passage: Passage<'_>| {
        chunks(passage, &mut |part| {
            let cost = part.title.len()
                + part.heading.len()
                + part.tags.len()
                + part.keys.len()
                + part.metadata.len()
                + part.body.len();
            remaining = remaining.saturating_sub(cost);
            if remaining > 0 {
                visit(part);
            }
        })
    };

    match format {
        Format::Markdown => markdown::sections(text, &mut emit),
        Format::Json => json::file(text, &mut emit, &mut warnings),
        Format::JsonLines => json::lines(text, &mut emit, &mut warnings),
        Format::Text => emit(Passage {
            body: text,
            ..Passage::default()
        }),
    }

    if remaining == 0 {
        warnings.push("excessive passage expansion; partial results".into());
    }

    warnings
}

fn chunks(mut passage: Passage<'_>, visit: &mut impl FnMut(Passage<'_>)) {
    let mut rest = passage.body.trim();
    let mut number = 1;
    let heading = passage.heading;

    while !rest.is_empty() {
        let end = rest
            .char_indices()
            .nth(CHUNK_CHARS)
            .map_or(rest.len(), |(i, _)| i);
        passage.body = rest[..end].trim();

        if !passage.body.is_empty() {
            if number == 1 {
                visit(passage);
            } else {
                visit(Passage {
                    heading: &format!("{heading} [{number}]"),
                    ..passage
                });
            }
        }
        if end == rest.len() {
            break;
        }

        let overlap = rest[..end]
            .char_indices()
            .rev()
            .nth(OVERLAP - 1)
            .map_or(0, |(i, _)| i);
        rest = &rest[overlap..];
        number += 1;
    }
}

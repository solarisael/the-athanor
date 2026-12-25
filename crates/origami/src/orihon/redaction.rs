use std::sync::LazyLock;

use anyhow::{Result, anyhow, ensure};
use regex::Regex;

const KEY: &str = r"password|passwd|secret|token|api[_-]?key|authorization|cookie|credential|private[_-]?key|database[_-]?(?:url|dsn)|connection[_-]?string";
const JSON_STRING: &str = r#""(?:\\.|[^"\\])*""#;
const MASK: &str = "[REDACTED]";

static KEYS: LazyLock<Result<Regex, regex::Error>> =
    LazyLock::new(|| Regex::new(&format!(r"(?i)(?:{KEY})$")));
static STRINGS: LazyLock<Result<Regex, regex::Error>> = LazyLock::new(|| Regex::new(JSON_STRING));
static URL: LazyLock<Result<Regex, regex::Error>> =
    LazyLock::new(|| Regex::new(r#"(?i)([a-z][a-z0-9+.-]*://)[^/\s@"']+@"#));
static TEXT: LazyLock<Result<Regex, regex::Error>> = LazyLock::new(|| {
    Regex::new(&format!(
        r#"(?ix)
        (\b(?:proxy-)?authorization\s*:\s*(?:bearer|basic|token)\s+)[^\s,;]+
        |(\b(?:bearer|basic|token)\s+)[\w.~+/=-]{{16,}}
        |(["']?\b[a-z0-9_.-]*(?:{KEY})["']?\s*[:=]\s*)
            (?:{JSON_STRING}|'(?:\\.|[^'\\])*'|[^\s,;=)}}][^\s,;)}}]*)"#
    ))
});

pub(super) fn redact(text: &str) -> Result<String> {
    redact_layer(text, 0)
}

fn redact_layer(text: &str, depth: u8) -> Result<String> {
    ensure!(depth <= 32, "too many nested Orihon JSON strings");
    if serde_json::from_str::<serde::de::IgnoredAny>(text).is_err() {
        let urls = URL.as_ref().map_err(|err| anyhow!("{err}"))?;
        let patterns = TEXT.as_ref().map_err(|err| anyhow!("{err}"))?;
        let input = urls.replace_all(text, "${1}[REDACTED]@");
        return Ok(patterns
            .replace_all(&input, "${1}${2}${3}[REDACTED]")
            .into_owned());
    }

    let strings = STRINGS.as_ref().map_err(|err| anyhow!("{err}"))?;
    let keys = KEYS.as_ref().map_err(|err| anyhow!("{err}"))?;
    // Preserve duplicate keys and every byte outside altered string values.
    let mut result = String::with_capacity(text.len());
    let mut at = 0;
    while let Some(token) = strings.find_at(text, at) {
        let decoded = decode_string(token.as_str())?;
        let after = text[token.end()..].trim_start().strip_prefix(':');
        result.push_str(&text[at..token.start()]);
        at = token.end();

        if let Some(rest) = after.filter(|_| keys.is_match(&decoded)) {
            let value = rest.trim_start();
            let mut stream =
                serde_json::Deserializer::from_str(value).into_iter::<serde::de::IgnoredAny>();
            stream
                .next()
                .ok_or(anyhow!("missing Orihon JSON value"))??;
            let start = text.len() - value.len();
            result.push_str(&text[token.start()..start]);
            result.push_str(&serde_json::to_string(MASK)?);
            at = start + stream.byte_offset();
            continue;
        }

        let redacted = redact_layer(&decoded, depth + 1)?;

        if redacted == decoded {
            result.push_str(token.as_str());
        } else {
            result.push_str(&serde_json::to_string(&redacted)?);
        }
    }
    result.push_str(&text[at..]);
    Ok(result)
}

// Serde accepts lone UTF-16 units when skipping JSON, but not when decoding a String.
// Keep escaped backslashes and valid pairs; repair only the copy inspected for secrets.
static SURROGATES: LazyLock<Result<Regex, regex::Error>> = LazyLock::new(|| {
    Regex::new(r"(?i)\\\\|\\ud[89ab][0-9a-f]{2}\\ud[c-f][0-9a-f]{2}|(\\ud[8-f][0-9a-f]{2})")
});

fn decode_string(token: &str) -> Result<String> {
    if let Ok(decoded) = serde_json::from_str(token) {
        return Ok(decoded);
    }

    let pattern = SURROGATES.as_ref().map_err(|err| anyhow!("{err}"))?;
    let repaired = pattern.replace_all(token, |capture: &regex::Captures<'_>| {
        if capture.get(1).is_some() {
            "\u{fffd}".to_owned()
        } else {
            capture[0].to_owned()
        }
    });

    serde_json::from_str(&repaired).map_err(|_| anyhow!("invalid Orihon JSON string"))
}

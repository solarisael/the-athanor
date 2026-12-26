//! Masks common credential formats before Orihon stores text.
use std::sync::LazyLock;

use anyhow::{Result, anyhow, bail};
use regex::Regex;

const KEY: &str = r"password|passwd|secret|token|api[_-]?key|authorization|cookie|credential|private[_-]?key|database[_-]?(?:url|dsn)|connection[_-]?string";
const JSON_STRING: &str = r#""(?:\\.|[^"\\])*""#;
const MASK: &str = "[REDACTED]";

pub fn redact(text: &str) -> Result<String> {
    redact_layer(text, 0)
}

fn redact_layer(text: &str, depth: u8) -> Result<String> {
    if depth > 32 {
        bail!("too many nested Orihon JSON strings");
    }
    if serde_json::from_str::<serde::de::IgnoredAny>(text).is_err() {
        let rules = patterns()?;
        let mut input = rules.urls.replace_all(text, "${1}[REDACTED]@");
        for regex in &rules.credentials {
            if let std::borrow::Cow::Owned(masked) = regex.replace_all(&input, "${1}[REDACTED]") {
                input = masked.into();
            }
        }
        return Ok(input.into_owned());
    }

    let rules = patterns()?;
    // Preserve duplicate keys and every byte outside altered string values.
    let mut result = String::with_capacity(text.len());
    let mut at = 0;
    while let Some(token) = rules.strings.find_at(text, at) {
        let decoded = decode_string(token.as_str())?;
        let after = text[token.end()..].trim_start().strip_prefix(':');
        result.push_str(&text[at..token.start()]);
        at = token.end();

        if let Some(rest) = after
            && rules.keys.is_match(&decoded)
        {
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

fn decode_string(token: &str) -> Result<String> {
    if let Ok(decoded) = serde_json::from_str(token) {
        return Ok(decoded);
    }

    let pattern = &patterns()?.surrogates;
    let repaired = pattern.replace_all(token, |capture: &regex::Captures<'_>| {
        if capture.get(1).is_some() {
            "\u{fffd}".to_owned()
        } else {
            capture[0].to_owned()
        }
    });

    serde_json::from_str(&repaired).map_err(|_| anyhow!("invalid Orihon JSON string"))
}

const AUTH_HEADER: &str =
    r"(?i)(\b(?:proxy-)?authorization\s*:\s*(?:bearer|basic|token)\s+)[^\s,;]+";
const AUTH_TOKEN: &str = r"(?i)(\b(?:bearer|basic|token)\s+)[\w.~+/=-]{16,}";
const BARE_SECRET: &str = r"()\b(?:sk-(?:proj-|ant-|live-|test-)?[A-Za-z0-9_-]{20,}|gh[pousr]_[A-Za-z0-9]{20,}|github_pat_[A-Za-z0-9_]{20,}|AKIA[0-9A-Z]{16}|xox[baprs]-[A-Za-z0-9-]{10,}|AIza[0-9A-Za-z_-]{35})\b";
const QUOTED_ASSIGNMENT: &str = r#"(?i)(\b[a-z0-9_.-]*(?:KEY)\s*=\s*)(?:VALUE|'(?:\\.|[^'\\])*')"#;
const ENV_ASSIGNMENT: &str = r#"(?i)(\b[a-z0-9_.-]*(?:KEY)=)[^\s,;"'\\}=>(][^\s,;"'\\})]*"#;
const JSON_FIELD: &str =
    r#"(?i)(["']?\b[a-z0-9_.-]*(?:KEY)["']?\s*:\s*)(?:VALUE|'(?:\\.|[^'\\])*')"#;

struct Patterns {
    keys: Regex,
    strings: Regex,
    urls: Regex,
    surrogates: Regex,
    credentials: [Regex; 6],
}
fn patterns() -> Result<&'static Patterns> {
    static RULES: LazyLock<Result<Patterns, regex::Error>> = LazyLock::new(compile);
    RULES.as_ref().map_err(|err| anyhow!("{err}"))
}
fn compile() -> Result<Patterns, regex::Error> {
    let assignment =
        |pattern: &str| Regex::new(&pattern.replace("KEY", KEY).replace("VALUE", JSON_STRING));
    Ok(Patterns {
        keys: Regex::new(&format!(r"(?i)(?:{KEY})$"))?,
        strings: Regex::new(JSON_STRING)?,
        urls: Regex::new(r#"(?i)([a-z][a-z0-9+.-]*://)[^/\s@"']+@"#)?,
        surrogates: Regex::new(
            r"(?i)\\\\|\\ud[89ab][0-9a-f]{2}\\ud[c-f][0-9a-f]{2}|(\\ud[8-f][0-9a-f]{2})",
        )?,
        credentials: [
            assignment(QUOTED_ASSIGNMENT)?,
            assignment(JSON_FIELD)?,
            assignment(ENV_ASSIGNMENT)?,
            Regex::new(AUTH_HEADER)?,
            Regex::new(AUTH_TOKEN)?,
            Regex::new(BARE_SECRET)?,
        ],
    })
}

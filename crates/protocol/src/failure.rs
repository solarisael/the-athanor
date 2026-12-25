//! Unified typed Failure contract + boundary-aware secret redaction.

use serde::{Deserialize, Serialize};
use std::fmt;
use std::panic::Location;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FailureClass {
    InvalidInput,
    Unauthorized,
    Forbidden,
    NotFound,
    Conflict,
    IllegalTransition,
    PreconditionFailed,
    RateLimited,
    Timeout,
    Unavailable,
    OutcomeUnknown,
    Internal,
    Configuration,
    NotPermitted,
}

impl FailureClass {
    pub const fn retryable(self) -> bool {
        matches!(self, Self::RateLimited | Self::Timeout | Self::Unavailable)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FailureHop {
    pub layer: String,
    pub file: String,
    pub line: u32,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawFailure {
    class: FailureClass,
    code: String,
    message: String,
    retryable: bool,
    hop: FailureHop,
}

/// Wire failure always carries redacted text and `retryable == class.retryable()`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "RawFailure")]
pub struct Failure {
    class: FailureClass,
    code: String,
    message: String,
    retryable: bool,
    hop: FailureHop,
}

impl Failure {
    #[track_caller]
    pub fn new(
        class: FailureClass,
        code: impl Into<String>,
        layer: impl Into<String>,
        message: impl AsRef<str>,
    ) -> Self {
        let loc = Location::caller();
        Self {
            class,
            code: code.into(),
            message: redact_secrets(message.as_ref()),
            retryable: class.retryable(),
            hop: FailureHop {
                layer: layer.into(),
                file: loc.file().to_owned(),
                line: loc.line(),
            },
        }
    }

    pub const fn class(&self) -> FailureClass { self.class }
    pub fn code(&self) -> &str { &self.code }
    pub fn message(&self) -> &str { &self.message }
    pub const fn retryable(&self) -> bool { self.retryable }
    pub fn hop(&self) -> &FailureHop { &self.hop }
}

impl TryFrom<RawFailure> for Failure {
    type Error = &'static str;
    fn try_from(raw: RawFailure) -> Result<Self, Self::Error> {
        if raw.retryable != raw.class.retryable() {
            return Err("failure.retryable must match failure.class.retryable()");
        }
        Ok(Self {
            class: raw.class,
            code: raw.code,
            message: redact_secrets(&raw.message),
            retryable: raw.retryable,
            hop: raw.hop,
        })
    }
}

impl fmt::Display for Failure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "[{:?}:{}] {}", self.class, self.code, self.message)
    }
}

impl std::error::Error for Failure {}

const CRED_SCHEMES: &[&str] = &[
    "postgres://",
    "postgresql://",
    "nats://",
    "redis://",
    "amqp://",
    "mysql://",
    "mongodb://",
    "http://",
    "https://",
];

const KEY_PREFIXES: &[&str] = &[
    "sk-",
    "ghp_",
    "gho_",
    "github_pat_",
    "akia",
    "aiza",
    "xoxb-",
    "eyj",
];

const SECRET_KEYS: &[&str] = &[
    "bearer",
    "basic",
    "password",
    "passwd",
    "token",
    "api_key",
    "apikey",
    "secret",
];

const SECRET_SUFFIXES: &[&str] = &[
    "_password",
    "_token",
    "_secret",
    "_key",
    "_key_id",
    "-key",
    "-token",
    "-secret",
];

fn is_url_stop(c: char) -> bool {
    c.is_whitespace() || matches!(c, '"' | '\'' | '(' | ')' | '[' | ']' | '{' | '}' | ',' | ';')
}

fn is_token_sep(c: char) -> bool {
    is_url_stop(c) || matches!(c, ':' | '=' | '?' | '&')
}

fn is_secret_key(lower: &str) -> bool {
    SECRET_KEYS.contains(&lower) || SECRET_SUFFIXES.iter().any(|s| lower.ends_with(s))
}

fn match_url_prefix(rest: &str) -> Option<(&'static str, usize)> {
    let lower_head: String = rest.chars().take(16).map(|c| c.to_ascii_lowercase()).collect();
    let scheme = CRED_SCHEMES.iter().copied().find(|s| lower_head.starts_with(s))?;
    let end = rest.find(is_url_stop).unwrap_or(rest.len());
    Some((scheme, end))
}

/// Boundary-aware secret redactor preserving newlines, tabs, and JSON/URL punctuation.
pub fn redact_secrets(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut i = 0;
    let mut redact_next = false;

    while i < input.len() {
        let rest = &input[i..];
        if rest.starts_with("[REDACTED]") {
            out.push_str("[REDACTED]");
            redact_next = false;
            i += "[REDACTED]".len();
            continue;
        }
        if let Some((scheme, url_len)) = match_url_prefix(rest) {
            let url = &rest[..url_len];
            let has_http_creds = !scheme.starts_with("http") || url.contains('@');
            if has_http_creds || redact_next {
                out.push_str("[REDACTED]");
                redact_next = false;
                i += url_len;
                continue;
            }
        }
        let ch = rest.chars().next().unwrap_or(' ');
        if is_token_sep(ch) {
            out.push(ch);
            i += ch.len_utf8();
            continue;
        }
        let tok_len = rest.find(is_token_sep).unwrap_or(rest.len());
        let tok = &rest[..tok_len];
        let lower = tok.to_ascii_lowercase();
        let is_key = is_secret_key(&lower);
        let is_val = KEY_PREFIXES.iter().any(|p| lower.starts_with(p));

        if redact_next && !is_key {
            out.push_str("[REDACTED]");
            redact_next = false;
        } else if is_key {
            out.push_str(tok);
            redact_next = true;
        } else if is_val {
            out.push_str("[REDACTED]");
        } else {
            out.push_str(tok);
        }
        i += tok_len;
    }
    out
}

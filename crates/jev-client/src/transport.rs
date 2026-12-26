//! Bounded HTTP transport and calibrated TypeSafe SystemOne answer parsers.
use std::collections::BTreeMap;
use std::time::Duration;

use reqwest::{Client, StatusCode, redirect::Policy};
use serde_json::{Map, Value};
use tokio::time::timeout;
use url::Url;

pub(crate) const MAX_GIGA_PACKET_BYTES: usize = 32_768;
pub(crate) const MAX_RECALL_PACKET_BYTES: usize = 65_536;
pub(crate) const MAX_RESPONSE_BYTES: usize = 65_536;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TransportError {
    Timeout,
    Oversize,
    HttpStatus(u16),
    Network,
    Malformed,
}

#[derive(Clone)]
pub(crate) struct HttpTransport {
    client: Client,
    endpoint: Url,
    api_key: String,
}

impl HttpTransport {
    pub(crate) fn new(endpoint: Url, api_key: String) -> Result<Self, TransportError> {
        // A loopback endpoint may be plain HTTP, and a proxy would then read the key.
        let client = Client::builder()
            .no_proxy()
            .redirect(Policy::none())
            .build()
            .map_err(|_| TransportError::Network)?;

        Ok(Self {
            client,
            endpoint,
            api_key,
        })
    }

    pub(crate) async fn post_json(
        &self,
        body: String,
        max_packet_bytes: usize,
        deadline: Duration,
    ) -> Result<Map<String, Value>, TransportError> {
        if body.len() > max_packet_bytes {
            return Err(TransportError::Oversize);
        }
        if deadline.is_zero() {
            return Err(TransportError::Timeout);
        }

        let request = self
            .client
            .post(self.endpoint.clone())
            .timeout(deadline)
            .bearer_auth(&self.api_key)
            .header("accept", "application/json")
            .header("content-type", "application/json")
            .body(body);

        let raw = timeout(deadline, read_bounded(request))
            .await
            .map_err(|_| TransportError::Timeout)??;
        parse_envelope(&raw)
    }
}

fn reqwest_err(error: reqwest::Error) -> TransportError {
    if error.is_timeout() {
        TransportError::Timeout
    } else {
        TransportError::Network
    }
}

async fn read_bounded(request: reqwest::RequestBuilder) -> Result<String, TransportError> {
    let mut response = request.send().await.map_err(reqwest_err)?;
    let status = response.status();
    if status != StatusCode::OK {
        return Err(TransportError::HttpStatus(status.as_u16()));
    }

    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(reqwest_err)? {
        if bytes.len().saturating_add(chunk.len()) > MAX_RESPONSE_BYTES {
            return Err(TransportError::Oversize);
        }
        bytes.extend_from_slice(&chunk);
    }

    String::from_utf8(bytes).map_err(|_| TransportError::Malformed)
}

fn parse_envelope(raw: &str) -> Result<Map<String, Value>, TransportError> {
    let trimmed = raw.strip_prefix('\u{feff}').unwrap_or(raw);
    let parsed: Value = serde_json::from_str(trimmed).map_err(|_| TransportError::Malformed)?;
    let _model = parsed
        .get("model")
        .and_then(Value::as_str)
        .filter(|name| valid_model_name(name))
        .ok_or(TransportError::Malformed)?;

    parsed
        .get("answers")
        .and_then(Value::as_object)
        .cloned()
        .ok_or(TransportError::Malformed)
}

fn valid_model_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"._:/-".contains(&byte))
}

fn unit_f64(value: Option<&Value>) -> Option<f64> {
    value
        .and_then(Value::as_f64)
        .filter(|number| number.is_finite() && (0.0..=1.0).contains(number))
}

fn distribution(answer: &Value, keys: &[&str]) -> Option<BTreeMap<String, f64>> {
    let probs = answer.get("probabilities")?.as_object()?;
    if probs.len() != keys.len() {
        return None;
    }

    let mut out = BTreeMap::new();
    let mut sum = 0.0;
    for key in keys {
        let value = unit_f64(probs.get(*key))?;
        sum += value;
        out.insert((*key).to_owned(), value);
    }
    ((sum - 1.0).abs() <= 0.01).then_some(out)
}

pub(crate) fn parse_choice(
    answers: &Map<String, Value>,
    id: &str,
    allowed: &[&str],
) -> Option<(String, f64)> {
    let answer = answers.get(id)?;
    if answer.get("type").and_then(Value::as_str) != Some("choice") {
        return None;
    }
    let choice = answer
        .get("choice")
        .and_then(Value::as_str)
        .filter(|value| allowed.contains(value))?;
    let confidence = unit_f64(answer.get("confidence"))?;
    let probs = distribution(answer, allowed)?;
    let top = probs.values().copied().fold(0.0_f64, f64::max);
    let picked = *probs.get(choice)?;
    (picked + 1e-6 >= top).then(|| (choice.to_owned(), confidence))
}

pub(crate) fn parse_score(answers: &Map<String, Value>, id: &str) -> Option<f64> {
    let answer = answers.get(id)?;
    if answer.get("type").and_then(Value::as_str) != Some("score") {
        return None;
    }
    let score = unit_f64(answer.get("score"))?;
    let _confidence = unit_f64(answer.get("confidence"))?;
    let probs = distribution(answer, &["0", "1"])?;
    let expected = *probs.get("1")?;
    ((score - expected).abs() <= 0.05).then_some(score)
}

pub(crate) fn parse_noul(answers: &Map<String, Value>, id: &str) -> Option<f64> {
    let answer = answers.get(id)?.as_object()?;
    if answer.len() != 2 || answer.get("type").and_then(Value::as_str) != Some("noul") {
        return None;
    }
    unit_f64(answer.get("noul"))
}

/// Control characters go: storage refuses them, and JSON spends six bytes on each.
pub(crate) fn clip_chars(text: &str, max_chars: usize) -> String {
    printable(text).take(max_chars).collect()
}

/// Also bounds the bytes that the text takes inside a JSON string.
pub(crate) fn clip_json(text: &str, max_chars: usize, max_bytes: usize) -> String {
    printable(text)
        .take(max_chars)
        .scan(0, |bytes, c| {
            *bytes += match c {
                '"' | '\\' | '\n' | '\r' | '\t' => 2,
                _ => c.len_utf8(),
            };
            (*bytes <= max_bytes).then_some(c)
        })
        .collect()
}

fn printable(text: &str) -> impl Iterator<Item = char> {
    text.chars().filter(|c| giga::is_printable(*c))
}

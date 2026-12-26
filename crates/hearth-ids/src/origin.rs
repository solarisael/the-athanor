//! Where a turn of conversation was said.
use crate::{NonEmptyText, Rfc3339Timestamp, Slug};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

/// One conversation in one harness. Two panes in the same room are two sessions.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HarnessSession {
    pub harness: Slug,
    pub harness_session_id: NonEmptyText<256>,
}

/// A room stores one page for each harness and `source_turn_id`, however often it arrives.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TurnOrigin {
    pub harness: Slug,
    pub harness_session_id: NonEmptyText<256>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_turn_id: Option<NonEmptyText<256>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<NonEmptyText<160>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub said_at: Option<Rfc3339Timestamp>,
}

impl TurnOrigin {
    pub fn is_from(&self, session: &HarnessSession) -> bool {
        (&self.harness, &self.harness_session_id) == (&session.harness, &session.harness_session_id)
    }

    /// When the turn was said: the harness's own time, unless its clock runs ahead of the archive's.
    pub fn time(&self, recorded_at: Option<DateTime<Utc>>) -> Option<DateTime<Utc>> {
        let said_at = self.said_at.map(|at| at.as_utc());

        said_at.into_iter().chain(recorded_at).min()
    }

    /// The last characters of the session ID. IDs often start with a clock, so two panes opened
    /// together differ only at the end.
    pub fn short_session(&self) -> String {
        let id = self.harness_session_id.as_str();
        let plain: Vec<char> = id.chars().filter(char::is_ascii_alphanumeric).collect();

        plain[plain.len().saturating_sub(8)..].iter().collect()
    }

    /// Names the speaker in prepared text. `originTag` in `adapters/core/src/turns.ts` writes the same.
    pub fn tag(&self, at: Option<DateTime<Utc>>) -> String {
        let session = self.short_session();
        let session = Some(session).filter(|id| !id.is_empty());
        let parts = [
            Some(format!("via {}", self.harness.as_str())),
            session.map(|id| format!("session {id}")),
            at.map(|at| format!("{}Z", at.format("%Y-%m-%d %H:%M"))),
        ];

        format!(
            "[{}]",
            parts.into_iter().flatten().collect::<Vec<_>>().join(" · ")
        )
    }
}

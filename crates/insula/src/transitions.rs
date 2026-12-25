use chrono::{DateTime, NaiveDate, Utc};
use hearth::machines::Transition;
use sqlx::FromRow;
use uuid::Uuid;

use crate::Insula;

#[derive(Debug, PartialEq, Eq, FromRow)]
pub struct DailyEdge {
    pub machine: String,
    pub from_state: String,
    pub event_name: String,
    pub to_state: String,
    pub transition_count: i64,
}

pub(crate) fn valid_transition(edge: &Transition) -> bool {
    let subject = &edge.subject_id;

    (1..=256).contains(&subject.len())
        && subject
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_.:/@-".contains(&b))
        && [edge.machine, edge.from, edge.event, edge.to]
            .into_iter()
            .all(valid_name)
}

fn valid_name(name: &str) -> bool {
    name.len() <= 64
        && name.as_bytes().first().is_some_and(u8::is_ascii_lowercase)
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
}

impl Insula {
    /// Each invocation is a new move, even if two moves share a timestamp.
    /// Use `record_transition_once` when the caller owns a stable event ID.
    pub async fn record_transition(
        &self,
        transition: &Transition,
        observed_at: DateTime<Utc>,
    ) -> Result<(), sqlx::Error> {
        self.record_transition_once(Uuid::new_v4(), transition, observed_at)
            .await
            .map(|_| ())
    }

    /// Count only the first delivery of a House event. Return false for an exact replay;
    /// refuse a reused ID whose subject, edge or PostgreSQL timestamp changed.
    pub async fn record_transition_once(
        &self,
        event_id: Uuid,
        transition: &Transition,
        observed_at: DateTime<Utc>,
    ) -> Result<bool, sqlx::Error> {
        if !valid_transition(transition) {
            return Err(sqlx::Error::InvalidArgument(
                "invalid transition identifier".into(),
            ));
        }

        let mut tx = self.begin_ingest().await?;
        let recorded = sqlx::query(include_str!("../sql/transition.sql"))
            .bind(self.house_id.as_str())
            .bind(event_id)
            .bind(transition.machine)
            .bind(&transition.subject_id)
            .bind(transition.from)
            .bind(transition.event)
            .bind(transition.to)
            .bind(observed_at)
            .execute(&mut *tx)
            .await?
            .rows_affected()
            == 1;

        if !recorded {
            let matches: bool = sqlx::query_scalar(
                "SELECT (machine, subject_id, from_state, event_name, to_state, recorded_at)
                      = ($3, $4, $5, $6, $7, $8)
                 FROM insula_transition_houses JOIN insula_transitions ON transition_id = id
                 WHERE house_id = $1 AND event_id = $2",
            )
            .bind(self.house_id.as_str())
            .bind(event_id)
            .bind(transition.machine)
            .bind(&transition.subject_id)
            .bind(transition.from)
            .bind(transition.event)
            .bind(transition.to)
            .bind(observed_at)
            .fetch_one(&mut *tx)
            .await?;

            if !matches {
                return Err(sqlx::Error::InvalidArgument(
                    "transition event ID conflict".into(),
                ));
            }
        }

        tx.commit().await?;
        Ok(recorded)
    }

    /// Read the named UTC day's edge totals for this House, in edge order.
    pub async fn daily_edges(&self, day: NaiveDate) -> Result<Vec<DailyEdge>, sqlx::Error> {
        sqlx::query_as(
            "SELECT machine, from_state, event_name, to_state, transition_count
             FROM insula_transitions_daily
             WHERE house_id = $1 AND day = $2
             ORDER BY machine, from_state, event_name, to_state",
        )
        .bind(self.house_id.as_str())
        .bind(day)
        .fetch_all(&self.pool)
        .await
    }
}

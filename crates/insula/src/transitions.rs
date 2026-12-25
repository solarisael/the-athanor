use chrono::{DateTime, NaiveDate, Utc};
use hearth::machines::Transition;
use sqlx::FromRow;

use crate::Insula;

#[derive(Debug, PartialEq, Eq, FromRow)]
pub struct DailyEdge {
    pub machine: String,
    pub from_state: String,
    pub event_name: String,
    pub to_state: String,
    pub transition_count: i64,
}

impl Insula {
    /// Record a committed Hearth move. Store attribution and the rollup in the same statement.
    pub async fn record_transition(
        &self,
        transition: &Transition,
        observed_at: DateTime<Utc>,
    ) -> Result<(), sqlx::Error> {
        sqlx::query(
            "WITH recorded AS (
                INSERT INTO insula_transitions
                    (machine, subject_id, from_state, event_name, to_state, recorded_at)
                VALUES ($2, $3, $4, $5, $6, $7)
                RETURNING id, machine, from_state, event_name, to_state, recorded_at
            ), attributed AS (
                INSERT INTO insula_transition_houses (transition_id, house_id)
                SELECT id, $1 FROM recorded RETURNING transition_id, house_id
            )
            INSERT INTO insula_transitions_daily AS daily
                (house_id, day, machine, from_state, event_name, to_state, transition_count)
            SELECT house_id, (recorded_at AT TIME ZONE 'UTC')::date,
                   machine, from_state, event_name, to_state, 1
            FROM recorded JOIN attributed ON id = transition_id
            ON CONFLICT (house_id, day, machine, from_state, event_name, to_state)
            DO UPDATE SET transition_count = daily.transition_count + 1",
        )
        .bind(self.house_id.as_str())
        .bind(transition.machine)
        .bind(&transition.subject_id)
        .bind(transition.from)
        .bind(transition.event)
        .bind(transition.to)
        .bind(observed_at)
        .execute(&self.pool)
        .await?;

        Ok(())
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

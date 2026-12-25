use std::{collections::HashSet, future::Future, num::NonZeroU16};

use hearth::machines::{
    StateAtom, Transition,
    giga::{GigaReviewEvent as Event, GigaReviewState as State, step_review},
};
use hearth_ids::{NonEmptyText, PositiveId, RoomKey};
use protocol::commands::{memory::LessonWrite, planes::GigaReviewCommand};
use serde::{Deserialize, Serialize};
use sqlx::{PgConnection, types::Json};

use crate::{Error, Source, Store};

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct CandidateDraft {
    pub summary: NonEmptyText<2048>,
    pub proof_ids: Vec<NonEmptyText<256>>,
}

/// All is a trusted Host capability, not a scope inferred from a room string.
pub enum CandidateScope<'a> {
    Room(&'a RoomKey),
    All,
}

#[derive(Debug)]
pub struct Candidate {
    pub id: i64,
    pub room: RoomKey,
    pub event_id: Option<i64>,
    pub summary: String,
    pub proof_ids: Vec<String>,
    pub state: State,
}

#[derive(Debug)]
pub struct Review {
    pub transition: Transition,
    pub audit_id: i64,
}

pub enum Promotion {
    Memory {
        title: NonEmptyText<240>,
        body: NonEmptyText<65536>,
    },
    Lesson(LessonWrite),
}

#[derive(Debug, PartialEq, Eq)]
pub enum PromotionReceipt {
    Memory(PositiveId),
    Lesson(PositiveId),
}

/// Trusted transactional destination. Implementations must write on `db` only,
/// in the authorized room/scope, without committing or performing external effects.
pub trait MemoryWriter {
    fn write_memory(
        &self,
        db: &mut PgConnection,
        room: &RoomKey,
        title: &NonEmptyText<240>,
        body: &NonEmptyText<65536>,
    ) -> impl Future<Output = Result<PositiveId, Error>> + Send;
    fn write_lesson(
        &self,
        db: &mut PgConnection,
        room: &RoomKey,
        lesson: &LessonWrite,
    ) -> impl Future<Output = Result<PositiveId, Error>> + Send;
}

impl Store {
    pub async fn candidates(
        &self,
        scope: CandidateScope<'_>,
        before: Option<PositiveId>,
        limit: NonZeroU16,
    ) -> Result<Vec<Candidate>, Error> {
        let room = match scope {
            CandidateScope::Room(room) => Some(room.as_str()),
            CandidateScope::All => None,
        };
        let rows = sqlx::query_as(
            "SELECT candidate_id, room, event_id, summary, proof_ids, review_state FROM giga_candidates
             WHERE ($1::text IS NULL OR room = $1) AND ($2::bigint IS NULL OR candidate_id < $2)
             ORDER BY candidate_id DESC LIMIT $3",
        ).bind(room).bind(before.map(PositiveId::get)).bind(i64::from(limit.get().min(100)))
            .fetch_all(&self.pool).await?;
        rows.into_iter().map(decode_candidate).collect()
    }

    pub async fn review(
        &self,
        room: &RoomKey,
        command: &GigaReviewCommand,
    ) -> Result<Review, Error> {
        if command.event == Event::Promote {
            return Err(Error::PromotionRequired);
        }
        let mut tx = self.pool.begin().await?;
        let review = move_review(
            &mut tx,
            room,
            command.candidate_id,
            command.event,
            command.note.as_ref(),
        )
        .await?;
        tx.commit().await?;
        Ok(review)
    }

    /// The transition, its trigger-written audit and the destination write share one transaction.
    pub async fn promote(
        &self,
        room: &RoomKey,
        id: PositiveId,
        note: Option<&NonEmptyText<2048>>,
        promotion: &Promotion,
        writer: &impl MemoryWriter,
    ) -> Result<(Review, PromotionReceipt), Error> {
        let mut tx = self.pool.begin().await?;
        let review = move_review(&mut tx, room, id, Event::Promote, note).await?;
        let receipt = match promotion {
            Promotion::Memory { title, body } => {
                PromotionReceipt::Memory(writer.write_memory(&mut tx, room, title, body).await?)
            }
            Promotion::Lesson(lesson) => {
                PromotionReceipt::Lesson(writer.write_lesson(&mut tx, room, lesson).await?)
            }
        };
        let (memory, lesson) = match receipt {
            PromotionReceipt::Memory(id) => (Some(id.get()), None),
            PromotionReceipt::Lesson(id) => (None, Some(id.get())),
        };
        sqlx::query_scalar::<_, i64>(
            "INSERT INTO giga_promotion_targets (review_id, memory_id, lesson_id)
            SELECT $1, $2, $3 WHERE $2::bigint IS NULL OR EXISTS (
                SELECT FROM memories WHERE id=$2 AND room=$4 FOR SHARE) RETURNING review_id",
        )
        .bind(review.audit_id)
        .bind(memory)
        .bind(lesson)
        .bind(room.as_str())
        .fetch_optional(&mut *tx)
        .await?
        .ok_or(Error::InvalidState)?;
        tx.commit().await?;
        Ok((review, receipt))
    }
}

fn decode_candidate(
    (id, room, event_id, summary, proof_ids, state): (
        i64,
        String,
        Option<i64>,
        String,
        Vec<String>,
        String,
    ),
) -> Result<Candidate, Error> {
    Ok(Candidate {
        id,
        room: RoomKey::parse(room).map_err(|_| Error::InvalidState)?,
        event_id,
        summary,
        proof_ids,
        state: State::parse(&state).ok_or(Error::InvalidState)?,
    })
}

async fn move_review(
    db: &mut PgConnection,
    room: &RoomKey,
    id: PositiveId,
    event: Event,
    note: Option<&NonEmptyText<2048>>,
) -> Result<Review, Error> {
    let from: String = sqlx::query_scalar(
        "SELECT c.review_state FROM giga_candidates c LEFT JOIN giga_events e USING (room,event_id)
         WHERE c.room = $1 AND c.candidate_id = $2 AND (NOT $4 OR (e.queue_state = $3
         AND cardinality(c.proof_ids) > 0 AND c.proof_ids <@ ARRAY(SELECT item->>'id' FROM jsonb_array_elements(e.payload) item))) FOR UPDATE OF c",
    )
    .bind(room.as_str())
    .bind(id.get())
    .bind(hearth::machines::giga::GigaQueueState::Done.as_str())
    .bind(event == Event::Promote)
    .fetch_optional(&mut *db)
    .await?
    .ok_or(Error::NotFound)?;
    let from = State::parse(&from).ok_or(Error::InvalidState)?;
    let (to, transition) = step_review(id.get().to_string(), from, event)?;

    // The v1 trigger owns the audit append and consumes this transaction-local note.
    sqlx::query("SELECT set_config('athanor.giga_review_note', $1, true)")
        .bind(note.map_or("", NonEmptyText::as_str))
        .execute(&mut *db)
        .await?;
    sqlx::query("UPDATE giga_candidates SET review_state = $2 WHERE candidate_id = $1")
        .bind(id.get())
        .bind(to.as_str())
        .execute(&mut *db)
        .await?;
    let audit_id = sqlx::query_scalar(
        "SELECT review_id FROM giga_reviews WHERE candidate_id = $1 ORDER BY review_id DESC LIMIT 1",
    ).bind(id.get()).fetch_one(db).await?;
    Ok(Review {
        transition,
        audit_id,
    })
}

pub(crate) fn validate_drafts(drafts: &[CandidateDraft], sources: &[Source]) -> Result<(), Error> {
    if drafts.len() > 8 {
        return Err(Error::InvalidInput);
    }
    for draft in drafts {
        if draft.proof_ids.is_empty() || draft.proof_ids.len() > sources.len() {
            return Err(Error::InvalidInput);
        }
        let mut seen = HashSet::new();
        for proof in &draft.proof_ids {
            if !seen.insert(proof.as_str()) || !sources.iter().any(|source| source.id == *proof) {
                return Err(Error::InvalidInput);
            }
        }
    }
    Ok(())
}

pub(crate) async fn insert_candidates(
    db: &mut PgConnection,
    room: &RoomKey,
    event_id: i64,
    drafts: Vec<CandidateDraft>,
) -> Result<(), Error> {
    sqlx::query(
        "INSERT INTO giga_candidates (room, event_id, summary, proof_ids)
         SELECT $1, $2, draft.summary, draft.proof_ids
         FROM jsonb_to_recordset($3) AS draft(summary text, proof_ids text[])",
    )
    .bind(room.as_str())
    .bind(event_id)
    .bind(Json(drafts))
    .execute(db)
    .await?;
    Ok(())
}

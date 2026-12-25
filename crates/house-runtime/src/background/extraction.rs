//! Local review proposals only. No conversation evidence leaves the House.
use giga::{CandidateDraft, Classifier, ClassifierFailure, RecallReader, Source, SourceRole};
use hearth_ids::{NonEmptyText, OperatorKey, RoomKey};
use sqlx::PgPool;

pub(super) struct Local<'a> {
    pub pool: &'a PgPool,
    pub operator: Option<&'a OperatorKey>,
}

impl RecallReader for Local<'_> {
    async fn known_memory(
        &self,
        room: &RoomKey,
        _event_id: i64,
    ) -> Result<Vec<NonEmptyText<1024>>, ClassifierFailure> {
        let rows = sqlx::query_scalar::<_, String>(
            "SELECT left(body, 1024) FROM akasha_recallable($1, $2) ORDER BY id DESC LIMIT 8",
        )
        .bind(room.as_str())
        .bind(self.operator.map(OperatorKey::as_str))
        .fetch_all(self.pool)
        .await
        .map_err(|_| ClassifierFailure::Temporary)?;

        rows.into_iter()
            .map(NonEmptyText::parse)
            .collect::<Result<_, _>>()
            .map_err(|_| ClassifierFailure::InvalidEvidence)
    }
}

impl Classifier for Local<'_> {
    // enough: lexical overlap with the eight recent excerpts, not semantic recall.
    // Use a broader comparison when older paraphrases crowd the review queue.
    async fn classify(
        &self,
        sources: &[Source],
        known: &[NonEmptyText<1024>],
    ) -> Result<Vec<CandidateDraft>, ClassifierFailure> {
        let mut drafts = Vec::new();
        let mut seen = std::collections::HashSet::new();

        for source in sources {
            if let SourceRole::Assistant = source.role {
                continue;
            }

            // Preserve a whole declarative line and its exact source pointer,
            // never convert a question, acknowledgement or duplicate into a fact.
            let line = source.text.lines().map(str::trim).find(|line| {
                line.split_whitespace().nth(2).is_some()
                    && !line.ends_with(['?', '？'])
                    && line.chars().count() <= 2048
                    && !known.iter().any(|memory| memory.as_str().contains(line))
            });

            if let Some(line) = line
                && seen.insert(line)
            {
                let summary =
                    NonEmptyText::parse(line).map_err(|_| ClassifierFailure::InvalidEvidence)?;
                drafts.push(CandidateDraft {
                    summary,
                    proof_ids: vec![source.id.clone()],
                });
            }
        }

        Ok(drafts)
    }
}

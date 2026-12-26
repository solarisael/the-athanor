//! Local review proposals. Conversation evidence leaves the House only through an enabled
//! Jev judge, and never from a Quiet room.
use akasha::Actor;
use dispatch_library::recall_mode;
use giga::{CandidateDraft, Classifier, ClassifierFailure, RecallReader, Source, SourceRole};
use hearth_ids::{NonEmptyText, OperatorKey, RoomKey};
use jev_client::{GigaJudge, JevClient};
use protocol::commands::library::RecallMode;
use sqlx::PgPool;

pub(super) struct Judge<'a> {
    pub jev: Option<&'a JevClient>,
    pub room: &'a RoomKey,
    pub local: &'a Local<'a>,
}

impl Judge<'_> {
    /// A room whose policy cannot be read counts as Quiet.
    async fn quiet(&self) -> bool {
        let Some(operator) = self.local.operator.cloned() else {
            return true;
        };
        let room = self.room.clone();
        let mode = recall_mode(self.local.pool, &Actor { room, operator }).await;

        matches!(mode, Ok(RecallMode::Quiet) | Err(_))
    }
}

impl Classifier for Judge<'_> {
    async fn classify(
        &self,
        sources: &[Source],
        known: &[NonEmptyText<1024>],
    ) -> Result<Vec<CandidateDraft>, ClassifierFailure> {
        let jev = match self.jev {
            Some(client) if !self.quiet().await => Some(client),
            _ => None,
        };
        GigaJudge::new(jev, self.local)
            .classify(sources, known)
            .await
    }
}

pub(super) struct Local<'a> {
    pub pool: &'a PgPool,
    pub operator: Option<&'a OperatorKey>,
}

fn printable(text: &str) -> String {
    text.chars().filter(|c| giga::is_printable(*c)).collect()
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

        // Context only: a memory that cannot be shown must not fail the event.
        Ok(rows
            .iter()
            .filter_map(|body| NonEmptyText::parse(printable(body)).ok())
            .collect())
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
            let text = printable(&source.text);
            let line = text.lines().map(str::trim).find(|line| {
                line.split_whitespace().nth(2).is_some()
                    && !line.ends_with(['?', '？'])
                    && line.chars().count() <= 2048
                    && !known.iter().any(|memory| memory.as_str().contains(line))
            });

            if let Some(line) = line
                && let Ok(summary) = NonEmptyText::parse(line)
                && seen.insert(summary.clone())
            {
                drafts.push(CandidateDraft {
                    summary,
                    proof_ids: vec![source.id.clone()],
                });
            }
        }

        Ok(drafts)
    }
}

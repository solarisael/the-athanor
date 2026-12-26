//! TypeSafe/Jev implementation of `giga::Classifier` with strict proof grounding.
use std::collections::{BTreeMap, HashSet};

use giga::{CandidateDraft, Classifier, ClassifierFailure, Source, SourceRole};
use hearth_ids::NonEmptyText;
use serde_json::{Map, Value, json};

use crate::JevClient;
use crate::transport::{
    MAX_GIGA_PACKET_BYTES, TransportError, clip_chars, clip_json, parse_choice, parse_score,
};

const MAX_BATCH_SOURCES: usize = 8;
// Eight full sources and excerpts, with the fixed questions, stay below MAX_GIGA_PACKET_BYTES.
const MAX_SOURCE_CHARS: usize = 600;
const MAX_SOURCE_BYTES: usize = 2_048;
const MAX_KNOWN_EXCERPTS: usize = 8;
const MAX_KNOWN_CHARS: usize = 200;
const MAX_KNOWN_BYTES: usize = 600;
const KINDS: &[&str] = &[
    "none",
    "memory",
    "coding_lesson",
    "project_lesson",
    "correction",
    "supersession",
];

/// Asks Jev first when it is on. The local classifier answers whenever Jev cannot.
pub struct GigaJudge<'a, F> {
    jev: Option<&'a JevClient>,
    fallback: &'a F,
}

impl<'a, F> GigaJudge<'a, F> {
    pub fn new(jev: Option<&'a JevClient>, fallback: &'a F) -> Self {
        Self { jev, fallback }
    }
}

impl<F> Classifier for GigaJudge<'_, F>
where
    F: Classifier + Sync,
{
    async fn classify(
        &self,
        sources: &[Source],
        known_memory: &[NonEmptyText<1024>],
    ) -> Result<Vec<CandidateDraft>, ClassifierFailure> {
        if let Some(client) = self.jev {
            match client.classify_giga(sources, known_memory).await {
                Ok(drafts) => return Ok(drafts),
                // The event is sound even when the provider is not. Never spend its attempts.
                Err(error) => eprintln!("Jev unavailable, classifying locally: {error:?}"),
            }
        }
        self.fallback.classify(sources, known_memory).await
    }
}

impl JevClient {
    pub async fn classify_giga(
        &self,
        sources: &[Source],
        known: &[NonEmptyText<1024>],
    ) -> Result<Vec<CandidateDraft>, TransportError> {
        let eligible: Vec<&Source> = sources
            .iter()
            .filter(|src| !matches!(src.role, SourceRole::Assistant) && !src.text.trim().is_empty())
            .take(MAX_BATCH_SOURCES)
            .collect();
        if eligible.is_empty() {
            return Ok(Vec::new());
        }

        let body = build_packet(self.model(), &eligible, known);
        let answers = self
            .transport
            .post_json(body, MAX_GIGA_PACKET_BYTES, self.giga_timeout)
            .await?;

        decode_drafts(&eligible, &answers).ok_or(TransportError::Malformed)
    }
}

fn kind_criteria() -> BTreeMap<&'static str, &'static str> {
    BTreeMap::from([
        ("none", "No durable, source-grounded change is present."),
        (
            "memory",
            "A durable decision, commitment, consent boundary, preference, or current-state change.",
        ),
        (
            "coding_lesson",
            "A transferable engineering rule stated in this source.",
        ),
        (
            "project_lesson",
            "A stable rule bound to a specific project stated in this source.",
        ),
        (
            "correction",
            "A direct correction replacing an earlier interpretation.",
        ),
        (
            "supersession",
            "An explicit replacement of an older state with a newer state.",
        ),
    ])
}

fn build_packet(model: &str, sources: &[&Source], known: &[NonEmptyText<1024>]) -> String {
    let criteria = kind_criteria();
    let mut questions = Map::new();
    let mut rows = Vec::with_capacity(sources.len());

    for (idx, source) in sources.iter().enumerate() {
        // Row numbers, not turn IDs: IDs can be long, and the provider has no use for them.
        let token = format!("s{idx}");
        rows.push(json!({
            "id": token,
            "text": clip_json(source.text.trim(), MAX_SOURCE_CHARS, MAX_SOURCE_BYTES),
        }));
        questions.insert(
            format!("kind_{idx}"),
            json!({
                "type": "choice",
                "instructions": format!("For source `{token}`, choose one kind or none. Judge only this source; known_memory is context only."),
                "criteria": criteria,
            }),
        );
        questions.insert(
            format!("priority_{idx}"),
            json!({
                "type": "score",
                "instructions": format!("For source `{token}`, how strongly should it matter for later human review?"),
                "criteria": ["Does not matter for review.", "Strongly matters for review."],
            }),
        );
        questions.insert(
            format!("durability_{idx}"),
            json!({
                "type": "score",
                "instructions": format!("For source `{token}`, how likely is it to stay meaningful after the exchange?"),
                "criteria": ["Ephemeral.", "Durable."],
            }),
        );
    }

    let memory_context: Vec<String> = known
        .iter()
        .take(MAX_KNOWN_EXCERPTS)
        .map(|item| clip_json(item.as_str(), MAX_KNOWN_CHARS, MAX_KNOWN_BYTES))
        .collect();

    json!({
        "model": model,
        "state": {
            "schemaVersion": "jev-giga.v1",
            "sources": rows,
            "known_memory": memory_context,
        },
        "questions": questions,
    })
    .to_string()
}

fn decode_drafts(sources: &[&Source], answers: &Map<String, Value>) -> Option<Vec<CandidateDraft>> {
    if answers.len() != sources.len() * 3 {
        return None;
    }

    let mut drafts = Vec::new();
    let mut seen = HashSet::new();

    for (idx, source) in sources.iter().enumerate() {
        let (kind, _confidence) = parse_choice(answers, &format!("kind_{idx}"), KINDS)?;
        let priority = parse_score(answers, &format!("priority_{idx}"))?;
        let durability = parse_score(answers, &format!("durability_{idx}"))?;

        if kind == "none" || priority < 0.5 || durability < 0.5 {
            continue;
        }

        let grounded = format!("[{kind}] {}", clip_chars(source.text.trim(), 2000));
        if seen.insert(grounded.clone()) {
            let summary = NonEmptyText::parse(grounded).ok()?;
            drafts.push(CandidateDraft {
                summary,
                proof_ids: vec![source.id.clone()],
            });
        }
    }

    Some(drafts)
}

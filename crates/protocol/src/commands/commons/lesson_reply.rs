use super::{LessonFamily, LessonTrigger, Urgency};
use hearth_ids::{CommonsOrRoomKey, LessonTag, PositiveId, Slug};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LessonView {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub redirected_from: Vec<i64>,
    pub rule: Option<String>,
    pub authority_state: String,
    pub superseded_by: Option<i64>,
    pub id: PositiveId,
    pub scope: CommonsOrRoomKey,
    pub project: Option<String>,
    pub slug: String,
    pub title: String,
    pub body: String,
    pub tags: Vec<LessonTag>,
    pub stage: Option<Slug>,
    pub trigger: Option<LessonTrigger>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PatternKind {
    Regex,
    Ast,
    Surface,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LessonFire {
    pub lesson_id: PositiveId,
    pub family: LessonFamily,
    pub title: String,
    pub body: String,
    pub urgency: Urgency,
    pub pattern_kind: PatternKind,
    pub matched_pattern: String,
    /// Fires in this room's ledger. A block repeated inside its cooldown adds none.
    pub fires: i64,
}

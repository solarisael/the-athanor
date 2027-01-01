//! Memory, Recall, Lesson, and Canon wire commands.

use hearth_ids::{
    CalendarDate, CommonsOrRoomKey, LessonTag, NonEmptyText, PositiveId, Slug, VisibilityScope,
};
use serde::{Deserialize, Serialize};
use std::num::NonZeroU16;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RecallQuery {
    pub query: NonEmptyText<512>,
    /// Include directly linked thread history without changing primary ranking.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub include_neighbors: bool,
    #[serde(default)]
    pub limit: Option<NonZeroU16>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "family", rename_all = "snake_case", deny_unknown_fields)]
pub enum LessonWrite {
    Coding {
        slug: Slug,
        title: NonEmptyText<200>,
        body: NonEmptyText<16_384>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        tags: Vec<LessonTag>,
    },
    Project {
        project: Slug,
        slug: Slug,
        title: NonEmptyText<200>,
        body: NonEmptyText<16_384>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        tags: Vec<LessonTag>,
    },
    Writing {
        slug: Slug,
        title: NonEmptyText<200>,
        body: NonEmptyText<16_384>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        tags: Vec<LessonTag>,
    },
    Design {
        slug: Slug,
        title: NonEmptyText<200>,
        body: NonEmptyText<16_384>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        tags: Vec<LessonTag>,
    },
    Audio {
        slug: Slug,
        stage: Slug,
        title: NonEmptyText<200>,
        body: NonEmptyText<16_384>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        tags: Vec<LessonTag>,
    },
}

pub(super) fn lesson_rule<'de, D: serde::Deserializer<'de>>(
    input: D,
) -> Result<Option<NonEmptyText<240>>, D::Error> {
    let rule = Option::<NonEmptyText<240>>::deserialize(input)?;
    rule.as_ref()
        .is_none_or(|text| !text.as_str().contains(['\r', '\n', '\u{2028}', '\u{2029}']))
        .then_some(rule)
        .ok_or("lesson rule must fit on one line")
        .map_err(serde::de::Error::custom)
}

/// Family-specific fields (including rejection of unknown keys) belong to LessonWrite.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LessonRequest {
    /// Omitted means the authenticated room. Only the House commons may be targeted remotely.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub room: Option<CommonsOrRoomKey>,
    #[serde(
        default,
        deserialize_with = "lesson_rule",
        skip_serializing_if = "Option::is_none"
    )]
    pub rule: Option<NonEmptyText<240>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub supersedes: Option<PositiveId>,
    #[serde(flatten)]
    pub lesson: LessonWrite,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum RememberWrite {
    Memory {
        /// Omitted means the authenticated room. Only the House commons may be targeted remotely.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        room: Option<CommonsOrRoomKey>,
        title: NonEmptyText<240>,
        body: NonEmptyText<65_536>,
        scope: VisibilityScope,
        #[serde(default)]
        event_date: Option<CalendarDate>,
        #[serde(default)]
        supersedes: Option<PositiveId>,
    },
    Lesson(LessonRequest),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AmendMemory {
    pub target_id: PositiveId,
    pub changed: NonEmptyText<4_096>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CanonWrite {
    pub owner: CommonsOrRoomKey,
    pub name: NonEmptyText<160>,
    pub entity_type: Slug,
    pub summary: NonEmptyText<16_384>,
    pub scope: VisibilityScope,
    #[serde(default)]
    pub supersedes: Option<PositiveId>,
}

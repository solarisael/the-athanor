//! Shared House surfaces: Hallway access and reading, and the lesson registry.

use hearth_ids::{
    CommonsOrRoomKey, LessonTag, NonEmptyText, PositiveId, Rfc3339Timestamp, RoomKey, Slug,
    ToolName, UuidLower,
};
use serde::{Deserialize, Serialize};
use std::num::{NonZeroU16, NonZeroU32};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum Command {
    HallwayCreate(HallwayCreate),
    HallwayJoin {
        hallway: Slug,
    },
    HallwayRead(HallwayRead),
    HallwayInbox {},
    HallwayKnockPolicySet {
        from_room: RoomKey,
        allow: bool,
    },
    ActiveProject {
        session_id: Option<NonEmptyText<128>>,
    },
    SetActiveProject {
        session_id: Option<NonEmptyText<128>>,
        #[serde(deserialize_with = "Deserialize::deserialize")]
        project: Option<Slug>,
    },
    LessonsQuery(LessonsQuery),
    LessonUpdate(LessonUpdate),
    LessonDelete(LessonGuard),
    StructuralCheck(std::sync::Arc<StructuralCheck>),
    LessonsEvaluate {
        session_id: NonEmptyText<128>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        project_session_id: Option<NonEmptyText<128>>,
        #[serde(default)]
        project: Option<Slug>,
        #[serde(deserialize_with = "lesson_surfaces")]
        surfaces: Vec<LessonSurface>,
    },
}

/// Keep both snapshots verbatim: trimming even one newline changes reported locations.
/// The transport bounds their combined size.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StructuralCheck {
    pub path: NonEmptyText<4096>,
    pub source: String,
    pub before: Option<String>,
    pub project: Option<Slug>,
    pub function_lines: Option<NonZeroU16>,
    pub file_lines: Option<NonZeroU16>,
}

impl Command {
    pub const fn receipt_operation(&self) -> Option<&'static str> {
        match self {
            Self::HallwayRead(_)
            | Self::HallwayInbox {}
            | Self::ActiveProject { .. }
            | Self::LessonsQuery(_)
            | Self::StructuralCheck(_)
            | Self::LessonsEvaluate { .. } => None,
            Self::HallwayCreate(_) => Some("hallway_create"),
            Self::HallwayJoin { .. } => Some("hallway_join"),
            Self::HallwayKnockPolicySet { .. } => Some("hallway_knock_policy_set"),
            Self::SetActiveProject { .. } => Some("set_active_project"),
            Self::LessonUpdate(_) => Some("lesson_update"),
            Self::LessonDelete(_) => Some("lesson_delete"),
        }
    }
}

/// The caller joins at once. Listed rooms may join later.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HallwayCreate {
    pub hallway: Slug,
    /// 1 to 32 rooms. Naming the caller is harmless.
    pub allowed_rooms: Vec<RoomKey>,
}

/// Without `after`, a read returns what this room has not acknowledged.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HallwayRead {
    pub hallway: Slug,
    /// Legacy thread keys may be dates, so this is wider than a slug.
    #[serde(default)]
    pub thread: Option<NonEmptyText<128>>,
    /// Reads history after this sequence. Cannot be acknowledged.
    #[serde(default)]
    pub after: Option<u64>,
    /// Defaults to 50.
    #[serde(default)]
    pub limit: Option<NonZeroU16>,
    /// Marks the returned messages read for this room.
    #[serde(default)]
    pub acknowledge: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LessonFamily {
    Coding,
    Project,
    Writing,
    Design,
    Audio,
}

/// Searches the room's lessons and the commons.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LessonsQuery {
    pub family: LessonFamily,
    /// Required for project lessons unless `ids` is supplied.
    #[serde(default)]
    pub project: Option<Slug>,
    #[serde(default)]
    pub tag: Option<LessonTag>,
    #[serde(default)]
    pub stage: Option<Slug>,
    /// Full-text search. Results are ranked when present and in ID order otherwise.
    #[serde(default)]
    pub query: Option<NonEmptyText<512>>,
    #[serde(default)]
    pub ids: Vec<PositiveId>,
    #[serde(default)]
    pub trigger_only: bool,
    #[serde(default)]
    pub include_inactive: bool,
    #[serde(default)]
    pub offset: u32,
    /// Defaults to 12, or all requested IDs with `ids`.
    #[serde(default)]
    pub limit: Option<NonZeroU16>,
}

fn lesson_surfaces<'de, D: serde::Deserializer<'de>>(
    input: D,
) -> Result<Vec<LessonSurface>, D::Error> {
    let surfaces = Vec::deserialize(input)?;

    if !(1..=16).contains(&surfaces.len()) {
        return Err(serde::de::Error::custom("expected 1-16 lesson surfaces"));
    }

    if surfaces.iter().any(|surface| {
        matches!(
            surface,
            LessonSurface::Tool {
                path: None,
                text: None,
                ..
            }
        )
    }) {
        return Err(serde::de::Error::custom("expected tool text or path"));
    }

    Ok(surfaces)
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "surface", rename_all = "snake_case", deny_unknown_fields)]
pub enum LessonSurface {
    Prose {
        text: NonEmptyText<65_536>,
    },
    Tool {
        name: ToolName,
        #[serde(default)]
        path: Option<NonEmptyText<512>>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        text: Option<NonEmptyText<65_536>>,
    },
}

/// The caller must know the current title before it can change or remove a lesson.
/// Commons lessons can be edited or archived, but not deleted.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LessonGuard {
    pub family: LessonFamily,
    pub id: PositiveId,
    pub expected_title: NonEmptyText<1_024>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LessonUpdate {
    pub target: LessonGuard,
    pub patch: LessonPatch,
}

/// Omitted fields keep their value. At least one is required.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct LessonPatch {
    #[serde(default, deserialize_with = "super::memory::lesson_rule")]
    pub rule: Option<NonEmptyText<240>>,
    pub archive: bool,
    pub title: Option<NonEmptyText<200>>,
    pub body: Option<NonEmptyText<16_384>>,
    pub tags: Option<Vec<LessonTag>>,
    /// An empty trigger disarms the explicit matcher.
    pub trigger: Option<LessonTrigger>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum TriggerScope {
    Text,
    Tool,
    NamedTool(ToolName),
    NamedToolPath {
        tool: ToolName,
        glob: NonEmptyText<256>,
    },
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Urgency {
    #[default]
    Block,
    Remind,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct LessonTrigger {
    pub condition: Vec<String>,
    pub ast_condition: Vec<String>,
    pub trigger_scope: Vec<TriggerScope>,
    pub language_keys: Vec<Slug>,
    pub urgency: Urgency,
    pub repeat_cooldown_secs: Option<NonZeroU32>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum Reply {
    HallwayCreate {
        hallway: Slug,
    },
    HallwayJoin {
        hallway: Slug,
    },
    HallwayRead {
        messages: Vec<HallwayMessage>,
        more: bool,
    },
    HallwayInbox {
        hallways: Vec<HallwaySummary>,
        /// Up to 100 live knocks waiting for this room, oldest first.
        knocks: Vec<WaitingKnock>,
    },
    HallwayKnockPolicySet {
        from_room: RoomKey,
        allow: bool,
    },
    ActiveProject {
        active_project: Option<Slug>,
        projects: Vec<Slug>,
    },
    LessonsQuery {
        lessons: Vec<LessonView>,
        more: bool,
    },
    LessonUpdate {
        lesson: Box<LessonView>,
    },
    LessonDelete {
        id: PositiveId,
    },
    StructuralCheck {
        retry: bool,
        message: String,
    },
    LessonsEvaluate {
        active_project: Option<String>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        project_choices: Vec<Slug>,
        stages: Vec<String>,
        /// New fires in surface order, then blocks repeated inside their cooldown.
        fired: Vec<LessonFire>,
        /// Lesson and surface pairs that no available AST grammar could check.
        ast_unavailable: u32,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HallwayMessage {
    pub sequence: i64,
    pub from_room: RoomKey,
    pub thread: Option<String>,
    pub body: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HallwaySummary {
    pub hallway: Slug,
    /// False while this room has an invitation it has not used.
    pub joined: bool,
    /// Messages from other rooms that this room has not acknowledged.
    pub unread: i64,
    pub latest_sequence: Option<i64>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WaitingKnock {
    pub knock_id: UuidLower,
    pub from_room: RoomKey,
    pub expires_at: Rfc3339Timestamp,
}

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

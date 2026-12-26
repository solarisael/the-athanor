//! Canon, design catalogue, spellbook pages, worker notebooks, room state and Recall policy.

use hearth::machines::{authority::RecordAuthority, spirits::SpiritLifecycle};
use hearth_ids::{
    CommonsOrRoomKey, NonEmptyText, OperatorKey, PositiveId, Rfc3339Timestamp, RoomKey, Slug,
};
use serde::{Deserialize, Deserializer, Serialize};
use std::{collections::BTreeMap, num::NonZeroU16};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum Command {
    CanonRead(CanonRead),
    DesignDocRead(DesignDocRead),
    DesignDocWrite(DesignDocWrite),
    /// Replaces the page whole. A room writes only its own page; `house` is refused.
    SpellbookWrite {
        scope: CommonsOrRoomKey,
        page: SpellbookPage,
    },
    FamiliarStatus {},
    WorkerNotebookAppend(WorkerNotebookAppend),
    WorkerNotebookRead(WorkerNotebookRead),
    RoomStateRead {},
    RoomStateSet(RoomStateSet),
    RecallPolicyRead {},
    RecallPolicySet {
        mode: RecallMode,
    },
    FamiliarContinuityRead {
        familiar_id: NonEmptyText<128>,
        /// Exclusive cursor: the last note id on the previous page.
        #[serde(
            default,
            deserialize_with = "present",
            skip_serializing_if = "Option::is_none"
        )]
        before: Option<PositiveId>,
        #[serde(
            default,
            deserialize_with = "present",
            skip_serializing_if = "Option::is_none"
        )]
        limit: Option<NonZeroU16>,
    },
    FamiliarContinuityWrite {
        familiar_id: NonEmptyText<128>,
        kind: FamiliarNoteKind,
        body: NonEmptyText<8_192>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        project: Option<Slug>,
    },
    FamiliarContinuityPrune {
        familiar_id: NonEmptyText<128>,
        #[serde(
            default,
            deserialize_with = "present",
            skip_serializing_if = "Option::is_none"
        )]
        keep_latest: Option<u16>,
    },
}

impl Command {
    pub const fn receipt_operation(&self) -> Option<&'static str> {
        match self {
            Self::CanonRead(_)
            | Self::DesignDocRead(_)
            | Self::FamiliarStatus {}
            | Self::WorkerNotebookRead(_)
            | Self::RoomStateRead {}
            | Self::RecallPolicyRead {}
            | Self::FamiliarContinuityRead { .. }
            | Self::FamiliarContinuityWrite { .. }
            | Self::FamiliarContinuityPrune { .. } => None,
            Self::DesignDocWrite(_) => Some("design_doc_write"),
            Self::SpellbookWrite { .. } => Some("spellbook_write"),
            Self::WorkerNotebookAppend(_) => Some("worker_notebook_append"),
            Self::RoomStateSet(_) => Some("room_state_set"),
            Self::RecallPolicySet { .. } => Some("recall_policy_set"),
        }
    }

    /// This command updates the caller's own `spirits` row. A dispatcher that holds
    /// that row FOR SHARE on another connection would wait on itself forever.
    pub const fn owns_spirit_lock(&self) -> bool {
        matches!(self, Self::RoomStateSet(_))
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum Reply {
    CanonRead {
        entities: Vec<CanonEntity>,
    },
    DesignDocRead {
        documents: Vec<DesignDoc>,
        /// Counts for the whole system, before `name`, `group`, `query` and `limit`.
        taxonomy: Vec<DesignDocCount>,
    },
    DesignDocWrite {
        id: i64,
    },
    SpellbookWrite {
        scope: CommonsOrRoomKey,
        /// The written page; a room page is laid over the House page.
        effective: SpellbookPage,
    },
    FamiliarStatus {
        effective: SpellbookPage,
    },
    WorkerNotebookAppend {
        entry_id: PositiveId,
    },
    WorkerNotebookRead {
        entries: Vec<WorkerNotebookEntry>,
        more: bool,
    },
    RoomStateRead {
        state: RoomState,
    },
    RoomStateSet {
        state: RoomState,
    },
    RecallPolicyRead {
        policy: RecallPolicy,
    },
    RecallPolicySet {
        policy: RecallPolicy,
    },
    FamiliarContinuityRead {
        persistent: bool,
        notes: Vec<FamiliarNote>,
        more: bool,
    },
    FamiliarContinuityWrite {
        id: PositiveId,
    },
    FamiliarContinuityPrune {
        deleted: u64,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CanonRead {
    pub selector: CanonSelector,
    /// Follow supersession both ways and return every visible retained row.
    #[serde(default)]
    pub include_history: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "by", rename_all = "snake_case", deny_unknown_fields)]
pub enum CanonSelector {
    Id {
        id: PositiveId,
    },
    Name {
        name: NonEmptyText<160>,
    },
    /// Facts about one person: all of them, or one by name.
    Subject {
        subject: OperatorKey,
        #[serde(default)]
        name: Option<NonEmptyText<160>>,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CanonEntity {
    pub id: i64,
    pub owner: String,
    pub subject: Option<String>,
    pub name: String,
    pub entity_type: String,
    pub summary: String,
    pub authority: RecordAuthority,
    /// Absent when the successor is not visible to this operator.
    pub superseded_by: Option<i64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DesignDocType {
    Token,
    Component,
    Contract,
    Guideline,
}

pub use protocol_json::DesignValue;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DesignDocRead {
    pub system: NonEmptyText<160>,
    #[serde(default)]
    pub doc_type: Option<DesignDocType>,
    #[serde(default)]
    pub name: Option<NonEmptyText<240>>,
    #[serde(default)]
    pub group: Option<NonEmptyText<160>>,
    /// Full-text search over name and body.
    #[serde(default)]
    pub query: Option<NonEmptyText<512>>,
    #[serde(default)]
    pub include_superseded: bool,
    /// Defaults to 12.
    #[serde(default)]
    pub limit: Option<NonZeroU16>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DesignDocWrite {
    pub system: NonEmptyText<160>,
    pub doc_type: DesignDocType,
    pub name: NonEmptyText<240>,
    #[serde(default)]
    pub group: Option<NonEmptyText<160>>,
    #[serde(default, deserialize_with = "protocol_json::bounded_fields")]
    pub values: BTreeMap<String, DesignValue>,
    #[serde(default)]
    pub body: Option<NonEmptyText<65_536>>,
    #[serde(default, deserialize_with = "protocol_json::bounded_fields")]
    pub provenance: BTreeMap<String, DesignValue>,
    #[serde(default)]
    pub tags: Vec<NonEmptyText<160>>,
    #[serde(default)]
    pub supersedes: Option<PositiveId>,
    /// Permit the successor to have a different system, type or name.
    #[serde(default)]
    pub allow_identity_change: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DesignDoc {
    pub id: i64,
    /// Imported House documents name their retired holding room.
    pub room: String,
    pub system: String,
    pub doc_type: DesignDocType,
    pub name: String,
    pub group: Option<String>,
    pub values: DesignValue,
    pub body: String,
    pub provenance: DesignValue,
    pub tags: Vec<String>,
    pub authority: RecordAuthority,
    pub superseded_by: Option<i64>,
    pub created_at: Rfc3339Timestamp,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DesignDocCount {
    pub doc_type: DesignDocType,
    pub count: i64,
}

/// One stored page, in its stored spelling. An omitted key inherits the House
/// value; a present key replaces it, an empty value included.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SpellbookPage {
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub version: Option<u8>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub collective: Option<String>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub collective_aliases: Option<Vec<String>>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub spellbook_aliases: Option<Vec<String>>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub guide: Option<String>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub familiars: Option<Vec<Familiar>>,
}

// An explicit null must not silently erase an override.
fn present<'de, T: Deserialize<'de>, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<T>, D::Error> {
    T::deserialize(deserializer).map(Some)
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Familiar {
    pub id: Slug,
    pub name: NonEmptyText<160>,
    #[serde(default)]
    pub aliases: Vec<NonEmptyText<160>>,
    pub lane: WorkerLane,
    /// `omp_agent` and `model_role` are given together or not at all.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub omp_agent: Option<Slug>,
    /// Spelled `@lowercase_role`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model_role: Option<NonEmptyText<160>>,
    pub description: NonEmptyText<8_192>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub temperament: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub appearance: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub persistent: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pinned_book: Option<NonEmptyText<128>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FamiliarNoteKind {
    Craft,
    Anamnesis,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FamiliarNote {
    pub id: PositiveId,
    pub kind: FamiliarNoteKind,
    pub body: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project: Option<Slug>,
    pub created_at: Rfc3339Timestamp,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum WorkerLane {
    SmolScout,
    SmolExecutor,
    Tester,
    Verifier,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorkerNotebookAppend {
    pub book_id: NonEmptyText<128>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub familiar: Option<NonEmptyText<128>>,
    pub body: NonEmptyText<65_536>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorkerNotebookRead {
    pub book_id: NonEmptyText<128>,
    /// Exclusive entry cursor within the caller's room and book.
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub after: Option<PositiveId>,
    /// Defaults to 50.
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub limit: Option<NonZeroU16>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorkerNotebookEntry {
    pub entry_id: PositiveId,
    pub familiar: Option<String>,
    pub body: String,
    pub created_at: Rfc3339Timestamp,
}

/// Display names only. Room and operator keys come from the authenticated host.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RoomStateSet {
    #[serde(default)]
    pub operator_name: Option<NonEmptyText<160>>,
    #[serde(default)]
    pub embodied_spirit: Option<NonEmptyText<160>>,
}

/// A Vault room has no spirit registry, so its names are absent.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RoomState {
    pub room: RoomKey,
    pub operator: Option<OperatorKey>,
    pub operator_name: Option<String>,
    pub embodied_spirit: Option<String>,
    pub lifecycle: SpiritLifecycle,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RecallMode {
    Auto,
    Conversation,
    Work,
    Mixed,
    Quiet,
}

/// The policy `prepare_context` applies.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RecallPolicy {
    pub requested_mode: RecallMode,
    pub max_candidates: u16,
}

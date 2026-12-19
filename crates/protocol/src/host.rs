use hearth::context::{ContextAnalysis, ContextAnalysisRequest};
use hearth::conversation::VisibleMessage;
use hearth::hallway::HallwayInboxReceipt;
use hearth::lineage::{QuestBatch, QuestLifecycle, QuestMemory};
use hearth::triggers::ProcessLesson;
use origami::cranes::broker::BoatReceiptProjection;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::Value;
use summoning::presence::{
    PresenceCloseRequest, PresenceOpenRequest, PresenceResult, PresenceSettleRequest,
    PresenceTurnRequest,
};

pub const HOST_SCHEMA_VERSION: u8 = 1;
pub const HOST_API_VERSION: u32 = 3;
/// The refusal of a frame whose command type no projection owns.
pub const COMMAND_REFUSED: &str = "athanor.command_refused";
pub const PAPER_BOAT_RECEIPT_PROJECTION_ID: &str = "paper_boat_receipt";
pub const PAPER_BOAT_RECEIPT_SUBSCRIBE: &str = "athanor.paper_boat_receipt.subscribe";
pub const PAPER_BOAT_RECEIPT_SNAPSHOT: &str = "athanor.paper_boat_receipt.snapshot";
pub const CONTEXT_PROJECTION_ID: &str = "context";
pub const CONTEXT_ANALYZE: &str = "athanor.context.analyze";
pub const CONTEXT_ANALYZED: &str = "athanor.context.analyzed";
pub const CONTEXT_VIEWPORT: &str = "athanor.context.viewport";
pub const CONTEXT_VIEWPORTED: &str = "athanor.context.viewported";
pub const CONTEXT_COMMAND_FAILED: &str = "athanor.context.command_failed";
pub const HALLWAY_PROJECTION_ID: &str = "hallway";
pub const HALLWAY_INBOX_PROJECT: &str = "athanor.hallway.inbox_project";
pub const HALLWAY_INBOX_PROJECTED: &str = "athanor.hallway.inbox_projected";
pub const HALLWAY_COMMAND_FAILED: &str = "athanor.hallway.command_failed";
pub const HALLWAY_KNOCK_CLAIM: &str = "athanor.hallway.knock_claim";
pub const HALLWAY_KNOCK_CLAIMED: &str = "athanor.hallway.knock_claimed";
pub const HALLWAY_KNOCK_SETTLE: &str = "athanor.hallway.knock_settle";
pub const HALLWAY_KNOCK_SETTLED: &str = "athanor.hallway.knock_settled";
pub const HALLWAY_KNOCK_COMMAND_FAILED: &str = "athanor.hallway.knock_command_failed";
pub const HALLWAY_KNOCK_COMMAND_REFUSED: &str = "athanor.hallway.knock_command_refused";

pub const AKASHA_PROJECTION_ID: &str = "akasha";
pub const AKASHA_RECALL_QUERY: &str = "athanor.akasha.recall_query";
pub const AKASHA_RECALL_RESULT: &str = "athanor.akasha.recall_result";
pub const AKASHA_LESSON_QUERY: &str = "athanor.akasha.lesson_query";
pub const AKASHA_LESSON_RESULT: &str = "athanor.akasha.lesson_result";
pub const AKASHA_COMMAND_FAILED: &str = "athanor.akasha.command_failed";
pub const PRESENCE_PROJECTION_ID: &str = "presence";
pub const PRESENCE_OPEN: &str = "athanor.presence.open";
pub const PRESENCE_COMPILE: &str = "athanor.presence.compile";
pub const PRESENCE_SETTLE: &str = "athanor.presence.settle";
pub const PRESENCE_CLOSE: &str = "athanor.presence.close";
pub const PRESENCE_OPENED: &str = "athanor.presence.opened";
pub const PRESENCE_COMPILED: &str = "athanor.presence.compiled";
pub const PRESENCE_SETTLED: &str = "athanor.presence.settled";
pub const PRESENCE_CLOSED: &str = "athanor.presence.closed";
pub const PRESENCE_COMMAND_REFUSED: &str = "athanor.presence.command_refused";
pub const ROUTING_PROJECTION_ID: &str = "routing";
pub const ROUTING_STATUS: &str = "athanor.routing.status";
pub const ROUTING_DISPATCH: &str = "athanor.routing.dispatch";
pub const FAMILIAR_STATUS: &str = "athanor.familiar.status";
pub const SPELLBOOK_WRITE: &str = "athanor.spellbook.write";
pub const ROUTING_RESULT: &str = "athanor.routing.result";
pub const LINEAGE_PROJECTION_ID: &str = "lineage";
pub const LINEAGE_NORMALIZE: &str = "athanor.lineage.normalize";
pub const LINEAGE_LIFECYCLE: &str = "athanor.lineage.lifecycle";
pub const LINEAGE_NORMALIZED: &str = "athanor.lineage.normalized";
pub const SHELL_PROJECTION_ID: &str = "shell";
pub const SHELL_CONVERSATION_LOG: &str = "athanor.shell.conversation_log";
pub const SHELL_LESSON_PLAN: &str = "athanor.shell.lesson_plan";
pub const SHELL_PROCESS_LESSONS: &str = "athanor.shell.process_lessons";
pub const SHELL_RESULT: &str = "athanor.shell.result";
pub const RECALL_POLICY_PROJECTION_ID: &str = "recall_policy";
pub const RECALL_POLICY_SUBSCRIBE: &str = "athanor.recall_policy.subscribe";
pub const RECALL_POLICY_RESYNC: &str = "athanor.recall_policy.resync";
pub const RECALL_POLICY_SET_REQUESTED_MODE: &str = "athanor.recall_policy.set_requested_mode";
pub const RECALL_POLICY_JUDGED_MODE: &str = "athanor.recall_policy.judged_mode";
pub const RECALL_POLICY_JUDGED_MODE_SOURCE: &str = "jev";
pub const RECALL_POLICY_ACKNOWLEDGE: &str = "athanor.recall_policy.acknowledge";
pub const RECALL_POLICY_EVALUATE: &str = "athanor.recall_policy.evaluate";
pub const RECALL_POLICY_COMPLETE_REFRESH: &str = "athanor.recall_policy.complete_refresh";
pub const RECALL_POLICY_FAIL_REFRESH: &str = "athanor.recall_policy.fail_refresh";
pub const RECALL_POLICY_INVALIDATE_AFTER_COMPACTION: &str =
    "athanor.recall_policy.invalidate_after_compaction";
pub const RECALL_POLICY_SNAPSHOT: &str = "athanor.recall_policy.snapshot";
pub const RECALL_POLICY_DELTA: &str = "athanor.recall_policy.delta";
pub const RECALL_POLICY_COMMAND_ACCEPTED: &str = "athanor.recall_policy.command_accepted";
pub const RECALL_POLICY_COMMAND_REFUSED: &str = "athanor.recall_policy.command_refused";
pub const RECALL_POLICY_COMMAND_FAILED: &str = "athanor.recall_policy.command_failed";
pub const RECALL_POLICY_FIELD_UPDATE: &str = "field_update";
pub const CHAT_PROJECTION_ID: &str = "chat";
pub const CHAT_SUBSCRIBE: &str = "athanor.chat.subscribe";
pub const CHAT_SAY: &str = "athanor.chat.say";
pub const CHAT_TURN: &str = "athanor.chat.turn";
pub const CHAT_DRAFT: &str = "athanor.chat.draft";
pub const CHAT_SNAPSHOT: &str = "athanor.chat.snapshot";
pub const CHAT_DELTA: &str = "athanor.chat.delta";
pub const CHAT_COMMAND_ACCEPTED: &str = "athanor.chat.command_accepted";
pub const CHAT_COMMAND_REFUSED: &str = "athanor.chat.command_refused";
pub const ROOM_PROJECTION_ID: &str = "room";
pub const ROOM_STATE: &str = "athanor.room.state";
pub const ROOM_STATE_RESULT: &str = "athanor.room.state_result";
pub const ORGAN_PROJECTION_ID: &str = "organ";
pub const ORGAN_CALL: &str = "athanor.organ.call";
pub const ORGAN_RESULT: &str = "athanor.organ.result";
pub const JUDGMENT_PROJECTION_ID: &str = "judgment";
pub const JUDGMENT_RUN: &str = "athanor.judgment.run";
pub const JUDGMENT_RESULT: &str = "athanor.judgment.result";
pub const LIFECYCLE_PROJECTION_ID: &str = "lifecycle";
pub const LIFECYCLE_PLAN: &str = "athanor.lifecycle.plan";
pub const LIFECYCLE_RESULT: &str = "athanor.lifecycle.result";
pub const CONTEXT_PREPARE: &str = "athanor.context.prepare";
pub const CONTEXT_PREPARED: &str = "athanor.context.prepared";
pub const CONTEXT_LESSON_PLAN: &str = "athanor.context.lesson_plan";
pub const CONTEXT_LESSON_PLANNED: &str = "athanor.context.lesson_planned";
pub const TURN_CONTEXT_CUSTOM_TYPE: &str = "athanor-turn-context";

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RecallRequestedMode {
    Auto,
    Conversation,
    Work,
    Mixed,
    Quiet,
}

impl RecallRequestedMode {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Conversation => "conversation",
            Self::Work => "work",
            Self::Mixed => "mixed",
            Self::Quiet => "quiet",
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RecallResolvedMode {
    Conversation,
    Work,
    Mixed,
    Quiet,
}

impl RecallResolvedMode {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Conversation => "conversation",
            Self::Work => "work",
            Self::Mixed => "mixed",
            Self::Quiet => "quiet",
        }
    }
}

/// Frozen session-level system prompt appendix delivered once per session and
/// refreshed only when identity, presence pulse, mode, or compaction changes.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SystemPromptAppendix {
    pub text: String,
    pub hash: String,
    pub mode: RecallResolvedMode,
}

/// Per-turn observational context delivered only when new content arrives and
/// its content digest differs from the last emitted turn message.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct TurnMessage {
    pub text: String,
    pub hash: String,
    pub custom_type: String,
}

/// One JEV reading of the exchange: the mode a judge would retrieve under,
/// stamped with the policy revision that produced it. `quiet` is an operator
/// choice, never a judgment, so the parse arm refuses it.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct RecallJudgedMode {
    pub mode: RecallResolvedMode,
    pub source: String,
    pub revision: String,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RecallPolicyState {
    pub requested_mode: RecallRequestedMode,
    pub resolved_mode: RecallResolvedMode,
    pub active_project: Option<String>,
    pub resolution_reason: String,
    pub last_refresh_reason: Option<String>,
    pub last_refresh_at: Option<String>,
    pub working_set_entries: u64,
    pub recovery_state: RecoveryState,
    pub degraded: Option<String>,
    pub updated_at: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum RecoveryState {
    Idle,
    Pending { terms: Vec<String> },
}

impl RecoveryState {
    pub fn is_pending(&self) -> bool {
        matches!(self, Self::Pending { .. })
    }

    pub fn terms(&self) -> &[String] {
        match self {
            Self::Idle => &[],
            Self::Pending { terms } => terms,
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct LegacyRecallPolicyState {
    #[serde(alias = "requested_mode")]
    requested_mode: RecallRequestedMode,
    #[serde(alias = "resolved_mode")]
    resolved_mode: RecallResolvedMode,
    #[serde(alias = "active_project")]
    active_project: Option<String>,
    #[serde(alias = "resolution_reason")]
    resolution_reason: String,
    #[serde(alias = "last_refresh_reason")]
    last_refresh_reason: Option<String>,
    #[serde(alias = "last_refresh_at")]
    last_refresh_at: Option<String>,
    #[serde(alias = "working_set_entries")]
    working_set_entries: u64,
    #[serde(alias = "recovery_pending")]
    recovery_pending: bool,
    #[serde(alias = "recovery_terms")]
    recovery_terms: Vec<String>,
    degraded: Option<String>,
    #[serde(alias = "updated_at")]
    updated_at: Option<String>,
}

impl<'de> Deserialize<'de> for RecallPolicyState {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let legacy = LegacyRecallPolicyState::deserialize(deserializer)?;
        let recovery_state = if legacy.recovery_pending {
            RecoveryState::Pending {
                terms: legacy.recovery_terms,
            }
        } else {
            RecoveryState::Idle
        };
        Ok(Self {
            requested_mode: legacy.requested_mode,
            resolved_mode: legacy.resolved_mode,
            active_project: legacy.active_project,
            resolution_reason: legacy.resolution_reason,
            last_refresh_reason: legacy.last_refresh_reason,
            last_refresh_at: legacy.last_refresh_at,
            working_set_entries: legacy.working_set_entries,
            recovery_state,
            degraded: legacy.degraded,
            updated_at: legacy.updated_at,
        })
    }
}

impl Serialize for RecallPolicyState {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        #[derive(Serialize)]
        #[serde(rename_all = "camelCase")]
        struct Legacy<'a> {
            requested_mode: RecallRequestedMode,
            resolved_mode: RecallResolvedMode,
            active_project: &'a Option<String>,
            resolution_reason: &'a String,
            last_refresh_reason: &'a Option<String>,
            last_refresh_at: &'a Option<String>,
            working_set_entries: u64,
            recovery_pending: bool,
            recovery_terms: &'a [String],
            degraded: &'a Option<String>,
            updated_at: &'a Option<String>,
        }
        Legacy {
            requested_mode: self.requested_mode,
            resolved_mode: self.resolved_mode,
            active_project: &self.active_project,
            resolution_reason: &self.resolution_reason,
            last_refresh_reason: &self.last_refresh_reason,
            last_refresh_at: &self.last_refresh_at,
            working_set_entries: self.working_set_entries,
            recovery_pending: self.recovery_state.is_pending(),
            recovery_terms: self.recovery_state.terms(),
            degraded: &self.degraded,
            updated_at: &self.updated_at,
        }
        .serialize(serializer)
    }
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct RecallQueryRoute {
    #[serde(default)]
    pub intent: String,
    #[serde(default)]
    pub terms: Vec<String>,
    #[serde(default)]
    pub required_terms: Vec<String>,
    #[serde(default)]
    pub recognized_entities: Vec<String>,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RecallPlanAction {
    Skip,
    Reuse,
    Search,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct RecallContextTurn {
    pub turn_id: String,
    pub role: String,
    pub text: String,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct RecallQueryPlan {
    pub action: RecallPlanAction,
    pub query: String,
    pub intent: String,
    pub subject_terms: Vec<String>,
    pub source_turn_ids: Vec<String>,
    pub reason: String,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct RecallPolicyFacts {
    pub query_route: RecallQueryRoute,
    #[serde(default)]
    pub active_project: Option<String>,
    #[serde(default)]
    pub conversation_tokens: u64,
    #[serde(default)]
    pub working_set_present: bool,
    #[serde(default)]
    pub tool_evidence: bool,
    #[serde(default)]
    pub query_plan: Option<RecallQueryPlan>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct RecallRefreshCompletion {
    pub query_terms: Vec<String>,
    pub refresh_reason: String,
    pub entries: u64,
    pub has_working_set: bool,
    #[serde(default)]
    pub warning: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RecallPolicyDecision {
    pub action: RecallAction,
    pub query: String,
    pub query_terms: Vec<String>,
    pub refresh_reason: Option<String>,
    pub intent: String,
    pub resolved_mode: RecallResolvedMode,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RecallAction {
    None,
    Clear,
    Refresh,
    ClearThenRefresh,
}

impl RecallAction {
    pub const fn clears_working_set(self) -> bool {
        matches!(self, Self::Clear | Self::ClearThenRefresh)
    }

    pub const fn refreshes(self) -> bool {
        matches!(self, Self::Refresh | Self::ClearThenRefresh)
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct LegacyRecallPolicyDecision {
    #[serde(alias = "should_recall")]
    should_recall: bool,
    #[serde(alias = "clear_working_set")]
    clear_working_set: bool,
    query: String,
    #[serde(alias = "query_terms")]
    query_terms: Vec<String>,
    #[serde(alias = "refresh_reason")]
    refresh_reason: Option<String>,
    intent: String,
    #[serde(alias = "resolved_mode")]
    resolved_mode: RecallResolvedMode,
}

impl<'de> Deserialize<'de> for RecallPolicyDecision {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let legacy = LegacyRecallPolicyDecision::deserialize(deserializer)?;
        let action = match (legacy.clear_working_set, legacy.should_recall) {
            (false, false) => RecallAction::None,
            (true, false) => RecallAction::Clear,
            (false, true) => RecallAction::Refresh,
            (true, true) => RecallAction::ClearThenRefresh,
        };
        Ok(Self {
            action,
            query: legacy.query,
            query_terms: legacy.query_terms,
            refresh_reason: legacy.refresh_reason,
            intent: legacy.intent,
            resolved_mode: legacy.resolved_mode,
        })
    }
}

impl Serialize for RecallPolicyDecision {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        #[derive(Serialize)]
        #[serde(rename_all = "camelCase")]
        struct Legacy<'a> {
            should_recall: bool,
            clear_working_set: bool,
            query: &'a String,
            query_terms: &'a Vec<String>,
            refresh_reason: &'a Option<String>,
            intent: &'a String,
            resolved_mode: RecallResolvedMode,
        }
        Legacy {
            should_recall: self.action.refreshes(),
            clear_working_set: self.action.clears_working_set(),
            query: &self.query,
            query_terms: &self.query_terms,
            refresh_reason: &self.refresh_reason,
            intent: &self.intent,
            resolved_mode: self.resolved_mode,
        }
        .serialize(serializer)
    }
}
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SourceRecordRef {
    pub record_type: String,
    pub record_id: String,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct HallwayKnockSettlePayload {
    pub knock_id: String,
    pub outcome: hearth::hallway::HallwayKnockOutcome,
    #[serde(default)]
    pub reason: Option<String>,
}

/// One read-only AKASHA recall query. The room is never carried here: it comes
/// from the command binding, so a client can only ever search its own room.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct AkashaRecallQueryPayload {
    pub query: String,
}

/// The lesson families the substrate registry knows. Mirrors
/// `akasha::LessonFamily` on the wire; the protocol crate cannot
/// depend on the substrate, so the Host maps this one enum across the seam.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum AkashaLessonFamily {
    Coding,
    Project,
    Writing,
    Design,
    Audio,
}

/// One read-only AKASHA lesson query: the substrate's bounded lesson filters
/// minus every identity field. `room` is binding, never payload.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct AkashaLessonQueryPayload {
    #[serde(rename = "type")]
    pub family: AkashaLessonFamily,
    #[serde(default)]
    pub shape: Option<String>,
    #[serde(default)]
    pub project: Option<String>,
    #[serde(default)]
    pub register: Option<String>,
    #[serde(default)]
    pub stage: Option<String>,
    #[serde(default)]
    pub language_keys: Vec<String>,
    #[serde(default)]
    pub technology_keys: Vec<String>,
    #[serde(default)]
    pub query: Option<String>,
    #[serde(default)]
    pub limit: Option<u32>,
    /// Exact lesson ids inside the family; a direct lookup skips eligibility keys.
    #[serde(default)]
    pub ids: Vec<i64>,
}

const AKASHA_QUERY_MAX_CHARS: usize = 512;
const AKASHA_FILTER_MAX_CHARS: usize = 128;
const AKASHA_KEY_MAX_CHARS: usize = 64;
const AKASHA_KEYS_MAX: usize = 16;

/// Trims one bounded free-text query, refusing blank and oversize text.
fn bounded_akasha_query(field: &str, value: &str) -> Result<String, String> {
    let trimmed = value.trim();
    let length = trimmed.chars().count();
    if length == 0 || length > AKASHA_QUERY_MAX_CHARS {
        return Err(format!(
            "{field} must be 1 through {AKASHA_QUERY_MAX_CHARS} characters after trimming"
        ));
    }
    Ok(trimmed.to_owned())
}

/// Trims one bounded optional filter. A present-but-blank filter is refused
/// rather than dropped: an empty filter would match nothing in the substrate,
/// and a silent zero-row answer is not an honest one.
fn bounded_akasha_filter(field: &str, value: &str, max: usize) -> Result<String, String> {
    let trimmed = value.trim();
    let length = trimmed.chars().count();
    if length == 0 || length > max {
        return Err(format!(
            "{field} must be omitted or 1 through {max} characters after trimming"
        ));
    }
    Ok(trimmed.to_owned())
}

impl AkashaRecallQueryPayload {
    fn normalize(&mut self) -> Result<(), String> {
        self.query = bounded_akasha_query("recall query", &self.query)?;
        Ok(())
    }
}

impl AkashaLessonQueryPayload {
    fn normalize(&mut self) -> Result<(), String> {
        for (field, filter) in [
            ("shape", &mut self.shape),
            ("project", &mut self.project),
            ("register", &mut self.register),
            ("stage", &mut self.stage),
        ] {
            if let Some(value) = filter {
                *value = bounded_akasha_filter(field, value, AKASHA_FILTER_MAX_CHARS)?;
            }
        }
        for (field, keys) in [
            ("languageKeys", &mut self.language_keys),
            ("technologyKeys", &mut self.technology_keys),
        ] {
            if keys.len() > AKASHA_KEYS_MAX {
                return Err(format!("{field} carries more than {AKASHA_KEYS_MAX} keys"));
            }
            for key in keys.iter_mut() {
                *key = bounded_akasha_filter(field, key, AKASHA_KEY_MAX_CHARS)?;
            }
        }
        if let Some(query) = &mut self.query {
            *query = bounded_akasha_query("lesson query", query)?;
        }
        if self.limit == Some(0) {
            return Err("limit must be positive".into());
        }
        if self.ids.iter().any(|id| *id <= 0) {
            return Err("ids must be positive lesson ids".into());
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawClientCommand {
    schema_version: u8,
    message_id: String,
    house_id: String,
    sender_room: String,
    sender_spirit: String,
    sender_session: String,
    recipient: String,
    command_or_event_type: String,
    correlation_id: String,
    causation_id: String,
    reply_target: String,
    idempotency_key: String,
    source_record_refs: Vec<SourceRecordRef>,
    scope: String,
    visibility: String,
    authority_class: String,
    created_at: String,
    expires_at: String,
    max_hops: u8,
    projection_id: String,
    #[serde(default)]
    base_version: Option<u64>,
    #[serde(default)]
    mutations: Option<Vec<RawMutation>>,
    #[serde(default)]
    version: Option<u64>,
    #[serde(default)]
    sequence: Option<u64>,
    #[serde(default)]
    facts: Option<RecallPolicyFacts>,
    #[serde(default)]
    refresh: Option<RecallRefreshCompletion>,
    #[serde(default)]
    failure_reason: Option<String>,
    #[serde(default)]
    compaction_summary: Option<String>,
    #[serde(default)]
    judged_mode: Option<RecallJudgedMode>,
    #[serde(default)]
    context_request: Option<ContextAnalysisRequest>,
    #[serde(default)]
    context_viewport_mode: Option<crate::RecallViewportMode>,
    #[serde(default)]
    routing_request: Option<Value>,
    #[serde(default)]
    lineage_request: Option<QuestBatch>,
    #[serde(default)]
    lineage_lifecycle: Option<QuestLifecycle>,
    #[serde(default)]
    conversation_request: Option<ConversationLogRequest>,
    #[serde(default)]
    trigger_request: Option<ProcessTriggerRequest>,
    #[serde(default)]
    recall_result: Option<crate::RecallResultInput>,
    #[serde(default)]
    hallway_knock_settle: Option<HallwayKnockSettlePayload>,
    #[serde(default)]
    akasha_recall_query: Option<AkashaRecallQueryPayload>,
    #[serde(default)]
    akasha_lesson_query: Option<AkashaLessonQueryPayload>,
    #[serde(default)]
    presence_open: Option<PresenceOpenRequest>,
    #[serde(default)]
    presence_compile: Option<PresenceTurnRequest>,
    #[serde(default)]
    presence_settle: Option<PresenceSettleRequest>,
    #[serde(default)]
    presence_close: Option<PresenceCloseRequest>,
    #[serde(default)]
    chat_say: Option<ChatSayPayload>,
    #[serde(default)]
    chat_turn: Option<ChatTurnPayload>,
    #[serde(default)]
    chat_draft: Option<ChatDraftPayload>,
    #[serde(default)]
    room_request: Option<Value>,
    #[serde(default)]
    organ_request: Option<crate::organ::OrganRequest>,
    #[serde(default)]
    judgment_request: Option<Value>,
    #[serde(default)]
    lifecycle_request: Option<Value>,
    #[serde(default)]
    context_prepare: Option<Value>,
}

/// One conversation-capture request: the visible window as the harness renders
/// it, plus who the room attributes each side to. Every rule about identity,
/// freshness, dedupe, and transcript shape lives in `hearth::conversation`.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct ConversationLogRequest {
    pub room_dir: String,
    #[serde(default)]
    pub session_id: String,
    #[serde(default)]
    pub operator: String,
    #[serde(default)]
    pub spirit: String,
    #[serde(default)]
    pub source: String,
    /// Replayed sessions observe turns without making them durable.
    #[serde(default)]
    pub persist: bool,
    #[serde(default)]
    pub messages: Vec<VisibleMessage>,
    /// GIGA capture asked of this window. Absent: the caller is no GIGA
    /// producer, and the Host admits no GIGA turn jobs.
    #[serde(default)]
    pub giga: Option<ConversationGigaCapture>,
}

/// The harness's GIGA switches for one capture. Replay and subagent sessions
/// state their opt-out; the Host never infers either one.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct ConversationGigaCapture {
    pub giga_enabled: bool,
    pub hippocampus_enabled: bool,
    pub replay_mode: bool,
    pub subagent: bool,
    #[serde(default)]
    pub project_keys: Vec<String>,
}

/// A matched process trigger, optionally carrying the lesson rows the adapter
/// fetched for the plan this Host issued.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct ProcessTriggerRequest {
    #[serde(default)]
    pub trigger: Option<String>,
    #[serde(default)]
    pub lessons: Vec<ProcessLesson>,
}

/// Who authored one visible chat line. The Host stamps sequence and time;
/// callers only ever claim the side they actually are.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ChatAuthor {
    Operator,
    Spirit,
}

/// Where one tool step of a spirit answer stands.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ChatStepStatus {
    Running,
    Ok,
    Error,
}

/// One tool the spirit used while answering a say, as the chat surface shows
/// it: the tool's own stated intent or a short argument summary, never the
/// full input or result.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct ChatStep {
    pub tool_call_id: String,
    pub tool: String,
    pub summary: String,
    pub status: ChatStepStatus,
    pub started_at: String,
    #[serde(default)]
    pub elapsed_ms: Option<u64>,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ChatOutcome {
    #[default]
    Complete,
    Error,
    Aborted,
}

impl<'de> Deserialize<'de> for ChatOutcome {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct OutcomeVisitor;

        impl serde::de::Visitor<'_> for OutcomeVisitor {
            type Value = ChatOutcome;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("a chat outcome string: complete, error, or aborted")
            }

            fn visit_str<E: serde::de::Error>(self, value: &str) -> Result<Self::Value, E> {
                match value {
                    "complete" => Ok(ChatOutcome::Complete),
                    "error" => Ok(ChatOutcome::Error),
                    "aborted" => Ok(ChatOutcome::Aborted),
                    _ => Err(E::unknown_variant(value, &["complete", "error", "aborted"])),
                }
            }
        }

        deserializer.deserialize_str(OutcomeVisitor)
    }
}

/// One line of the room conversation as the chat projection serves it.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct ChatMessage {
    pub sequence: u64,
    pub author: ChatAuthor,
    pub author_name: String,
    pub text: String,
    pub at: String,
    /// The say id for operator lines; the settled turn id for spirit lines.
    /// The room's doorman dedupes injections against it.
    pub turn_id: String,
    /// The tools a spirit line used on its way to this text; empty for
    /// operator lines.
    #[serde(default)]
    pub steps: Vec<ChatStep>,
    /// Displayable thinking only; the Host caps blocks and total characters.
    #[serde(default)]
    pub thinking: Vec<String>,
    #[serde(default)]
    pub outcome: ChatOutcome,
}

/// The spirit side of a say still being answered: the text so far and the
/// tools used so far. Every report replaces the whole draft; the settled
/// turn retires it.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct ChatDraft {
    pub turn_id: String,
    pub author_name: String,
    pub text: String,
    pub steps: Vec<ChatStep>,
    #[serde(default)]
    pub thinking: Vec<String>,
    pub at: String,
}

/// An operator surface asking the room to hear one message.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct ChatSayPayload {
    pub room: String,
    pub text: String,
    /// Caller-minted id; the say is idempotent on it within the room ring.
    pub say_id: String,
}

/// The room's adapter reporting the spirit side of a settled turn.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct ChatTurnPayload {
    pub room: String,
    pub turn_id: String,
    pub author_name: String,
    pub text: String,
    #[serde(default)]
    pub steps: Vec<ChatStep>,
    #[serde(default)]
    pub thinking: Vec<String>,
    #[serde(default)]
    pub outcome: ChatOutcome,
}

/// The room's adapter reporting the spirit side of a turn still running.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct ChatDraftPayload {
    pub room: String,
    pub turn_id: String,
    pub author_name: String,
    pub text: String,
    #[serde(default)]
    pub steps: Vec<ChatStep>,
    #[serde(default)]
    pub thinking: Vec<String>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawMutation {
    mutation_type: String,
    field: String,
    value: Value,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CommandMeta {
    pub schema_version: u8,
    pub message_id: String,
    pub house_id: String,
    pub sender_room: String,
    pub sender_spirit: String,
    pub sender_session: String,
    pub recipient: String,
    pub correlation_id: String,
    pub causation_id: String,
    pub reply_target: String,
    pub idempotency_key: String,
    pub source_record_refs: Vec<SourceRecordRef>,
    pub scope: String,
    pub visibility: String,
    pub authority_class: String,
    pub created_at: String,
    pub expires_at: String,
    pub max_hops: u8,
    pub projection_id: String,
}

/// The projection that owns a client command type. `None` means that no client
/// command has this type.
pub fn command_projection(command_type: &str) -> Option<&'static str> {
    let projection = match command_type {
        PAPER_BOAT_RECEIPT_SUBSCRIBE => PAPER_BOAT_RECEIPT_PROJECTION_ID,
        CONTEXT_ANALYZE | CONTEXT_VIEWPORT => CONTEXT_PROJECTION_ID,
        HALLWAY_INBOX_PROJECT | HALLWAY_KNOCK_CLAIM | HALLWAY_KNOCK_SETTLE => HALLWAY_PROJECTION_ID,
        AKASHA_RECALL_QUERY | AKASHA_LESSON_QUERY => AKASHA_PROJECTION_ID,
        PRESENCE_OPEN | PRESENCE_COMPILE | PRESENCE_SETTLE | PRESENCE_CLOSE => {
            PRESENCE_PROJECTION_ID
        }
        ROUTING_STATUS | ROUTING_DISPATCH | FAMILIAR_STATUS | SPELLBOOK_WRITE => {
            ROUTING_PROJECTION_ID
        }
        LINEAGE_NORMALIZE | LINEAGE_LIFECYCLE => LINEAGE_PROJECTION_ID,
        SHELL_CONVERSATION_LOG | SHELL_LESSON_PLAN | SHELL_PROCESS_LESSONS => SHELL_PROJECTION_ID,
        CHAT_SUBSCRIBE | CHAT_SAY | CHAT_TURN | CHAT_DRAFT => CHAT_PROJECTION_ID,
        ROOM_STATE => ROOM_PROJECTION_ID,
        ORGAN_CALL => ORGAN_PROJECTION_ID,
        JUDGMENT_RUN => JUDGMENT_PROJECTION_ID,
        LIFECYCLE_PLAN => LIFECYCLE_PROJECTION_ID,
        CONTEXT_PREPARE | CONTEXT_LESSON_PLAN => CONTEXT_PROJECTION_ID,
        RECALL_POLICY_SUBSCRIBE
        | RECALL_POLICY_RESYNC
        | RECALL_POLICY_SET_REQUESTED_MODE
        | RECALL_POLICY_JUDGED_MODE
        | RECALL_POLICY_ACKNOWLEDGE
        | RECALL_POLICY_EVALUATE
        | RECALL_POLICY_COMPLETE_REFRESH
        | RECALL_POLICY_FAIL_REFRESH
        | RECALL_POLICY_INVALIDATE_AFTER_COMPACTION => RECALL_POLICY_PROJECTION_ID,
        _ => return None,
    };

    Some(projection)
}

impl RawClientCommand {
    fn meta(&self) -> Result<CommandMeta, CommandParseError> {
        if self.schema_version != HOST_SCHEMA_VERSION {
            return Err(CommandParseError::new(
                self.message_id.clone(),
                self.idempotency_key.clone(),
                format!(
                    "unsupported schema_version {}; expected {}",
                    self.schema_version, HOST_SCHEMA_VERSION
                ),
            ));
        }
        if self.message_id.trim().is_empty() {
            return Err(CommandParseError::new(
                String::new(),
                self.idempotency_key.clone(),
                "message_id must not be blank",
            ));
        }
        if self.idempotency_key.trim().is_empty() {
            return Err(CommandParseError::new(
                self.message_id.clone(),
                String::new(),
                "idempotency_key must not be blank",
            ));
        }
        // An unknown type owns no projection to compare; the type match in
        // `parse_client_command` refuses it by name.
        if let Some(expected) = command_projection(&self.command_or_event_type)
            && self.projection_id != expected
        {
            return Err(CommandParseError::new(
                self.message_id.clone(),
                self.idempotency_key.clone(),
                format!("foreign projection_id {}", self.projection_id),
            ));
        }
        Ok(CommandMeta {
            schema_version: self.schema_version,
            message_id: self.message_id.clone(),
            house_id: self.house_id.clone(),
            sender_room: self.sender_room.clone(),
            sender_spirit: self.sender_spirit.clone(),
            sender_session: self.sender_session.clone(),
            recipient: self.recipient.clone(),
            correlation_id: self.correlation_id.clone(),
            causation_id: self.causation_id.clone(),
            reply_target: self.reply_target.clone(),
            idempotency_key: self.idempotency_key.clone(),
            source_record_refs: self.source_record_refs.clone(),
            scope: self.scope.clone(),
            visibility: self.visibility.clone(),
            authority_class: self.authority_class.clone(),
            created_at: self.created_at.clone(),
            expires_at: self.expires_at.clone(),
            max_hops: self.max_hops,
            projection_id: self.projection_id.clone(),
        })
    }

    fn no_command_payload(&self, meta: &CommandMeta) -> Result<(), CommandParseError> {
        if self.base_version.is_some()
            || self.mutations.is_some()
            || self.version.is_some()
            || self.sequence.is_some()
            || self.facts.is_some()
            || self.refresh.is_some()
            || self.failure_reason.is_some()
            || self.compaction_summary.is_some()
            || self.routing_request.is_some()
            || self.context_request.is_some()
            || self.context_viewport_mode.is_some()
            || self.lineage_request.is_some()
            || self.lineage_lifecycle.is_some()
            || self.conversation_request.is_some()
            || self.trigger_request.is_some()
            || self.recall_result.is_some()
            || self.judged_mode.is_some()
        {
            return Err(CommandParseError::from_meta(
                meta,
                "command carries fields not allowed for its type",
            ));
        }
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum ClientCommand {
    Subscribe {
        meta: CommandMeta,
    },
    PaperBoatReceiptSubscribe {
        meta: CommandMeta,
    },
    Resync {
        meta: CommandMeta,
    },
    SetRequestedMode {
        meta: CommandMeta,
        base_version: u64,
        requested_mode: RecallRequestedMode,
    },
    JudgedMode {
        meta: CommandMeta,
        judged: RecallJudgedMode,
    },
    Evaluate {
        meta: CommandMeta,
        facts: RecallPolicyFacts,
    },
    CompleteRefresh {
        meta: CommandMeta,
        refresh: RecallRefreshCompletion,
    },
    FailRefresh {
        meta: CommandMeta,
        reason: String,
    },
    InvalidateAfterCompaction {
        meta: CommandMeta,
        summary: String,
    },
    Acknowledge {
        meta: CommandMeta,
        version: u64,
        sequence: u64,
    },
    AnalyzeContext {
        meta: CommandMeta,
        request: ContextAnalysisRequest,
    },
    ProjectHallwayInbox {
        meta: CommandMeta,
    },
    ClaimHallwayKnock {
        meta: CommandMeta,
    },
    SettleHallwayKnock {
        meta: CommandMeta,
        request: HallwayKnockSettlePayload,
    },
    /// Read-only AKASHA recall, bound to the sender's room.
    AkashaRecallQuery {
        meta: CommandMeta,
        payload: AkashaRecallQueryPayload,
    },
    /// Read-only AKASHA lesson query, bound to the sender's room.
    AkashaLessonQuery {
        meta: CommandMeta,
        payload: AkashaLessonQueryPayload,
    },
    PresenceOpen {
        meta: CommandMeta,
        request: PresenceOpenRequest,
    },
    PresenceCompile {
        meta: CommandMeta,
        request: PresenceTurnRequest,
    },
    PresenceSettle {
        meta: CommandMeta,
        request: PresenceSettleRequest,
    },
    PresenceClose {
        meta: CommandMeta,
        request: PresenceCloseRequest,
    },
    RoutingStatus {
        meta: CommandMeta,
    },
    /// One dispatch selector — a lane or a familiar — resolved by the House
    /// against the spellbook pages PostgreSQL holds for this Host's room.
    RoutingDispatch {
        meta: CommandMeta,
        request: Value,
    },
    FamiliarStatus {
        meta: CommandMeta,
    },
    /// Replace one spellbook page whole: this Host's room or `house`.
    SpellbookWrite {
        meta: CommandMeta,
        request: Value,
    },
    NormalizeLineage {
        meta: CommandMeta,
        request: QuestBatch,
    },
    SettleLineage {
        meta: CommandMeta,
        lifecycle: QuestLifecycle,
    },
    LogConversation {
        meta: CommandMeta,
        request: ConversationLogRequest,
    },
    PlanTriggerLessons {
        meta: CommandMeta,
        request: ProcessTriggerRequest,
    },
    BraidTriggerLessons {
        meta: CommandMeta,
        request: ProcessTriggerRequest,
    },
    ApplyRecallViewport {
        meta: CommandMeta,
        result: crate::RecallResultInput,
        mode: crate::RecallViewportMode,
    },
    ChatSubscribe {
        meta: CommandMeta,
    },
    ChatSay {
        meta: CommandMeta,
        payload: ChatSayPayload,
    },
    ChatTurn {
        meta: CommandMeta,
        payload: ChatTurnPayload,
    },
    ChatDraft {
        meta: CommandMeta,
        payload: ChatDraftPayload,
    },
    RoomState {
        meta: CommandMeta,
        request: Value,
    },
    OrganCall {
        meta: CommandMeta,
        request: crate::organ::OrganRequest,
    },
    JudgmentRun {
        meta: CommandMeta,
        request: Value,
    },
    LifecyclePlan {
        meta: CommandMeta,
        request: Value,
    },
    PrepareContext {
        meta: CommandMeta,
        request: Value,
    },
    ContextLessonPlan {
        meta: CommandMeta,
        request: Value,
    },
}

impl ClientCommand {
    pub fn meta(&self) -> &CommandMeta {
        match self {
            Self::Subscribe { meta }
            | Self::PaperBoatReceiptSubscribe { meta }
            | Self::Resync { meta }
            | Self::SetRequestedMode { meta, .. }
            | Self::JudgedMode { meta, .. }
            | Self::Evaluate { meta, .. }
            | Self::CompleteRefresh { meta, .. }
            | Self::FailRefresh { meta, .. }
            | Self::InvalidateAfterCompaction { meta, .. }
            | Self::AnalyzeContext { meta, .. }
            | Self::ProjectHallwayInbox { meta }
            | Self::ClaimHallwayKnock { meta }
            | Self::SettleHallwayKnock { meta, .. }
            | Self::AkashaRecallQuery { meta, .. }
            | Self::AkashaLessonQuery { meta, .. }
            | Self::PresenceOpen { meta, .. }
            | Self::PresenceCompile { meta, .. }
            | Self::PresenceSettle { meta, .. }
            | Self::PresenceClose { meta, .. }
            | Self::RoutingStatus { meta }
            | Self::RoutingDispatch { meta, .. }
            | Self::FamiliarStatus { meta, .. }
            | Self::SpellbookWrite { meta, .. }
            | Self::NormalizeLineage { meta, .. }
            | Self::SettleLineage { meta, .. }
            | Self::LogConversation { meta, .. }
            | Self::PlanTriggerLessons { meta, .. }
            | Self::BraidTriggerLessons { meta, .. }
            | Self::ApplyRecallViewport { meta, .. }
            | Self::ChatSubscribe { meta }
            | Self::ChatSay { meta, .. }
            | Self::ChatTurn { meta, .. }
            | Self::RoomState { meta, .. }
            | Self::OrganCall { meta, .. }
            | Self::JudgmentRun { meta, .. }
            | Self::LifecyclePlan { meta, .. }
            | Self::PrepareContext { meta, .. }
            | Self::ContextLessonPlan { meta, .. }
            | Self::ChatDraft { meta, .. }
            | Self::Acknowledge { meta, .. } => meta,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CommandParseError {
    pub message_id: String,
    pub idempotency_key: String,
    pub reason: String,
}

impl CommandParseError {
    fn new(message_id: String, idempotency_key: String, reason: impl Into<String>) -> Self {
        Self {
            message_id,
            idempotency_key,
            reason: reason.into(),
        }
    }

    fn from_meta(meta: &CommandMeta, reason: impl Into<String>) -> Self {
        Self::new(
            meta.message_id.clone(),
            meta.idempotency_key.clone(),
            reason,
        )
    }
}

impl RawClientCommand {
    fn native_command(
        &mut self,
        meta: CommandMeta,
    ) -> Result<Option<ClientCommand>, CommandParseError> {
        let kind = self.command_or_event_type.as_str();
        for (present, allowed) in [
            (self.room_request.is_some(), &[ROOM_STATE][..]),
            (self.organ_request.is_some(), &[ORGAN_CALL][..]),
            (self.judgment_request.is_some(), &[JUDGMENT_RUN][..]),
            (self.lifecycle_request.is_some(), &[LIFECYCLE_PLAN][..]),
            (
                self.context_prepare.is_some(),
                &[CONTEXT_PREPARE, CONTEXT_LESSON_PLAN][..],
            ),
        ] {
            if present && !allowed.contains(&kind) {
                return Err(CommandParseError::from_meta(
                    &meta,
                    "native payload belongs only to its command",
                ));
            }
        }
        if !matches!(
            kind,
            ROOM_STATE
                | ORGAN_CALL
                | JUDGMENT_RUN
                | LIFECYCLE_PLAN
                | CONTEXT_PREPARE
                | CONTEXT_LESSON_PLAN
        ) {
            return Ok(None);
        }
        self.no_command_payload(&meta)?;
        if [
            self.hallway_knock_settle.is_some(),
            self.akasha_recall_query.is_some(),
            self.akasha_lesson_query.is_some(),
            self.presence_open.is_some(),
            self.presence_compile.is_some(),
            self.presence_settle.is_some(),
            self.presence_close.is_some(),
            self.chat_say.is_some(),
            self.chat_turn.is_some(),
            self.chat_draft.is_some(),
        ]
        .contains(&true)
        {
            return Err(CommandParseError::from_meta(
                &meta,
                "native command carries another command's payload",
            ));
        }
        let missing =
            || CommandParseError::from_meta(&meta, "native command requires its request payload");
        let command = match kind {
            ROOM_STATE => ClientCommand::RoomState {
                request: self.room_request.take().ok_or_else(missing)?,
                meta,
            },
            ORGAN_CALL => ClientCommand::OrganCall {
                request: self.organ_request.take().ok_or_else(missing)?,
                meta,
            },
            JUDGMENT_RUN => ClientCommand::JudgmentRun {
                request: self.judgment_request.take().ok_or_else(missing)?,
                meta,
            },
            LIFECYCLE_PLAN => ClientCommand::LifecyclePlan {
                request: self.lifecycle_request.take().ok_or_else(missing)?,
                meta,
            },
            CONTEXT_PREPARE => ClientCommand::PrepareContext {
                request: self.context_prepare.take().ok_or_else(missing)?,
                meta,
            },
            CONTEXT_LESSON_PLAN => ClientCommand::ContextLessonPlan {
                request: self.context_prepare.take().ok_or_else(missing)?,
                meta,
            },
            _ => unreachable!(),
        };
        Ok(Some(command))
    }
}

pub fn parse_client_command(value: Value) -> Result<ClientCommand, CommandParseError> {
    let fallback_message_id = value
        .get("message_id")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned();
    let fallback_idempotency_key = value
        .get("idempotency_key")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned();
    let mut raw: RawClientCommand = serde_json::from_value(value).map_err(|error| {
        CommandParseError::new(
            fallback_message_id,
            fallback_idempotency_key,
            format!("malformed command envelope: {error}"),
        )
    })?;
    let meta = raw.meta()?;
    if let Some(command) = raw.native_command(meta.clone())? {
        return Ok(command);
    }
    if raw.hallway_knock_settle.is_some() && raw.command_or_event_type != HALLWAY_KNOCK_SETTLE {
        return Err(CommandParseError::from_meta(
            &meta,
            "hallway knock settle payload belongs only to its command",
        ));
    }
    if raw.akasha_recall_query.is_some() && raw.command_or_event_type != AKASHA_RECALL_QUERY {
        return Err(CommandParseError::from_meta(
            &meta,
            "akasha recall query payload belongs only to its command",
        ));
    }
    if raw.akasha_lesson_query.is_some() && raw.command_or_event_type != AKASHA_LESSON_QUERY {
        return Err(CommandParseError::from_meta(
            &meta,
            "akasha lesson query payload belongs only to its command",
        ));
    }
    let presence_payloads = [
        (raw.presence_open.is_some(), PRESENCE_OPEN, "presence_open"),
        (
            raw.presence_compile.is_some(),
            PRESENCE_COMPILE,
            "presence_compile",
        ),
        (
            raw.presence_settle.is_some(),
            PRESENCE_SETTLE,
            "presence_settle",
        ),
        (
            raw.presence_close.is_some(),
            PRESENCE_CLOSE,
            "presence_close",
        ),
    ];
    let active_presence = presence_payloads
        .iter()
        .filter(|(present, _, _)| *present)
        .collect::<Vec<_>>();
    if active_presence.len() > 1 {
        return Err(CommandParseError::from_meta(
            &meta,
            "Presence command carries more than one operation payload",
        ));
    }
    if let Some((_, expected, field)) = active_presence.first()
        && raw.command_or_event_type != *expected
    {
        return Err(CommandParseError::from_meta(
            &meta,
            format!("{field} belongs only to {expected}"),
        ));
    }
    match raw.command_or_event_type.as_str() {
        PAPER_BOAT_RECEIPT_SUBSCRIBE => {
            raw.no_command_payload(&meta)?;
            Ok(ClientCommand::PaperBoatReceiptSubscribe { meta })
        }
        HALLWAY_INBOX_PROJECT => {
            raw.no_command_payload(&meta)?;
            Ok(ClientCommand::ProjectHallwayInbox { meta })
        }
        HALLWAY_KNOCK_CLAIM => {
            raw.no_command_payload(&meta)?;
            Ok(ClientCommand::ClaimHallwayKnock { meta })
        }
        AKASHA_RECALL_QUERY => {
            raw.no_command_payload(&meta)?;
            let mut payload = raw.akasha_recall_query.ok_or_else(|| {
                CommandParseError::from_meta(
                    &meta,
                    "akasha recall query requires akasha_recall_query",
                )
            })?;
            payload
                .normalize()
                .map_err(|reason| CommandParseError::from_meta(&meta, reason))?;
            Ok(ClientCommand::AkashaRecallQuery { meta, payload })
        }
        AKASHA_LESSON_QUERY => {
            raw.no_command_payload(&meta)?;
            let mut payload = raw.akasha_lesson_query.ok_or_else(|| {
                CommandParseError::from_meta(
                    &meta,
                    "akasha lesson query requires akasha_lesson_query",
                )
            })?;
            payload
                .normalize()
                .map_err(|reason| CommandParseError::from_meta(&meta, reason))?;
            Ok(ClientCommand::AkashaLessonQuery { meta, payload })
        }
        PRESENCE_OPEN => {
            raw.no_command_payload(&meta)?;
            let request = raw.presence_open.ok_or_else(|| {
                CommandParseError::from_meta(&meta, "Presence open requires presence_open")
            })?;
            Ok(ClientCommand::PresenceOpen { meta, request })
        }
        PRESENCE_COMPILE => {
            raw.no_command_payload(&meta)?;
            let request = raw.presence_compile.ok_or_else(|| {
                CommandParseError::from_meta(&meta, "Presence compile requires presence_compile")
            })?;
            Ok(ClientCommand::PresenceCompile { meta, request })
        }
        PRESENCE_SETTLE => {
            raw.no_command_payload(&meta)?;
            let request = raw.presence_settle.ok_or_else(|| {
                CommandParseError::from_meta(&meta, "Presence settle requires presence_settle")
            })?;
            Ok(ClientCommand::PresenceSettle { meta, request })
        }
        PRESENCE_CLOSE => {
            raw.no_command_payload(&meta)?;
            let request = raw.presence_close.ok_or_else(|| {
                CommandParseError::from_meta(&meta, "Presence close requires presence_close")
            })?;
            Ok(ClientCommand::PresenceClose { meta, request })
        }
        HALLWAY_KNOCK_SETTLE => {
            let request = raw.hallway_knock_settle.clone().ok_or_else(|| {
                CommandParseError::from_meta(
                    &meta,
                    "knock settle command requires hallwayKnockSettle",
                )
            })?;
            if raw.base_version.is_some()
                || raw.mutations.is_some()
                || raw.version.is_some()
                || raw.sequence.is_some()
                || raw.facts.is_some()
                || raw.refresh.is_some()
                || raw.failure_reason.is_some()
                || raw.compaction_summary.is_some()
                || raw.routing_request.is_some()
                || raw.context_request.is_some()
                || raw.context_viewport_mode.is_some()
                || raw.lineage_request.is_some()
                || raw.lineage_lifecycle.is_some()
                || raw.conversation_request.is_some()
                || raw.trigger_request.is_some()
                || raw.recall_result.is_some()
            {
                return Err(CommandParseError::from_meta(
                    &meta,
                    "knock settle command carries fields for another command type",
                ));
            }
            Ok(ClientCommand::SettleHallwayKnock { meta, request })
        }
        RECALL_POLICY_SUBSCRIBE => {
            raw.no_command_payload(&meta)?;
            Ok(ClientCommand::Subscribe { meta })
        }
        RECALL_POLICY_RESYNC => {
            raw.no_command_payload(&meta)?;
            Ok(ClientCommand::Resync { meta })
        }
        RECALL_POLICY_SET_REQUESTED_MODE => {
            if raw.version.is_some()
                || raw.sequence.is_some()
                || raw.facts.is_some()
                || raw.refresh.is_some()
                || raw.failure_reason.is_some()
                || raw.compaction_summary.is_some()
            {
                return Err(CommandParseError::from_meta(
                    &meta,
                    "set command carries fields for another command type",
                ));
            }
            let base_version = raw.base_version.ok_or_else(|| {
                CommandParseError::from_meta(&meta, "set command requires base_version")
            })?;
            let mutations = raw.mutations.ok_or_else(|| {
                CommandParseError::from_meta(&meta, "set command requires mutations")
            })?;
            let [mutation]: [RawMutation; 1] = mutations.try_into().map_err(|_| {
                CommandParseError::from_meta(
                    &meta,
                    "set command requires exactly one requested_mode mutation",
                )
            })?;
            if mutation.mutation_type != RECALL_POLICY_FIELD_UPDATE
                || mutation.field != "requested_mode"
            {
                return Err(CommandParseError::from_meta(
                    &meta,
                    "set command may update only requested_mode",
                ));
            }
            let requested_mode = serde_json::from_value(mutation.value).map_err(|error| {
                CommandParseError::from_meta(&meta, format!("unknown requested_mode: {error}"))
            })?;
            Ok(ClientCommand::SetRequestedMode {
                meta,
                base_version,
                requested_mode,
            })
        }
        RECALL_POLICY_JUDGED_MODE => {
            if raw.base_version.is_some()
                || raw.mutations.is_some()
                || raw.version.is_some()
                || raw.sequence.is_some()
                || raw.facts.is_some()
                || raw.refresh.is_some()
                || raw.failure_reason.is_some()
                || raw.compaction_summary.is_some()
            {
                return Err(CommandParseError::from_meta(
                    &meta,
                    "judged_mode command carries fields for another command type",
                ));
            }
            let judged = raw.judged_mode.ok_or_else(|| {
                CommandParseError::from_meta(&meta, "judged_mode command requires judged_mode")
            })?;
            if judged.source != RECALL_POLICY_JUDGED_MODE_SOURCE {
                return Err(CommandParseError::from_meta(
                    &meta,
                    format!(
                        "judged_mode accepts only source {RECALL_POLICY_JUDGED_MODE_SOURCE}, not {}",
                        judged.source
                    ),
                ));
            }
            if judged.revision.trim().is_empty() {
                return Err(CommandParseError::from_meta(
                    &meta,
                    "judged_mode requires a nonblank revision",
                ));
            }
            if judged.mode == RecallResolvedMode::Quiet {
                return Err(CommandParseError::from_meta(
                    &meta,
                    "judged_mode may pick only conversation, work, or mixed",
                ));
            }
            Ok(ClientCommand::JudgedMode { meta, judged })
        }
        RECALL_POLICY_EVALUATE => {
            if raw.base_version.is_some()
                || raw.mutations.is_some()
                || raw.version.is_some()
                || raw.sequence.is_some()
                || raw.refresh.is_some()
                || raw.failure_reason.is_some()
                || raw.compaction_summary.is_some()
            {
                return Err(CommandParseError::from_meta(
                    &meta,
                    "evaluate command carries fields for another command type",
                ));
            }
            let facts = raw.facts.ok_or_else(|| {
                CommandParseError::from_meta(&meta, "evaluate command requires facts")
            })?;
            Ok(ClientCommand::Evaluate { meta, facts })
        }
        RECALL_POLICY_COMPLETE_REFRESH => {
            if raw.base_version.is_some()
                || raw.mutations.is_some()
                || raw.version.is_some()
                || raw.sequence.is_some()
                || raw.facts.is_some()
                || raw.failure_reason.is_some()
                || raw.compaction_summary.is_some()
            {
                return Err(CommandParseError::from_meta(
                    &meta,
                    "complete_refresh command carries fields for another command type",
                ));
            }
            let refresh = raw.refresh.ok_or_else(|| {
                CommandParseError::from_meta(&meta, "complete_refresh command requires refresh")
            })?;
            Ok(ClientCommand::CompleteRefresh { meta, refresh })
        }
        RECALL_POLICY_FAIL_REFRESH => {
            if raw.base_version.is_some()
                || raw.mutations.is_some()
                || raw.version.is_some()
                || raw.sequence.is_some()
                || raw.facts.is_some()
                || raw.refresh.is_some()
                || raw.compaction_summary.is_some()
            {
                return Err(CommandParseError::from_meta(
                    &meta,
                    "fail_refresh command carries fields for another command type",
                ));
            }
            let reason = raw
                .failure_reason
                .filter(|reason| !reason.trim().is_empty())
                .ok_or_else(|| {
                    CommandParseError::from_meta(
                        &meta,
                        "fail_refresh command requires a nonblank failure_reason",
                    )
                })?;
            Ok(ClientCommand::FailRefresh { meta, reason })
        }
        RECALL_POLICY_INVALIDATE_AFTER_COMPACTION => {
            if raw.base_version.is_some()
                || raw.mutations.is_some()
                || raw.version.is_some()
                || raw.sequence.is_some()
                || raw.facts.is_some()
                || raw.refresh.is_some()
                || raw.failure_reason.is_some()
            {
                return Err(CommandParseError::from_meta(
                    &meta,
                    "invalidate command carries fields for another command type",
                ));
            }
            Ok(ClientCommand::InvalidateAfterCompaction {
                meta,
                summary: raw.compaction_summary.unwrap_or_default(),
            })
        }
        RECALL_POLICY_ACKNOWLEDGE => {
            if raw.base_version.is_some()
                || raw.mutations.is_some()
                || raw.facts.is_some()
                || raw.refresh.is_some()
                || raw.failure_reason.is_some()
                || raw.compaction_summary.is_some()
            {
                return Err(CommandParseError::from_meta(
                    &meta,
                    "acknowledge command carries fields for another command type",
                ));
            }
            let version = raw.version.ok_or_else(|| {
                CommandParseError::from_meta(&meta, "acknowledge requires version")
            })?;
            let sequence = raw.sequence.ok_or_else(|| {
                CommandParseError::from_meta(&meta, "acknowledge requires sequence")
            })?;
            Ok(ClientCommand::Acknowledge {
                meta,
                version,
                sequence,
            })
        }
        CONTEXT_ANALYZE => {
            if raw.base_version.is_some()
                || raw.mutations.is_some()
                || raw.version.is_some()
                || raw.sequence.is_some()
                || raw.facts.is_some()
                || raw.refresh.is_some()
                || raw.failure_reason.is_some()
                || raw.compaction_summary.is_some()
                || raw.context_viewport_mode.is_some()
                || raw.recall_result.is_some()
            {
                return Err(CommandParseError::from_meta(
                    &meta,
                    "context analyze carries fields not allowed for its type",
                ));
            }
            let request = raw.context_request.ok_or_else(|| {
                CommandParseError::from_meta(&meta, "context analyze requires context_request")
            })?;
            request
                .validate(&meta.sender_room)
                .map_err(|error| CommandParseError::from_meta(&meta, error.to_string()))?;
            Ok(ClientCommand::AnalyzeContext { meta, request })
        }
        ROUTING_STATUS => {
            raw.no_command_payload(&meta)?;
            Ok(ClientCommand::RoutingStatus { meta })
        }
        CHAT_SUBSCRIBE => {
            raw.no_command_payload(&meta)?;
            if raw.chat_say.is_some() || raw.chat_turn.is_some() || raw.chat_draft.is_some() {
                return Err(CommandParseError::from_meta(
                    &meta,
                    "chat subscribe carries fields not allowed for its type",
                ));
            }
            Ok(ClientCommand::ChatSubscribe { meta })
        }
        CHAT_SAY => {
            let payload = raw
                .chat_say
                .ok_or_else(|| CommandParseError::from_meta(&meta, "chat say requires chat_say"))?;
            if payload.room.trim().is_empty()
                || payload.text.trim().is_empty()
                || payload.say_id.trim().is_empty()
            {
                return Err(CommandParseError::from_meta(
                    &meta,
                    "chat say requires a nonblank room, text, and say_id",
                ));
            }
            Ok(ClientCommand::ChatSay { meta, payload })
        }
        CHAT_TURN => {
            let payload = raw.chat_turn.ok_or_else(|| {
                CommandParseError::from_meta(&meta, "chat turn requires chat_turn")
            })?;
            if payload.room.trim().is_empty() || payload.turn_id.trim().is_empty() {
                return Err(CommandParseError::from_meta(
                    &meta,
                    "chat turn requires a nonblank room and turn_id",
                ));
            }
            Ok(ClientCommand::ChatTurn { meta, payload })
        }
        CHAT_DRAFT => {
            let payload = raw.chat_draft.ok_or_else(|| {
                CommandParseError::from_meta(&meta, "chat draft requires chat_draft")
            })?;
            if payload.room.trim().is_empty() || payload.turn_id.trim().is_empty() {
                return Err(CommandParseError::from_meta(
                    &meta,
                    "chat draft requires a nonblank room and turn_id",
                ));
            }
            Ok(ClientCommand::ChatDraft { meta, payload })
        }
        ROUTING_DISPATCH => {
            let request = raw.routing_request.ok_or_else(|| {
                CommandParseError::from_meta(&meta, "routing dispatch requires routing_request")
            })?;
            Ok(ClientCommand::RoutingDispatch { meta, request })
        }
        FAMILIAR_STATUS => Ok(ClientCommand::FamiliarStatus { meta }),
        SPELLBOOK_WRITE => {
            let request = raw.routing_request.ok_or_else(|| {
                CommandParseError::from_meta(&meta, "spellbook write requires routing_request")
            })?;
            Ok(ClientCommand::SpellbookWrite { meta, request })
        }
        LINEAGE_NORMALIZE => {
            let request = raw.lineage_request.ok_or_else(|| {
                CommandParseError::from_meta(&meta, "lineage normalize requires lineage_request")
            })?;
            Ok(ClientCommand::NormalizeLineage { meta, request })
        }
        LINEAGE_LIFECYCLE => {
            let lifecycle = raw.lineage_lifecycle.ok_or_else(|| {
                CommandParseError::from_meta(&meta, "lineage lifecycle requires lineage_lifecycle")
            })?;
            Ok(ClientCommand::SettleLineage { meta, lifecycle })
        }
        SHELL_CONVERSATION_LOG => {
            let request = raw.conversation_request.ok_or_else(|| {
                CommandParseError::from_meta(
                    &meta,
                    "conversation log requires conversation_request",
                )
            })?;
            if request.room_dir.trim().is_empty() {
                return Err(CommandParseError::from_meta(
                    &meta,
                    "conversation log requires room_dir",
                ));
            }
            Ok(ClientCommand::LogConversation { meta, request })
        }
        SHELL_LESSON_PLAN => {
            let request = raw.trigger_request.ok_or_else(|| {
                CommandParseError::from_meta(&meta, "lesson plan requires trigger_request")
            })?;
            Ok(ClientCommand::PlanTriggerLessons { meta, request })
        }
        SHELL_PROCESS_LESSONS => {
            let request = raw.trigger_request.ok_or_else(|| {
                CommandParseError::from_meta(&meta, "process lessons requires trigger_request")
            })?;
            Ok(ClientCommand::BraidTriggerLessons { meta, request })
        }
        CONTEXT_VIEWPORT => {
            if raw.context_request.is_some()
                || raw.base_version.is_some()
                || raw.mutations.is_some()
                || raw.version.is_some()
                || raw.sequence.is_some()
                || raw.facts.is_some()
                || raw.refresh.is_some()
                || raw.failure_reason.is_some()
                || raw.compaction_summary.is_some()
            {
                return Err(CommandParseError::from_meta(
                    &meta,
                    "context viewport carries fields not allowed for its type",
                ));
            }
            let result = raw.recall_result.ok_or_else(|| {
                CommandParseError::from_meta(&meta, "context viewport requires recall_result")
            })?;
            Ok(ClientCommand::ApplyRecallViewport {
                meta,
                result,
                mode: raw
                    .context_viewport_mode
                    .unwrap_or(crate::RecallViewportMode::Automatic),
            })
        }
        unknown => Err(CommandParseError::from_meta(
            &meta,
            format!("unknown command_or_event_type {unknown}"),
        )),
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct ContextAnalysisEvent {
    #[serde(flatten)]
    pub meta: EventMeta,
    pub analysis: ContextAnalysis,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct ContextViewportEvent {
    #[serde(flatten)]
    pub meta: EventMeta,
    pub result: crate::RecallViewportResult,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct HallwayInboxProjectionEvent {
    #[serde(flatten)]
    pub meta: EventMeta,
    pub changed: bool,
    pub inbox: HallwayInboxReceipt,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct HallwayKnockClaimedEvent {
    #[serde(flatten)]
    pub meta: EventMeta,
    pub result: hearth::hallway::HallwayKnockClaimReceipt,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct HallwayKnockSettledEvent {
    #[serde(flatten)]
    pub meta: EventMeta,
    pub result: hearth::hallway::HallwayKnockSettleReceipt,
}

/// One AKASHA recall answer. `result` is the substrate return serialized
/// verbatim: the Host reads, it never reshapes evidence.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct AkashaRecallResultEvent {
    #[serde(flatten)]
    pub meta: EventMeta,
    pub result: Value,
}

/// One AKASHA lesson answer, carrying the substrate result verbatim.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct AkashaLessonResultEvent {
    #[serde(flatten)]
    pub meta: EventMeta,
    pub result: Value,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct PresenceResultEvent {
    #[serde(flatten)]
    pub meta: EventMeta,
    pub result: PresenceResult,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct RoutingResultEvent {
    #[serde(flatten)]
    pub meta: EventMeta,
    pub result: Value,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct LineageResultEvent {
    #[serde(flatten)]
    pub meta: EventMeta,
    /// Whether the quest this event answers has reached a terminal state. The
    /// adapter releases its join bookkeeping on this, never on its own reading
    /// of a status string.
    pub settled: bool,
    pub memories: Vec<QuestMemory>,
}

/// Bounded result of one OMP-shell decision: conversation capture, a lesson
/// plan, or a process-lesson braid.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct ShellResultEvent {
    #[serde(flatten)]
    pub meta: EventMeta,
    pub result: Value,
}

/// One chat frame: the whole ring for a snapshot, the new lines for a delta.
/// Drafts ride beside the lines: every open spirit draft on a snapshot, the
/// changed one on a delta.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct ChatEvent {
    #[serde(flatten)]
    pub meta: EventMeta,
    pub room: String,
    pub messages: Vec<ChatMessage>,
    #[serde(default)]
    pub drafts: Vec<ChatDraft>,
}
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct EventMeta {
    pub schema_version: u8,
    pub event_id: String,
    pub house_id: String,
    pub sender_room: String,
    pub sender_spirit: String,
    pub sender_session: String,
    pub recipient: String,
    pub command_or_event_type: String,
    pub correlation_id: String,
    pub causation_id: String,
    pub reply_target: String,
    pub idempotency_key: String,
    pub source_record_refs: Vec<SourceRecordRef>,
    pub scope: String,
    pub visibility: String,
    pub authority_class: String,
    pub created_at: String,
    pub projection_id: String,
    pub sequence: u64,
    pub state_hash: String,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct SnapshotEvent {
    #[serde(flatten)]
    pub meta: EventMeta,
    pub snapshot_id: String,
    pub version: u64,
    pub state: RecallPolicyState,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct RecallPolicyMutation {
    mutation_type: RecallPolicyMutationType,
    field: RecallPolicyField,
    value: Value,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
enum RecallPolicyMutationType {
    FieldUpdate,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
enum RecallPolicyField {
    RequestedMode,
    ResolvedMode,
    ActiveProject,
    ResolutionReason,
    LastRefreshReason,
    LastRefreshAt,
    WorkingSetEntries,
    RecoveryPending,
    RecoveryTerms,
    Degraded,
    UpdatedAt,
}

impl RecallPolicyMutation {
    pub fn between(previous: &RecallPolicyState, next: &RecallPolicyState) -> Vec<Self> {
        let mut mutations = Vec::with_capacity(4);
        macro_rules! changed {
            ($field:ident, $name:ident) => {
                if previous.$field != next.$field {
                    mutations.push(Self {
                        mutation_type: RecallPolicyMutationType::FieldUpdate,
                        field: RecallPolicyField::$name,
                        value: serde_json::to_value(&next.$field)
                            .expect("Recall Policy fields are JSON serializable"),
                    });
                }
            };
        }
        changed!(requested_mode, RequestedMode);
        changed!(resolved_mode, ResolvedMode);
        changed!(active_project, ActiveProject);
        changed!(resolution_reason, ResolutionReason);
        changed!(last_refresh_reason, LastRefreshReason);
        changed!(last_refresh_at, LastRefreshAt);
        changed!(working_set_entries, WorkingSetEntries);
        if previous.recovery_state.is_pending() != next.recovery_state.is_pending() {
            mutations.push(Self {
                mutation_type: RecallPolicyMutationType::FieldUpdate,
                field: RecallPolicyField::RecoveryPending,
                value: Value::Bool(next.recovery_state.is_pending()),
            });
        }
        if previous.recovery_state.terms() != next.recovery_state.terms() {
            mutations.push(Self {
                mutation_type: RecallPolicyMutationType::FieldUpdate,
                field: RecallPolicyField::RecoveryTerms,
                value: serde_json::to_value(next.recovery_state.terms())
                    .expect("Recall recovery terms are JSON serializable"),
            });
        }
        changed!(degraded, Degraded);
        changed!(updated_at, UpdatedAt);
        mutations
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct DeltaEvent {
    #[serde(flatten)]
    pub meta: EventMeta,
    pub delta_id: String,
    pub base_version: u64,
    pub next_version: u64,
    pub source_event_ids: Vec<String>,
    pub mutations: Vec<RecallPolicyMutation>,
    pub coalesce_key: String,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(from = "CommandOutcomeWire")]
pub struct CommandOutcomeEvent {
    #[serde(flatten)]
    pub meta: EventMeta,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failure: Option<crate::Failure>,
    #[serde(default)]
    pub version: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state: Option<RecallPolicyState>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decision: Option<RecallPolicyDecision>,
}

// Receipts saved before slice A1 (`recall-policy-receipts.json`) carry only a
// `reason` string, and an idempotent replay sends them again. They load as a
// `legacy_refusal`, so a replayed refusal stays a refusal.
#[derive(Deserialize)]
struct CommandOutcomeWire {
    #[serde(flatten)]
    meta: EventMeta,
    #[serde(default)]
    failure: Option<crate::Failure>,
    #[serde(default)]
    reason: Option<String>,
    #[serde(default)]
    version: u64,
    #[serde(default)]
    state: Option<RecallPolicyState>,
    #[serde(default)]
    decision: Option<RecallPolicyDecision>,
}

impl From<CommandOutcomeWire> for CommandOutcomeEvent {
    fn from(wire: CommandOutcomeWire) -> Self {
        let failure = wire.failure.or_else(|| {
            wire.reason.map(|reason| crate::Failure {
                class: crate::FailureClass::Internal,
                code: "legacy_refusal".into(),
                message: reason,
                hops: Vec::new(),
                details: None,
            })
        });
        Self {
            meta: wire.meta,
            failure,
            version: wire.version,
            state: wire.state,
            decision: wire.decision,
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PaperBoatReceiptStatus {
    Pending,
    Delivered,
    Degraded,
    Refused,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct PaperBoatReceiptState {
    pub status: PaperBoatReceiptStatus,
    pub receipt: Option<BoatReceiptProjection>,
    pub diagnostic: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct PaperBoatReceiptEvent {
    #[serde(flatten)]
    pub meta: EventMeta,
    pub snapshot_id: String,
    pub state: PaperBoatReceiptState,
}

#[cfg(test)]
mod receipt_tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn recall_policy_state_reads_legacy_snake_case_receipts_but_writes_camel_case() {
        let legacy = json!({
            "requested_mode": "auto",
            "resolved_mode": "conversation",
            "active_project": null,
            "resolution_reason": "explicit-lookup",
            "last_refresh_reason": "empty-working-set",
            "last_refresh_at": "2026-08-12T22:44:47.061Z",
            "working_set_entries": 0,
            "recovery_pending": false,
            "recovery_terms": [],
            "degraded": null,
            "updated_at": "2026-08-12T22:44:49.981Z"
        });
        let state: RecallPolicyState = serde_json::from_value(legacy).unwrap();
        assert_eq!(state.recovery_state, RecoveryState::Idle);
        let current = serde_json::to_value(state).unwrap();
        assert_eq!(current["requestedMode"], "auto");
        assert!(current.get("requested_mode").is_none());
    }

    #[test]
    fn recall_policy_decision_reads_legacy_snake_case_but_writes_camel_case() {
        let legacy = json!({
            "should_recall": true,
            "clear_working_set": false,
            "query": "exact evidence",
            "query_terms": ["exact", "evidence"],
            "refresh_reason": "explicit-lookup",
            "intent": "work",
            "resolved_mode": "conversation"
        });
        let decision: RecallPolicyDecision = serde_json::from_value(legacy).unwrap();
        assert_eq!(decision.action, RecallAction::Refresh);
        let current = serde_json::to_value(decision).unwrap();
        assert_eq!(current["shouldRecall"], true);
        assert_eq!(current["resolvedMode"], "conversation");
        assert!(current.get("should_recall").is_none());
    }

    #[test]
    fn every_requested_mode_keeps_its_wire_name_through_the_set_command() {
        for (mode, wire) in [
            (RecallRequestedMode::Auto, "auto"),
            (RecallRequestedMode::Conversation, "conversation"),
            (RecallRequestedMode::Work, "work"),
            (RecallRequestedMode::Mixed, "mixed"),
            (RecallRequestedMode::Quiet, "quiet"),
        ] {
            assert_eq!(serde_json::to_value(mode).unwrap(), wire);
            assert_eq!(mode.as_str(), wire);

            let command = json!({
                "schema_version": 1,
                "message_id": format!("set-{wire}"),
                "house_id": "",
                "sender_room": "",
                "sender_spirit": "",
                "sender_session": "",
                "recipient": "",
                "command_or_event_type": RECALL_POLICY_SET_REQUESTED_MODE,
                "correlation_id": format!("set-{wire}"),
                "causation_id": "",
                "reply_target": "",
                "idempotency_key": format!("set-{wire}"),
                "source_record_refs": [],
                "scope": "",
                "visibility": "",
                "authority_class": "",
                "created_at": "2026-11-21T18:00:00Z",
                "expires_at": "2026-11-21T18:01:00Z",
                "max_hops": 1,
                "projection_id": RECALL_POLICY_PROJECTION_ID,
                "base_version": 1,
                "mutations": [{
                    "mutation_type": RECALL_POLICY_FIELD_UPDATE,
                    "field": "requested_mode",
                    "value": wire
                }]
            });
            let parsed = parse_client_command(command);

            assert!(
                matches!(
                    parsed,
                    Ok(ClientCommand::SetRequestedMode { requested_mode, .. }) if requested_mode == mode
                ),
                "{wire} must parse as its requested mode"
            );
        }
    }

    #[test]
    fn a_stored_policy_state_reads_each_requested_mode() {
        for wire in ["auto", "conversation", "work", "mixed", "quiet"] {
            let stored = json!({
                "requestedMode": wire,
                "resolvedMode": "conversation",
                "activeProject": null,
                "resolutionReason": "default",
                "lastRefreshReason": null,
                "lastRefreshAt": null,
                "workingSetEntries": 0,
                "recoveryPending": false,
                "recoveryTerms": [],
                "degraded": null,
                "updatedAt": null
            });
            let state: RecallPolicyState = serde_json::from_value(stored).unwrap();

            assert_eq!(state.requested_mode.as_str(), wire);
            assert_eq!(serde_json::to_value(state).unwrap()["requestedMode"], wire);
        }
    }

    #[test]
    fn paper_boat_subscription_uses_its_own_projection() {
        let command = json!({
            "schema_version": 1,
            "message_id": "message-1",
            "house_id": "",
            "sender_room": "",
            "sender_spirit": "",
            "sender_session": "",
            "recipient": "",
            "command_or_event_type": PAPER_BOAT_RECEIPT_SUBSCRIBE,
            "correlation_id": "message-1",
            "causation_id": "",
            "reply_target": "",
            "idempotency_key": "receipt-subscribe-1",
            "source_record_refs": [],
            "scope": "",
            "visibility": "",
            "authority_class": "",
            "created_at": "2026-08-10T09:30:00Z",
            "expires_at": "2026-08-10T09:31:00Z",
            "max_hops": 1,
            "projection_id": PAPER_BOAT_RECEIPT_PROJECTION_ID
        });
        assert!(matches!(
            parse_client_command(command),
            Ok(ClientCommand::PaperBoatReceiptSubscribe { .. })
        ));
    }
    #[test]
    fn hallway_inbox_projection_uses_host_owned_projection() {
        let command = json!({
            "schema_version": 1,
            "message_id": "hallway-1",
            "house_id": "solarisael",
            "sender_room": "tuner",
            "sender_spirit": "Tuner",
            "sender_session": "session-1",
            "recipient": "house-host",
            "command_or_event_type": HALLWAY_INBOX_PROJECT,
            "correlation_id": "hallway-1",
            "causation_id": "",
            "reply_target": "session-1",
            "idempotency_key": "hallway-1",
            "source_record_refs": [],
            "scope": "room:tuner:recall_policy",
            "visibility": "operator",
            "authority_class": "room_state",
            "created_at": "2026-08-18T18:00:00Z",
            "expires_at": "2026-08-18T18:01:00Z",
            "max_hops": 1,
            "projection_id": HALLWAY_PROJECTION_ID
        });
        assert!(matches!(
            parse_client_command(command),
            Ok(ClientCommand::ProjectHallwayInbox { .. })
        ));
    }

    #[test]
    fn hallway_knock_claim_and_settle_keep_the_hallway_projection() {
        let envelope = |kind: &str, message_id: &str| {
            json!({
                "schema_version": 1,
                "message_id": message_id,
                "house_id": "solarisael",
                "sender_room": "kodo",
                "sender_spirit": "Kodo",
                "sender_session": "session-knock",
                "recipient": "house-host",
                "command_or_event_type": kind,
                "correlation_id": message_id,
                "causation_id": "",
                "reply_target": "session-knock",
                "idempotency_key": message_id,
                "source_record_refs": [],
                "scope": "room:kodo:recall_policy",
                "visibility": "operator",
                "authority_class": "room_state",
                "created_at": "2026-08-18T18:00:00Z",
                "expires_at": "2026-08-18T18:01:00Z",
                "max_hops": 1,
                "projection_id": HALLWAY_PROJECTION_ID
            })
        };
        assert!(matches!(
            parse_client_command(envelope(HALLWAY_KNOCK_CLAIM, "knock-claim")),
            Ok(ClientCommand::ClaimHallwayKnock { .. })
        ));

        let mut settle = envelope(HALLWAY_KNOCK_SETTLE, "knock-settle");
        settle["hallway_knock_settle"] = json!({
            "knockId": "5af35bb5-e9a1-4e58-849b-b78b6614bc15",
            "outcome": "completed",
            "reason": null
        });
        assert!(matches!(
            parse_client_command(settle),
            Ok(ClientCommand::SettleHallwayKnock { .. })
        ));
    }

    #[test]
    fn chat_commands_keep_their_projection_and_typed_payloads() {
        let mut subscribe = akasha_envelope(CHAT_SUBSCRIBE, "chat-subscribe");
        subscribe["projection_id"] = json!(CHAT_PROJECTION_ID);
        assert!(matches!(
            parse_client_command(subscribe.clone()),
            Ok(ClientCommand::ChatSubscribe { .. })
        ));
        subscribe["chat_say"] = json!({ "room": "kodo", "text": "hi", "sayId": "say-1" });
        assert!(parse_client_command(subscribe).is_err());

        let mut say = akasha_envelope(CHAT_SAY, "chat-say");
        say["projection_id"] = json!(CHAT_PROJECTION_ID);
        say["chat_say"] = json!({ "room": "kodo", "text": "hello dragon", "sayId": "say-2" });
        let Ok(ClientCommand::ChatSay { meta, payload }) = parse_client_command(say) else {
            panic!("a complete chat say parses");
        };
        assert_eq!(meta.projection_id, CHAT_PROJECTION_ID);
        assert_eq!(payload.text, "hello dragon");

        let mut blank = akasha_envelope(CHAT_SAY, "chat-say-blank");
        blank["projection_id"] = json!(CHAT_PROJECTION_ID);
        blank["chat_say"] = json!({ "room": "kodo", "text": "   ", "sayId": "say-3" });
        assert!(parse_client_command(blank).is_err());

        let mut foreign = akasha_envelope(CHAT_SAY, "chat-say-foreign");
        foreign["chat_say"] = json!({ "room": "kodo", "text": "hi", "sayId": "say-4" });
        assert!(
            parse_client_command(foreign).is_err(),
            "a chat say under the akasha projection is foreign"
        );

        let mut turn = akasha_envelope(CHAT_TURN, "chat-turn");
        turn["projection_id"] = json!(CHAT_PROJECTION_ID);
        turn["chat_turn"] = json!({
            "room": "kodo",
            "turnId": "turn-1",
            "authorName": "Kodo",
            "text": "thump thump"
        });
        assert!(matches!(
            parse_client_command(turn),
            Ok(ClientCommand::ChatTurn { .. })
        ));
    }

    fn akasha_envelope(kind: &str, message_id: &str) -> serde_json::Value {
        json!({
            "schema_version": 1,
            "message_id": message_id,
            "house_id": "solarisael",
            "sender_room": "kodo",
            "sender_spirit": "Kodo",
            "sender_session": "session-akasha",
            "recipient": "house-host",
            "command_or_event_type": kind,
            "correlation_id": message_id,
            "causation_id": "",
            "reply_target": "session-akasha",
            "idempotency_key": message_id,
            "source_record_refs": [],
            "scope": "room:kodo:akasha",
            "visibility": "operator",
            "authority_class": "room_state",
            "created_at": "2026-08-20T18:00:00Z",
            "expires_at": "2026-08-20T18:01:00Z",
            "max_hops": 1,
            "projection_id": AKASHA_PROJECTION_ID
        })
    }

    #[test]
    fn akasha_recall_query_parses_a_trimmed_bounded_query() {
        let mut command = akasha_envelope(AKASHA_RECALL_QUERY, "recall-1");
        command["akasha_recall_query"] = json!({ "query": "  paper boat  " });
        let Ok(ClientCommand::AkashaRecallQuery { meta, payload }) = parse_client_command(command)
        else {
            panic!("bounded recall query parses");
        };
        assert_eq!(payload.query, "paper boat");
        assert_eq!(meta.sender_room, "kodo");
        assert_eq!(meta.projection_id, AKASHA_PROJECTION_ID);
    }

    #[test]
    fn akasha_recall_query_refuses_blank_and_oversize_queries() {
        let oversize = "x".repeat(513);
        for query in ["   ", oversize.as_str()] {
            let mut command = akasha_envelope(AKASHA_RECALL_QUERY, "recall-refused");
            command["akasha_recall_query"] = json!({ "query": query });
            let error = parse_client_command(command).expect_err("query bound is enforced");
            assert!(
                error.reason.contains("recall query must be 1 through 512"),
                "unexpected refusal: {}",
                error.reason
            );
        }
    }

    #[test]
    fn akasha_query_refuses_a_foreign_projection() {
        let mut command = akasha_envelope(AKASHA_RECALL_QUERY, "recall-foreign");
        command["projection_id"] = json!(RECALL_POLICY_PROJECTION_ID);
        command["akasha_recall_query"] = json!({ "query": "paper boat" });
        let error = parse_client_command(command).expect_err("foreign projection is refused");
        assert_eq!(error.reason, "foreign projection_id recall_policy");
    }

    #[test]
    fn akasha_lesson_query_preserves_limit_and_refuses_zero() {
        let mut command = akasha_envelope(AKASHA_LESSON_QUERY, "lesson-1");
        command["akasha_lesson_query"] = json!({
            "type": "coding",
            "shape": "  process  ",
            "languageKeys": [" rust "],
            "query": " host command ",
            "limit": 75
        });
        let Ok(ClientCommand::AkashaLessonQuery { payload, .. }) = parse_client_command(command)
        else {
            panic!("lesson query parses");
        };
        assert_eq!(payload.family, AkashaLessonFamily::Coding);
        assert_eq!(payload.shape.as_deref(), Some("process"));
        assert_eq!(payload.language_keys, vec!["rust".to_owned()]);
        assert_eq!(payload.query.as_deref(), Some("host command"));
        assert_eq!(payload.limit, Some(75));

        let mut zero = akasha_envelope(AKASHA_LESSON_QUERY, "lesson-zero");
        zero["akasha_lesson_query"] = json!({ "type": "coding", "limit": 0 });
        assert!(parse_client_command(zero).is_err());
        for invalid in [
            json!({"type": "coding", "limit": -1}),
            json!({"type": "coding", "limit": 1.5}),
            json!({"type": "coding", "limit": 4294967296_u64}),
        ] {
            let mut command = akasha_envelope(AKASHA_LESSON_QUERY, "lesson-invalid-limit");
            command["akasha_lesson_query"] = invalid;
            assert!(parse_client_command(command).is_err());
        }

        let mut default = akasha_envelope(AKASHA_LESSON_QUERY, "lesson-default");
        default["akasha_lesson_query"] = json!({ "type": "writing" });
        let Ok(ClientCommand::AkashaLessonQuery { payload, .. }) = parse_client_command(default)
        else {
            panic!("omitted limit parses");
        };
        assert_eq!(payload.limit, None);
        assert!(payload.shape.is_none());
    }
    #[test]
    fn akasha_lesson_query_refuses_blank_filters_and_a_foreign_payload() {
        let mut blank = akasha_envelope(AKASHA_LESSON_QUERY, "lesson-blank");
        blank["akasha_lesson_query"] = json!({ "type": "coding", "shape": "  " });
        let error = parse_client_command(blank).expect_err("blank filters are refused");
        assert!(
            error.reason.contains("shape must be omitted"),
            "unexpected refusal: {}",
            error.reason
        );

        let mut crossed = akasha_envelope(AKASHA_RECALL_QUERY, "lesson-crossed");
        crossed["akasha_recall_query"] = json!({ "query": "paper boat" });
        crossed["akasha_lesson_query"] = json!({ "type": "coding" });
        let error =
            parse_client_command(crossed).expect_err("a lesson payload is not a recall payload");
        assert_eq!(
            error.reason,
            "akasha lesson query payload belongs only to its command"
        );
    }

    #[test]
    fn presence_open_parses_one_typed_payload_and_refuses_crossed_operations() {
        let mut command = akasha_envelope(PRESENCE_OPEN, "presence-open");
        command["projection_id"] = json!(PRESENCE_PROJECTION_ID);
        command["presence_open"] = json!({
            "binding": {
                "room": "kintsu",
                "spirit": "Kintsu",
                "operator": "Sol",
                "session": "session-1"
            },
            "identity": [{
                "id": "identity:kintsu",
                "authority": {
                    "kind": "identity",
                    "source": "active_spirit.md",
                    "sha256": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"
                },
                "role": "identity",
                "body": "Kintsu meets Sol directly.",
                "salience": 1000
            }],
            "relationship": [],
            "continuity": [],
            "anamnesis": [],
            "previousBoat": null,
            "uncertainties": []
        });
        assert!(matches!(
            parse_client_command(command.clone()),
            Ok(ClientCommand::PresenceOpen { .. })
        ));

        let mut compile = akasha_envelope(PRESENCE_COMPILE, "presence-compile");
        compile["projection_id"] = json!(PRESENCE_PROJECTION_ID);
        compile["presence_compile"] = json!({
            "frameId": "frame",
            "turnId": "turn",
            "userText": "hello",
            "recalled": [],
            "lessons": [],
            "directives": [],
            "frameVersion": 1
        });
        assert!(matches!(
            parse_client_command(compile),
            Ok(ClientCommand::PresenceCompile { .. })
        ));

        let mut settle = akasha_envelope(PRESENCE_SETTLE, "presence-settle");
        settle["projection_id"] = json!(PRESENCE_PROJECTION_ID);
        settle["presence_settle"] = json!({
            "contractId": "contract",
            "attempt": 1,
            "evaluatedDirectives": [],
            "violations": [],
            "decision": "accept",
            "responseDigest": "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb"
        });
        assert!(matches!(
            parse_client_command(settle),
            Ok(ClientCommand::PresenceSettle { .. })
        ));

        let mut close = akasha_envelope(PRESENCE_CLOSE, "presence-close");
        close["projection_id"] = json!(PRESENCE_PROJECTION_ID);
        close["presence_close"] = json!({
            "frameId": "",
            "body": "letter",
            "frameVersion": 1
        });
        assert!(matches!(
            parse_client_command(close),
            Ok(ClientCommand::PresenceClose { .. })
        ));

        command["presence_compile"] = json!({
            "frameId": "frame",
            "turnId": "turn",
            "userText": "hello",
            "recalled": [],
            "lessons": [],
            "directives": [],
            "frameVersion": 1
        });
        let error = parse_client_command(command).expect_err("crossed Presence payloads refuse");
        assert_eq!(
            error.reason,
            "Presence command carries more than one operation payload"
        );
    }

    #[test]
    fn context_appendix_and_turn_message_match_wire_contract() {
        let appendix = SystemPromptAppendix {
            text: "## Room identity\n- Room: kodo".into(),
            hash: "a".repeat(64),
            mode: RecallResolvedMode::Conversation,
        };
        let appendix_json = serde_json::to_value(&appendix).unwrap();
        assert_eq!(
            appendix_json,
            json!({
                "text": "## Room identity\n- Room: kodo",
                "hash": "a".repeat(64),
                "mode": "conversation",
            })
        );
        assert_eq!(
            serde_json::from_value::<SystemPromptAppendix>(appendix_json).unwrap(),
            appendix
        );
        assert!(
            serde_json::from_value::<SystemPromptAppendix>(json!({
                "text": "x",
                "hash": "y",
                "mode": "work",
                "extra": true
            }))
            .is_err()
        );

        let message = TurnMessage {
            text: "## Recalled notes\n- **Note**: body".into(),
            hash: "b".repeat(64),
            custom_type: TURN_CONTEXT_CUSTOM_TYPE.into(),
        };
        let message_json = serde_json::to_value(&message).unwrap();
        assert_eq!(
            message_json,
            json!({
                "text": "## Recalled notes\n- **Note**: body",
                "hash": "b".repeat(64),
                "customType": "athanor-turn-context",
            })
        );
        assert_eq!(
            serde_json::from_value::<TurnMessage>(message_json).unwrap(),
            message
        );
        assert!(
            serde_json::from_value::<TurnMessage>(json!({
                "text": "x",
                "hash": "y",
                "customType": "athanor-turn-context",
                "extra": 1
            }))
            .is_err()
        );
    }
}

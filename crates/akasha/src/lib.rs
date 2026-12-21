mod anamnesis;
pub mod backup;
mod bm25f;
mod canon;
mod canon_scope;
mod cluster;
mod config;
mod docket;
mod entity;
mod giga;
mod giga_worker;
mod hallway;
mod health;
pub mod insula;
pub mod insula_writer;
mod lesson;
pub mod migrations;
pub mod native;
pub mod operator_card;
pub mod operator_registry;
pub mod orihon_folder;
pub mod orihon_navigator;
mod paper_boat;
mod presence;
mod recall;
mod remember;
mod restart;
pub mod room_marker;
pub mod settings;
pub mod spells;
pub mod spirit_texts;
pub mod spirits;
pub mod state;
mod timeline;
mod typesafe;
pub mod worker_lifecycle;

pub use anamnesis::{anamnesis, anamnesis_write};
pub use backup::{backup, restore};
pub use canon::{canon_read, canon_write};
pub use cluster::{
    ClusterGroup, ClusterMembers, ClusterStaleness, cluster_is_stale, cluster_maintenance,
    cluster_staleness, spherical_kmeans,
};
pub use config::{AppError, Config, EmbeddingMode, POOL_ACQUIRE_TIMEOUT};
pub use docket::{
    AcceptanceSummary, QuestBoardItem, QuestBoardParams, QuestBoardResult, QuestChargebookParams,
    QuestChargebookResult, QuestChargebookRow, QuestChargebookTotals, QuestClaimParams,
    QuestClaimResult, QuestClockDueItem, QuestClockParams, QuestClockResult, QuestEvidenceEvent,
    QuestEvidenceItem, QuestEvidenceParams, QuestEvidenceReceipt, QuestEvidenceResult,
    QuestPostAction, QuestPostParams, QuestPostResult, QuestReportAction, QuestReportParams,
    QuestReportResult, quest_board, quest_chargebook, quest_claim, quest_clock, quest_evidence,
    quest_post, quest_report, require_docket_capability,
};
pub use entity::{EntityMatch, EntityResolveParams, EntityResolveResult, entity_resolve};
pub use giga::{
    giga_candidate_list, giga_candidate_store, giga_conversation_ingest, giga_event_claim,
    giga_event_deadline_settle, giga_event_finish, giga_event_ingest, giga_event_replay,
    giga_health, giga_promote, giga_queue_maintenance, giga_review, giga_tool_promote,
    giga_tool_review, giga_turn_release,
};
pub use giga_worker::{
    GigaClassifierConfig, GigaEnablement, GigaWorkerHandle, giga_process, spawn_giga_worker,
    spawn_room_giga_worker,
};
pub use hallway::{
    hallway_create, hallway_inbox, hallway_join, hallway_knock, hallway_knock_claim,
    hallway_knock_policy, hallway_knock_settle, hallway_messages, hallway_post, hallway_read,
};
pub use health::{
    SubstrateHealthOptions, SubstrateHealthResult, substrate_health, substrate_health_with_config,
};
pub use insula::{
    INSULA_MAX_BATCH_EVENTS, INSULA_MAX_RETENTION_ROWS, INSULA_MAX_SPAN_ROWS,
    INSULA_MAX_TRACE_ROWS, INSULA_MAX_UNVERIFIED_EXIT_ROWS, INSULA_MAX_VITALS_ROWS,
    INSULA_QUERY_VERSION, INSULA_SCHEMA_VERSION, IdempotencyScope, IngestBatch, IngestConflict,
    IngestConflictKind, IngestReceipt, InsulaError, ObservationEvent, ObservationPhase,
    OutcomeClass, RetentionReadResult, RetentionReceipt, RetentionReceiptRow, RetentionStatus,
    SpanRow, SpanWindow, SpansQuery, SpansResult, TRANSITION_RETENTION_DAYS, TraceResult, TraceRow,
    TraceScope, TransitionRow, TrustedBinding, UnverifiedExitResult, UnverifiedExitRow,
    VitalsQuery, VitalsResult, VitalsRow, derive_idempotency_key_v1, derive_semantic_hash_v1,
    ingest_batch, ingest_transitions, query_retention, query_spans, query_trace,
    query_unverified_exit, query_vitals, run_retention, run_transition_retention,
    validate_trusted_binding,
};
pub use insula_writer::{
    EmitterSpan, end_span, flush_insula_emitter, init_insula_emitter, record_point,
    record_transitions, start_span, system_binding,
};
pub use lesson::{
    DesignDocument, DesignDocumentFilters, DesignDocumentQueryParams, DesignDocumentQueryResult,
    DesignDocumentTaxonomy, DesignDocumentWriteParams, DesignDocumentWriteReceipt,
    LessonContextFilters, LessonContextMatch, LessonContextParams, LessonContextRecord,
    LessonContextResult, LessonDeleteParams, LessonFamily, LessonFilters, LessonMutationKind,
    LessonMutationReceipt, LessonQueryParams, LessonQueryResult, LessonRecord, LessonTaxonomy,
    LessonTriggerFired, LessonTriggerMatchParams, LessonTriggerMatchResult,
    LessonTriggerRecordParams, LessonTriggerRecordResult, LessonTriggerSurface, LessonUpdateParams,
    design_document_query, design_document_write, lesson_context, lesson_delete,
    lesson_delivery_rows, lesson_query, lesson_trigger_match, lesson_trigger_record, lesson_update,
};
pub use paper_boat::{paper_boat_sleep, paper_boat_wake};
pub use presence::{
    PresenceSessionRow, presence_session_close, presence_session_load, presence_session_open,
    presence_session_write_ledger,
};
pub use recall::{RecallResult, recall, refresh_semantic_vocabulary};
#[doc(hidden)]
pub use recall::explain_content_lane_for_test;
pub use remember::{
    MemoryAmendParams, MemoryAmendReceipt, MemoryThreadJoinParams, MemoryThreadJoinReceipt,
    MemoryThreadLeaveParams, MemoryThreadLeaveReceipt, memory_amend, memory_thread_join,
    memory_thread_leave, remember,
};
pub use restart::{
    CLAIMANT_LOST_REASON, EXIT_UNCLAIMED_REASON, EXITING_DEADLINE_SECS, RELAUNCH_ATTEMPT_LIMIT,
    RELAUNCHING_DEADLINE_SECS, REQUESTED_TTL_SECS, RestartPreflightDoor,
    STORM_MAX_EXITING_PER_WINDOW, STORM_WINDOW_SECS, restart_claim, restart_preflight,
    restart_request, restart_status, restart_transition, restart_verify,
};
pub use settings::RoomSettings;
pub use timeline::{
    LessonTimelineItem, LessonTimelineParams, LessonTimelineResult, MemoryReadParams,
    MemoryReadResult, MemoryReader, MemoryRecord, MemoryTimelineItem, MemoryTimelineParams,
    MemoryTimelineResult, lesson_timeline, memory_read, memory_timeline,
};
pub use typesafe::{
    TYPESAFE_ENDPOINT, TYPESAFE_MAX_PACKET_BYTES, TYPESAFE_MAX_RESPONSE_BYTES, TYPESAFE_MODEL,
    jev_giga_policy, jev_giga_policy_from_marker, request_provider,
};

mod assembly;
mod cache;
mod delivery;
mod identity;
mod lessons;
mod materials;
mod observations;
mod orihon;
mod recall;
mod render;
mod telemetry;

use super::*;
use crate::judgment::{JudgmentRequest, RecallGrantKind};
use cache::{Block, BlockKind, LegacyMemo, SavedSession};
pub(super) use cache::{ContextSession, ContextSessions};
use protocol::organ::{OrganOperation, OrganRequest, OrganTargetScope};
use serde::{Deserialize, Serialize};

// The adapter holds the same value in `AUTOMATIC_CONTEXT_IO_TIMEOUT_MS`
// (adapters/omp/house-proof/constants.ts). Change both together.
const CONTEXT_BUDGET_MS: u64 = 20_000;
const COMMIT_RESERVE_MS: u64 = 500;

#[derive(Default)]
struct AssemblyWarnings {
    first_class: Option<&'static str>,
    messages: Vec<String>,
}

impl AssemblyWarnings {
    fn push(&mut self, class: &'static str, message: String) {
        self.first_class.get_or_insert(class);
        self.messages.push(message);
    }
}

struct AssemblyLifetime {
    span: Option<EmitterSpan>,
}

impl Drop for AssemblyLifetime {
    fn drop(&mut self) {
        end_span(
            self.span.take(),
            OutcomeClass::Cancelled,
            Some("automatic_context_cancelled"),
        );
    }
}

fn default_deliver_turn_message() -> bool {
    true
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct ContextPrepareRequest {
    turn_id: String,
    #[serde(skip)]
    operation_id: String,
    prompt: String,
    native_user: bool,
    visible_turn_ids: Vec<String>,
    history: Vec<HistoryTurn>,
    existing_block_kinds: Vec<BlockKind>,
    context_characters: u64,
    context_window_tokens: Option<u64>,
    compaction_threshold_tokens: Option<u64>,
    user_turn_ordinal: u64,
    fresh_conversation: bool,
    active_project: Option<String>,
    tool_evidence_revision: u64,
    tool_evidence_epoch: String,
    capabilities: Capabilities,
    plan_token: String,
    credential: Option<String>,
    legacy_memo: Option<LegacyMemo>,
    legacy_rejection: Option<LegacyRejection>,
    recall_telemetry_override: Option<String>,
    prior_presence: Option<PriorPresence>,
    previous_request: Option<observations::PreviousRequest>,
    #[serde(default = "default_deliver_turn_message")]
    deliver_turn_message: bool,
}

#[derive(Clone, Copy, Deserialize, Serialize)]
#[serde(rename_all = "kebab-case")]
enum LegacyRejection {
    UnpairedSurrogate,
}

#[derive(Clone, Copy, Deserialize, Serialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Capabilities {
    automatic_recall: bool,
    top_level: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct PriorPresence {
    frame_id: String,
    frame_rendered: String,
    #[serde(default)]
    frame_version: Option<u32>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct HistoryTurn {
    kind: HistoryKind,
    text: String,
    turn_id: Option<String>,
}

#[derive(Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
enum HistoryKind {
    User,
    Assistant,
    Generated,
}

pub(super) async fn session(
    state: &AppState,
    session: &str,
) -> tokio::sync::OwnedMutexGuard<ContextSession> {
    let handle = state.context_sessions.lock().await.get(session);
    handle.lock_owned().await
}

pub(super) fn invalidate(
    state: &AppState,
    session: &str,
    context: &mut ContextSession,
) -> Result<(), String> {
    if context.saved.is_none() && !cache::file(state, session).exists() {
        // An empty native file here would prevent later legacy adoption.
        return Ok(());
    }
    let mut saved = match context.saved.take() {
        Some(saved) => saved,
        None => cache::load(state, session, None, &[])?,
    };
    cache::retire_recall(&mut saved);
    // Compaction clears the prompt window, so the frozen appendix, wake snapshot, and turn dedup reset.
    saved.wake_refresh_pending = true;
    saved.system_prompt_appendix = None;
    saved.wake_snapshot = None;
    saved.woken = false;
    saved.last_turn_hash = None;
    saved.last_turn_message = None;
    context.woken = false;
    let result = cache::commit(state, session, &saved);
    context.saved = Some(saved);
    result
}

pub(super) async fn lesson_plan(state: &AppState, meta: CommandMeta, raw: Value) -> Responses {
    let result: Result<Value, String> = async {
        let request: lessons::LessonPlanRequest =
            serde_json::from_value(raw).map_err(|error| error.to_string())?;
        if request.native_user && !request.capabilities.top_level {
            return Err("nativeUser requires a top-level context".into());
        }
        if request.turn_id.trim().is_empty() {
            return Err("lesson plan requires a turn identity".into());
        }
        let deadline = request.deadline.min(now_ms() + CONTEXT_BUDGET_MS);
        let mut plan = bounded(
            deadline,
            lessons::select(state, &meta.sender_session, request),
        )
        .await?;
        let mut context = session(state, &meta.sender_session).await;
        if context.saved.is_none() {
            if let Ok(saved) = cache::load(state, &meta.sender_session, None, &[]) {
                if saved.identity_epoch.is_some() {
                    context.saved = Some(saved);
                }
            }
        }
        if let Some(saved) = context.saved.as_ref() {
            if identity::replay_eligible(state, &meta, saved, &plan.turn_id)
                .await
                .unwrap_or(false)
            {
                plan.requires_credential = false;
            }
        }
        let result = plan.response();
        context.plans.retain(|_, plan| plan.deadline > now_ms());
        context.plans.insert(plan.token.clone(), plan);
        Ok(result)
    }
    .await;
    // ponytail: every lesson-plan refusal is Internal; upgrade when the inner
    // chain returns Failure (slice C) and each refusal declares its own class.
    let result = result.map_err(|reason| {
        protocol::Failure::new(
            protocol::FailureClass::Internal,
            "lesson_plan_failed",
            reason,
        )
    });
    response(state, &meta, "athanor.context.lesson_planned", result).await
}

pub(super) async fn prepare(state: &AppState, meta: CommandMeta, raw: Value) -> Responses {
    // ponytail: every prepare refusal is Internal; upgrade when prepare_inner
    // returns Failure (slice C) and each refusal declares its own class.
    let result = prepare_inner(state, &meta, raw).await.map_err(|reason| {
        protocol::Failure::new(
            protocol::FailureClass::Internal,
            "context_prepare_failed",
            reason,
        )
    });
    response(state, &meta, "athanor.context.prepared", result).await
}

async fn prepare_inner(state: &AppState, meta: &CommandMeta, raw: Value) -> Result<Value, String> {
    let mut request: ContextPrepareRequest =
        serde_json::from_value(raw).map_err(|error| error.to_string())?;
    if request.native_user && !request.capabilities.top_level {
        return Err("nativeUser requires a top-level context".into());
    }
    if request.legacy_memo.is_some() && request.legacy_rejection.is_some() {
        return Err("a legacy proposal cannot also be a rejection".into());
    }
    if request.turn_id.trim().is_empty() || !request.visible_turn_ids.contains(&request.turn_id) {
        return Err("context turn identity is absent from visible turns".into());
    }
    let mut context = session(state, &meta.sender_session).await;
    context.plans.retain(|token, plan| {
        token == &request.plan_token
            || (request.visible_turn_ids.contains(&plan.turn_id) && plan.deadline > now_ms())
    });
    let plan = context
        .plans
        .get(&request.plan_token)
        .filter(|plan| plan.turn_id == request.turn_id)
        .cloned()
        .ok_or("context lesson plan is absent or belongs to another turn")?;
    if !request.capabilities.top_level {
        // Workers use their own notebook wake. Drop old room blocks before
        // either native replay or legacy adoption can reintroduce them.
        let saved = SavedSession::default();
        cache::commit(state, &meta.sender_session, &saved)?;
        context.saved = Some(saved);
        return Ok(json!({
            "turns": [],
            "replayed": false,
            "nativeOwned": true,
            "adoption": "rebuilt",
            "adoptionRejection": request.legacy_rejection,
            "invalidationReason": "worker-context-isolated",
            "activities": [],
            "warnings": [],
            "presenceSettlement": null,
            "presenceSettledContractId": null,
            "system_prompt_appendix": null,
            "turn_message": null
        }));
    }
    let compacted_before_adoption = if context.saved.is_none()
        && request.legacy_memo.is_some()
        && !cache::file(state, &meta.sender_session).exists()
    {
        state
            .runtime
            .lock()
            .await
            .policy
            .sessions
            .get(&meta.sender_session)
            .is_some_and(RecallPolicySession::has_pending_recovery)
    } else {
        false
    };
    let saved = match context.saved.as_ref() {
        Some(saved) => saved.clone(),
        None => cache::load(
            state,
            &meta.sender_session,
            request.legacy_memo.take(),
            &request.visible_turn_ids,
        )?,
    };
    let mut saved = saved;
    if compacted_before_adoption {
        cache::retire_recall(&mut saved);
        saved.wake_refresh_pending = true;
        saved.system_prompt_appendix = None;
        saved.wake_snapshot = None;
        saved.woken = false;
        saved.last_turn_hash = None;
        saved.last_turn_message = None;
        context.woken = false;
    }
    let pruned = cache::prune(&mut saved, &request.visible_turn_ids);
    let identity = bounded(
        plan.deadline,
        identity::synchronize(state, meta, &mut context, &mut saved, &mut request),
    )
    .await?;
    request.operation_id = format!("{}:{}", saved.generation, request.turn_id);
    if identity.invalidation.is_none()
        && saved
            .turns
            .iter()
            .any(|turn| turn.turn_id == request.turn_id)
    {
        let report_coverage = coverage(state).await;
        let (pending, settled, replay_mode) = {
            let identity_fence = bounded(plan.deadline, identity::fence(state, &saved)).await?;
            let (pending, settled) =
                settlement_fields(&identity_fence, meta, &saved, &request.turn_id)?;
            let replay_mode = identity_fence
                .policy
                .state_for_session(&meta.sender_session)
                .resolved_mode;

            (pending, settled, replay_mode)
        };
        let wake_refreshed = if saved.wake_refresh_pending && !saved.woken {
            bounded(
                plan.deadline,
                assembly::refresh_wake_for_replay(state, meta, &mut saved, &mut context),
            )
            .await?
        } else {
            false
        };
        let appendix_refreshed = bounded(
            plan.deadline,
            assembly::ensure_appendix(state, &mut saved, replay_mode),
        )
        .await?;

        if pruned || wake_refreshed || appendix_refreshed {
            cache::commit(state, &meta.sender_session, &saved)
                .map_err(|error| format!("context pruning journal failed: {error}"))?;
        }


        let system_prompt_appendix = saved
            .system_prompt_appendix
            .as_ref()
            .map(|cached| cached.appendix.clone());
        let turn_message = saved
            .last_turn_message
            .as_ref()
            .filter(|cached| cached.turn_id == request.turn_id)
            .map(|cached| cached.message.clone());
        let result = json!({
            "turns": saved.turns,
            "replayed": true,
            "activities": [],
            "warnings": [],
            "nativeOwned": cache::file(state, &meta.sender_session).exists(),
            "adoption": identity.adoption,
            "adoptionRejection": request.legacy_rejection,
            "invalidationReason": identity.invalidation,
            "coverage": report_coverage,
            "presenceSettlement": pending,
            "presenceSettledContractId": settled,
            "system_prompt_appendix": system_prompt_appendix,
            "turn_message": turn_message,
        });
        context.saved = Some(saved);

        return Ok(result);
    }

    let mut lifetime = AssemblyLifetime {
        span: start_span(
            state.insula_binding.as_ref(),
            "host",
            "host",
            "context_assembly",
        ),
    };
    let assembled = bounded(
        plan.deadline,
        assembly::assemble(state, meta, &request, &plan, &mut saved, &mut context),
    )
    .await;

    match assembled {
        Ok(mut result) => {
            let report_coverage = coverage(state).await;
            let identity_fence = bounded(plan.deadline, identity::fence(state, &saved)).await?;

            if now_ms() >= plan.deadline {
                end_span(
                    lifetime.span.take(),
                    OutcomeClass::Timeout,
                    Some("automatic_context_timeout"),
                );
                return Err("automatic context deadline elapsed before commit".into());
            }

            cache::merge(
                &mut saved,
                &request.turn_id,
                std::mem::take(&mut result.blocks),
            );
            let (pending, settled) =
                settlement_fields(&identity_fence, meta, &saved, &request.turn_id)?;
            let durable = cache::commit(state, &meta.sender_session, &saved).is_ok();

            if !durable {
                result.warnings.push(
                    "memo_durability",
                    "native context memo durability degraded".into(),
                );
            }

            let error_class = result.warnings.first_class;
            let outcome = if error_class.is_some() {
                OutcomeClass::Degraded
            } else {
                OutcomeClass::Ok
            };
            let mut output = json!({
                "turns": saved.turns,
                "replayed": false,
                "activities": result.activities,
                "warnings": result.warnings.messages,
                "presenceSettlement": pending,
                "presenceSettledContractId": settled,
                "nativeOwned": durable,
                "adoption": identity.adoption,
                "adoptionRejection": request.legacy_rejection,
                "invalidationReason": identity.invalidation,
                "coverage": report_coverage,
                "system_prompt_appendix": result.system_prompt_appendix,
                "turn_message": result.turn_message,
            });

            if let Some(rules) = result.lesson_rules {
                output["lessonRules"] = rules;
            }
            context.saved = Some(saved);
            if now_ms() >= plan.deadline {
                end_span(
                    lifetime.span.take(),
                    OutcomeClass::Timeout,
                    Some("automatic_context_timeout"),
                );
                return Err(
                    "automatic context deadline elapsed; complete native memo retained for replay"
                        .into(),
                );
            }
            end_span(lifetime.span.take(), outcome, error_class);
            Ok(output)
        }
        Err(error) => {
            end_span(
                lifetime.span.take(),
                OutcomeClass::Timeout,
                Some("automatic_context_timeout"),
            );
            Err(error)
        }
    }
}

fn settlement_fields(
    runtime: &super::RuntimeState,
    meta: &CommandMeta,
    saved: &SavedSession,
    turn_id: &str,
) -> Result<(Option<Value>, Option<String>), String> {
    let Some(block) = cache::latest_for_turn(saved, turn_id, BlockKind::PresenceContext) else {
        return Ok((None, None));
    };
    let contract_id = text(&block.details["contractId"]);
    match runtime
        .presence
        .settlement_state(&meta.sender_session, contract_id)
    {
        Some(crate::presence::SettlementState::Settled(id)) => Ok((None, Some(id.to_owned()))),
        Some(crate::presence::SettlementState::Pending(contract)) => {
            let mut directives = Vec::new();
            for directive in contract
                .must_enact
                .iter()
                .chain(&contract.must_avoid)
                .chain(&contract.guards)
            {
                if directive.severity == summoning::presence::PresenceSeverity::Hard
                    && !directives.contains(&directive.id.as_str())
                {
                    directives.push(directive.id.as_str());
                }
            }
            let nonempty = contract.guards.iter().any(|guard| {
                guard.id == "presence:nonempty-response"
                    && guard.severity == summoning::presence::PresenceSeverity::Hard
            });
            Ok((
                Some(json!({
                    "contractId": contract.contract_id,
                    "directiveIds": directives,
                    "nonemptyGuardId": nonempty.then_some("presence:nonempty-response"),
                })),
                None,
            ))
        }
        None => Err("cached Presence contract is no longer active".into()),
    }
}

async fn response(
    state: &AppState,
    meta: &CommandMeta,
    kind: &str,
    result: Result<Value, protocol::Failure>,
) -> Responses {
    let result = match result {
        Ok(result) => result,
        Err(failure) => {
            return Responses {
                direct: vec![serialize(
                    &projection_failure(
                        state,
                        meta,
                        CONTEXT_PROJECTION_ID,
                        CONTEXT_COMMAND_FAILED,
                        failure,
                    )
                    .await,
                )],
            };
        }
    };
    let sequence = state.runtime.lock().await.policy.cursor.sequence;
    let metadata = event_meta_for_projection(
        state,
        Some(meta),
        &meta.message_id,
        &meta.idempotency_key,
        kind,
        CONTEXT_PROJECTION_ID,
        sequence,
        body_hash(&result).expect("context result hashes"),
        new_id(),
    );
    let mut event = serde_json::to_value(metadata).expect("context event metadata serializes");
    event["result"] = result;
    Responses {
        direct: vec![serialize(&event)],
    }
}

async fn organ(
    state: &AppState,
    meta: &CommandMeta,
    operation: OrganOperation,
    params: Value,
) -> Result<Value, protocol::Failure> {
    let params = params.as_object().cloned().ok_or_else(|| {
        protocol::Failure::new(
            protocol::FailureClass::InputRefused,
            "invalid_params",
            "organ parameters must be an object",
        )
    })?;
    crate::organ::call(
        &state.config,
        state.hallway_pool.as_ref(),
        meta,
        OrganRequest {
            operation,
            params,
            target_scope: OrganTargetScope::Room,
        },
        &state.giga,
        &state.orihon,
    )
    .await
}

fn child_meta(meta: &CommandMeta, turn: &str, stage: &str, projection: &str) -> CommandMeta {
    let mut child = meta.clone();
    child.idempotency_key = if stage.is_empty() {
        turn.into()
    } else {
        format!("{turn}:{stage}")
    };
    child.message_id = new_id();
    child.correlation_id = child.message_id.clone();
    child.causation_id = meta.message_id.clone();
    child.projection_id = projection.into();
    child
}

async fn command(state: &AppState, command: ClientCommand, hash: Value) -> Result<Value, String> {
    super::validate_command(state, &command).map_err(|failure| failure.message)?;
    // The service dispatcher is a large future; do not inline it into every
    // nested context command's polling frame.
    let response = Box::pin(super::execute_service_command(
        state,
        command,
        body_hash(&hash)?,
    ))
    .await;
    let mut answer = None;
    for raw in response.direct {
        let value: Value = serde_json::from_str(&raw).map_err(|error| error.to_string())?;
        let kind = text(&value["command_or_event_type"]);
        if kind.ends_with("command_failed") || kind.ends_with("command_refused") {
            // ponytail: the nested class is dropped here; upgrade when callers
            // chain Failure instead of String (slice C).
            let failure = protocol::Failure::deserialize(&value["failure"])
                .map_err(|error| format!("{kind} carried no readable failure: {error}"))?;
            return Err(failure.message);
        }
        answer = Some(value);
    }
    answer.ok_or_else(|| "native context operation returned no result".into())
}

async fn judge(state: &AppState, request: JudgmentRequest) -> Result<Value, String> {
    let grant = match &request {
        JudgmentRequest::RecallPlan { .. } => Some("recallPlan"),
        JudgmentRequest::RecallRerank {
            grant: RecallGrantKind::Recall,
            ..
        } => Some("recall"),
        JudgmentRequest::RecallRerank {
            grant: RecallGrantKind::Lessons,
            ..
        } => Some("lessons"),
        _ => None,
    };
    let mut result = crate::judgment::execute(
        &state.config.room_dir,
        state.config.house_dir.as_deref(),
        &state.config.room,
        request,
    )
    .await
    // ponytail: the judgment class is dropped here; upgrade when judge's
    // callers chain Failure instead of String (slice C).
    .map_err(|failure| failure.message);
    if let Some(grant) = grant {
        if let Ok(result) = &mut result {
            result["receipt"] = observations::receipt(&result["receipt"]);
        }
        let mut sessions = state.context_sessions.lock().await;
        let counts = sessions
            .coverage
            .entry(grant.into())
            .or_insert_with(empty_coverage);
        counts["turns"] = json!(counts["turns"].as_u64().unwrap_or_default() + 1);
        if let Ok(result) = &result {
            let receipt = &result["receipt"];
            let status = text(&receipt["status"]);
            if counts.get(status).and_then(Value::as_u64).is_some() {
                counts[status] = json!(counts[status].as_u64().unwrap_or_default() + 1);
            }
            if status != "disabled" {
                counts["approved"] = json!(counts["approved"].as_u64().unwrap_or_default() + 1);
            }
            counts["selected"] = json!(
                counts["selected"].as_u64().unwrap_or_default()
                    + receipt["selected"].as_u64().unwrap_or_default()
            );
            counts["last"] = receipt.clone();
        } else {
            counts["failed"] = json!(counts["failed"].as_u64().unwrap_or_default() + 1);
        }
    }
    result
}

fn empty_coverage() -> Value {
    json!({"turns":0,"approved":0,"disabled":0,"refused":0,"unavailable":0,"failed":0,"shadow":0,"active":0,"selected":0,"last":null})
}

async fn coverage(state: &AppState) -> Value {
    let sessions = state.context_sessions.lock().await;
    json!({
        "recall":sessions.coverage.get("recall").cloned().unwrap_or_else(empty_coverage),
        "recallPlan":sessions.coverage.get("recallPlan").cloned().unwrap_or_else(empty_coverage),
        "lessons":sessions.coverage.get("lessons").cloned().unwrap_or_else(empty_coverage)
    })
}

fn now_ms() -> u64 {
    chrono::Utc::now().timestamp_millis().max(0) as u64
}

fn judge_deadline(deadline: u64) -> Option<u64> {
    let now = now_ms();
    let available = deadline.saturating_sub(now + COMMIT_RESERVE_MS + 100);
    (available > 0).then_some(now + available.min(1_500))
}

async fn bounded<T>(
    deadline: u64,
    future: impl std::future::Future<Output = Result<T, String>>,
) -> Result<T, String> {
    if now_ms() >= deadline {
        return Err("automatic context deadline elapsed".into());
    }
    tokio::time::timeout(
        Duration::from_millis(deadline.saturating_sub(now_ms())),
        future,
    )
    .await
    .map_err(|_| "automatic context deadline elapsed".to_owned())?
}

fn text(value: &Value) -> &str {
    value.as_str().unwrap_or_default()
}
fn array(value: &Value) -> &[Value] {
    value.as_array().map(Vec::as_slice).unwrap_or_default()
}
fn clip(text: &str, limit: usize) -> String {
    if limit == 0 {
        return String::new();
    }
    let mut units = 0;
    let mut cut_byte = None;
    for (byte, character) in text.char_indices() {
        let next = units + character.len_utf16();
        if next > limit {
            cut_byte = Some(byte);
            break;
        }
        units = next;
    }
    let Some(byte) = cut_byte else {
        return text.to_owned();
    };
    if limit < 16 {
        return text[..byte].to_owned();
    }
    let head = text[..byte].trim_end();
    let head_chars = head.chars().count();
    let snapped = if head_chars >= 24 {
        let min_word = (head_chars * 3) / 4;
        let word_cut = head
            .char_indices()
            .enumerate()
            .filter(|(idx, (_, ch))| *idx >= min_word && ch.is_whitespace())
            .map(|(_, (b, _))| b)
            .last();
        match word_cut {
            Some(w) if w > 0 => head[..w].trim_end(),
            _ => head,
        }
    } else {
        head
    };
    if snapped.ends_with('…') {
        return snapped.to_owned();
    }
    let mut out = String::new();
    let mut out_units = 0;
    let budget = limit.saturating_sub(1);
    for ch in snapped.chars() {
        if out_units + ch.len_utf16() > budget {
            break;
        }
        out.push(ch);
        out_units += ch.len_utf16();
    }
    out.push('…');
    out
}

#[cfg(test)]
mod tests;

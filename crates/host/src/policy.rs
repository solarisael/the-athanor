use protocol::{
    RecallAction, RecallPlanAction, RecallPolicyDecision, RecallPolicyFacts, RecallPolicyState,
    RecallRefreshCompletion, RecallRequestedMode, RecallResolvedMode, RecoveryState,
};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

const WORKING_SET_STALE_TURNS: u64 = 8;
const WORKING_SET_STALE_TOKEN_DELTA: u64 = 4_096;
const CONVERSATION_HYSTERESIS_TURNS: u64 = 2;

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
struct RecallWorkingSet {
    query_terms: Vec<String>,
    mode: RecallResolvedMode,
    active_project: Option<String>,
    entries: u64,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RecallPolicySession {
    requested_mode: RecallRequestedMode,
    resolved_mode: RecallResolvedMode,
    active_project: Option<String>,
    resolution_reason: String,
    conversation_streak: u64,
    judged_mode: Option<RecallResolvedMode>,
    turns_since_refresh: u64,
    observed_conversation_tokens: u64,
    last_refresh_conversation_tokens: u64,
    working_set: Option<RecallWorkingSet>,
    recovery_state: RecoveryState,
    last_refresh_reason: Option<String>,
    last_refresh_at: Option<String>,
    degraded: Option<String>,
    updated_at: Option<String>,
    mode_change_pending: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct LegacyRecallPolicySession {
    requested_mode: RecallRequestedMode,
    resolved_mode: RecallResolvedMode,
    active_project: Option<String>,
    resolution_reason: String,
    conversation_streak: u64,
    #[serde(default)]
    judged_mode: Option<RecallResolvedMode>,
    turns_since_refresh: u64,
    observed_conversation_tokens: u64,
    last_refresh_conversation_tokens: u64,
    working_set: Option<RecallWorkingSet>,
    recovery_pending: bool,
    recovery_terms: Vec<String>,
    last_refresh_reason: Option<String>,
    last_refresh_at: Option<String>,
    degraded: Option<String>,
    #[serde(default)]
    updated_at: Option<String>,
    #[serde(default)]
    mode_change_pending: bool,
}

impl<'de> Deserialize<'de> for RecallPolicySession {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let legacy = LegacyRecallPolicySession::deserialize(deserializer)?;
        Ok(Self {
            requested_mode: legacy.requested_mode,
            resolved_mode: legacy.resolved_mode,
            active_project: legacy.active_project,
            resolution_reason: legacy.resolution_reason,
            conversation_streak: legacy.conversation_streak,
            judged_mode: legacy.judged_mode,
            turns_since_refresh: legacy.turns_since_refresh,
            observed_conversation_tokens: legacy.observed_conversation_tokens,
            last_refresh_conversation_tokens: legacy.last_refresh_conversation_tokens,
            working_set: legacy.working_set,
            recovery_state: if legacy.recovery_pending {
                RecoveryState::Pending {
                    terms: legacy.recovery_terms,
                }
            } else {
                RecoveryState::Idle
            },
            last_refresh_reason: legacy.last_refresh_reason,
            last_refresh_at: legacy.last_refresh_at,
            degraded: legacy.degraded,
            updated_at: legacy.updated_at,
            mode_change_pending: legacy.mode_change_pending,
        })
    }
}

impl Serialize for RecallPolicySession {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        #[derive(Serialize)]
        struct Legacy<'a> {
            requested_mode: RecallRequestedMode,
            resolved_mode: RecallResolvedMode,
            active_project: &'a Option<String>,
            resolution_reason: &'a String,
            conversation_streak: u64,
            judged_mode: &'a Option<RecallResolvedMode>,
            turns_since_refresh: u64,
            observed_conversation_tokens: u64,
            last_refresh_conversation_tokens: u64,
            working_set: &'a Option<RecallWorkingSet>,
            recovery_pending: bool,
            recovery_terms: &'a [String],
            last_refresh_reason: &'a Option<String>,
            last_refresh_at: &'a Option<String>,
            degraded: &'a Option<String>,
            updated_at: &'a Option<String>,
            mode_change_pending: bool,
        }
        Legacy {
            requested_mode: self.requested_mode,
            resolved_mode: self.resolved_mode,
            active_project: &self.active_project,
            resolution_reason: &self.resolution_reason,
            conversation_streak: self.conversation_streak,
            judged_mode: &self.judged_mode,
            turns_since_refresh: self.turns_since_refresh,
            observed_conversation_tokens: self.observed_conversation_tokens,
            last_refresh_conversation_tokens: self.last_refresh_conversation_tokens,
            working_set: &self.working_set,
            recovery_pending: self.recovery_state.is_pending(),
            recovery_terms: self.recovery_state.terms(),
            last_refresh_reason: &self.last_refresh_reason,
            last_refresh_at: &self.last_refresh_at,
            degraded: &self.degraded,
            updated_at: &self.updated_at,
            mode_change_pending: self.mode_change_pending,
        }
        .serialize(serializer)
    }
}

impl RecallPolicySession {
    pub fn from_projection(projection: &RecallPolicyState) -> Self {
        Self {
            requested_mode: projection.requested_mode,
            resolved_mode: projection.resolved_mode,
            active_project: projection.active_project.clone(),
            resolution_reason: projection.resolution_reason.clone(),
            conversation_streak: 0,
            judged_mode: None,
            turns_since_refresh: 0,
            observed_conversation_tokens: 0,
            last_refresh_conversation_tokens: 0,
            working_set: None,
            recovery_state: projection.recovery_state.clone(),
            last_refresh_reason: projection.last_refresh_reason.clone(),
            last_refresh_at: projection.last_refresh_at.clone(),
            degraded: projection.degraded.clone(),
            updated_at: projection.updated_at.clone(),
            mode_change_pending: false,
        }
    }

    pub fn fresh(projection: &RecallPolicyState) -> Self {
        let resolved_mode = projection.requested_mode.resolved();
        Self {
            requested_mode: projection.requested_mode,
            resolved_mode,
            active_project: None,
            resolution_reason: if projection.requested_mode == RecallRequestedMode::Auto {
                "default".to_owned()
            } else {
                "explicit-override".to_owned()
            },
            conversation_streak: 0,
            judged_mode: None,
            turns_since_refresh: 0,
            observed_conversation_tokens: 0,
            last_refresh_conversation_tokens: 0,
            working_set: None,
            recovery_state: RecoveryState::Idle,
            last_refresh_reason: None,
            last_refresh_at: None,
            degraded: None,
            updated_at: projection.updated_at.clone(),
            mode_change_pending: false,
        }
    }

    pub fn requested_mode(&self) -> RecallRequestedMode {
        self.requested_mode
    }

    pub fn set_requested_mode(&mut self, requested_mode: RecallRequestedMode, now: String) {
        let changed = self.requested_mode != requested_mode;
        self.requested_mode = requested_mode;
        if requested_mode == RecallRequestedMode::Auto {
            self.resolution_reason = "awaiting-auto-resolution".to_owned();
        } else {
            self.resolved_mode = requested_mode.resolved();
            self.resolution_reason = "explicit-override".to_owned();
        }
        if changed {
            self.working_set = None;
            self.mode_change_pending = true;
        }
        self.updated_at = Some(now);
    }

    pub fn evaluate(
        &mut self,
        requested_mode: RecallRequestedMode,
        facts: RecallPolicyFacts,
    ) -> RecallPolicyDecision {
        if !facts.working_set_present {
            self.working_set = None;
        }
        let routed_intent =
            normalized(&facts.query_route.intent).unwrap_or_else(|| "general".to_owned());
        let exact_lookup = is_explicit_lookup(&routed_intent)
            && (!facts.query_route.required_terms.is_empty()
                || facts.query_route.terms.windows(2).any(|terms| {
                    matches!(terms[0].as_str(), "memory" | "memories")
                        && !terms[1].is_empty()
                        && terms[1].chars().all(|character| character.is_ascii_digit())
                }));
        // Exact references retain precedence; ordinary memory words can also
        // describe a write request or a question already answered in context.
        let plan = facts.query_plan.as_ref().filter(|_| !exact_lookup);
        let intent = if is_explicit_lookup(&routed_intent) {
            routed_intent
        } else {
            plan.and_then(|plan| normalized(&plan.intent))
                .unwrap_or(routed_intent)
        };
        let active_project = facts.active_project.and_then(|value| normalized(&value));
        let previous_mode = self.resolved_mode;
        let previous_project = self.active_project.clone();
        let requested_changed = requested_mode != self.requested_mode || self.mode_change_pending;
        self.mode_change_pending = false;

        let (resolved_mode, resolution_reason, conversation_streak) =
            if requested_mode == RecallRequestedMode::Auto {
                resolve_auto_mode(
                    self,
                    &intent,
                    active_project.as_deref(),
                    facts.tool_evidence,
                )
            } else {
                (requested_mode.resolved(), "explicit-override".to_owned(), 0)
            };

        let mode_changed = requested_changed || resolved_mode != previous_mode;
        let project_changed = active_project != previous_project;
        if mode_changed || project_changed {
            self.working_set = None;
        }

        self.requested_mode = requested_mode;
        self.resolved_mode = resolved_mode;
        self.active_project = active_project.clone();
        self.resolution_reason = resolution_reason;
        self.conversation_streak = conversation_streak;
        // The judgment lives exactly one turn: a turn that ignored it, because
        // the operator pinned a mode, spends it unheard.
        self.judged_mode = None;
        self.turns_since_refresh = self.turns_since_refresh.saturating_add(1);
        self.observed_conversation_tokens = facts.conversation_tokens;

        let explicit_lookup = is_explicit_lookup(&intent);
        let technical = intent == "technical_project";
        let recovery_due = self.recovery_state.is_pending();
        let recovery_query_terms = self.recovery_state.terms();
        let planned_action = plan.map(|plan| plan.action);
        // A name that canon holds earns a search when the plan says Skip.
        // enough: only recognized entities qualify. A Skip for a statement or
        // for an answered question stays a skip. Widen this rule only with
        // measured cases (issue #4).
        let named_skip = planned_action == Some(RecallPlanAction::Skip)
            && resolved_mode == RecallResolvedMode::Conversation
            && !facts.query_route.recognized_entities.is_empty();
        // The operator ruled that a pinned conversation mode (Bard) searches on
        // each message. Auto keeps the Skip of the plan.
        let searches_each_message = requested_mode == RecallRequestedMode::Conversation;
        let eligible = resolved_mode != RecallResolvedMode::Quiet
            && (recovery_due
                || searches_each_message
                || match planned_action {
                    Some(RecallPlanAction::Search) => true,
                    Some(RecallPlanAction::Skip) => named_skip,
                    Some(RecallPlanAction::Reuse) => false,
                    None => explicit_lookup || technical,
                });
        let route_terms = unique_terms(
            facts
                .query_route
                .required_terms
                .into_iter()
                .chain(facts.query_route.recognized_entities)
                .chain(
                    matches!(
                        resolved_mode,
                        RecallResolvedMode::Work | RecallResolvedMode::Mixed
                    )
                    .then_some(active_project.clone())
                    .flatten(),
                )
                .chain(recovery_query_terms.iter().cloned())
                .chain(facts.query_route.terms),
            16,
        );
        let query_terms = if !recovery_due {
            plan.map(|plan| unique_terms(plan.subject_terms.clone(), 16))
                .filter(|terms| !terms.is_empty())
                .unwrap_or(route_terms)
        } else {
            route_terms
        };
        let query = if !recovery_due {
            plan.and_then(|plan| bounded(&plan.query, 1024))
                .unwrap_or_else(|| query_terms.join(" "))
        } else {
            query_terms.join(" ")
        };
        let prior_terms = self
            .working_set
            .as_ref()
            .map(|working_set| working_set.query_terms.as_slice())
            .unwrap_or_default();
        let topic_changed = query_terms.len() >= 3
            && prior_terms.len() >= 3
            && overlap_ratio(&query_terms, prior_terms) < 0.25;
        let explicit_query_changed = explicit_lookup && query_terms.as_slice() != prior_terms;
        let stale = self.turns_since_refresh >= WORKING_SET_STALE_TURNS
            || self
                .observed_conversation_tokens
                .saturating_sub(self.last_refresh_conversation_tokens)
                >= WORKING_SET_STALE_TOKEN_DELTA;

        let refresh_reason = if eligible && recovery_due {
            Some("post-compaction-recovery")
        } else if eligible && requested_changed {
            Some("requested-mode-change")
        } else if eligible && project_changed {
            Some("active-project-change")
        } else if eligible && mode_changed {
            Some("resolved-mode-change")
        } else if eligible && self.working_set.is_none() {
            Some("empty-working-set")
        } else if eligible && explicit_query_changed {
            Some("explicit-lookup")
        } else if eligible && topic_changed {
            Some("topic-change")
        } else if eligible && planned_action == Some(RecallPlanAction::Search) {
            Some("query-plan-search")
        } else if eligible && named_skip {
            Some("named-entity-skip")
        } else if eligible && searches_each_message {
            Some("conversation-searches-each-message")
        } else if eligible && stale {
            Some("stale-working-set")
        } else {
            None
        }
        .map(str::to_owned);

        let refresh = refresh_reason.is_some() && !query_terms.is_empty();
        let clear = resolved_mode == RecallResolvedMode::Quiet
            || mode_changed
            || project_changed
            || (topic_changed && planned_action == Some(RecallPlanAction::Skip));
        if clear || refresh {
            self.working_set = None;
        }
        RecallPolicyDecision {
            action: match (clear, refresh) {
                (false, false) => RecallAction::None,
                (true, false) => RecallAction::Clear,
                (false, true) => RecallAction::Refresh,
                (true, true) => RecallAction::ClearThenRefresh,
            },
            query,
            query_terms,
            refresh_reason,
            intent,
            resolved_mode,
        }
    }

    pub fn complete_refresh(&mut self, input: RecallRefreshCompletion, now: String) {
        self.turns_since_refresh = 0;
        self.last_refresh_conversation_tokens = self.observed_conversation_tokens;
        self.recovery_state = RecoveryState::Idle;
        self.last_refresh_reason = Some(input.refresh_reason);
        self.last_refresh_at = Some(now.clone());
        self.updated_at = Some(now);
        self.degraded = input.warning.and_then(|value| bounded(&value, 240));
        self.working_set = input.has_working_set.then(|| RecallWorkingSet {
            query_terms: unique_terms(input.query_terms, 16),
            mode: self.resolved_mode,
            active_project: self.active_project.clone(),
            entries: input.entries,
        });
    }

    pub fn fail_refresh(&mut self, reason: &str, now: String) {
        self.working_set = None;
        self.last_refresh_reason = Some("failed".to_owned());
        self.last_refresh_at = Some(now.clone());
        self.updated_at = Some(now);
        self.degraded = bounded(reason, 240).or_else(|| Some("recall unavailable".to_owned()));
    }

    pub fn invalidate_after_compaction(&mut self, summary: &str) {
        self.working_set = None;
        self.recovery_state = RecoveryState::Pending {
            terms: summary_terms(summary),
        };
        self.turns_since_refresh = 0;
        self.last_refresh_reason = Some("compaction-invalidated".to_owned());
    }

    pub(crate) fn has_pending_recovery(&self) -> bool {
        self.recovery_state.is_pending()
    }

    pub fn judge_mode(&mut self, mode: RecallResolvedMode) {
        self.judged_mode = Some(mode);
    }

    pub fn state(&self) -> RecallPolicyState {
        RecallPolicyState {
            requested_mode: self.requested_mode,
            resolved_mode: self.resolved_mode,
            active_project: self.active_project.clone(),
            resolution_reason: self.resolution_reason.clone(),
            last_refresh_reason: self.last_refresh_reason.clone(),
            last_refresh_at: self.last_refresh_at.clone(),
            working_set_entries: self
                .working_set
                .as_ref()
                .map(|working_set| working_set.entries)
                .unwrap_or(0),
            recovery_state: self.recovery_state.clone(),
            degraded: self.degraded.clone(),
            updated_at: self.updated_at.clone(),
        }
    }

    pub fn projection(&self, updated_at: String) -> RecallPolicyState {
        let mut state = self.state();
        state.updated_at = Some(updated_at);
        state
    }
}

pub fn apply_requested_mode(
    projection: &RecallPolicyState,
    requested_mode: RecallRequestedMode,
    now: String,
) -> RecallPolicyState {
    let mut next = projection.clone();
    next.requested_mode = requested_mode;
    if requested_mode == RecallRequestedMode::Auto {
        next.resolution_reason = "awaiting-auto-resolution".to_owned();
    } else {
        next.resolved_mode = requested_mode.resolved();
        next.resolution_reason = "explicit-override".to_owned();
    }
    next.updated_at = Some(now);
    next
}

fn resolve_auto_mode(
    session: &RecallPolicySession,
    intent: &str,
    active_project: Option<&str>,
    tool_evidence: bool,
) -> (RecallResolvedMode, String, u64) {
    if intent == "technical_project" {
        return (RecallResolvedMode::Work, "technical-project".to_owned(), 0);
    }
    if is_explicit_lookup(intent) {
        return if active_project.is_some() {
            (
                RecallResolvedMode::Mixed,
                "project-aware-lookup".to_owned(),
                0,
            )
        } else {
            (
                RecallResolvedMode::Conversation,
                "explicit-lookup".to_owned(),
                0,
            )
        };
    }
    // Hands on files outrank prompt vocabulary: a session that has edited or
    // written this conversation is working, whatever the words sound like.
    if tool_evidence {
        return (RecallResolvedMode::Work, "tool-evidence".to_owned(), 0);
    }
    // A judge only reads words, so it loses to hands on files and to the routed
    // intents above, and wins over the conversation hysteresis below.
    if let Some(judged) = session.judged_mode {
        return (judged, "jev-judged".to_owned(), 0);
    }
    if active_project.is_some()
        && matches!(
            session.resolved_mode,
            RecallResolvedMode::Work | RecallResolvedMode::Mixed
        )
    {
        let streak = session.conversation_streak.saturating_add(1);
        return if streak >= CONVERSATION_HYSTERESIS_TURNS {
            (
                RecallResolvedMode::Conversation,
                "conversation-hysteresis-complete".to_owned(),
                streak,
            )
        } else {
            (
                RecallResolvedMode::Mixed,
                "conversation-hysteresis".to_owned(),
                streak,
            )
        };
    }
    (
        RecallResolvedMode::Conversation,
        if intent == "casual_contact" {
            "casual-contact"
        } else {
            "general"
        }
        .to_owned(),
        0,
    )
}

fn is_explicit_lookup(intent: &str) -> bool {
    matches!(intent, "memory_lookup" | "entity_lookup" | "date_lookup")
}

fn normalized(value: &str) -> Option<String> {
    let value = value.trim();
    (!value.is_empty()).then(|| value.to_owned())
}

fn bounded(value: &str, limit: usize) -> Option<String> {
    normalized(value).map(|value| value.chars().take(limit).collect())
}

fn unique_terms(values: impl IntoIterator<Item = String>, limit: usize) -> Vec<String> {
    let mut terms = Vec::new();
    let mut seen = HashSet::new();
    for value in values {
        let term = value.trim().to_lowercase();
        if term.chars().count() < 2 || !seen.insert(term.clone()) {
            continue;
        }
        terms.push(term);
        if terms.len() >= limit {
            break;
        }
    }
    terms
}

fn summary_terms(summary: &str) -> Vec<String> {
    let mut candidates = Vec::new();
    let mut current = String::new();
    for character in summary.chars() {
        if is_summary_initial(character)
            || matches!(character, '_' | '.' | ':' | '/' | '+' | '#' | '-')
        {
            current.push(character);
        } else {
            push_summary_candidate(&mut candidates, &mut current);
        }
    }
    push_summary_candidate(&mut candidates, &mut current);
    unique_terms(candidates, 12)
}

fn is_summary_initial(character: char) -> bool {
    character.is_ascii_alphanumeric() || ('\u{00c0}'..='\u{00ff}').contains(&character)
}

fn push_summary_candidate(candidates: &mut Vec<String>, current: &mut String) {
    let candidate = current.trim_start_matches(|character| !is_summary_initial(character));
    if candidate.chars().count() >= 3 {
        candidates.push(candidate.to_owned());
    }
    current.clear();
}

fn overlap_ratio(left: &[String], right: &[String]) -> f64 {
    if left.is_empty() || right.is_empty() {
        return 0.0;
    }
    let right: HashSet<&str> = right.iter().map(String::as_str).collect();
    let overlap = left
        .iter()
        .filter(|term| right.contains(term.as_str()))
        .count();
    overlap as f64 / left.len().min(right.len()) as f64
}

trait ResolvedRequestedMode {
    fn resolved(self) -> RecallResolvedMode;
}

impl ResolvedRequestedMode for RecallRequestedMode {
    fn resolved(self) -> RecallResolvedMode {
        match self {
            Self::Auto | Self::Conversation => RecallResolvedMode::Conversation,
            Self::Work => RecallResolvedMode::Work,
            Self::Mixed => RecallResolvedMode::Mixed,
            Self::Quiet => RecallResolvedMode::Quiet,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{RecallPolicySession, apply_requested_mode, resolve_auto_mode};
    use protocol::{
        RecallPolicyFacts, RecallPolicyState, RecallQueryRoute, RecallRequestedMode,
        RecallResolvedMode, RecoveryState,
    };

    fn projection() -> RecallPolicyState {
        RecallPolicyState {
            requested_mode: RecallRequestedMode::Auto,
            resolved_mode: RecallResolvedMode::Conversation,
            active_project: None,
            resolution_reason: "default".to_owned(),
            last_refresh_reason: None,
            last_refresh_at: None,
            working_set_entries: 0,
            recovery_state: RecoveryState::Idle,
            degraded: None,
            updated_at: None,
        }
    }

    fn session(resolved_mode: RecallResolvedMode, conversation_streak: u64) -> RecallPolicySession {
        let mut session = RecallPolicySession::fresh(&projection());
        session.resolved_mode = resolved_mode;
        session.conversation_streak = conversation_streak;
        session
    }

    fn facts(intent: &str, tool_evidence: bool) -> RecallPolicyFacts {
        RecallPolicyFacts {
            query_route: RecallQueryRoute {
                intent: intent.to_owned(),
                ..RecallQueryRoute::default()
            },
            active_project: None,
            conversation_tokens: 0,
            working_set_present: false,
            tool_evidence,
            query_plan: None,
        }
    }

    #[test]
    fn tool_evidence_resolves_work_whatever_the_prompt_sounds_like() {
        for intent in ["general", "casual_contact", ""] {
            assert_eq!(
                resolve_auto_mode(
                    &session(RecallResolvedMode::Conversation, 0),
                    intent,
                    None,
                    true,
                ),
                (RecallResolvedMode::Work, "tool-evidence".to_owned(), 0),
                "hands on files must outrank the prompt vocabulary of {intent:?}"
            );
        }
    }

    #[test]
    fn tool_evidence_outranks_conversation_hysteresis() {
        assert_eq!(
            resolve_auto_mode(
                &session(RecallResolvedMode::Work, 0),
                "casual_contact",
                Some("the-athanor"),
                true,
            ),
            (RecallResolvedMode::Work, "tool-evidence".to_owned(), 0)
        );
    }

    #[test]
    fn intent_and_explicit_lookups_outrank_tool_evidence() {
        assert_eq!(
            resolve_auto_mode(
                &session(RecallResolvedMode::Conversation, 0),
                "technical_project",
                Some("the-athanor"),
                true,
            ),
            (RecallResolvedMode::Work, "technical-project".to_owned(), 0)
        );
        assert_eq!(
            resolve_auto_mode(
                &session(RecallResolvedMode::Conversation, 0),
                "memory_lookup",
                None,
                true,
            ),
            (
                RecallResolvedMode::Conversation,
                "explicit-lookup".to_owned(),
                0
            )
        );
        assert_eq!(
            resolve_auto_mode(
                &session(RecallResolvedMode::Conversation, 0),
                "entity_lookup",
                Some("the-athanor"),
                true,
            ),
            (
                RecallResolvedMode::Mixed,
                "project-aware-lookup".to_owned(),
                0
            )
        );
    }

    #[test]
    fn without_tool_evidence_the_prompt_decides_and_hysteresis_walks_work_back_to_conversation() {
        assert_eq!(
            resolve_auto_mode(
                &session(RecallResolvedMode::Conversation, 0),
                "general",
                None,
                false,
            ),
            (RecallResolvedMode::Conversation, "general".to_owned(), 0)
        );
        assert_eq!(
            resolve_auto_mode(
                &session(RecallResolvedMode::Conversation, 0),
                "casual_contact",
                None,
                false,
            ),
            (
                RecallResolvedMode::Conversation,
                "casual-contact".to_owned(),
                0
            )
        );
        assert_eq!(
            resolve_auto_mode(
                &session(RecallResolvedMode::Work, 0),
                "casual_contact",
                Some("the-athanor"),
                false,
            ),
            (
                RecallResolvedMode::Mixed,
                "conversation-hysteresis".to_owned(),
                1
            )
        );
        assert_eq!(
            resolve_auto_mode(
                &session(RecallResolvedMode::Mixed, 1),
                "casual_contact",
                Some("the-athanor"),
                false,
            ),
            (
                RecallResolvedMode::Conversation,
                "conversation-hysteresis-complete".to_owned(),
                2
            )
        );
    }

    #[test]
    fn a_judged_mode_flips_the_next_auto_resolution_once() {
        let mut session = session(RecallResolvedMode::Conversation, 0);
        session.judge_mode(RecallResolvedMode::Mixed);
        let judged = session.evaluate(RecallRequestedMode::Auto, facts("general", false));
        assert_eq!(judged.resolved_mode, RecallResolvedMode::Mixed);
        assert_eq!(session.resolution_reason, "jev-judged");
        assert_eq!(
            session.judged_mode, None,
            "the judgment is spent on the turn it lands"
        );
        let after = session.evaluate(RecallRequestedMode::Auto, facts("general", false));
        assert_eq!(after.resolved_mode, RecallResolvedMode::Conversation);
        assert_eq!(session.resolution_reason, "general");
    }

    #[test]
    fn an_explicit_work_mode_ignores_the_judged_mode() {
        let mut session = session(RecallResolvedMode::Conversation, 0);
        session.judge_mode(RecallResolvedMode::Conversation);
        let decision = session.evaluate(RecallRequestedMode::Work, facts("general", false));
        assert_eq!(decision.resolved_mode, RecallResolvedMode::Work);
        assert_eq!(session.resolution_reason, "explicit-override");
        assert_eq!(
            session.judged_mode, None,
            "an explicit turn spends the judgment unheard"
        );
    }

    #[test]
    fn an_explicit_mixed_mode_resolves_mixed_on_every_path() {
        let mut session = session(RecallResolvedMode::Conversation, 0);
        session.judge_mode(RecallResolvedMode::Work);
        let decision = session.evaluate(RecallRequestedMode::Mixed, facts("general", false));

        assert_eq!(decision.resolved_mode, RecallResolvedMode::Mixed);
        assert_eq!(session.resolution_reason, "explicit-override");

        let applied =
            apply_requested_mode(&projection(), RecallRequestedMode::Mixed, "now".to_owned());

        assert_eq!(applied.resolved_mode, RecallResolvedMode::Mixed);
        assert_eq!(applied.resolution_reason, "explicit-override");

        let fresh = RecallPolicySession::fresh(&applied);

        assert_eq!(fresh.resolved_mode, RecallResolvedMode::Mixed);
        assert_eq!(fresh.resolution_reason, "explicit-override");
    }

    #[test]
    fn a_judged_mode_survives_the_session_file() {
        let mut stored = session(RecallResolvedMode::Conversation, 0);
        stored.judge_mode(RecallResolvedMode::Work);
        let written = serde_json::to_string(&stored).expect("session serializes");
        let read: RecallPolicySession =
            serde_json::from_str(&written).expect("written session parses");
        assert_eq!(read.judged_mode, Some(RecallResolvedMode::Work));
        let older = written.replace(r#""judged_mode":"work","#, "");
        assert_ne!(
            older, written,
            "an older session file carries no judged_mode"
        );
        let read_older: RecallPolicySession =
            serde_json::from_str(&older).expect("older session parses");
        assert_eq!(read_older.judged_mode, None);
    }
    fn planned_facts(action: protocol::RecallPlanAction) -> RecallPolicyFacts {
        let mut input = facts("general", false);
        input.query_plan = Some(protocol::RecallQueryPlan {
            action,
            query: "What about its limits?\nOrchard retrieval policy".into(),
            intent: "memory_lookup".into(),
            subject_terms: vec!["orchard".into(), "retrieval".into(), "limits".into()],
            source_turn_ids: vec!["user-1".into()],
            reason: "visible user subject".into(),
        });
        input
    }

    #[test]
    fn contextual_plan_preserves_natural_query_and_enables_conversation_search() {
        let mut session = session(RecallResolvedMode::Conversation, 0);
        let input = planned_facts(protocol::RecallPlanAction::Search);
        let expected = input.query_plan.as_ref().unwrap().query.clone();
        let decision = session.evaluate(RecallRequestedMode::Conversation, input);
        assert!(decision.action.refreshes());
        assert_eq!(decision.query, expected);
        assert_eq!(decision.intent, "memory_lookup");
    }

    #[test]
    fn quiet_and_recovery_outrank_contextual_actions() {
        let mut quiet = session(RecallResolvedMode::Conversation, 0);
        quiet.invalidate_after_compaction("Orchard retrieval policy");
        let decision = quiet.evaluate(
            RecallRequestedMode::Quiet,
            planned_facts(protocol::RecallPlanAction::Search),
        );
        assert!(matches!(decision.action, protocol::RecallAction::Clear));
        assert!(quiet.has_pending_recovery());

        let mut recovery = session(RecallResolvedMode::Conversation, 0);
        recovery.invalidate_after_compaction("Orchard retrieval policy");
        let decision = recovery.evaluate(
            RecallRequestedMode::Conversation,
            planned_facts(protocol::RecallPlanAction::Skip),
        );
        assert!(decision.action.refreshes());
        assert_eq!(
            decision.refresh_reason.as_deref(),
            Some("post-compaction-recovery")
        );
        assert!(decision.query.contains("orchard"));
    }

    #[test]
    fn explicit_id_lookup_cannot_be_replaced_or_skipped_by_a_plan() {
        for action in [
            protocol::RecallPlanAction::Skip,
            protocol::RecallPlanAction::Search,
        ] {
            let mut session = session(RecallResolvedMode::Conversation, 0);
            let mut input = planned_facts(action);
            input.query_route.intent = "memory_lookup".into();
            input.query_route.terms = vec!["memory".into(), "42".into()];
            let decision = session.evaluate(RecallRequestedMode::Conversation, input);
            assert!(decision.action.refreshes());
            assert!(decision.query.contains("42"));
            assert!(!decision.query.contains("Orchard"));
        }
    }

    #[test]
    fn a_skipped_new_subject_retires_old_working_evidence() {
        let mut session = session(RecallResolvedMode::Conversation, 0);
        session.requested_mode = RecallRequestedMode::Auto;
        session.complete_refresh(
            protocol::RecallRefreshCompletion {
                query_terms: vec!["orchard".into(), "retrieval".into(), "policy".into()],
                refresh_reason: "explicit-lookup".into(),
                entries: 1,
                has_working_set: true,
                warning: None,
            },
            "before".into(),
        );
        let mut input = planned_facts(protocol::RecallPlanAction::Skip);
        input.working_set_present = true;
        let plan = input.query_plan.as_mut().unwrap();
        plan.intent = "general".into();
        plan.query = "We adopted a rabbit named Juniper.".into();
        plan.subject_terms = vec!["adopted".into(), "rabbit".into(), "juniper".into()];
        let decision = session.evaluate(RecallRequestedMode::Auto, input);

        assert!(decision.action.clears_working_set());
        assert!(!decision.action.refreshes());
        assert_eq!(session.projection("after".into()).working_set_entries, 0);
    }

    #[test]
    fn ordinary_memory_words_do_not_override_a_judged_skip() {
        let mut session = session(RecallResolvedMode::Conversation, 0);
        let mut input = planned_facts(protocol::RecallPlanAction::Skip);
        input.query_route.intent = "memory_lookup".into();
        input.query_route.terms = vec!["remember".into(), "jasmine".into(), "tea".into()];
        let decision = session.evaluate(RecallRequestedMode::Auto, input);

        assert!(!decision.action.refreshes());
    }

    #[test]
    fn a_skip_plan_with_a_canon_name_searches_in_conversation_mode() {
        let mut session = session(RecallResolvedMode::Conversation, 0);
        let mut input = planned_facts(protocol::RecallPlanAction::Skip);
        input.query_route.recognized_entities = vec!["orchard".into()];
        let decision = session.evaluate(RecallRequestedMode::Conversation, input);

        assert!(decision.action.refreshes());
    }

    #[test]
    fn a_skip_plan_with_a_canon_name_searches_in_auto_conversation_mode() {
        let mut named = session(RecallResolvedMode::Conversation, 0);
        let mut input = planned_facts(protocol::RecallPlanAction::Skip);
        input.query_route.recognized_entities = vec!["orchard".into()];
        let decision = named.evaluate(RecallRequestedMode::Auto, input);

        assert_eq!(decision.resolved_mode, RecallResolvedMode::Conversation);
        assert!(decision.action.refreshes());

        let mut unnamed = session(RecallResolvedMode::Conversation, 0);
        let decision = unnamed.evaluate(
            RecallRequestedMode::Auto,
            planned_facts(protocol::RecallPlanAction::Skip),
        );

        assert!(!decision.action.refreshes());
    }

    #[test]
    fn a_skip_plan_with_a_canon_name_stays_a_skip_in_work_mode() {
        let mut session = session(RecallResolvedMode::Work, 0);
        let mut input = planned_facts(protocol::RecallPlanAction::Skip);
        input.query_route.recognized_entities = vec!["orchard".into()];
        let decision = session.evaluate(RecallRequestedMode::Work, input);

        assert!(!decision.action.refreshes());
    }

    fn refreshed_session(
        requested_mode: RecallRequestedMode,
        resolved_mode: RecallResolvedMode,
    ) -> RecallPolicySession {
        let mut session = session(resolved_mode, 0);
        session.requested_mode = requested_mode;
        session.complete_refresh(
            protocol::RecallRefreshCompletion {
                query_terms: vec!["orchard".into(), "retrieval".into(), "policy".into()],
                refresh_reason: "query-plan-search".into(),
                entries: 1,
                has_working_set: true,
                warning: None,
            },
            "before".into(),
        );
        session
    }

    fn plain_message(action: protocol::RecallPlanAction) -> RecallPolicyFacts {
        let mut input = planned_facts(action);
        input.working_set_present = true;
        let plan = input.query_plan.as_mut().unwrap();
        plan.intent = "general".into();
        plan.query = "The orchard retrieval policy has limits.".into();
        input
    }

    #[test]
    fn requested_conversation_searches_a_skip_plan_with_the_message_text() {
        let mut session = refreshed_session(
            RecallRequestedMode::Conversation,
            RecallResolvedMode::Conversation,
        );
        let decision = session.evaluate(
            RecallRequestedMode::Conversation,
            plain_message(protocol::RecallPlanAction::Skip),
        );

        assert!(decision.action.refreshes());
        assert_eq!(
            decision.refresh_reason.as_deref(),
            Some("conversation-searches-each-message")
        );
        assert_eq!(decision.query, "The orchard retrieval policy has limits.");
    }

    #[test]
    fn requested_conversation_searches_a_reuse_plan() {
        let mut session = refreshed_session(
            RecallRequestedMode::Conversation,
            RecallResolvedMode::Conversation,
        );
        let decision = session.evaluate(
            RecallRequestedMode::Conversation,
            plain_message(protocol::RecallPlanAction::Reuse),
        );

        assert!(decision.action.refreshes());
        assert_eq!(
            decision.refresh_reason.as_deref(),
            Some("conversation-searches-each-message")
        );
    }

    #[test]
    fn auto_resolved_to_conversation_keeps_a_skip_plan_a_skip() {
        let mut session =
            refreshed_session(RecallRequestedMode::Auto, RecallResolvedMode::Conversation);
        let decision = session.evaluate(
            RecallRequestedMode::Auto,
            plain_message(protocol::RecallPlanAction::Skip),
        );

        assert_eq!(decision.resolved_mode, RecallResolvedMode::Conversation);
        assert!(!decision.action.refreshes());
    }

    #[test]
    fn requested_work_keeps_a_skip_plan_a_skip() {
        let mut session = refreshed_session(RecallRequestedMode::Work, RecallResolvedMode::Work);
        let decision = session.evaluate(
            RecallRequestedMode::Work,
            plain_message(protocol::RecallPlanAction::Skip),
        );

        assert!(!decision.action.refreshes());
    }

    #[test]
    fn requested_conversation_lets_a_specific_reason_win() {
        let mut session = refreshed_session(
            RecallRequestedMode::Conversation,
            RecallResolvedMode::Conversation,
        );
        let mut input = plain_message(protocol::RecallPlanAction::Skip);
        input.active_project = Some("orchard".into());
        let decision = session.evaluate(RecallRequestedMode::Conversation, input);

        assert!(decision.action.refreshes());
        assert_eq!(
            decision.refresh_reason.as_deref(),
            Some("active-project-change")
        );
    }

    #[test]
    fn project_boundary_clears_even_when_plan_reuses() {
        let mut session = session(RecallResolvedMode::Work, 0);
        session.active_project = Some("orchard".into());
        let mut input = planned_facts(protocol::RecallPlanAction::Reuse);
        input.active_project = Some("harbor".into());
        let decision = session.evaluate(RecallRequestedMode::Work, input);
        assert!(matches!(decision.action, protocol::RecallAction::Clear));
    }
}

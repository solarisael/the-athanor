use super::*;
use futures_util::FutureExt;
use serde::Deserialize;

pub(super) use super::delivery::{Lesson, LessonPlan, Selection};

type SieveDecision = (Option<std::collections::HashSet<u64>>, Value);
type SieveFuture =
    futures_util::future::Shared<futures_util::future::BoxFuture<'static, SieveDecision>>;
pub(super) type SieveCache = std::collections::VecDeque<(String, SieveFuture)>;

pub(super) fn sieve_once(
    cache: &mut SieveCache,
    state: &AppState,
    request: &ContextPrepareRequest,
    candidates: &[&Lesson],
    deadline: u64,
    cancellation: CancellationToken,
) -> SieveFuture {
    let mut digest = Sha256::new();
    digest.update(request.prompt.as_bytes());
    for lesson in candidates {
        digest.update(lesson.id.to_be_bytes());
        digest.update(lesson.family.as_bytes());
        digest.update(Sha256::digest(lesson.body.as_bytes()));
    }
    let key = format!("{}\0{:x}", request.turn_id, digest.finalize());
    if let Some((_, decision)) = cache.iter().find(|(existing, _)| existing == &key) {
        return decision.clone();
    }
    let owned_state = state.clone();
    let query = request.prompt.clone();
    let credential = request.credential.clone();
    // A registry ID is unique only within its family. Jev returns positions in this packet.
    let candidates = candidates
        .iter()
        .enumerate()
        .map(|(index, lesson)| json!({"id":index,"body":lesson.body}))
        .collect();
    let task = state.tasks.spawn(async move {
        tokio::select! {
            _ = cancellation.cancelled() => (None, json!({"status":"refused","reason":"cancelled","fallbackUsed":true})),
            _ = owned_state.cancellation.cancelled() => (None, json!({"status":"refused","reason":"cancelled","fallbackUsed":true})),
            decision = score_sieve(&owned_state, &query, &credential, candidates, deadline) => decision,
        }
    });
    let decision = async move {
        task.await.unwrap_or_else(|_| {
            (
                None,
                json!({"status":"failed","reason":"sieve-failed","fallbackUsed":true}),
            )
        })
    }
    .boxed()
    .shared();
    cache.push_back((key, decision.clone()));
    if cache.len() > 64 {
        cache.pop_front();
    }
    decision
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(super) struct LessonPlanRequest {
    pub turn_id: String,
    pub active_project: Option<String>,
    pub manager_available: bool,
    pub deadline: u64,
    pub native_user: bool,
    pub capabilities: Capabilities,
}

pub(super) async fn select(
    state: &AppState,
    request: LessonPlanRequest,
) -> Result<LessonPlan, String> {
    let rows = match state.hallway_pool.as_ref() {
        Some(pool) => akasha::lesson_delivery_rows(
            pool,
            &state.config.room,
            request.active_project.as_deref(),
        )
        .await
        .map_err(|error| format!("lesson selection failed: {error}"))?,
        None => Vec::new(),
    };
    let requires_credential = requires_credential(state, &request).await;
    let mode = state.runtime.lock().await.policy.projection.resolved_mode;

    Ok(LessonPlan::new(request, rows, mode, requires_credential))
}

async fn requires_credential(state: &AppState, request: &LessonPlanRequest) -> bool {
    if request.capabilities.automatic_recall
        && request.capabilities.top_level
        && crate::judgment::orihon_policy(
            &state.config.room_dir,
            state.config.house_dir.as_deref(),
            &state.config.room,
        )
        .await["approved"]
            == true
    {
        return true;
    }
    let mut policies = Vec::new();
    if request.capabilities.automatic_recall {
        policies.push(JudgmentRequest::RecallPolicy {
            grant: RecallGrantKind::Recall,
        });
    }
    if request.capabilities.top_level {
        policies.push(JudgmentRequest::RecallPolicy {
            grant: RecallGrantKind::Lessons,
        });
    }
    if request.native_user {
        policies.push(JudgmentRequest::ModePolicy);
        policies.push(JudgmentRequest::VerdictPolicy);
    }
    futures_util::future::join_all(policies.into_iter().map(|request| async move {
        let typesafe_only = matches!(&request, JudgmentRequest::RecallPolicy { .. });
        match judge(state, request).await {
            Ok(policy) => {
                policy["approved"] == true && (typesafe_only || policy["provider"] == "typesafe")
            }
            Err(_) => false,
        }
    }))
    .await
    .into_iter()
    .any(|required| required)
}

pub(super) fn normalized_project(project: &str) -> String {
    project
        .split_whitespace()
        .collect::<Vec<_>>()
        .join("-")
        .to_lowercase()
}

fn strings(value: &Value) -> Vec<String> {
    array(value)
        .iter()
        .filter_map(Value::as_str)
        .filter(|value| !value.is_empty())
        .map(str::to_owned)
        .collect()
}

fn scoped(row: &Value, active_project: Option<&str>) -> Option<Vec<String>> {
    let language_bound = !array(&row["languageKeys"]).is_empty();
    let project_bound = row["type"] == "project" && !text(&row["project"]).is_empty();
    let same_project = normalized_project(text(&row["project"]))
        == normalized_project(active_project.unwrap_or_default());
    let mut scope = strings(&row["triggerScope"]);
    if language_bound || (project_bound && !same_project) {
        scope.retain(|scope| scope != "text");
    }
    if (language_bound || project_bound) && scope.is_empty() {
        scope.push("tool".into());
    }
    if !scope.is_empty()
        && !scope
            .iter()
            .any(|scope| scope == "text" || scope == "tool" || scope.starts_with("tool:"))
    {
        return None;
    }
    Some(scope)
}

pub(super) fn rule(row: &Value, active_project: Option<&str>) -> Option<Value> {
    if !array(&row["tags"]).iter().any(|tag| tag == "ttsr-approved") {
        return None;
    }
    let condition = strings(&row["condition"]);
    let ast_condition = strings(&row["astCondition"]);
    if condition.is_empty() && ast_condition.is_empty() {
        return None;
    }
    let scope = scoped(row, active_project)?;
    let mut identity = vec![
        format!("\"condition\":{}", json!(condition)),
        format!("\"astCondition\":{}", json!(ast_condition)),
        format!("\"scope\":{}", json!(scope)),
    ];
    for (name, key) in [
        ("project", "project"),
        ("languageKeys", "languageKeys"),
        ("mode", "interruptMode"),
        ("body", "lesson"),
    ] {
        if let Some(value) = row.get(key) {
            identity.push(format!("\"{name}\":{value}"));
        }
    }
    let digest = format!(
        "{:x}",
        Sha256::digest(format!("{{{}}}", identity.join(",")).as_bytes())
    );
    let path = format!("athanor://lessons/{}/{}", text(&row["type"]), row["id"]);
    let mut content = vec![
        text(&row["title"]).to_owned(),
        text(&row["lesson"]).to_owned(),
    ];
    if !text(&row["proofPattern"]).is_empty() {
        content.push(format!("Proof pattern: {}", text(&row["proofPattern"])));
    }
    content.retain(|part| !part.is_empty());
    let mut rule = json!({"name":format!("athanor-{}-{}-{}",text(&row["type"]),row["id"],&digest[..12]),"path":path,"content":content.join("\n\n"),"description":row["title"],"interruptMode":if row["interruptMode"] == "remind" {"never"} else {"always"},"_source":{"provider":"athanor-lessons","providerName":"The Athanor","path":path,"level":"native"}});
    for (key, values) in [
        ("condition", condition),
        ("astCondition", ast_condition),
        ("scope", scope),
        ("globs", globs(row)),
    ] {
        if !values.is_empty() {
            rule[key] = json!(values);
        }
    }
    Some(rule)
}

fn globs(row: &Value) -> Vec<String> {
    let mut extensions = Vec::new();
    for key in strings(&row["languageKeys"]) {
        let family = key.trim().to_lowercase();
        let mut family = family.as_str();
        while let Some((base, version)) = family.rsplit_once('-') {
            if version.is_empty() || !version.bytes().all(|byte| byte.is_ascii_digit()) {
                break;
            }
            family = base;
        }
        for extension in language_extensions(family) {
            if !extensions.contains(extension) {
                extensions.push(*extension);
            }
        }
    }
    let project = normalized_project(text(&row["project"]));
    let prefix = if project.is_empty() {
        "**".into()
    } else {
        format!("**/{project}/**")
    };
    if extensions.is_empty() {
        return if project.is_empty() {
            Vec::new()
        } else {
            vec![prefix]
        };
    }
    extensions
        .into_iter()
        .map(|extension| format!("{prefix}/*.{extension}"))
        .collect()
}

fn language_extensions(language: &str) -> &'static [&'static str] {
    const EXTENSIONS: &[(&str, &[&str])] = &[
        ("rust", &["rs"]),
        ("typescript", &["ts", "tsx", "mts", "cts"]),
        ("javascript", &["js", "jsx", "mjs", "cjs"]),
        ("python", &["py"]),
        ("powershell", &["ps1", "psm1", "psd1"]),
        ("shell", &["sh", "bash"]),
        ("sql", &["sql"]),
        ("css", &["css", "scss", "sass", "less"]),
        ("html", &["html", "htm"]),
        ("markdown", &["md", "mdx"]),
        ("go", &["go"]),
        ("ruby", &["rb"]),
        ("java", &["java"]),
        ("c", &["c", "h"]),
        ("cpp", &["cc", "cpp", "hpp"]),
        ("csharp", &["cs"]),
        ("lua", &["lua"]),
        ("zig", &["zig"]),
        ("gdscript", &["gd"]),
        ("glsl", &["glsl", "vert", "frag"]),
        ("wgsl", &["wgsl"]),
        ("bend", &["bend"]),
    ];
    EXTENSIONS
        .iter()
        .find(|(key, _)| *key == language)
        .map(|(_, extensions)| *extensions)
        .unwrap_or_default()
}

async fn score_sieve(
    state: &AppState,
    query: &str,
    credential: &Option<String>,
    candidates: Vec<Value>,
    deadline: u64,
) -> SieveDecision {
    let fallback = || {
        (
            None,
            json!({"status":"failed","reason":"sieve-failed","fallbackUsed":true}),
        )
    };
    let policy = judge(
        state,
        JudgmentRequest::RecallPolicy {
            grant: RecallGrantKind::Lessons,
        },
    )
    .await;
    let Ok(policy) = policy else {
        return fallback();
    };
    let deadline = judge_deadline(deadline);
    if policy["approved"] == true && deadline.is_none() {
        return (
            None,
            json!({"status":"refused","reason":"deadline","fallbackUsed":true}),
        );
    }
    let result = judge(
        state,
        JudgmentRequest::RecallRerank {
            grant: RecallGrantKind::Lessons,
            query: query.into(),
            context: Vec::new(),
            retrieval_candidates: candidates,
            rerank_candidates: None,
            credential: credential.clone(),
            deadline,
            exact_candidate_indexes: Vec::new(),
        },
    )
    .await;
    let Ok(result) = result else {
        return fallback();
    };
    if result["receipt"]["status"] != "active" {
        return (None, result["receipt"].clone());
    }
    let keep: std::collections::HashSet<u64> = array(&result["retrievalCandidates"])
        .iter()
        .filter_map(|lesson| lesson["id"].as_u64())
        .collect();
    (Some(keep), result["receipt"].clone())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unapproved_and_language_bound_triggers_do_not_gain_text_scope() {
        let mut row = json!({"id":1,"type":"coding","title":"Guard","lesson":"Body","condition":["reject"],"triggerScope":["text","tool:edit"],"languageKeys":["rust"]});
        assert!(rule(&row, None).is_none());
        row["tags"] = json!(["ttsr-approved"]);
        let prepared = rule(&row, None).unwrap();
        assert_eq!(prepared["scope"], json!(["tool:edit"]));
        assert_eq!(prepared["globs"], json!(["**/*.rs"]));
        row["languageKeys"] = json!(["bend-2"]);
        assert_eq!(rule(&row, None).unwrap()["globs"], json!(["**/*.bend"]));
        row["languageKeys"] = json!(["bend2"]);
        assert!(rule(&row, None).unwrap().get("globs").is_none());
    }

    #[test]
    fn project_trigger_text_scope_requires_the_observed_project() {
        let row = json!({"id":2,"type":"project","project":"target","title":"Guard","lesson":"Body",
            "condition":["reject"],"triggerScope":["text","tool:write"],"tags":["ttsr-approved"]});
        assert_eq!(
            rule(&row, Some("other")).unwrap()["scope"],
            json!(["tool:write"])
        );
        assert_eq!(
            rule(&row, Some("target")).unwrap()["scope"],
            json!(["text", "tool:write"])
        );
    }
}

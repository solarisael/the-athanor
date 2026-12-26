//! Select the evidence source before doing any personal retrieval.
use crate::F;
use dispatch_context::{require_active_spirit, sql, storage};
use hearth_ids::{RoomKey, Slug};
use presence::{Mode, PastTurn, PresenceFrame, RecallProfile};
use protocol::{RecallHit, commands::PrepareContext};
use std::{future::Future, num::NonZeroU16};

pub async fn context<'a, FL, FR, FP>(
    room: &RoomKey,
    request: &'a PrepareContext,
    profile: RecallProfile,
    familiar: impl FnOnce(&'a str) -> FL,
    recall: impl FnOnce(NonZeroU16) -> FR,
    past: impl FnOnce(()) -> FP,
) -> F<String>
where
    FL: Future<Output = F<String>>,
    FR: Future<Output = F<Vec<RecallHit>>>,
    FP: Future<Output = F<Vec<PastTurn>>>,
{
    if let Some(name) = &request.familiar {
        if profile.requested == Some(Mode::Quiet) {
            return Ok(String::new());
        }
        return familiar(name.as_str()).await;
    }

    let query = request.query.as_str();
    let bound = u16::try_from(profile.plan(query).limit()).map_err(storage)?;
    let (hits, turns) = match NonZeroU16::new(bound) {
        Some(limit) => (recall(limit).await?, past(()).await?),
        None => (Vec::new(), Vec::new()),
    };
    Ok(presence::prepare_with_profile(
        room,
        &profile,
        query,
        &hits,
        &turns,
        usize::from(request.max_bytes.get()),
    ))
}

fn role(name: &str) -> Option<&'static str> {
    match name.to_ascii_lowercase().as_str() {
        "cisma-kitten" | "faro-dragonling" | "caliper-fledgling" | "smol-scout" | "scout" => {
            Some("familiar-role:scout")
        }
        "sutura-kitten" | "talha-dragonling" | "kerf-fledgling" | "smol-executor" | "executor" => {
            Some("familiar-role:executor")
        }
        "tempera-kitten" | "crisol-dragonling" | "burr-fledgling" | "tester" => {
            Some("familiar-role:tester")
        }
        "prumo-kitten" | "fiel-dragonling" | "plumb-fledgling" | "verifier" => {
            Some("familiar-role:verifier")
        }
        "forja-kitten" | "lavra-dragonling" | "builder" => Some("familiar-role:builder"),
        _ => None,
    }
}

pub async fn lessons(
    pool: &sqlx::PgPool,
    actor: &akasha::Actor,
    name: &str,
    request: &PrepareContext,
) -> F<String> {
    let mut tx = pool.begin().await.map_err(sql)?;
    require_active_spirit(&mut *tx, actor, true).await?;
    // Interleave shared, specialist and project rows so one large family cannot
    // monopolize the frame. A multi-tag lesson is still a single row.
    let rows = sqlx::query_as::<_, (i64, String, String)>(
        "WITH candidates AS (
             SELECT id, title, body, CASE WHEN family='project' THEN 2
                    WHEN trigger_spec->'tags' ? 'familiar-role:shared' THEN 0 ELSE 1 END AS lane
             FROM lessons WHERE scope IN ('house', $1)
               AND octet_length(title) + octet_length(body) <= $4
               AND ((family='coding' AND (trigger_spec->'tags' ? 'familiar-role:shared'
                                          OR trigger_spec->'tags' ? $2))
                    OR (family='project' AND project=$3))
         ) SELECT id, title, body FROM candidates
           ORDER BY row_number() OVER (PARTITION BY lane ORDER BY id), lane LIMIT 48",
    )
    .bind(actor.room.as_str())
    .bind(role(name))
    .bind(request.project.as_ref().map(Slug::as_str))
    .bind(i32::from(request.max_bytes.get()))
    .fetch_all(&mut *tx)
    .await
    .map_err(sql)?;
    tx.commit().await.map_err(sql)?;
    Ok(
        PresenceFrame::room(&actor.room)
            .render_lessons(&rows, usize::from(request.max_bytes.get())),
    )
}

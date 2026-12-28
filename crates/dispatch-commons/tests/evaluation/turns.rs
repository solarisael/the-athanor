use super::{Desk, coding, fired};
use anyhow::Result;
use serde_json::json;
use sqlx::PgPool;

#[sqlx::test(migrations = false)]
async fn explicit_turns_use_defaults_and_overrides(pool: PgPool) -> Result<()> {
    let desk = Desk::open(pool).await?;
    let legacy = json!({"condition": ["danger"], "urgency": "remind", "repeat_cooldown_secs": 3600});
    let default = desk.arm("north", coding("default"), legacy.clone()).await?.get();
    let mut override_trigger = legacy;
    override_trigger["repeat_cooldown_turns"] = json!(2);
    let shorter = desk.arm("north", coding("shorter"), override_trigger).await?.get();
    let hit = json!([{"surface": "prose", "text": "danger"}]);

    for (turn, expected) in [
        (1, vec![(default, 1), (shorter, 1)]),
        (1, vec![]),
        (2, vec![]),
        (3, vec![(shorter, 2)]),
        (4, vec![(default, 2)]),
    ] {
        let reply = desk.evaluate_turn("watch", Some(turn), None, hit.clone()).await?;
        let observed: Vec<_> = fired(&reply).into_iter().map(|(id, _, _, n)| (id, n)).collect();
        assert_eq!(observed, expected, "turn {turn}");
    }

    let independent = desk.evaluate_turn("elsewhere", Some(1), None, hit).await?;
    assert_eq!(fired(&independent), [(default, "remind", "regex", 3), (shorter, "remind", "regex", 3)]);
    Ok(())
}

#[sqlx::test(migrations = false)]
async fn omitted_turns_count_misses_and_serialize_at_the_threshold(pool: PgPool) -> Result<()> {
    let desk = Desk::open(pool).await?;
    let trigger = json!({"condition": ["danger"], "urgency": "remind"});
    let id = desk.arm("north", coding("hint"), trigger).await?.get();
    let hit = json!([{"surface": "prose", "text": "danger"}]);
    let miss = json!([{"surface": "prose", "text": "safe"}]);
    let first = desk.evaluate("watch", None, hit.clone()).await?;
    assert_eq!(fired(&first), [(id, "remind", "regex", 1)]);
    assert!(fired(&desk.evaluate("watch", None, miss).await?).is_empty());
    assert!(fired(&desk.evaluate("watch", None, hit.clone()).await?).is_empty());

    let (one, two) = tokio::try_join!(
        desk.evaluate("watch", None, hit.clone()),
        desk.evaluate("watch", None, hit),
    )?;
    let observed: Vec<_> = fired(&one).into_iter().chain(fired(&two)).collect();
    assert_eq!(observed, [(id, "remind", "regex", 2)]);
    let turns: Vec<i64> = sqlx::query_scalar(
        "SELECT turn_seq FROM lesson_trigger_events WHERE session_id = 'watch' ORDER BY id",
    )
    .fetch_all(&desk.pool)
    .await?;
    assert_eq!(turns, [1, 4]);
    Ok(())
}

#[sqlx::test(migrations = false)]
async fn quiet_mode_evaluations_advance_omitted_turns(pool: PgPool) -> Result<()> {
    let desk = Desk::open(pool).await?;
    let trigger = json!({"condition": ["danger"], "urgency": "remind"});
    let id = desk.arm("north", coding("hint"), trigger).await?.get();
    let hit = json!([{"surface": "prose", "text": "danger"}]);
    let first = desk.evaluate("watch", None, hit.clone()).await?;
    assert_eq!(fired(&first), [(id, "remind", "regex", 1)]);

    sqlx::query(
        "INSERT INTO room_settings(room,key,value_json)
         VALUES ('north','recall-mode','{\"mode\":\"quiet\"}'::jsonb)",
    )
    .execute(&desk.pool)
    .await?;

    for _ in 2..4 {
        let quiet = desk.evaluate("watch", None, hit.clone()).await?;
        assert!(fired(&quiet).is_empty());
    }
    sqlx::query("DELETE FROM room_settings WHERE room='north' AND key='recall-mode'")
        .execute(&desk.pool)
        .await?;

    let fourth = desk.evaluate("watch", None, hit).await?;
    assert_eq!(fired(&fourth), [(id, "remind", "regex", 2)]);
    Ok(())
}

#[sqlx::test(migrations = false)]
async fn surface_reminders_stay_once_per_session_across_turns(pool: PgPool) -> Result<()> {
    let desk = Desk::open(pool).await?;
    let mut note = coding("evidence");
    note["tags"] = json!(["stage-prove"]);
    let scope = super::CommonsOrRoomKey::parse("north")?;
    let id = super::store::write(&desk.pool, &scope, &serde_json::from_value(note)?).await?.id;
    let contact = json!([{"surface": "tool", "name": "bash", "text": "cargo test -p api"}]);

    let first = desk.evaluate_turn("watch", Some(1), None, contact.clone()).await?;
    assert_eq!(fired(&first), [(id, "remind", "surface", 1)]);
    for turn in 2..=7 {
        let repeated = desk.evaluate_turn("watch", Some(turn), None, contact.clone()).await?;
        assert!(fired(&repeated).is_empty(), "turn {turn}");
    }

    let elsewhere = desk.evaluate_turn("elsewhere", Some(1), None, contact).await?;
    assert_eq!(fired(&elsewhere), [(id, "remind", "surface", 2)]);
    Ok(())
}

#[sqlx::test(migrations = false)]
async fn install_preserves_legacy_ledger_rows(pool: PgPool) -> Result<()> {
    let desk = Desk::open(pool).await?;
    let trigger = json!({"condition": ["danger"], "urgency": "remind"});
    let id = desk.arm("north", coding("legacy"), trigger).await?.get();
    sqlx::raw_sql(
        "ALTER TABLE lesson_trigger_events DROP COLUMN turn_seq;
         DROP TABLE lesson_evaluation_turns;",
    )
    .execute(&desk.pool)
    .await?;

    sqlx::query(
        "INSERT INTO lesson_trigger_events
            (lesson_id, room, session_id, surface, pattern_kind, matched_pattern, urgency)
         VALUES ($1, 'north', 'watch', 'prose', 'regex', 'danger', 'remind')",
    )
    .bind(id)
    .execute(&desk.pool)
    .await?;

    lessons::install(&desk.pool).await?;
    let hit = json!([{"surface": "prose", "text": "danger"}]);
    let reply = desk.evaluate("watch", None, hit).await?;
    assert_eq!(fired(&reply), [(id, "remind", "regex", 2)]);

    lessons::install(&desk.pool).await?;
    let turns: Vec<Option<i64>> = sqlx::query_scalar(
        "SELECT turn_seq FROM lesson_trigger_events WHERE session_id = 'watch' ORDER BY id",
    )
    .fetch_all(&desk.pool)
    .await?;
    assert_eq!(turns, [None, Some(1)]);
    Ok(())
}

//! Lesson evaluation through the typed door, against the real store and ledger.

use anyhow::{Result, bail};
use dispatch_context::Context;
use hearth_ids::{CommonsOrRoomKey, OperatorKey, PositiveId, RoomKey, Slug};
use lessons::store;
use protocol::{ClientCommand, ClientEnvelope};
use serde_json::{Value, json};
use sqlx::PgPool;

struct Desk {
    pool: PgPool,
    actor: akasha::Actor,
    house_id: Slug,
    insula: insula::Insula,
}

impl Desk {
    async fn open(pool: PgPool) -> Result<Self> {
        sqlx::raw_sql(include_str!("../../../substrate/schema_v1.sql"))
            .execute(&pool)
            .await?;
        lessons::install(&pool).await?;
        sqlx::raw_sql(
            "INSERT INTO operators(operator_key,display_name) VALUES ('reader','Reader');
             INSERT INTO spirits(room,operator_key,spirit_name) VALUES ('north','reader','North')",
        )
        .execute(&pool)
        .await?;

        let house_id = Slug::parse("port")?;
        Ok(Self {
            actor: akasha::Actor {
                room: RoomKey::parse("north")?,
                operator: OperatorKey::parse("reader")?,
            },
            insula: insula::Insula::new(pool.clone(), house_id.clone()),
            house_id,
            pool,
        })
    }

    async fn arm(&self, scope: &str, lesson: Value, trigger: Value) -> Result<PositiveId> {
        let scope = CommonsOrRoomKey::parse(scope)?;
        let lesson = store::write(&self.pool, &scope, &serde_json::from_value(lesson)?).await?;
        let id = PositiveId::parse(lesson.id)?;
        let trigger = serde_json::from_value(trigger)?;
        store::set_trigger(&self.pool, &scope, id, Some(&trigger)).await?;
        Ok(id)
    }

    async fn evaluate(
        &self,
        session: &str,
        project: Option<&str>,
        surfaces: Value,
    ) -> Result<Value> {
        let frame: ClientEnvelope = serde_json::from_value(json!({
            "meta": {"room": "north", "request_id": "550e8400-e29b-41d4-a716-446655440000"},
            "command": {
                "type": "commons",
                "action": "lessons_evaluate",
                "session_id": session,
                "project": project,
                "surfaces": surfaces,
            },
        }))?;
        let ClientCommand::Commons(command) = &frame.command else {
            bail!("expected a commons command")
        };
        let ctx = Context {
            pool: &self.pool,
            actor: &self.actor,
            house_id: &self.house_id,
            insula: &self.insula,
            frame: &frame,
        };
        let reply = dispatch_commons::execute(&ctx, command, None).await?;
        Ok(serde_json::to_value(reply)?)
    }

    async fn ledger_rows(&self, session: &str) -> Result<i64> {
        Ok(
            sqlx::query_scalar("SELECT count(*) FROM lesson_trigger_events WHERE session_id = $1")
                .bind(session)
                .fetch_one(&self.pool)
                .await?,
        )
    }
}

fn coding(slug: &str) -> Value {
    json!({"family": "coding", "slug": slug, "title": "Care", "body": "coil the rope"})
}

fn tool(name: &str, path: &str, text: &str) -> Value {
    json!({"surface": "tool", "name": name, "path": path, "text": text})
}

/// Each fire as (lesson ID, urgency, pattern kind, fires).
fn fired(reply: &Value) -> Vec<(i64, &str, &str, i64)> {
    reply["fired"]
        .as_array()
        .unwrap()
        .iter()
        .map(|fire| {
            (
                fire["lesson_id"].as_i64().unwrap(),
                fire["urgency"].as_str().unwrap(),
                fire["pattern_kind"].as_str().unwrap(),
                fire["fires"].as_i64().unwrap(),
            )
        })
        .collect()
}

#[sqlx::test(migrations = false)]
async fn a_cooldown_quiets_reminders_but_never_a_block(pool: PgPool) -> Result<()> {
    let desk = Desk::open(pool).await?;
    let once = json!({"condition": ["danger"]});
    let once = desk.arm("north", coding("once"), once).await?.get();
    let tree = json!({"ast_condition": ["danger($A)"], "repeat_cooldown_secs": 3600});
    let tree = desk.arm("house", coding("tree"), tree).await?.get();
    let hint = json!({"condition": ["danger"], "urgency": "remind", "repeat_cooldown_secs": 3600});
    let hint = desk.arm("north", coding("hint"), hint).await?.get();
    let violation = json!([tool("edit", "src/a.ts", "danger(rope);")]);

    let first = desk.evaluate("watch", None, violation.clone()).await?;
    assert_eq!(
        fired(&first),
        [
            (once, "block", "regex", 1),
            (tree, "block", "ast", 1),
            (hint, "remind", "regex", 1),
        ]
    );

    for _ in 0..2 {
        let again = desk.evaluate("watch", None, violation.clone()).await?;
        assert_eq!(
            fired(&again),
            [(once, "block", "regex", 1), (tree, "block", "ast", 1)]
        );
    }
    let clean = json!([tool("edit", "src/a.ts", "coil(rope);")]);
    let clean = desk.evaluate("watch", None, clean).await?;
    assert!(fired(&clean).is_empty(), "{clean}");
    assert_eq!(desk.ledger_rows("watch").await?, 3);

    let elsewhere = desk.evaluate("dusk", None, violation).await?;
    assert_eq!(
        fired(&elsewhere),
        [
            (once, "block", "regex", 2),
            (tree, "block", "ast", 2),
            (hint, "remind", "regex", 2),
        ]
    );
    Ok(())
}

#[sqlx::test(migrations = false)]
async fn a_repeated_block_still_obeys_its_scope_and_current_policy(pool: PgPool) -> Result<()> {
    let desk = Desk::open(pool).await?;
    let lesson = json!({
        "family": "project", "project": "demo", "slug": "shader",
        "title": "Care", "body": "coil the rope",
    });
    let trigger = |urgency: &str| {
        json!({
            "condition": ["danger"],
            "trigger_scope": [{"named_tool_path": {"tool": "edit", "glob": "**/*.wgsl"}}],
            "urgency": urgency,
        })
    };
    let id = desk.arm("house", lesson, trigger("block")).await?;
    let shader = json!([tool("edit", "/repo/src/a.wgsl", "danger")]);
    let blocked = [(id.get(), "block", "regex", 1)];

    for _ in 0..2 {
        let reply = desk.evaluate("watch", Some("demo"), shader.clone()).await?;
        assert_eq!(fired(&reply), blocked);
    }
    for (project, surface) in [
        (Some("other"), shader[0].clone()),
        (None, shader[0].clone()),
        (Some("demo"), tool("write", "/repo/src/a.wgsl", "danger")),
        (Some("demo"), tool("edit", "/repo/src/a.glsl", "danger")),
        (Some("demo"), json!({"surface": "prose", "text": "danger"})),
    ] {
        let case = format!("{project:?} {surface}");
        let reply = desk.evaluate("watch", project, json!([surface])).await?;
        assert!(fired(&reply).is_empty(), "{case}");
    }

    // An omitted urgency means block.
    sqlx::query("UPDATE lessons SET trigger_spec = trigger_spec #- '{trigger,urgency}'")
        .execute(&desk.pool)
        .await?;
    let reply = desk.evaluate("watch", Some("demo"), shader.clone()).await?;
    assert_eq!(fired(&reply), blocked);

    let house = CommonsOrRoomKey::Commons;
    let reminder = serde_json::from_value(trigger("remind"))?;
    for policy in [Some(&reminder), None] {
        store::set_trigger(&desk.pool, &house, id, policy).await?;
        let reply = desk.evaluate("watch", Some("demo"), shader.clone()).await?;
        assert!(fired(&reply).is_empty(), "{reply}");
    }
    assert_eq!(desk.ledger_rows("watch").await?, 1);
    Ok(())
}

#[sqlx::test(migrations = false)]
async fn simultaneous_violations_all_block_on_one_ledger_row(pool: PgPool) -> Result<()> {
    let desk = Desk::open(pool).await?;
    let trigger = json!({"condition": ["danger"], "repeat_cooldown_secs": 3600});
    let id = desk.arm("north", coding("once"), trigger).await?.get();
    let violation = json!([{"surface": "prose", "text": "danger"}]);

    let (one, two) = tokio::try_join!(
        desk.evaluate("watch", None, violation.clone()),
        desk.evaluate("watch", None, violation),
    )?;
    for reply in [one, two] {
        assert_eq!(fired(&reply), [(id, "block", "regex", 1)]);
    }
    assert_eq!(desk.ledger_rows("watch").await?, 1);
    Ok(())
}

#[sqlx::test(migrations = false)]
async fn the_door_bounds_surfaces_and_answers_in_the_agreed_shape(pool: PgPool) -> Result<()> {
    let desk = Desk::open(pool).await?;
    let trigger = json!({"ast_condition": ["danger($A)"]});
    let id = desk.arm("north", coding("tree"), trigger).await?.get();

    for count in [0, 17] {
        let surfaces = vec![tool("edit", "src/a.ts", "danger(rope);"); count];
        let refused = desk
            .evaluate("watch", None, surfaces.into())
            .await
            .unwrap_err()
            .downcast::<serde_json::Error>()?;
        assert!(
            refused.to_string().contains("1-16 lesson surfaces"),
            "{count}: {refused}"
        );
    }
    assert_eq!(desk.ledger_rows("watch").await?, 0);

    // Markdown has no grammar here, so only the second surface can be checked.
    let mut surfaces = vec![tool("edit", "notes.md", "danger(rope);")];
    surfaces.resize(16, tool("edit", "src/a.ts", "danger(rope);"));
    let reply = desk.evaluate("watch", None, surfaces.into()).await?;
    assert_eq!(
        reply,
        json!({
            "action": "lessons_evaluate",
            "fired": [{
                "lesson_id": id,
                "family": "coding",
                "title": "Care",
                "body": "coil the rope",
                "urgency": "block",
                "pattern_kind": "ast",
                "matched_pattern": "danger($A)",
                "fires": 1,
            }],
            "ast_unavailable": 1,
        })
    );
    Ok(())
}

use super::{F, Projects};
use dispatch_context::{require_active_spirit, sql};

#[derive(sqlx::FromRow)]
struct Entry {
    id: i64,
    title: String,
    stage: String,
    body: Option<String>,
    rule: Option<String>,
}

impl Projects<'_> {
    pub(super) async fn index(&self, budget: usize) -> F<String> {
        let Some(project) = self.active.as_ref().filter(|_| !self.shown) else {
            return Ok(String::new());
        };
        let mut tx = self.pool.begin().await.map_err(sql)?;
        require_active_spirit(&mut *tx, self.actor, true).await?;
        let entries: Vec<Entry> = sqlx::query_as(
            "WITH cards AS (
               SELECT id, title, coalesce(trigger_spec->>'stage',
                  (SELECT substr(tag,7) FROM jsonb_array_elements_text(trigger_spec->'tags') tag
                   WHERE tag LIKE 'stage-%' LIMIT 1), '-') AS stage, body, rule,
                  coalesce((trigger_spec->>'stage'='start' OR trigger_spec->'tags' ? 'stage-start')
                       AND trigger_spec->'tags' ? 'type-project-map', false) AS map
               FROM lessons WHERE scope IN ('house',$1) AND project=$2 AND authority_state='active'
             ) SELECT id, title, stage, CASE WHEN map THEN body END AS body, rule
               FROM cards ORDER BY map DESC, id LIMIT 16",
        )
        .bind(self.actor.room.as_str())
        .bind(project.as_str())
        .fetch_all(&mut *tx)
        .await
        .map_err(sql)?;
        let text = render(project.as_str(), &entries, budget.saturating_sub(128));
        if text.is_empty() {
            return Ok(text);
        }
        // Concurrent opening turns cannot both deliver the index. A tool switch
        // during retrieval must not mark the new project as already delivered.
        let claim = sqlx::query(
            "INSERT INTO lesson_projects AS p(room,session_id,project,pinned,shown) VALUES ($1,$2,$3,$4,true)
             ON CONFLICT (room,session_id) DO UPDATE SET shown=true
             WHERE NOT p.shown AND p.project=excluded.project",
        ).bind(self.actor.room.as_str()).bind(self.session).bind(project.as_str()).bind(self.pinned)
            .execute(&mut *tx).await.map_err(sql)?;
        tx.commit().await.map_err(sql)?;
        Ok(if claim.rows_affected() == 1 {
            text
        } else {
            String::new()
        })
    }
}

fn render(project: &str, entries: &[Entry], budget: usize) -> String {
    let mut text = format!("\n\n## Project: {project}");
    let mut map = None;
    let header = text.len();
    for entry in entries {
        let title = entry
            .title
            .replace(['\r', '\n', '\u{2028}', '\u{2029}'], " ");
        let line = format!("\n[{}] ({}) {title}", entry.id, entry.stage);
        let size = text.len() + line.len();
        if size > 1200 || size > budget {
            break;
        }
        if text.len() == header && entry.body.is_some() {
            map = [entry.body.as_deref(), entry.rule.as_deref()]
                .into_iter()
                .flatten()
                .find(|body| size + 1 + body.len() <= budget);
        }
        if size + map.map_or(0, |body| body.len() + 1) > budget {
            break;
        }
        text.push_str(&line);
    }
    if let Some(body) = map {
        text.push('\n');
        text.push_str(body);
    }
    if text.len() == header {
        String::new()
    } else {
        text
    }
}

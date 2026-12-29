use super::{ask, frame, open, setup};
use anyhow::{Result, bail};
use protocol::{ServerEnvelope, ServerResponse, commands::continuity::Reply};
use serde_json::json;
use sqlx::PgPool;
use uuid::Uuid;

#[sqlx::test(migrations = false)]
async fn wake_fits_complete_drawers_in_the_correlated_frame(pool: PgPool) -> Result<()> {
    setup(&pool).await?;
    let north = open(&pool, "north", "reader")?;
    sqlx::raw_sql(
        "INSERT INTO anamnesis(room,kind,activation,title,ramp)
         SELECT 'north','pillar','wake','Harbour ' || n, 'quoted' FROM generate_series(1,11) n;",
    )
    .execute(&pool)
    .await?;
    let mut request = frame(
        "north",
        json!({"action":"anamnesis_read","mode":"wake","limit":2}),
    )?;
    request.meta.correlation_id = Some(serde_json::from_value(json!(Uuid::new_v4()))?);
    let measure = |response| {
        serde_json::to_vec(&ServerEnvelope::response(&request.meta, response))
            .map(|bytes| bytes.len())
    };
    let base = measure(north.execute(&request).await?)?;
    let pad = "雪\"".repeat((8192 - base) / 5) + &"x".repeat((8192 - base) % 5);
    sqlx::query("UPDATE anamnesis SET ramp = ramp || $1 WHERE title = 'Harbour 10'")
        .bind(&pad)
        .execute(&pool)
        .await?;
    let exact = north.execute(&request).await?;
    assert!(
        matches!(&exact, ServerResponse::Continuity(Reply::AnamnesisRead { omitted_drawers: 9, entries, .. }) if entries[1].ramp == format!("quoted{pad}"))
    );
    assert_eq!(measure(exact)?, 8192);
    sqlx::query("UPDATE anamnesis SET ramp = ramp || '!' WHERE title = 'Harbour 10'")
        .execute(&pool)
        .await?;
    let over = north.execute(&request).await?;
    assert!(
        matches!(&over, ServerResponse::Continuity(Reply::AnamnesisRead { omitted_drawers: 10, entries, .. }) if entries.len() == 1 && entries[0].title == "Harbour 11")
    );
    assert!(measure(over)? < 8192);
    Ok(())
}

#[sqlx::test(migrations = false)]
async fn large_first_drawer_remains_consultable_and_warnings_are_separate(
    pool: PgPool,
) -> Result<()> {
    setup(&pool).await?;
    let north = open(&pool, "north", "reader")?;
    sqlx::raw_sql(
        "INSERT INTO anamnesis(room,kind,activation,title,ramp) VALUES
         ('north','pillar','wake','Overlong',repeat('雪',4000)),
         ('north','cycle','wake','Blank','r'),('north','cycle','wake','Blank too','r'),
         ('south','pillar','wake','Private','r'),('north','pillar','fork','Fork','r')",
    )
    .execute(&pool)
    .await?;
    let wake = ask(
        &north,
        json!({"action":"anamnesis_read","mode":"wake","limit":1}),
    )
    .await?;
    assert!(
        matches!(wake, Reply::AnamnesisRead { entries, omitted_drawers:1, unverifiable, omitted_unverifiable:1 } if entries.is_empty() && unverifiable.len()==1)
    );
    let consult = ask(
        &north,
        json!({"action":"anamnesis_read","mode":"consult","query":"Overlong"}),
    )
    .await?;
    let Reply::AnamnesisRead {
        entries,
        omitted_drawers: 0,
        ..
    } = consult
    else {
        bail!("missing consult")
    };
    assert_eq!(entries[0].ramp, "雪".repeat(4000));
    Ok(())
}

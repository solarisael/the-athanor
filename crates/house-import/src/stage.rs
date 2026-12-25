use crate::{catalog, receipt, sequences};
use anyhow::{Context, Result, ensure};
use futures_util::TryStreamExt;
use lessons::store::Metadata;
use sha2::{Digest, Sha256};
use sqlx::{PgConnection, types::Json};

const MAPS: [&str; 8] = [
    include_str!("../sql/01.sql"),
    include_str!("../sql/02.sql"),
    include_str!("../sql/03.sql"),
    include_str!("../sql/04.sql"),
    include_str!("../sql/05.sql"),
    include_str!("../sql/06.sql"),
    include_str!("../sql/07.sql"),
    include_str!("../sql/08.sql"),
];

pub fn digest() -> String {
    let mut digest = Sha256::new();
    for sql in MAPS {
        digest.update(Sha256::digest(sql.as_bytes()));
    }

    format!("{:x}", digest.finalize())
}

pub async fn copy_snapshot(
    source: &mut PgConnection,
    target: &mut PgConnection,
    expected: &receipt::Tables,
) -> Result<()> {
    sqlx::raw_sql("CREATE TABLE public.import_source (rel text NOT NULL, doc jsonb NOT NULL);
        CREATE TABLE public.import_archive (LIKE public.import_source, reason text NOT NULL CHECK (btrim(reason) <> ''));
        CREATE TABLE public.import_checkpoint (singleton boolean PRIMARY KEY CHECK (singleton), receipt jsonb NOT NULL);
        REVOKE ALL ON public.import_source, public.import_archive, public.import_checkpoint FROM PUBLIC;
        CREATE TEMP TABLE legacy (LIKE public.import_source) ON COMMIT DROP")
        .execute(&mut *target).await.context("cannot create import staging tables")?;

    for rel in catalog::SOURCE.split_whitespace() {
        copy_table(source, target, rel)
            .await
            .with_context(|| format!("cannot stage {rel}"))?;
    }

    sqlx::raw_sql(
        "INSERT INTO public.import_source TABLE legacy;
                   CREATE INDEX ON legacy(rel); ANALYZE legacy",
    )
    .execute(&mut *target)
    .await
    .context("cannot retain legacy snapshot")?;
    receipt::verify_snapshot(target, expected).await
}

// PG binary COPY frames preserve JSONB without a numeric round-trip through Rust.
async fn copy_table(
    source: &mut PgConnection,
    target: &mut PgConnection,
    rel: &str,
) -> sqlx::Result<()> {
    let export = format!(
        "COPY (SELECT '{rel}'::text, to_jsonb(r) FROM ONLY {rel} r) TO STDOUT (FORMAT binary)"
    );
    let mut input = source.copy_out_raw(&export).await?;
    let mut output = target
        .copy_in_raw("COPY legacy FROM STDIN (FORMAT binary)")
        .await?;

    while let Some(chunk) = input.try_next().await? {
        output.send(chunk).await?;
    }

    output.finish().await?;
    Ok(())
}

pub async fn apply(
    target: &mut PgConnection,
    floors: &sequences::Floors,
    embedding_model: &str,
) -> Result<()> {
    sequences::restart(target, floors).await?;

    // Map 02 reads this setting. It ends with the transaction and never becomes SQL text.
    sqlx::query("SELECT set_config('athanor.import_embedding_model', $1, true)")
        .bind(embedding_model)
        .execute(&mut *target)
        .await
        .context("cannot set the embedding model")?;

    for (index, sql) in MAPS.iter().enumerate() {
        sqlx::raw_sql(sql)
            .execute(&mut *target)
            .await
            .with_context(|| format!("import map {:02} failed", index + 1))?;
    }

    sqlx::query("SET CONSTRAINTS ALL IMMEDIATE")
        .execute(&mut *target)
        .await
        .context("import violates deferred constraints")?;
    validate_lessons(target).await?;
    sequences::restart(target, floors).await
}

async fn validate_lessons(target: &mut PgConnection) -> Result<()> {
    let mut rows = sqlx::query_scalar::<_, Json<Metadata>>(
        "SELECT trigger_spec FROM public.lessons WHERE trigger_spec IS NOT NULL",
    )
    .fetch(target);

    while let Some(Json(metadata)) = rows
        .try_next()
        .await
        .context("invalid imported lesson metadata")?
    {
        if let Some(trigger) = metadata.trigger {
            ensure!(trigger.compile().is_ok(), "invalid imported lesson trigger");
        }
    }

    Ok(())
}

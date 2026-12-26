//! DATABASE_URL + Host ATHANOR_EMBED_* settings:
//! cargo run --locked -p lessons --example backfill-lesson-embeddings
use akasha::EmbeddingProvider;
use anyhow::{Context, Result};
use clap::Parser;
use embedding_config::EmbeddingArgs;
use lessons::store::{Lesson, embed_batch};
use sqlx::PgPool;

#[derive(Parser)]
struct Args {
    #[command(flatten)]
    embedding: EmbeddingArgs,
}

#[tokio::main]
async fn main() -> Result<()> {
    let client = Args::parse()
        .embedding
        .client()?
        .context("configure ATHANOR_EMBED_URL and ATHANOR_EMBED_MODEL")?;
    let pool = PgPool::connect(&std::env::var("DATABASE_URL")?).await?;
    let mut last = 0_i64;
    let mut written = 0;
    loop {
        let batch: Vec<Lesson> = sqlx::query_as(
            "SELECT l.* FROM lessons l WHERE l.id > $1 AND l.authority_state='active'
             AND NOT EXISTS (SELECT FROM lesson_embeddings e WHERE e.lesson_id=l.id
                             AND e.model=$2 AND e.dimensions=$3)
             ORDER BY l.id LIMIT 32",
        )
        .bind(last)
        .bind(client.model().as_str())
        .bind(i32::try_from(client.dimensions())?)
        .fetch_all(&pool)
        .await?;
        let Some(end) = batch.last() else {
            break;
        };
        last = end.id;
        written += embed_batch(&pool, &client, &batch)
            .await
            .context("embedding lesson batch; rerun to resume")?;
        eprintln!("through lesson {last}: {written} embedded");
    }
    println!("{written} lesson embeddings written");
    Ok(())
}

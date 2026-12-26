use crate::{catalog, sequences, stage};
use anyhow::{Context, Result, ensure};
use serde::Serialize;
use sqlx::{PgConnection, types::Json};
use std::collections::BTreeMap;

#[derive(Serialize)]
pub struct ImportReceipt {
    source_identity: String,
    target_identity: String,
    map_sha256: String,
    /// The operator names the model; v0.7 never recorded which one wrote its vectors.
    embedding_model: String,
    ignored_extra_tables: Vec<catalog::ExtraTable>,
    source: Tables,
    source_next_ids: sequences::Floors,
    target: Tables,
    archived: BTreeMap<String, BTreeMap<String, i64>>,
    sequences: BTreeMap<String, sequences::Watermark>,
    retention: &'static str,
}

pub type Tables = BTreeMap<&'static str, Fingerprint>;

#[derive(Serialize, sqlx::FromRow, PartialEq)]
pub struct Fingerprint {
    count: i64,
    sha256: String,
}

impl ImportReceipt {
    pub async fn capture(
        conn: &mut PgConnection,
        source_identity: String,
        target_identity: String,
        embedding_model: String,
        source: Tables,
        ignored_extra_tables: Vec<catalog::ExtraTable>,
        source_next_ids: sequences::Floors,
    ) -> Result<Self> {
        let mut target = measure(conn, &catalog::TARGET.split_whitespace().collect::<Vec<_>>()).await?;
        target.extend(measure(conn, &catalog::SNAPSHOT.split_whitespace().collect::<Vec<_>>()).await?);
        let reasons = sqlx::query_as::<_, (String, String, i64)>(
            "SELECT rel, reason, count(*) FROM public.import_archive GROUP BY rel, reason",
        )
        .fetch_all(&mut *conn)
        .await
        .context("cannot summarize archived rows")?;
        let mut archived = BTreeMap::<String, BTreeMap<String, i64>>::new();
        for (rel, reason, count) in reasons {
            ensure!(
                source.contains_key(rel.as_str()),
                "unknown archive relation"
            );
            *archived
                .entry(rel)
                .or_default()
                .entry(protocol::redact_secrets(&reason))
                .or_default() += count;
        }

        Ok(Self {
            source_identity,
            target_identity,
            map_sha256: stage::digest(),
            embedding_model,
            ignored_extra_tables,
            source,
            source_next_ids,
            target,
            archived,
            sequences: sequences::measure(conn).await?,
            retention: "import_source retains every legacy row, including fields and tables without a v1 representation. import_archive records explicit projection exclusions.",
        })
    }

    pub async fn checkpoint(&self, conn: &mut PgConnection, replay: bool) -> Result<()> {
        if replay {
            // Extra tables belong to other programs. Their changes cannot invalidate this import.
            let matches = sqlx::query_scalar::<_, bool>(
                "SELECT count(*)=1 AND bool_and(singleton IS TRUE
                    AND receipt - 'ignored_extra_tables'
                        IS NOT DISTINCT FROM $1::jsonb - 'ignored_extra_tables')
                FROM public.import_checkpoint",
            )
            .bind(Json(self))
            .fetch_one(conn)
            .await
            .context("cannot verify import checkpoint")?;

            ensure!(
                matches,
                "import checkpoint mismatch: source, mapping, embedding model, target or sequences changed"
            );
        } else {
            sqlx::query(
                "INSERT INTO public.import_checkpoint(singleton, receipt) VALUES (true,$1)",
            )
            .bind(Json(self))
            .execute(conn)
            .await
            .context("cannot record import checkpoint")?;
        }

        Ok(())
    }
}

// Fixed-width binary hashes make the multiset independent of scan order, including duplicates.
const FINGERPRINT: &str = "count(*) AS count,
    encode(sha256(coalesce(string_agg(h, ''::bytea ORDER BY h), ''::bytea)), 'hex') AS sha256";

pub async fn measure(conn: &mut PgConnection, names: &[&'static str]) -> Result<Tables> {
    let mut result = Tables::new();
    for &rel in names {
        let sql = format!(
            "SELECT {FINGERPRINT} FROM
            (SELECT sha256(convert_to(to_jsonb(r)::text,'UTF8')) h FROM ONLY {rel} r) hashes"
        );
        let fingerprint = sqlx::query_as(&sql)
            .fetch_one(&mut *conn)
            .await
            .with_context(|| format!("cannot fingerprint {rel}"))?;
        result.insert(rel, fingerprint);
    }

    Ok(result)
}

pub async fn verify_snapshot(conn: &mut PgConnection, expected: &Tables) -> Result<()> {
    let sql = format!(
        "SELECT rel, {FINGERPRINT} FROM
        (SELECT rel, sha256(convert_to(doc::text,'UTF8')) h FROM public.import_source) hashes
        GROUP BY rel"
    );
    let actual = sqlx::query_as::<_, (String, i64, String)>(&sql)
        .fetch_all(conn)
        .await
        .context("cannot fingerprint retained snapshot")?;
    let nonempty = expected.values().filter(|table| table.count > 0).count();

    ensure!(
        actual.len() == nonempty,
        "retained snapshot table count mismatch"
    );
    for (rel, count, sha256) in actual {
        ensure!(
            expected.get(rel.as_str()) == Some(&Fingerprint { count, sha256 }),
            "retained snapshot content mismatch"
        );
    }

    Ok(())
}

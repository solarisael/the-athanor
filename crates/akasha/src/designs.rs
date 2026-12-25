//! The design catalogue: typed documents identified by system, type and name.
use crate::{Actor, Error, documents, spirits};
use chrono::{DateTime, Utc};
use hearth::Transition;
use hearth_ids::{NonEmptyText, PositiveId, Slug};
use protocol::commands::library::{DesignDocRead, DesignDocType, DesignDocWrite, DesignValue};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use sqlx::{PgPool, Postgres, Transaction, types::Json};

/// The stored `body_json`. Imported rows carry extra legacy columns beside these keys.
#[derive(Debug, Serialize, Deserialize)]
pub struct Document {
    pub system: String,
    pub doc_type: DesignDocType,
    pub name: String,
    pub group_name: Option<String>,
    pub values: DesignValue,
    pub body: String,
    pub provenance: DesignValue,
    pub tags: Vec<String>,
}

#[derive(Debug, sqlx::FromRow)]
pub struct Row {
    pub id: i64,
    pub room: String,
    pub body_json: Json<Document>,
    pub authority_state: String,
    pub superseded_by: Option<i64>,
    pub created_at: DateTime<Utc>,
}

/// A JSON containment probe over `body_json`; absent keys match every document.
#[derive(Serialize)]
struct Probe<'a> {
    system: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    doc_type: Option<DesignDocType>,
    #[serde(skip_serializing_if = "Option::is_none")]
    name: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    group_name: Option<&'a str>,
}

pub async fn read(
    pool: &PgPool,
    actor: &Actor,
    request: &DesignDocRead,
    limit: u16,
) -> Result<Vec<Row>, Error> {
    let probe = Probe {
        system: request.system.as_str(),
        doc_type: request.doc_type,
        name: request.name.as_ref().map(NonEmptyText::as_str),
        group_name: request.group.as_ref().map(NonEmptyText::as_str),
    };

    let mut tx = spirits::begin_active(pool, actor).await?;
    // The legacy catalogue was indexed with the Portuguese configuration.
    // enough: unindexed search; add a stored vector when one system holds thousands of rows.
    let rows = sqlx::query_as(
        "SELECT id,room,body_json,authority_state,superseded_by,created_at
         FROM akasha_designs($1,$2) d
         CROSS JOIN LATERAL to_tsvector('portuguese', concat_ws(' ', body_json->>'name', body_json->>'body')) words
         CROSS JOIN plainto_tsquery('portuguese', coalesce($4,'')) wanted
         WHERE body_json @> $3 AND ($4::text IS NULL OR words @@ wanted)
         ORDER BY ts_rank(words, wanted) DESC, created_at DESC, id DESC LIMIT $5",
    )
    .bind(actor.room.as_str())
    .bind(request.include_superseded)
    .bind(Json(probe))
    .bind(request.query.as_ref().map(NonEmptyText::as_str))
    .bind(i64::from(limit))
    .fetch_all(&mut *tx)
    .await?;
    tx.commit().await?;

    Ok(rows)
}

/// Document counts for one whole system, largest type first.
pub async fn taxonomy(
    pool: &PgPool,
    actor: &Actor,
    request: &DesignDocRead,
) -> Result<Vec<(Json<DesignDocType>, i64)>, Error> {
    let mut tx = spirits::begin_active(pool, actor).await?;
    let counts = sqlx::query_as(
        "SELECT body_json->'doc_type', count(*) FROM akasha_designs($1,$2)
         WHERE body_json->>'system'=$3 GROUP BY 1 ORDER BY 2 DESC, 1",
    )
    .bind(actor.room.as_str())
    .bind(request.include_superseded)
    .bind(request.system.as_str())
    .fetch_all(&mut *tx)
    .await?;
    tx.commit().await?;

    Ok(counts)
}

/// A write supersedes, never mutates. The active slug index holds one current
/// document per identity in each room.
pub async fn write(
    pool: &PgPool,
    actor: &Actor,
    request: &DesignDocWrite,
) -> Result<(i64, Option<Transition>), Error> {
    let mut tx = spirits::begin_active(pool, actor).await?;

    if let Some(old) = request.supersedes
        && !request.allow_identity_change
    {
        same_identity(&mut tx, actor, old, request).await?;
    }

    let document = Document {
        system: request.system.as_str().to_owned(),
        doc_type: request.doc_type,
        name: request.name.as_str().to_owned(),
        group_name: request.group.clone().map(String::from),
        values: DesignValue::Fields(request.values.clone()),
        body: request.body.clone().map(String::from).unwrap_or_default(),
        provenance: DesignValue::Fields(request.provenance.clone()),
        tags: request.tags.iter().cloned().map(String::from).collect(),
    };

    let written = documents::insert_design(
        &mut tx,
        actor,
        &slug(request)?,
        &request.name,
        &document,
        request.supersedes,
    )
    .await?;
    tx.commit().await?;

    Ok(written)
}

/// Call only under the spirit lock: the answer reveals whether a document exists.
/// Stored bodies never change, so this check cannot go stale before the write.
async fn same_identity(
    tx: &mut Transaction<'_, Postgres>,
    actor: &Actor,
    old: PositiveId,
    request: &DesignDocWrite,
) -> Result<(), Error> {
    let same: bool =
        sqlx::query_scalar("SELECT body_json @> $3 FROM design_documents WHERE id=$1 AND room=$2")
            .bind(old.get())
            .bind(actor.room.as_str())
            .bind(Json(Probe {
                system: request.system.as_str(),
                doc_type: Some(request.doc_type),
                name: Some(request.name.as_str()),
                group_name: None,
            }))
            .fetch_one(&mut **tx)
            .await?;

    same.then_some(())
        .ok_or(Error::Refused("design document identity would change"))
}

/// Names are free text, so the unique slug is a digest of the whole identity.
fn slug(request: &DesignDocWrite) -> Result<Slug, Error> {
    let identity = serde_json::to_vec(&(&request.system, request.doc_type, &request.name))
        .map_err(|_| Error::Refused("invalid design document identity"))?;

    Slug::parse(format!("doc-{:x}", Sha256::digest(identity)))
        .map_err(|_| Error::Refused("invalid design document identity"))
}

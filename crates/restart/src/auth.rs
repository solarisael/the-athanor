use crate::{Error, Move, State};
use hearth::StateAtom;
use hearth_ids::{NonEmptyText, RoomKey};
use sqlx::{PgConnection, PgPool};
use uuid::Uuid;

pub enum Capability<'a> {
    Request(&'a RoomKey),
    Exit(&'a RoomKey),
    Verify(&'a RoomKey),
    Keeper(&'a NonEmptyText<4096>),
}

/// Trusted bootstrap only. A repeat must prove the original secret, never replace it.
pub async fn provision_capability(
    pool: &PgPool,
    scope: Capability<'_>,
    token: &str,
) -> Result<(), Error> {
    let (principal, operation, room) = match scope {
        Capability::Request(room) => (room.as_str(), "request", Some(room.as_str())),
        Capability::Exit(room) => (room.as_str(), "exit", Some(room.as_str())),
        Capability::Verify(room) => (room.as_str(), "verify", Some(room.as_str())),
        Capability::Keeper(workspace) => (workspace.as_str(), "keeper", None),
    };
    let mut tx = pool.begin().await?;
    sqlx::query(
        "INSERT INTO restart_capabilities(principal,operation,room,digest)
        VALUES ($1,$2,$3,sha256(convert_to($4,'UTF8'))) ON CONFLICT DO NOTHING",
    )
    .bind(principal)
    .bind(operation)
    .bind(room)
    .bind(token)
    .execute(&mut *tx)
    .await?;
    require_capability(&mut tx, principal, operation, token).await?;
    tx.commit().await?;

    Ok(())
}

pub(super) async fn authorize(
    conn: &mut PgConnection,
    id: Uuid,
    action: Move<'_>,
) -> Result<(), Error> {
    match action {
        Move::Claim(keeper) | Move::Expire(keeper) => {
            require_capability(conn, keeper.workspace.as_str(), "keeper", keeper.capability).await
        }
        Move::Relaunch { lease, .. } | Move::Fail { lease, .. } => {
            require_capability(
                conn,
                lease.keeper.workspace.as_str(),
                "keeper",
                lease.keeper.capability,
            )
            .await?;
            let valid: bool = sqlx::query_scalar(
                "SELECT coalesce(claim_epoch=$2 AND restart_digest_matches(lease_hash,$3), false)
                FROM restart_intents WHERE intent_id=$1",
            )
            .bind(id)
            .bind(lease.epoch)
            .bind(lease.token)
            .fetch_one(conn)
            .await?;
            authorized(valid)
        }
        Move::Arm { caller, capability } | Move::Cancel { caller, capability } => {
            require_capability(conn, caller.room.as_str(), "exit", capability).await?;
            let valid: bool = sqlx::query_scalar(
                "SELECT room=$2 AND requester_session=$3 AND requester_instance=$4
                AND state IN ($5,$6) FROM restart_intents WHERE intent_id=$1",
            )
            .bind(id)
            .bind(caller.room.as_str())
            .bind(caller.session.as_str())
            .bind(caller.instance.as_str())
            .bind(State::Requested.as_str())
            .bind(State::Exiting.as_str())
            .fetch_one(conn)
            .await?;
            authorized(valid)
        }
        Move::Verify {
            caller,
            capability,
            epoch,
            attempt,
            proof,
        } => {
            require_capability(conn, caller.room.as_str(), "verify", capability).await?;
            let valid: bool = sqlx::query_scalar(
                "SELECT coalesce(room=$2 AND ((requester_session=$3)=resume)
                AND requester_instance<>$4 AND claim_epoch=$5 AND relaunch_attempt=$6
                AND restart_digest_matches(successor_proof_hash,$7), false)
                FROM restart_intents WHERE intent_id=$1",
            )
            .bind(id)
            .bind(caller.room.as_str())
            .bind(caller.session.as_str())
            .bind(caller.instance.as_str())
            .bind(epoch)
            .bind(attempt)
            .bind(proof)
            .fetch_one(conn)
            .await?;
            authorized(valid)
        }
    }
}

pub(super) async fn require_capability(
    conn: &mut PgConnection,
    principal: &str,
    operation: &str,
    token: &str,
) -> Result<(), Error> {
    if token.trim().is_empty() || token.chars().count() > 256 {
        return Err(Error::Unauthorized);
    }

    // Keep retirement or a rename from racing a checked room capability.
    if operation != "keeper" {
        let active: bool = sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM spirits
            WHERE room=$1 AND status='active' FOR SHARE)",
        )
        .bind(principal)
        .fetch_one(&mut *conn)
        .await?;
        authorized(active)?;
    }
    let valid = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM restart_capabilities
        WHERE principal=$1 AND operation=$2 AND restart_digest_matches(digest,$3) FOR SHARE)",
    )
    .bind(principal)
    .bind(operation)
    .bind(token)
    .fetch_one(conn)
    .await?;
    authorized(valid)
}

fn authorized(valid: bool) -> Result<(), Error> {
    if valid {
        Ok(())
    } else {
        Err(Error::Unauthorized)
    }
}

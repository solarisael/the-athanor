use super::{PgHouse, Reply, Response, refuse, storage};
use hearth::machines::restart::RestartEvent;
use hearth_ids::{NonEmptyText, Sha256Hex, UuidLower};
use hmac::{Hmac, Mac};
use protocol::{
    Failure, FailureClass,
    commands::planes::{DocketAction, RestartAction},
};
use restart::{Capability, Move, Session};
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;

const REQUEST: &str = "restart.request";
const EXIT: &str = "restart.exit";
const DOCKET: &str = "docket";

impl PgHouse {
    /// Trusted room admission only. No wire command can register or rotate a capability.
    pub async fn provision(&self) -> Result<(), Failure> {
        let room = &self.identity.room;
        restart::provision_capability(&self.pool, Capability::Request(room), &self.token(REQUEST)?)
            .await
            .map_err(storage)?;
        restart::provision_capability(&self.pool, Capability::Exit(room), &self.token(EXIT)?)
            .await
            .map_err(storage)?;

        let digest = Sha256Hex::parse(digest(&self.token(DOCKET)?)).map_err(storage)?;
        docket::provision_capability(&self.pool, room, &digest)
            .await
            .map_err(storage)
    }

    fn token(&self, domain: &str) -> Result<String, Failure> {
        let mut mac = Hmac::<Sha256>::new_from_slice(&self.secret).map_err(storage)?;
        mac.update(domain.as_bytes());
        mac.update(b"\0");
        mac.update(self.house_id.as_str().as_bytes());
        mac.update(b"\0");
        mac.update(self.identity.room.as_str().as_bytes());

        Ok(format!("{:x}", mac.finalize().into_bytes()))
    }

    fn checked_token(&self, domain: &str, claimed: &Sha256Hex) -> Result<String, Failure> {
        let token = self.token(domain)?;

        if !bool::from(digest(&token).as_bytes().ct_eq(claimed.as_str().as_bytes())) {
            return Err(refuse(
                FailureClass::NotPermitted,
                "restart_scope",
                "Restart proof does not match this room and operation.",
            ));
        }

        Ok(token)
    }
}

fn digest(token: &str) -> String {
    format!("{:x}", Sha256::digest(token.as_bytes()))
}

pub(super) async fn restart(house: &PgHouse, id: UuidLower, action: &RestartAction) -> Reply {
    let room = &house.identity.room;
    let workspace = NonEmptyText::parse(format!("{}/{}", house.house_id.as_str(), room.as_str()))
        .map_err(storage)?;
    let session = NonEmptyText::parse(room.as_str()).map_err(storage)?;
    let instance = NonEmptyText::parse(house.claims.instance.to_string()).map_err(storage)?;
    let caller = Session {
        room,
        workspace: &workspace,
        session: &session,
        instance: &instance,
    };

    let receipt = match action {
        RestartAction::Request {
            reason,
            capability_digest,
        } => {
            let capability = house.checked_token(REQUEST, capability_digest)?;
            restart::request(
                &house.pool,
                id.into_inner(),
                caller,
                &capability,
                reason,
                true,
            )
            .await
            .map_err(storage)?
        }
        RestartAction::Transition {
            intent_id,
            event,
            proof_digest,
        } => {
            let token = house.checked_token(EXIT, proof_digest)?;
            let capability = token.as_str();
            let movement = match event {
                RestartEvent::ArmExit => Move::Arm { caller, capability },
                RestartEvent::Fail => Move::Cancel { caller, capability },
                _ => {
                    return Err(refuse(
                        FailureClass::NotPermitted,
                        "restart_process",
                        "This move requires a keeper or a successor process.",
                    ));
                }
            };
            restart::advance(&house.pool, intent_id.into_inner(), movement)
                .await
                .map_err(storage)?
                .receipt
        }
    };
    house.record(receipt.transition.as_slice()).await?;

    Ok(Response::Restart {
        intent_id: UuidLower::parse(&receipt.intent_id.to_string()).map_err(storage)?,
        state: receipt.state,
    })
}

pub(crate) async fn quests(house: &PgHouse, ctx: &dispatch_context::Context<'_>) -> Reply {
    use protocol::ClientCommand as C;
    let session = NonEmptyText::parse(house.claims.instance.to_string()).map_err(storage)?;
    let capability = NonEmptyText::parse(house.token(DOCKET)?).map_err(storage)?;
    let authority = dispatch_quests::Authority {
        session: &session,
        capability: &capability,
        leases: &house.claims.attempts,
    };
    match &ctx.frame.command {
        C::Quests(command) => dispatch_quests::execute(ctx, &authority, command)
            .await
            .map(Response::Quests),
        C::Docket(action) => dispatch_quests::docket(ctx, &authority, action, None).await,
        C::DocketSettleItem {
            quest_id,
            item_id,
            verdict,
            attempt_id,
        } => {
            let action = DocketAction::SettleItem {
                quest_id: *quest_id,
                item_id: *item_id,
                verdict: *verdict,
            };
            dispatch_quests::docket(ctx, &authority, &action, Some(*attempt_id)).await
        }
        _ => Err(super::invalid_state()),
    }
}

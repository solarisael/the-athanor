//! Host-held credentials never cross the command or receipt boundary.
mod authority;
mod knocks;

use crate::{
    PgHouse,
    failure_map::{inactive_spirit, refuse, storage},
};
use chrono::{DateTime, Utc};
use hearth::{
    StateAtom,
    machines::{
        giga::GigaReviewState,
        spells::{self as gate, CastPhase},
    },
};
use hearth_ids::{Sha256Hex, UuidLower};
use protocol::{
    ClientCommand as Command, ClientEnvelope, Failure, FailureClass, ServerResponse as Response,
    commands::{
        planes::{DocketAction, GigaReviewCommand},
        runtime::SpellCastRecord,
    },
};
use std::{collections::HashMap, sync::Arc};
use tokio::sync::Mutex;
use uuid::Uuid;

type Reply = Result<Response, Failure>;
type HeldKnocks = HashMap<UuidLower, (UuidLower, DateTime<Utc>)>;

// A reopened room is a new holder. Never recover lease secrets from database rows.
#[derive(Clone)]
pub(crate) struct Claims {
    instance: Uuid,
    attempts: Arc<Mutex<HashMap<i64, Sha256Hex>>>,
    knocks: Arc<Mutex<HeldKnocks>>,
}

impl Default for Claims {
    fn default() -> Self {
        Self {
            instance: Uuid::new_v4(),
            attempts: Arc::default(),
            knocks: Arc::default(),
        }
    }
}

pub(crate) async fn execute(house: &PgHouse, frame: &ClientEnvelope) -> Reply {
    let id = frame.meta.request_id;
    let room = origami::Room {
        pool: &house.pool,
        key: &house.identity.room,
    };

    match &frame.command {
        Command::HallwayPost(post) => {
            let message = origami::hallways::post(&room, id, post)
                .await
                .map_err(storage)?;
            Ok(Response::HallwayPost {
                sequence: message.sequence,
            })
        }
        Command::HallwayKnockCreate(command) => knocks::create(house, &room, id, command).await,
        Command::HallwayKnockStep(command) => knocks::advance(house, &room, command).await,
        Command::Docket(action) => authority::quest(house, id, action, None).await,
        Command::DocketSettleItem {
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
            authority::quest(house, id, &action, Some(*attempt_id)).await
        }
        Command::Restart(action) => authority::restart(house, id, action).await,
        Command::GigaReview(command) => review(house, command).await,
        Command::SpellCastEvidence { cast, evidence } => record_cast(house, cast, evidence).await,
        Command::SpellCastRecord(_) => Err(refuse(
            FailureClass::PreconditionFailed,
            "cast_evidence_required",
            "Supply runner observations with spell_cast_evidence.",
        )),
        _ => Err(refuse(
            FailureClass::NotPermitted,
            "not_a_plane",
            "Command is not a PostgreSQL plane operation.",
        )),
    }
}

async fn review(house: &PgHouse, command: &GigaReviewCommand) -> Reply {
    let review = giga::Store::new(house.pool.clone())
        .review(&house.identity.room, command)
        .await
        .map_err(|error| match error {
            giga::Error::InactiveSpirit => inactive_spirit(),
            other => storage(other),
        })?;
    house
        .record(std::slice::from_ref(&review.transition))
        .await?;
    let state = GigaReviewState::parse(review.transition.to).ok_or_else(invalid_state)?;

    Ok(Response::GigaReview {
        candidate_id: command.candidate_id,
        state,
    })
}

async fn record_cast(
    house: &PgHouse,
    cast: &SpellCastRecord,
    evidence: &protocol::CastEvidence,
) -> Reply {
    let evidence = spells::CastEvidence {
        manifest_targets: evidence.manifest_targets,
        covered: evidence.covered,
        not_covered: evidence.not_covered,
        findings: evidence.findings,
        bad_quotes: evidence.bad_quotes,
        verifier: evidence.verifier,
    };
    let stored = spells::record_cast(&house.pool, &house.identity.room, cast, evidence)
        .await
        .map_err(|error| match error {
            spells::Error::InactiveSpirit => inactive_spirit(),
            other => storage(other),
        })?;

    // The ledger returns the verified decision, not the transition it checked.
    let event = gate::decision_to_event(stored.receipt.decision);
    let (phase, transition) =
        gate::step_cast(stored.cast_id.to_string(), CastPhase::Running, event).map_err(storage)?;
    house.record(&[transition]).await?;

    Ok(Response::SpellCastRecord {
        cast_id: cast.cast_id(),
        phase,
    })
}

fn invalid_state() -> Failure {
    refuse(
        FailureClass::Internal,
        "invalid_transition_state",
        "Unrecognized transition state.",
    )
}

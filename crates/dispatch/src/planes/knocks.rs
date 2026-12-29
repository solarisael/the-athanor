use super::{PgHouse, Reply, Response, invalid_state, refuse, storage};
use chrono::Utc;
use hearth::{
    StateAtom, Transition,
    machines::hallway_knock::{HallwayKnockStatus, KnockEvent},
};
use hearth_ids::UuidLower;
use origami::{Room, hallways};
use protocol::{
    Failure, FailureClass,
    commands::hallway::{HallwayKnockCreate, HallwayKnockStep, KnockLetter},
};

pub(super) async fn create(
    house: &PgHouse,
    room: &Room<'_>,
    id: UuidLower,
    command: &HallwayKnockCreate,
) -> Reply {
    let mut swept = Vec::new();
    let created = hallways::create_knock(room, id, command, &mut swept).await;
    // Expiry commits separately even when admission subsequently fails.
    house.record(&swept).await?;

    Ok(Response::HallwayKnockCreate {
        knock_id: created.map_err(storage)?,
    })
}

pub(super) async fn advance(house: &PgHouse, room: &Room<'_>, command: &HallwayKnockStep) -> Reply {
    let mut changes = Vec::new();
    let result = step(house, room, command, &mut changes).await;
    house.record(&changes).await?;

    let (status, letter) = result?;

    Ok(Response::HallwayKnockStep {
        knock_id: command.knock_id,
        status,
        letter,
    })
}

async fn step(
    house: &PgHouse,
    room: &Room<'_>,
    command: &HallwayKnockStep,
    changes: &mut Vec<Transition>,
) -> Result<(HallwayKnockStatus, Option<KnockLetter>), Failure> {
    let id = command.knock_id;
    let mut held = house.claims.knocks.lock().await;
    let (change, letter) = match command.event {
        KnockEvent::Claim => {
            let delivery = hallways::claim_knock(room, Some(id), changes)
                .await
                .map_err(storage)?
                .ok_or_else(not_held)?;
            let now = Utc::now();
            held.retain(|_, (_, expiry)| *expiry > now);
            held.insert(id, (delivery.claim_token, delivery.expires_at));
            let letter = delivery.letter.map(|m| KnockLetter {
                sequence: m.sequence,
                hallway: m.hallway,
                from_room: m.from_room,
                thread: m.thread,
                body: m.body,
            });
            (delivery.transition, letter)
        }
        KnockEvent::Expire => {
            return Err(refuse(
                FailureClass::NotPermitted,
                "knock_expiry",
                "Only the database clock can expire a knock.",
            ));
        }
        event => {
            let (token, _) = held.get(&id).ok_or_else(not_held)?;
            let change = hallways::settle_knock(room, *token, command, changes)
                .await
                .map_err(storage)?;

            if event != KnockEvent::SettleStarted {
                held.remove(&id);
            }

            (change, None)
        }
    };
    let status = HallwayKnockStatus::parse(change.to);
    changes.push(change);

    Ok((status.ok_or_else(invalid_state)?, letter))
}

fn not_held() -> Failure {
    refuse(
        FailureClass::NotPermitted,
        "knock_not_held",
        "This room does not hold the requested knock.",
    )
}

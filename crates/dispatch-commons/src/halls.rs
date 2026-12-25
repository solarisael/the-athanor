use crate::F;
use dispatch_context::{refuse, sql, storage};
use hearth_ids::{Rfc3339Timestamp, RoomKey, Slug, UuidLower};
use origami::{Room, channels, hallways};
use protocol::{
    Failure, FailureClass,
    commands::commons::{
        HallwayCreate, HallwayMessage, HallwayRead, HallwaySummary, Reply, WaitingKnock,
    },
};

pub async fn create(room: &Room<'_>, request: &HallwayCreate) -> F<Reply> {
    channels::create(room, request).await.map_err(failure)?;
    Ok(Reply::HallwayCreate {
        hallway: request.hallway.clone(),
    })
}

pub async fn join(room: &Room<'_>, hallway: &Slug) -> F<Reply> {
    channels::join(room, hallway).await.map_err(failure)?;
    Ok(Reply::HallwayJoin {
        hallway: hallway.clone(),
    })
}

pub async fn read(room: &Room<'_>, request: &HallwayRead) -> F<Reply> {
    let page = channels::read(room, request).await.map_err(failure)?;
    Ok(Reply::HallwayRead {
        messages: page.messages.into_iter().map(message).collect::<F<_>>()?,
        more: page.more,
    })
}

pub async fn inbox(room: &Room<'_>) -> F<Reply> {
    let hallways = channels::inbox(room).await.map_err(failure)?;
    let knocks = channels::waiting_knocks(room).await.map_err(failure)?;
    Ok(Reply::HallwayInbox {
        hallways: hallways.into_iter().map(summary).collect::<F<_>>()?,
        knocks: knocks.into_iter().map(knock).collect::<F<_>>()?,
    })
}

pub async fn set_knock_policy(room: &Room<'_>, from_room: &RoomKey, allow: bool) -> F<Reply> {
    channels::set_knock_admission(room, from_room, allow)
        .await
        .map_err(failure)?;
    Ok(Reply::HallwayKnockPolicySet {
        from_room: from_room.clone(),
        allow,
    })
}

fn message(row: hallways::Message) -> F<HallwayMessage> {
    Ok(HallwayMessage {
        sequence: row.sequence,
        from_room: RoomKey::parse(row.from_room).map_err(storage)?,
        thread: row.thread,
        body: row.body,
    })
}

fn summary(row: channels::Summary) -> F<HallwaySummary> {
    Ok(HallwaySummary {
        hallway: Slug::parse(row.hallway).map_err(storage)?,
        joined: row.joined,
        unread: row.unread,
        latest_sequence: row.latest_sequence,
    })
}

fn knock(row: channels::WaitingKnock) -> F<WaitingKnock> {
    Ok(WaitingKnock {
        knock_id: UuidLower::parse(&row.knock_id.to_string()).map_err(storage)?,
        from_room: RoomKey::parse(row.from_room).map_err(storage)?,
        expires_at: Rfc3339Timestamp::from_utc(row.expires_at).map_err(storage)?,
    })
}

fn failure(error: channels::Error) -> Failure {
    match error {
        channels::Error::AccessDenied => refuse(
            FailureClass::Forbidden,
            "hallway_access_required",
            "This room has not joined that Hallway or was not invited to it",
        ),
        channels::Error::NameTaken => refuse(
            FailureClass::Conflict,
            "hallway_exists",
            "A Hallway with this name exists with other access",
        ),
        channels::Error::UnknownRoom => refuse(
            FailureClass::NotFound,
            "unknown_room",
            "A named room does not exist in this House",
        ),
        channels::Error::InvalidInput(reason) => refuse(
            FailureClass::InvalidInput,
            "invalid_hallway_request",
            reason,
        ),
        channels::Error::Storage(error) => sql(error),
    }
}

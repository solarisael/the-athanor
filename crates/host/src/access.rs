use std::sync::Arc;

use axum::Json;
use axum::extract::{FromRequestParts, Path, Request, State};
use axum::http::{StatusCode, header, request::Parts};
use axum::middleware::Next;
use axum::response::Response;
use hearth_ids::RoomKey;
use house_runtime::{House, Room};
use protocol::{Failure, FailureClass};
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;
use tokio_util::task::task_tracker::TaskTrackerToken;

pub(super) type Rejection = (StatusCode, Json<Failure>);

pub(super) async fn authenticate(
    State(expected): State<[u8; 32]>,
    request: Request,
    next: Next,
) -> Result<Response, Rejection> {
    let headers = request.headers();
    let mut auth = headers.get_all(header::AUTHORIZATION).iter();
    let token = auth
        .next()
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.strip_prefix("Bearer "))
        .ok_or_else(unauthorized)?;

    if request.uri().query().is_some()
        || headers.contains_key(header::SEC_WEBSOCKET_PROTOCOL)
        || auth.next().is_some()
        || token.is_empty()
        || token.contains(char::is_whitespace)
        || !bool::from(expected.ct_eq(&Sha256::digest(token)))
    {
        return Err(unauthorized());
    }

    Ok(next.run(request).await)
}

pub(super) struct ActiveRoom {
    pub room: Arc<Room>,
    // Reserve before upgrade: Axum may start the socket after HTTP shutdown begins.
    _lease: TaskTrackerToken,
}

impl FromRequestParts<Arc<House>> for ActiveRoom {
    type Rejection = Rejection;

    async fn from_request_parts(parts: &mut Parts, house: &Arc<House>) -> Result<Self, Rejection> {
        let Path(key) = Path::<RoomKey>::from_request_parts(parts, house)
            .await
            .map_err(|_| reject(invalid("invalid_room", "Invalid room key")))?;
        let room = house.room(&key).await.ok_or_else(inactive)?;
        let lease = room.tasks.token();

        if room.cancel.is_cancelled() {
            return Err(inactive());
        }

        Ok(Self {
            room,
            _lease: lease,
        })
    }
}

pub(super) fn reject(error: Failure) -> Rejection {
    use FailureClass::*;
    let status = match error.class() {
        InvalidInput => StatusCode::BAD_REQUEST,
        Unauthorized => StatusCode::UNAUTHORIZED,
        Forbidden | NotPermitted => StatusCode::FORBIDDEN,
        NotFound => StatusCode::NOT_FOUND,
        Conflict | IllegalTransition => StatusCode::CONFLICT,
        PreconditionFailed => StatusCode::PRECONDITION_FAILED,
        RateLimited => StatusCode::TOO_MANY_REQUESTS,
        Timeout => StatusCode::GATEWAY_TIMEOUT,
        Unavailable | Configuration => StatusCode::SERVICE_UNAVAILABLE,
        OutcomeUnknown | Internal => StatusCode::INTERNAL_SERVER_ERROR,
    };

    (status, Json(error))
}

#[track_caller]
pub(super) fn invalid(code: &str, message: &str) -> Failure {
    Failure::new(FailureClass::InvalidInput, code, "host", message)
}

fn unauthorized() -> Rejection {
    reject(Failure::new(
        FailureClass::Unauthorized,
        "unauthorized",
        "host",
        "House authorization required",
    ))
}

pub(super) fn inactive() -> Rejection {
    reject(inactive_failure())
}

pub(super) fn inactive_failure() -> Failure {
    Failure::new(
        FailureClass::NotFound,
        "inactive_room",
        "host",
        "Room is not active",
    )
}

pub(super) async fn not_found() -> Rejection {
    reject(Failure::new(
        FailureClass::NotFound,
        "unknown_route",
        "host",
        "Unknown route",
    ))
}

pub(super) async fn wrong_method() -> Rejection {
    (
        StatusCode::METHOD_NOT_ALLOWED,
        Json(invalid("wrong_method", "Method not allowed")),
    )
}

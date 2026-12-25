//! One House listener. Only the room resolved from the route grants access to a backend.

mod access;
mod socket;

use std::sync::Arc;
use std::time::Duration;

use access::{ActiveRoom, Rejection, invalid, reject};
use axum::extract::{DefaultBodyLimit, FromRequest, Request, State};
use axum::http::StatusCode;
use axum::routing::{get, post};
use axum::{Json, Router, middleware};
use house_runtime::{House, Room};
use protocol::{
    Failure, FailureClass, PROTOCOL_VERSION, PortableReply, PortableRequest, ServerResponse,
};
use sha2::{Digest, Sha256};

const HOST_API: u16 = 3;
const MAX_INPUT: usize = 2 * 1024 * 1024;

/// The caller owns the listener and must shut down the House to drain upgraded sockets.
pub fn router(house: Arc<House>, token: String) -> Router {
    let digest: [u8; 32] = Sha256::digest(token).into();

    Router::new()
        .route("/room/{room}/ws", get(socket::upgrade))
        .route("/room/{room}/session", post(session))
        .route("/room/{room}/spirits", get(spirits))
        .route("/room/{room}/insula/status", get(status))
        .route_layer(middleware::from_fn_with_state(digest, access::authenticate))
        .route("/health", get(health))
        .fallback(access::not_found)
        .method_not_allowed_fallback(access::wrong_method)
        .layer(DefaultBodyLimit::max(MAX_INPUT))
        .with_state(house)
}

async fn health(State(house): State<Arc<House>>) -> Json<ServerResponse> {
    Json(ServerResponse::Health {
        host_api: HOST_API,
        schema_version: PROTOCOL_VERSION,
        mode: house.mode(),
        rooms: house.rooms().await.len(),
    })
}

async fn spirits(_room: ActiveRoom, State(house): State<Arc<House>>) -> Json<ServerResponse> {
    Json(ServerResponse::Spirits {
        rooms: house.rooms().await,
    })
}

async fn status(active: ActiveRoom) -> Result<Json<ServerResponse>, Rejection> {
    let room = &active.room;
    let status = room.cancel.run_until_cancelled(room.backend.status()).await;

    status
        .ok_or_else(access::inactive)?
        .map(Json)
        .map_err(reject)
}

async fn session(active: ActiveRoom, request: Request) -> Result<Json<PortableReply>, Rejection> {
    let room = &active.room;
    let body = Json::<PortableRequest>::from_request(request, &());
    let bounded = tokio::time::timeout(Duration::from_secs(15), body);
    let body = room
        .cancel
        .run_until_cancelled(bounded)
        .await
        .ok_or_else(access::inactive)?;
    let Json(command) = body
        .map_err(|_| {
            reject(Failure::new(
                FailureClass::Timeout,
                "body_timeout",
                "host",
                "Session body timed out",
            ))
        })?
        .map_err(|error| {
            if error.status() == StatusCode::PAYLOAD_TOO_LARGE {
                return (
                    error.status(),
                    Json(invalid("body_limit", "Session body exceeds 2 MiB")),
                );
            }

            reject(invalid(
                "invalid_session",
                "Expected a portable session JSON request",
            ))
        })?;

    let sessions = room.sessions.clone();
    finish_write(room, async move { sessions.portable(command).await })
        .await
        .map(Json)
        .map_err(reject)
}

// Once admitted, a mutation belongs to the room, even if the client drops its reply.
async fn finish_write<T: Send + 'static>(
    room: &Room,
    write: impl Future<Output = Result<T, Failure>> + Send + 'static,
) -> Result<T, Failure> {
    if room.cancel.is_cancelled() {
        return Err(access::inactive_failure());
    }

    room.tasks.spawn(write).await.map_err(|_| {
        Failure::new(
            FailureClass::OutcomeUnknown,
            "write_interrupted",
            "host",
            "Room write did not return a result",
        )
    })?
}

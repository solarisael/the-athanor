use std::collections::VecDeque;
use std::time::Duration;

use axum::extract::ws::{
    Message, WebSocket, WebSocketUpgrade, rejection::WebSocketUpgradeRejection,
};
use axum::response::Response;
use house_runtime::Room;
use protocol::{
    ClientCommand, ClientEnvelope, Failure, FailureClass, ServerEnvelope, ServerEvent,
    ServerResponse, SubscriptionTopic,
};
use tokio::time::timeout;
use tokio_stream::{StreamExt, StreamMap, wrappers::BroadcastStream};

use crate::MAX_INPUT;
use crate::access::{ActiveRoom, Rejection, invalid, reject};

const WRITE_TIMEOUT: Duration = Duration::from_secs(3);
type Subscriptions = StreamMap<SubscriptionTopic, BroadcastStream<ServerEnvelope>>;

pub(super) async fn upgrade(
    active: ActiveRoom,
    request: Result<WebSocketUpgrade, WebSocketUpgradeRejection>,
) -> Result<Response, Rejection> {
    let upgrade =
        request.map_err(|_| reject(invalid("bad_upgrade", "Expected a WebSocket upgrade")))?;

    Ok(upgrade
        .max_frame_size(MAX_INPUT)
        .max_message_size(MAX_INPUT)
        .max_write_buffer_size(8 * MAX_INPUT)
        .on_upgrade(move |socket| serve(active, socket)))
}

async fn serve(active: ActiveRoom, mut socket: WebSocket) {
    let room = &active.room;
    let mut subscriptions = Subscriptions::new();
    let mut queued = VecDeque::new();

    while !room.cancel.is_cancelled() {
        let envelope = tokio::select! {
            _ = room.cancel.cancelled() => break,
            Some((topic, item)) = subscriptions.next(), if !subscriptions.is_empty() => {
                match item {
                    Ok(delta) => delta,
                    Err(_) => {
                        subscriptions.remove(&topic);
                        ServerEnvelope::error(None, Failure::new(FailureClass::Conflict,
                            "delta_lag", "host", format!("{topic:?} fell behind; subscribe again")))
                    }
                }
            }
            message = next_message(&mut socket, &mut queued) => match message {
                Some(Message::Text(text)) => command(room, &mut socket, &mut queued, &mut subscriptions, &text).await,
                Some(Message::Binary(_)) => ServerEnvelope::error(None, invalid("binary_frame", "Send a text command")),
                Some(Message::Ping(_) | Message::Pong(_)) => continue,
                _ => break,
            }
        };

        // A command may retire its own room. Flush its receipt before observing cancellation.
        if send(&mut socket, envelope).await.is_err() {
            return;
        }
    }

    // The peer may already have disconnected.
    let _ = timeout(WRITE_TIMEOUT, socket.send(Message::Close(None))).await;
}

async fn next_message(socket: &mut WebSocket, queued: &mut VecDeque<Message>) -> Option<Message> {
    if let Some(message) = queued.pop_front() {
        return Some(message);
    }

    socket.recv().await?.ok()
}

async fn send(socket: &mut WebSocket, envelope: ServerEnvelope) -> anyhow::Result<()> {
    let text = serde_json::to_string(&envelope)?;
    timeout(WRITE_TIMEOUT, socket.send(Message::Text(text.into()))).await??;

    Ok(())
}

async fn command(
    room: &Room,
    socket: &mut WebSocket,
    queued: &mut VecDeque<Message>,
    subscriptions: &mut Subscriptions,
    text: &str,
) -> ServerEnvelope {
    let Ok(frame) = serde_json::from_str::<ClientEnvelope>(text) else {
        return ServerEnvelope::error(None, invalid("invalid_command", "Invalid command envelope"));
    };
    let result = execute(room, socket, queued, subscriptions, &frame).await;

    match result {
        Ok(response) => ServerEnvelope::response(&frame.meta, response),
        Err(error) => ServerEnvelope::error(Some(&frame.meta), error),
    }
}

async fn execute(
    room: &Room,
    socket: &mut WebSocket,
    queued: &mut VecDeque<Message>,
    subscriptions: &mut Subscriptions,
    frame: &ClientEnvelope,
) -> Result<ServerResponse, Failure> {
    dispatch::validate(room.backend.identity(), frame)?;

    if room.cancel.is_cancelled() {
        return Err(crate::access::inactive_failure());
    }

    match &frame.command {
        ClientCommand::Subscribe { topic } => {
            let (snapshot, deltas) = room.sessions.subscribe(*topic)?;
            subscriptions.insert(*topic, BroadcastStream::new(deltas));
            Ok(snapshot)
        }
        ClientCommand::Unsubscribe { topic } => {
            subscriptions.remove(topic);
            Ok(ServerResponse::Unsubscribed { topic: *topic })
        }
        ClientCommand::ChatSay(chat) => {
            let (reply, changes) = room.sessions.say(chat).await;
            room.backend.record(&changes).await?;
            reply
        }
        ClientCommand::RecallQuery(_) | ClientCommand::PrepareContext { .. } => {
            let response = read(room, frame, socket, queued).await?;

            if let ServerResponse::Recall { hits } = &response {
                room.sessions
                    .publish(ServerEvent::RecallDelta { hits: hits.clone() })?;
            }

            Ok(response)
        }
        other => {
            let response = room.backend.execute(frame).await?;

            if let Some(operation) = other.receipt_operation() {
                room.sessions.publish(ServerEvent::ReceiptDelta {
                    request_id: frame.meta.request_id,
                    operation: operation.to_owned(),
                })?;
            }

            Ok(response)
        }
    }
}

// Only reads race the peer. Preserve pipelined frames in order without letting a
// slow read turn a socket into an unbounded command queue.
async fn read(
    room: &Room,
    frame: &ClientEnvelope,
    socket: &mut WebSocket,
    queued: &mut VecDeque<Message>,
) -> Result<ServerResponse, Failure> {
    let pending = room.backend.execute(frame);
    tokio::pin!(pending);

    loop {
        tokio::select! {
            _ = room.cancel.cancelled() => return Err(crate::access::inactive_failure()),
            response = &mut pending => return response,
            incoming = socket.recv() => match incoming {
                Some(Ok(Message::Ping(_) | Message::Pong(_))) => continue,
                Some(Ok(message @ (Message::Text(_) | Message::Binary(_)))) => {
                    queued.push_back(message);

                    if queued.len() == 4 {
                        return Err(Failure::new(FailureClass::RateLimited, "pipeline_full", "host", "Too many pipelined commands"));
                    }
                }
                _ => return Err(Failure::new(FailureClass::Unavailable, "disconnected", "host", "Client disconnected")),
            }
        }
    }
}

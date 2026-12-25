use std::{sync::Arc, time::Duration};

use axum::body::Bytes;
use axum::extract::{
    State,
    ws::{Message, WebSocket, WebSocketUpgrade},
};
use axum::http::{StatusCode, Uri, header};
use axum::response::Response;
use futures_util::{SinkExt, StreamExt};
use tokio::{net::TcpStream, time::timeout};
use tokio_tungstenite::{
    WebSocketStream, client_async_with_config,
    tungstenite::{Message as Frame, client::IntoClientRequest, protocol::WebSocketConfig},
};

use crate::{BAD_GATEWAY, MAX_INPUT, MAX_OUTPUT, Proxy};

const WRITE_TIMEOUT: Duration = Duration::from_secs(3);

pub(super) async fn upgrade(
    State(proxy): State<Arc<Proxy>>,
    uri: Uri,
    ws: WebSocketUpgrade,
) -> Result<Response, StatusCode> {
    let upstream = timeout(Duration::from_secs(5), connect(&proxy, uri.path()))
        .await
        .map_err(|_| StatusCode::GATEWAY_TIMEOUT)?
        .map_err(|_| BAD_GATEWAY)?;
    let lease = proxy.sockets.tasks.token();

    Ok(ws
        .max_frame_size(MAX_INPUT)
        .max_message_size(MAX_INPUT)
        .max_write_buffer_size(MAX_OUTPUT)
        .on_upgrade(move |mut browser| async move {
            let _lease = lease;
            let _ = proxy
                .sockets
                .stop
                .run_until_cancelled(relay(&proxy, &mut browser, upstream))
                .await;
            // A disconnect or a failed send may already have closed the browser.
            let _ = timeout(WRITE_TIMEOUT, browser.send(Message::Close(None))).await;
        }))
}

async fn connect(proxy: &Proxy, path: &str) -> anyhow::Result<WebSocketStream<TcpStream>> {
    let mut request = format!("ws://{}{path}", proxy.upstream).into_client_request()?;
    request
        .headers_mut()
        .insert(header::AUTHORIZATION, proxy.bearer.clone());
    let limits = WebSocketConfig::default()
        .max_message_size(Some(MAX_OUTPUT))
        .max_frame_size(Some(MAX_OUTPUT))
        .max_write_buffer_size(MAX_OUTPUT);
    let stream = TcpStream::connect(proxy.upstream).await?;
    let (host, _) = client_async_with_config(request, stream, Some(limits)).await?;
    Ok(host)
}

async fn relay(
    proxy: &Proxy,
    browser: &mut WebSocket,
    mut host: WebSocketStream<TcpStream>,
) -> anyhow::Result<()> {
    loop {
        tokio::select! {
            incoming = browser.recv() => {
                let frame = match incoming.transpose()? {
                    Some(Message::Text(text)) => Frame::Text(Bytes::from(text).try_into()?),
                    Some(Message::Binary(bytes)) => Frame::Binary(bytes),
                    Some(Message::Ping(_) | Message::Pong(_)) => continue,
                    _ => break,
                };
                timeout(WRITE_TIMEOUT, host.send(frame)).await??;
            }
            outgoing = host.next() => {
                let text = match outgoing.transpose()? {
                    Some(Frame::Text(text)) => text,
                    Some(Frame::Ping(_) | Frame::Pong(_)) => continue,
                    _ => break,
                };

                if proxy.exposes_token(text.as_bytes()) {
                    break;
                }

                let frame = Message::Text(Bytes::from(text).try_into()?);
                timeout(WRITE_TIMEOUT, browser.send(frame)).await??;
            }
        }
    }
    Ok(())
}

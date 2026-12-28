//! Real HTTP exchange split at the request so tests control when Ollama answers.
use std::{net::SocketAddr, num::NonZeroUsize, sync::Arc, time::Duration};

use akasha::EmbedClient;
use anyhow::{Context, Result};
use hearth_ids::NonEmptyText;
use serde_json::{Value, json};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    net::TcpStream,
    time::timeout,
};
use tokio_util::task::TaskTracker;

pub const MODEL: &str = "test:latest";

/// The test owns the unanswered HTTP request until it has inspected the committed row.
pub struct PendingEmbedding {
    stream: TcpStream,
    tasks: TaskTracker,
}

impl PendingEmbedding {
    pub async fn receive(stream: TcpStream, tasks: TaskTracker, passage: &str) -> Result<Self> {
        let (stream, request) = read_request(stream).await?;
        assert_eq!(request["model"], MODEL);
        assert_eq!(request["input"], format!("passage: {passage}"));
        assert!(!tasks.is_empty(), "the House must still own the write");
        Ok(Self { stream, tasks })
    }

    pub async fn release(self, vector: [f32; 2]) -> Result<()> {
        self.tasks.close();
        let body = json!({"model": MODEL, "embeddings": [vector]}).to_string();
        send_reply(self.stream, 200, &body).await?;
        timeout(Duration::from_secs(4), self.tasks.wait())
            .await
            .context("embedding job did not drain after the HTTP response")?;
        Ok(())
    }
}

pub fn client(address: SocketAddr, model: &str, timeout: Duration) -> Result<Arc<EmbedClient>> {
    Ok(Arc::new(EmbedClient::new(
        format!("http://{address}/api/embed").parse()?,
        NonEmptyText::parse(model)?,
        NonZeroUsize::new(2).context("dimensions")?,
        timeout,
    )?))
}

pub async fn read_request(stream: TcpStream) -> Result<(TcpStream, Value)> {
    let mut wire = BufReader::new(stream);
    let mut length = None;
    let mut line = String::new();
    wire.read_line(&mut line).await?;
    anyhow::ensure!(
        line.starts_with("POST /api/embed "),
        "unexpected embedding request: {line}"
    );
    line.clear();
    let mut json = false;
    while wire.read_line(&mut line).await? != 0 && !line.trim().is_empty() {
        if let Some((key, value)) = line.split_once(':')
            && key.eq_ignore_ascii_case("content-type")
        {
            json = value
                .trim()
                .split(';')
                .next()
                .is_some_and(|mime| mime.eq_ignore_ascii_case("application/json"));
        }
        if let Some(value) = line.to_ascii_lowercase().strip_prefix("content-length:") {
            length = Some(value.trim().parse::<usize>()?);
        }
        line.clear();
    }

    anyhow::ensure!(json, "missing JSON content type");
    let mut body = vec![0; length.context("missing embedding request length")?];
    wire.read_exact(&mut body).await?;
    Ok((wire.into_inner(), serde_json::from_slice(&body)?))
}

pub async fn send_reply(mut stream: TcpStream, status: u16, body: &str) -> Result<()> {
    let reply = format!(
        "HTTP/1.1 {status} Test\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    stream.write_all(reply.as_bytes()).await?;
    Ok(())
}

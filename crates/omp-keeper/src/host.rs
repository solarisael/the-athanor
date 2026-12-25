//! Only the child attaches. The keeper can observe presence and drain its dedicated slot once.

use anyhow::{Result, anyhow, bail};
use hearth_ids::{RoomKey, UuidLower};
use protocol::{PortableControl, PortableReply as Reply, PortableRequest as Request};
use reqwest::{Client, Url, redirect, retry};
use tokio::time::{Duration, timeout};

const CALL_LIMIT: Duration = Duration::from_secs(3);
const REPLY_LIMIT: usize = 64 * 1024;

pub(super) struct Host<'a> {
    client: Client,
    endpoint: Url,
    token: &'a str,
}

impl<'a> Host<'a> {
    pub fn new(origin: &str, room: &RoomKey, token: &'a str) -> Result<Self> {
        if token.len() < 32 || !token.bytes().all(|byte| byte.is_ascii_graphic()) {
            bail!("invalid ATHANOR_TOKEN");
        }

        let mut endpoint = loopback(origin)?;
        endpoint.set_path(&format!("/room/{room}/session"));
        let client = Client::builder()
            .no_proxy()
            .redirect(redirect::Policy::none())
            .retry(retry::never())
            .build()?;

        Ok(Self {
            client,
            endpoint,
            token,
        })
    }

    pub fn origin(&self) -> &str {
        &self.endpoint[..url::Position::BeforePath]
    }

    pub async fn present(&self, id: UuidLower) -> Result<bool> {
        let Reply::Status {
            instances,
            chat_recipient,
        } = self.call(Request::Status {}).await?
        else {
            bail!("Host did not return session status");
        };

        if chat_recipient == Some(id) {
            bail!("keeper refuses to drain a chat recipient");
        }

        Ok(instances.contains(&id))
    }

    pub async fn claim(&self, instance_id: UuidLower) -> Result<()> {
        let reply = self.call(Request::ChatDelivery { instance_id }).await?;
        let Reply::ChatDelivery { messages, controls } = reply else {
            bail!("Host did not return a delivery");
        };

        if !messages.is_empty() || controls != [PortableControl::Restart {}] {
            bail!("keeper requires exactly one restart control and no messages");
        }

        let detached = self.call(Request::Detach { instance_id }).await?;

        if detached != (Reply::Detached { instance_id }) {
            bail!("Host did not detach the predecessor");
        }

        Ok(())
    }

    async fn call(&self, request: Request) -> Result<Reply> {
        timeout(CALL_LIMIT, self.post(request))
            .await
            .map_err(|_| anyhow!("Host session request timed out"))?
    }

    async fn post(&self, request: Request) -> Result<Reply> {
        let mut response = self
            .client
            .post(self.endpoint.clone())
            .bearer_auth(self.token)
            .json(&request)
            .send()
            .await
            .map_err(|_| anyhow!("Host session request failed"))?;

        if !response.status().is_success() {
            bail!(
                "Host refused session request (HTTP {})",
                response.status().as_u16()
            );
        }

        let mut body = Vec::new();
        while let Some(chunk) = response
            .chunk()
            .await
            .map_err(|_| anyhow!("Host session read failed"))?
        {
            if body.len() + chunk.len() > REPLY_LIMIT {
                bail!("Host session reply too large");
            }

            body.extend_from_slice(&chunk);
        }

        // A malformed reply or its parse error can echo credentials.
        serde_json::from_slice(&body).map_err(|_| anyhow!("invalid Host session reply"))
    }
}

fn loopback(raw: &str) -> Result<Url> {
    let mut url = Url::parse(raw).map_err(|_| anyhow!("invalid Host URL"))?;
    let bare = raw.strip_suffix('/').unwrap_or(raw);
    let origin = url.origin().ascii_serialization();

    if url.scheme() != "http"
        || (bare != origin && bare.strip_suffix(":80") != Some(origin.as_str()))
        || url.port() == Some(0)
    {
        bail!("expected a bare loopback HTTP origin");
    }

    match url.host_str() {
        Some("localhost") => url.set_host(Some("127.0.0.1"))?,
        Some("127.0.0.1" | "[::1]") => (),
        _ => bail!("keeper requires a loopback Host"),
    }

    Ok(url)
}

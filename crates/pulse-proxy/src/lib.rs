//! Pulse's only browser origin. Neither side inherits headers from the other.
mod assets;
mod socket;

use std::{
    net::{Ipv4Addr, SocketAddr},
    path::PathBuf,
    sync::Arc,
    time::Duration,
};

use anyhow::{Context, Result, ensure};
use axum::Router;
use axum::body::{Body, to_bytes};
use axum::extract::{Request, State};
use axum::http::{HeaderValue, Method, StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use cap_std::fs::Dir;
use hearth_ids::RoomKey;
use reqwest::{Client, redirect};
use serde::Serialize;
use tokio::time::timeout;
use tokio_util::{sync::CancellationToken, task::TaskTracker};

const MAX_INPUT: usize = 2 * 1024 * 1024;
const MAX_OUTPUT: usize = 16 * 1024 * 1024;
const BAD_GATEWAY: StatusCode = StatusCode::BAD_GATEWAY;

pub struct Config {
    pub host_url: String,
    pub token: String,
    pub assets: PathBuf,
    pub rooms: Vec<RoomKey>,
}

#[derive(Clone, Default)]
pub struct Sockets {
    stop: CancellationToken,
    tasks: TaskTracker,
}

impl Sockets {
    /// Call after HTTP shutdown. Axum runs upgraded connections outside the listener.
    pub async fn shutdown(&self) {
        self.stop.cancel();
        self.tasks.close();
        self.tasks.wait().await;
    }
}

struct Proxy {
    authority: String,
    origin: String,
    upstream: SocketAddr,
    bearer: HeaderValue,
    client: Client,
    assets: Dir,
    sockets: Sockets,
}

impl Proxy {
    fn exposes_token(&self, data: &[u8]) -> bool {
        let token = &self.bearer.as_bytes()[b"Bearer ".len()..];
        memchr::memmem::find(data, token).is_some()
    }
}

#[derive(Serialize)]
struct Layout {
    rooms: Vec<RoomKey>,
}

/// Pass the actual local listener address, including the OS-assigned port.
/// This pins the asset directory and creates one client pool for this origin.
pub fn router(config: Config, address: SocketAddr, sockets: Sockets) -> Result<Router> {
    ensure!(
        address.ip() == Ipv4Addr::LOCALHOST && address.port() != 0,
        "Pulse requires a bound IPv4 loopback listener"
    );
    let upstream = host_address(&config.host_url)?;
    ensure!(upstream != address, "Pulse cannot proxy itself");
    ensure!(
        !config.token.is_empty() && config.token.bytes().all(|b| b.is_ascii_graphic()),
        "Invalid Host token"
    );

    let mut bearer = HeaderValue::from_str(&format!("Bearer {}", config.token))?;
    bearer.set_sensitive(true);
    let client = Client::builder()
        .no_proxy()
        .redirect(redirect::Policy::none())
        .timeout(Duration::from_secs(20))
        .build()?;
    let authority = if address.port() == 80 {
        address.ip().to_string()
    } else {
        address.to_string()
    };
    let proxy = Arc::new(Proxy {
        origin: format!("http://{authority}"),
        authority,
        upstream,
        bearer,
        client,
        assets: assets::open(&config.assets)?,
        sockets,
    });

    Ok(routes(config.rooms)?
        .fallback_service(get(assets::serve).with_state(proxy.clone()))
        .layer(middleware::from_fn_with_state(
            proxy.clone(),
            browser_boundary,
        ))
        .with_state(proxy))
}

fn host_address(url: &str) -> Result<SocketAddr> {
    let authority = url
        .strip_prefix("http://")
        .context("Expected http:// Host URL")?
        .trim_end_matches('/');
    let address = match authority.strip_prefix("localhost:") {
        Some(port) => SocketAddr::from((Ipv4Addr::LOCALHOST, port.parse()?)),
        None => authority.parse()?,
    };
    ensure!(
        address.ip().is_loopback() && address.port() != 0,
        "Expected a loopback Host URL with port"
    );

    Ok(address)
}

fn routes(rooms: Vec<RoomKey>) -> Result<Router<Arc<Proxy>>> {
    ensure!(!rooms.is_empty(), "Provide at least one Pulse room");
    let mut unique = std::collections::HashSet::new();
    let mut api = Router::new().route("/health", get(forward));

    for room in &rooms {
        ensure!(unique.insert(room), "Duplicate Pulse room");
        let base = format!("/room/{room}");
        api = api
            .route(&format!("{base}/spirits"), get(forward))
            .route(&format!("{base}/insula/status"), get(forward))
            .route(&format!("{base}/session"), post(forward))
            .route(&format!("{base}/ws"), get(socket::upgrade));
    }

    let layout = axum::body::Bytes::from(serde_json::to_vec(&Layout { rooms })?);
    let api = api.route(
        "/layout",
        get(move || async move { ([(header::CONTENT_TYPE, "application/json")], layout) }),
    );
    Ok(Router::new().nest("/api", api))
}

// A launcher may mark the initial tab as cross-site. Only the public entry
// document can be navigated that way, never a frame, API request or upgrade.
fn entry_navigation(req: &Request) -> bool {
    req.method() == Method::GET
        && req.uri().path() == "/"
        && req
            .headers()
            .get("sec-fetch-mode")
            .is_some_and(|v| v == "navigate")
        && req
            .headers()
            .get("sec-fetch-dest")
            .is_some_and(|v| v == "document")
}

fn admit(proxy: &Proxy, req: &Request) -> bool {
    let headers = req.headers();
    let origin_required = req.method() == Method::POST || req.uri().path().ends_with("/ws");
    let mut origins = headers.get_all(header::ORIGIN).iter();
    let same_origin = match origins.next() {
        Some(value) => value == proxy.origin.as_str() && origins.next().is_none(),
        None => !origin_required,
    };

    same_origin
        && headers
            .get_all(header::HOST)
            .iter()
            .map(HeaderValue::as_bytes)
            .eq([proxy.authority.as_bytes()])
        && (entry_navigation(req)
            || headers
                .get_all("sec-fetch-site")
                .iter()
                .all(|v| v == "same-origin" || v == "none"))
        && !headers.contains_key(header::SEC_WEBSOCKET_PROTOCOL)
        && req.uri().authority().is_none()
        && req.uri().query().is_none()
}

async fn browser_boundary(
    State(proxy): State<Arc<Proxy>>,
    req: Request,
    next: Next,
) -> Result<Response, StatusCode> {
    if !admit(&proxy, &req) {
        return Err(StatusCode::FORBIDDEN);
    }

    // Check complete bodies, not individual HTTP chunks: credentials may span chunks.
    let (mut parts, body) = next.run(req).await.into_parts();
    let bytes = to_bytes(body, MAX_OUTPUT).await.map_err(|_| BAD_GATEWAY)?;

    if proxy.exposes_token(&bytes) {
        return Err(BAD_GATEWAY);
    }

    parts
        .headers
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    parts.headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    parts
        .headers
        .insert(header::X_FRAME_OPTIONS, HeaderValue::from_static("DENY"));
    parts.headers.insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static(
            "default-src 'self'; connect-src 'self'; frame-ancestors 'none'; object-src 'none'; base-uri 'none'; form-action 'none'",
        ),
    );
    Ok(Response::from_parts(parts, Body::from(bytes)))
}

async fn forward(
    State(proxy): State<Arc<Proxy>>,
    request: Request,
) -> Result<Response, StatusCode> {
    let url = format!("http://{}{}", proxy.upstream, request.uri().path());
    let mut outbound = proxy
        .client
        .request(request.method().clone(), url)
        .header(header::AUTHORIZATION, proxy.bearer.clone());

    if request.method() == Method::POST {
        let content_type = request
            .headers()
            .get(header::CONTENT_TYPE)
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.split(';').next());

        if !content_type.is_some_and(|mime| mime.trim().eq_ignore_ascii_case("application/json")) {
            return Err(StatusCode::UNSUPPORTED_MEDIA_TYPE);
        }
        let body = timeout(
            Duration::from_secs(15),
            to_bytes(request.into_body(), MAX_INPUT),
        )
        .await
        .map_err(|_| StatusCode::REQUEST_TIMEOUT)?
        .map_err(|_| StatusCode::PAYLOAD_TOO_LARGE)?;
        outbound = outbound
            .header(header::CONTENT_TYPE, "application/json")
            .body(body);
    }

    let upstream: axum::http::Response<reqwest::Body> =
        outbound.send().await.map_err(|_| BAD_GATEWAY)?.into();
    let status = upstream.status();

    if status.is_redirection() || status.is_informational() {
        return Err(BAD_GATEWAY);
    }

    Ok((
        status,
        [(header::CONTENT_TYPE, "application/json")],
        Body::new(upstream.into_body()),
    )
        .into_response())
}

use std::{env, fs, net::SocketAddr, path::Path, time::Duration};

use anyhow::{Context, Result};
use axum::{
    Router,
    body::{Body, to_bytes},
    http::{HeaderMap, Request, StatusCode, header},
    middleware::{self, Next},
    response::Response,
};
use futures_util::{SinkExt, StreamExt};
use hearth_ids::{RoomKey, UuidLower};
use house_runtime::{House, Mode};
use protocol::{PortableReply, ServerBody, ServerEnvelope, ServerResponse, SubscriptionTopic};
use pulse_proxy::{Config, Sockets, router};
use reqwest::Client;
use tokio::{net::TcpListener, task::JoinHandle, time::timeout};
use tokio_tungstenite::{
    connect_async,
    tungstenite::{Message, client::IntoClientRequest},
};
use tokio_util::sync::CancellationToken;
use tower::ServiceExt;

const TOKEN: &str = "unique-pulse-upstream-only-secret";
const HOST: &str = "127.0.0.1:4175";
const ORIGIN: &str = "http://127.0.0.1:4175";
const TIMEOUT: Duration = Duration::from_secs(5);

fn config(dir: &Path, upstream: &str, token: &str) -> Result<Config> {
    Ok(Config {
        host_url: upstream.into(),
        token: token.into(),
        assets: dir.to_owned(),
        rooms: vec![RoomKey::parse("study")?],
    })
}

fn browser_headers(headers: &HeaderMap, token: &str) {
    assert!(!headers.contains_key(header::AUTHORIZATION));
    assert!(!headers.contains_key(header::SET_COOKIE));
    assert!(
        !headers
            .values()
            .any(|value| memchr::memmem::find(value.as_bytes(), token.as_bytes()).is_some())
    );
}

async fn request(app: &Router, req: Request<Body>, expected: StatusCode) -> Result<String> {
    let response = app.clone().oneshot(req).await?;
    assert_eq!(response.status(), expected);
    browser_headers(response.headers(), TOKEN);

    if expected == StatusCode::OK {
        assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
    }

    let bytes = to_bytes(response.into_body(), 8192).await?;
    let text = String::from_utf8(bytes.to_vec())?;
    assert!(!text.contains(TOKEN));
    Ok(text)
}

#[tokio::test]
async fn rejects_cross_origin_requests_even_on_loopback() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let local = || config(dir.path(), "http://127.0.0.1:8787", TOKEN);
    let address = HOST.parse()?;
    assert!(router(local()?, "0.0.0.0:4175".parse()?, Sockets::default()).is_err());

    for host in [
        "http://203.0.113.1:80",
        "http://127.0.0.1:80@external.invalid:80",
        ORIGIN,
    ] {
        assert!(
            router(
                config(dir.path(), host, TOKEN)?,
                address,
                Sockets::default()
            )
            .is_err()
        );
    }

    let app = router(local()?, address, Sockets::default())?;
    let layout = || Request::get("/api/layout").header(header::HOST, HOST);
    let same = layout()
        .header(header::ORIGIN, ORIGIN)
        .body(Body::empty())?;
    let body = request(&app, same, StatusCode::OK).await?;
    assert_eq!(body, r#"{"rooms":["study"]}"#);

    for invalid in [
        Request::get("/api/layout"),
        Request::get("/api/layout").header(header::HOST, "external.invalid:4175"),
        layout().header(header::HOST, HOST),
        layout().header(header::ORIGIN, "http://127.0.0.1:4176"),
        layout()
            .header(header::ORIGIN, ORIGIN)
            .header(header::ORIGIN, "null"),
        layout().header("sec-fetch-site", "cross-site"),
        Request::get("/api/health?token=wrong").header(header::HOST, HOST),
        Request::post("/api/room/study/session").header(header::HOST, HOST),
        Request::post("/api/room/study/session")
            .header(header::HOST, HOST)
            .header(header::ORIGIN, "https://external.invalid"),
        Request::get("/api/room/study/ws").header(header::HOST, HOST),
        Request::get("/api/room/study/ws")
            .header(header::HOST, HOST)
            .header(header::ORIGIN, ORIGIN)
            .header(header::SEC_WEBSOCKET_PROTOCOL, "hidden"),
    ] {
        request(&app, invalid.body(Body::empty())?, StatusCode::FORBIDDEN).await?;
    }

    let other = Request::get("/api/room/den/spirits")
        .header(header::HOST, HOST)
        .body(Body::empty())?;
    request(&app, other, StatusCode::NOT_FOUND).await?;
    Ok(())
}

#[tokio::test]
async fn static_files_never_follow_links_or_publish_a_credential() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let root = dir.path().join("pulse");
    fs::create_dir_all(root.join("src"))?;
    fs::write(root.join("index.html"), "<title>Pulse</title>")?;
    fs::write(root.join("src/main.js"), "export {};")?;
    fs::write(root.join("private.js"), TOKEN)?;
    fs::write(dir.path().join("outside.js"), "outside")?;
    let app = router(
        config(&root, "http://127.0.0.1:8787", TOKEN)?,
        HOST.parse()?,
        Sockets::default(),
    )?;
    let get = |path: &str| {
        Request::get(path)
            .header(header::HOST, HOST)
            .body(Body::empty())
    };
    assert_eq!(
        request(&app, get("/")?, StatusCode::OK).await?,
        "<title>Pulse</title>"
    );
    assert_eq!(
        request(&app, get("/src/main.js")?, StatusCode::OK).await?,
        "export {};"
    );
    request(&app, get("/private.js")?, StatusCode::BAD_GATEWAY).await?;

    let navigation = |path: &str| {
        Request::get(path)
            .header(header::HOST, HOST)
            .header("sec-fetch-mode", "navigate")
            .header("sec-fetch-dest", "document")
            .header("sec-fetch-site", "cross-site")
    };
    let entry = navigation("/").body(Body::empty())?;
    assert_eq!(
        request(&app, entry, StatusCode::OK).await?,
        "<title>Pulse</title>"
    );

    for forbidden in [
        navigation("/api/layout"),
        navigation("/").header(header::ORIGIN, "https://external.invalid"),
    ] {
        request(&app, forbidden.body(Body::empty())?, StatusCode::FORBIDDEN).await?;
    }

    for path in [
        "/../outside.js",
        "/src/../index.html",
        "/%2e%2e/outside.js",
        "/..%5Coutside.js",
        "//index.html",
    ] {
        request(&app, get(path)?, StatusCode::NOT_FOUND).await?;
    }

    #[cfg(unix)]
    {
        use std::os::unix::fs::symlink;
        symlink("../outside.js", root.join("escape.js"))?;
        symlink("src", root.join("alias"))?;
        symlink("index.html", root.join("alias.html"))?;

        for path in ["/escape.js", "/alias/main.js", "/alias.html"] {
            request(&app, get(path)?, StatusCode::NOT_FOUND).await?;
        }
    }
    Ok(())
}

struct Server {
    stop: CancellationToken,
    task: JoinHandle<std::io::Result<()>>,
}

impl Server {
    fn start(listener: TcpListener, app: Router) -> Self {
        let stop = CancellationToken::new();
        let serve =
            axum::serve(listener, app).with_graceful_shutdown(stop.clone().cancelled_owned());
        Self {
            stop,
            task: tokio::spawn(serve.into_future()),
        }
    }

    async fn shutdown(self) -> Result<()> {
        self.stop.cancel();
        timeout(TIMEOUT, self.task).await???;
        Ok(())
    }
}

async fn check_headers(req: Request<Body>, next: Next) -> Response {
    let headers = req.headers();
    assert!(!headers.contains_key(header::COOKIE));
    assert!(!headers.contains_key(header::ORIGIN));
    assert!(!headers.contains_key("x-forwarded-for"));
    let mut response = next.run(req).await;
    response
        .headers_mut()
        .insert(header::SET_COOKIE, header::HeaderValue::from_static(TOKEN));
    response
}

#[tokio::test]
async fn protected_routes_and_subscription_use_the_proxy_credentials() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let root = dir.path().join("vault");
    fs::create_dir_all(root.join("study"))?;
    let house = House::start(house_runtime::Config {
        secret: [33; 32],
        state_dir: dir.path().join("state"),
        mode: Mode::Vault {
            root,
            rooms: vec![RoomKey::parse("study")?],
        },
    })
    .await?;
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let url = format!("http://{}", listener.local_addr()?);
    let app = host::router(house.clone(), TOKEN.into()).layer(middleware::from_fn(check_headers));
    let host = Server::start(listener, app);

    let result = exercise(&url, TOKEN).await;
    host.shutdown().await?;
    timeout(TIMEOUT, house.shutdown()).await?;
    result?;

    // verify_doors runs this same contract against the separately launched
    // binary as well as the instrumented in-process Host above.
    if env::var_os("SANDBOX_MODE").is_some() {
        exercise(&env::var("SANDBOX_URL")?, &env::var("SANDBOX_TOKEN")?).await?;
    }

    Ok(())
}

async fn exercise(host: &str, token: &str) -> Result<()> {
    let dir = tempfile::tempdir()?;
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let address = listener.local_addr()?;
    let sockets = Sockets::default();
    let app = router(config(dir.path(), host, token)?, address, sockets.clone())?;
    let server = Server::start(listener, app);
    let origin = format!("http://{address}");
    let client = Client::builder().no_proxy().timeout(TIMEOUT).build()?;
    let unauth = client
        .get(format!("{host}/room/study/spirits"))
        .send()
        .await?;
    assert_eq!(unauth.status(), StatusCode::UNAUTHORIZED);

    for path in [
        "health",
        "room/study/spirits",
        "room/study/insula/status",
        "room/study/session",
    ] {
        let url = format!("{origin}/api/{path}");
        let request = if path.ends_with("session") {
            client
                .post(url)
                .header(header::CONTENT_TYPE, "application/json")
                .body(r#"{"action":"status"}"#)
        } else {
            client.get(url)
        };
        let reply = request
            .header(header::ORIGIN, &origin)
            .header(header::COOKIE, "other=private")
            .header("x-forwarded-for", "192.0.2.1")
            .bearer_auth("wrong")
            .send()
            .await?;
        assert_eq!(reply.status(), StatusCode::OK, "{path}");
        browser_headers(reply.headers(), token);
        let bytes = reply.bytes().await?;
        assert!(!std::str::from_utf8(&bytes)?.contains(token));

        match path {
            "health" => assert!(matches!(
                serde_json::from_slice(&bytes)?,
                ServerResponse::Health { .. }
            )),
            "room/study/spirits" => assert!(
                matches!(serde_json::from_slice(&bytes)?, ServerResponse::Spirits { rooms } if rooms.contains(&RoomKey::parse("study")?))
            ),
            "room/study/insula/status" => assert!(matches!(
                serde_json::from_slice(&bytes)?,
                ServerResponse::Insula { .. }
            )),
            _ => assert!(matches!(
                serde_json::from_slice(&bytes)?,
                PortableReply::Status { .. }
            )),
        }
    }

    let mut socket = subscribe(address, &origin, token).await?;
    server.shutdown().await?;
    timeout(TIMEOUT, sockets.shutdown()).await?;
    let closing = timeout(TIMEOUT, socket.next())
        .await?
        .context("missing close frame")??;
    assert!(closing.is_close());
    Ok(())
}

async fn subscribe(
    address: SocketAddr,
    origin: &str,
    token: &str,
) -> Result<
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>,
> {
    let mut request = format!("ws://{address}/api/room/study/ws").into_client_request()?;
    request
        .headers_mut()
        .insert(header::ORIGIN, origin.parse()?);
    request
        .headers_mut()
        .insert(header::AUTHORIZATION, "Bearer wrong".parse()?);
    let (mut socket, response) = timeout(TIMEOUT, connect_async(request)).await??;
    browser_headers(response.headers(), token);
    let id = "272872e6-7092-4364-b4fc-9fa933665191";
    socket.send(Message::text(format!(r#"{{"meta":{{"request_id":"{id}","room":"study"}},"command":{{"type":"subscribe","topic":"chat"}}}}"#))).await?;
    let frame = timeout(TIMEOUT, socket.next())
        .await?
        .context("missing subscription")??;
    let text = frame.to_text()?;
    assert!(!text.contains(token));
    let envelope: ServerEnvelope = serde_json::from_str(text)?;
    assert_eq!(envelope.request_id, Some(UuidLower::parse(id)?));
    assert!(matches!(
        envelope.body,
        ServerBody::Response(ServerResponse::Subscribed {
            topic: SubscriptionTopic::Chat,
            ..
        })
    ));
    Ok(socket)
}

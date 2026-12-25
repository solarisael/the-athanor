#![cfg(target_os = "linux")]

use anyhow::{Context, Result};
use axum::{
    Json, Router,
    extract::State,
    http::{HeaderMap, StatusCode, Uri},
    response::{IntoResponse, Response},
    routing::post,
};
use hearth_ids::UuidLower;
use interactive_process::ProcessWatch;
use omp_keeper::{Config, run};
use protocol::{PortableControl::Restart, PortableReply as Reply, PortableRequest as Request};
use std::{
    ffi::OsString,
    fs,
    future::pending,
    os::unix::fs::symlink,
    path::{Path, PathBuf},
    sync::Arc,
};
use tempfile::tempdir;
use tokio::{
    net::TcpListener,
    sync::{Mutex, Notify, oneshot},
    time::{self, Duration, sleep, timeout},
};

const TOKEN: &str = "keeper-test-bearer-not-for-the-command-line";
const CHILD: &str = r#"
set -eu
[ "$ATHANOR_ROOM" = study ] && [ "$ATHANOR_URL" = "$EXPECTED_ORIGIN" ] || exit 42
[ "$ATHANOR_TOKEN" = "$EXPECTED_TOKEN" ] && [ "$1" = 'two words' ] && [ $# = 1 ] || exit 43
if [ ! -f predecessor ]; then
    printf %s "$ATHANOR_KEEPER_INSTANCE" > predecessor
    exit 87
fi
printf %s "$$" > pid
printf %s "$ATHANOR_KEEPER_INSTANCE" > new-id
mv new-id successor
exec sleep 10
"#;

fn config<'a>(root: &'a Path, host_url: &'a str, argv: &'a [OsString]) -> Config<'a> {
    Config {
        root,
        cwd: root,
        host_url,
        argv,
        room: "study",
        token: TOKEN,
        environment: vec![
            ("PATH".into(), env!("PATH").into()),
            ("EXPECTED_ORIGIN".into(), host_url.into()),
            ("EXPECTED_TOKEN".into(), TOKEN.into()),
            ("ATHANOR_TOKEN".into(), "stale".into()),
        ],
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Scenario {
    Restart,
    Missing,
    Recipient,
    Empty,
    Duplicate,
    WrongDetach,
    EchoSecret,
    Timeout(usize),
    Stale,
}

struct Server {
    root: PathBuf,
    scenario: Scenario,
    calls: Mutex<Vec<Request>>,
    successor: Mutex<Option<ProcessWatch>>,
}

fn read_id(path: &Path) -> Result<UuidLower> {
    Ok(UuidLower::parse(&fs::read_to_string(path)?)?)
}

async fn session(
    State(server): State<Arc<Server>>,
    uri: Uri,
    headers: HeaderMap,
    Json(request): Json<Request>,
) -> Result<Response, StatusCode> {
    let auth = headers
        .get("authorization")
        .and_then(|value| value.to_str().ok());

    if auth != Some(format!("Bearer {TOKEN}").as_str()) || uri.query().is_some() {
        return Err(StatusCode::UNAUTHORIZED);
    }

    let mut calls = server.calls.lock().await;
    calls.push(request);
    let number = calls.len();
    drop(calls);

    let scenario = server.scenario;
    let old = read_id(&server.root.join("predecessor")).map_err(|_| StatusCode::CONFLICT)?;
    let unrelated = UuidLower::parse("abcdefab-cdef-4abc-9000-123456789abc")
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;

    if number >= 4 {
        while !server.root.join("successor").exists() {
            sleep(Duration::from_millis(5)).await;
        }

        let pid = fs::read_to_string(server.root.join("pid")).map_err(|_| StatusCode::CONFLICT)?;
        let pid = pid.parse().map_err(|_| StatusCode::CONFLICT)?;
        *server.successor.lock().await =
            Some(ProcessWatch::open(pid).map_err(|_| StatusCode::CONFLICT)?);
    }

    if scenario == Scenario::Timeout(number) {
        // Pause only after real socket I/O. The keeper's deadline must fire before this reply.
        time::pause();
        sleep(Duration::from_secs(10)).await;
        return Err(StatusCode::GATEWAY_TIMEOUT);
    }
    if scenario == Scenario::EchoSecret {
        return Ok(format!("{{\"action\":\"{TOKEN}\"}}").into_response());
    }

    let reply = match number {
        1 => Reply::Status {
            instances: if scenario == Scenario::Missing {
                vec![unrelated]
            } else {
                vec![unrelated, old]
            },
            chat_recipient: (scenario == Scenario::Recipient).then_some(old),
        },
        2 => Reply::ChatDelivery {
            messages: vec![],
            controls: match scenario {
                Scenario::Empty => vec![],
                Scenario::Duplicate => vec![Restart {}, Restart {}],
                _ => vec![Restart {}],
            },
        },
        3 => Reply::Detached {
            instance_id: if scenario == Scenario::WrongDetach {
                unrelated
            } else {
                old
            },
        },
        4 => Reply::Status {
            instances: vec![old],
            chat_recipient: None,
        },
        _ if scenario == Scenario::Stale => {
            time::pause();
            time::advance(Duration::from_secs(25)).await;
            return Err(StatusCode::GATEWAY_TIMEOUT);
        }
        _ => Reply::Status {
            instances: vec![
                read_id(&server.root.join("successor")).map_err(|_| StatusCode::CONFLICT)?,
            ],
            chat_recipient: None,
        },
    };

    Ok(Json(reply).into_response())
}

struct Receipt {
    exit: Result<i32>,
    steps: Vec<(&'static str, &'static str, &'static str)>,
    calls: Vec<Request>,
}

async fn exercise(scenario: Scenario) -> Result<Receipt> {
    let root = tempdir()?;
    let server = Arc::new(Server {
        root: root.path().into(),
        scenario,
        calls: Mutex::default(),
        successor: Mutex::default(),
    });
    let app = Router::new()
        .route("/room/study/session", post(session))
        .with_state(server.clone());
    let socket = TcpListener::bind("127.0.0.1:0").await?;
    let url = format!("http://{}", socket.local_addr()?);
    let (done, stop) = oneshot::channel::<()>();
    let task = tokio::spawn(async move {
        axum::serve(socket, app)
            .with_graceful_shutdown(async {
                let _ = stop.await;
            })
            .await
    });

    let argv = ["/bin/sh", "-c", CHILD, "fake-omp", "two words"].map(OsString::from);
    let mut steps = vec![];
    let shutdown = Notify::new();
    let keeper = run(
        config(root.path(), &url, &argv),
        shutdown.notified(),
        |step| {
            steps.push((step.from, step.event, step.to));
            if step.event == "verified" {
                shutdown.notify_one();
            }
        },
    );
    let exit = timeout(Duration::from_secs(40), keeper).await;
    drop(done);
    timeout(Duration::from_secs(15), task).await???;

    let old = read_id(&root.path().join("predecessor"))?;
    let calls = std::mem::take(&mut *server.calls.lock().await);
    let expected = [
        Request::Status {},
        Request::ChatDelivery { instance_id: old },
        Request::Detach { instance_id: old },
        Request::Status {},
        Request::Status {},
    ];
    assert_eq!(calls, expected[..calls.len()]);

    if calls.len() >= 4 {
        assert_ne!(old, read_id(&root.path().join("successor"))?);
        let successor = server.successor.lock().await;
        assert!(
            successor
                .as_ref()
                .context("unobserved successor")?
                .has_exited()?
        );
    } else {
        assert!(!root.path().join("successor").exists());
    }

    Ok(Receipt {
        exit: exit?,
        steps,
        calls,
    })
}

#[tokio::test]
async fn verifies_only_a_live_fresh_successor_after_one_claim() -> Result<()> {
    let receipt = exercise(Scenario::Restart).await?;
    assert_eq!(receipt.exit?, 0);
    assert_eq!(receipt.calls.len(), 5);
    assert_eq!(
        receipt.steps,
        [
            ("supervising", "child_exit_87", "querying_status"),
            ("querying_status", "intent_ready", "claiming"),
            ("claiming", "claimed", "relaunching"),
            ("relaunching", "spawned", "verifying"),
            ("verifying", "verified", "supervising"),
            ("supervising", "halt", "halted"),
        ]
    );
    Ok(())
}

#[tokio::test]
async fn missing_or_chat_slot_is_never_drained() -> Result<()> {
    for scenario in [Scenario::Missing, Scenario::Recipient, Scenario::EchoSecret] {
        let receipt = exercise(scenario).await?;
        assert_eq!(receipt.calls.len(), 1);
        assert_eq!(
            receipt.steps.last(),
            Some(&("querying_status", "no_intent", "halted"))
        );
        let error = receipt.exit.err().context("restart should fail")?;
        assert!(!format!("{error:#}").contains(TOKEN));
    }
    Ok(())
}

#[tokio::test]
async fn absent_or_ambiguous_claim_never_relaunches() -> Result<()> {
    for (scenario, calls) in [
        (Scenario::Empty, 2),
        (Scenario::Duplicate, 2),
        (Scenario::WrongDetach, 3),
    ] {
        let receipt = exercise(scenario).await?;
        assert!(receipt.exit.is_err());
        assert_eq!(receipt.calls.len(), calls);
        assert_eq!(receipt.steps.last(), Some(&("claiming", "halt", "halted")));
    }
    Ok(())
}

#[tokio::test]
async fn stalled_host_halts_without_retry_or_orphan() -> Result<()> {
    for (number, phase, event) in [
        (1, "querying_status", "no_intent"),
        (2, "claiming", "halt"),
        (3, "claiming", "halt"),
        (4, "verifying", "halt"),
    ] {
        let receipt = exercise(Scenario::Timeout(number)).await?;
        time::resume();
        let error = receipt.exit.err().context("timeout should fail")?;
        assert!(error.to_string().contains("timed out"));
        assert_eq!(receipt.calls.len(), number);
        assert_eq!(receipt.steps.last(), Some(&(phase, event, "halted")));
    }
    Ok(())
}

#[tokio::test]
async fn verification_has_a_deadline_across_polls() -> Result<()> {
    let receipt = exercise(Scenario::Stale).await?;
    let error = receipt.exit.err().context("stale status should fail")?;
    assert!(error.to_string().contains("verification timed out"));
    assert_eq!(receipt.steps.last(), Some(&("verifying", "halt", "halted")));
    Ok(())
}

#[tokio::test]
async fn contention_is_per_room_and_shutdown_releases_the_lock() -> Result<()> {
    let root = tempdir()?;
    let url = "http://localhost:4174";
    let argv = ["/bin/sh", "-c", "echo $$ > pid; exec sleep 10"].map(OsString::from);
    let contender = ["/bin/sh", "-c", "echo launched >> launches; exit 19"].map(OsString::from);
    let notify = Notify::new();
    let first = run(config(root.path(), url, &argv), notify.notified(), drop);
    let race = async {
        let pid = root.path().join("pid");
        while !fs::read_to_string(&pid).is_ok_and(|s| s.ends_with('\n')) {
            sleep(Duration::from_millis(5)).await;
        }
        let watch = ProcessWatch::open(fs::read_to_string(pid)?.trim().parse()?)?;
        let second = run(config(root.path(), url, &contender), pending(), drop).await;
        assert!(
            second
                .err()
                .context("contender launched")?
                .to_string()
                .contains("lock")
        );
        assert!(!root.path().join("launches").exists());
        let other = Config {
            room: "garden",
            ..config(root.path(), url, &contender)
        };
        assert_eq!(run(other, pending(), drop).await?, 19);
        assert!(!watch.has_exited()?);
        notify.notify_one();
        Ok::<_, anyhow::Error>(watch)
    };
    let (exit, watch) = timeout(Duration::from_secs(5), async {
        tokio::try_join!(first, race)
    })
    .await??;
    assert_eq!(exit, 0);
    assert!(watch.has_exited()?);
    assert_eq!(
        run(config(root.path(), url, &contender), pending(), drop).await?,
        19
    );
    assert_eq!(
        fs::read_to_string(root.path().join("launches"))?,
        "launched\nlaunched\n"
    );
    Ok(())
}

#[tokio::test]
async fn unsafe_lock_and_host_are_refused_before_launch() -> Result<()> {
    let root = tempdir()?;
    let argv = ["/bin/sh", "-c", "echo launched > launched"].map(OsString::from);
    for url in [
        "http://example.com",
        "http://user@localhost",
        "http://localhost/?token=bad",
        "http://127.0.0.1/a/..",
    ] {
        assert!(
            run(config(root.path(), url, &argv), pending(), drop)
                .await
                .is_err()
        );
    }
    let dir = root.path().join("rooms/study");
    fs::create_dir_all(&dir)?;
    let outside = root.path().join("unrelated");
    fs::write(&outside, "preserved")?;
    symlink(&outside, dir.join("omp-keeper.lock"))?;
    assert!(
        run(
            config(root.path(), "http://localhost", &argv),
            pending(),
            drop
        )
        .await
        .is_err()
    );
    assert_eq!(fs::read_to_string(outside)?, "preserved");
    assert!(!root.path().join("launched").exists());
    Ok(())
}

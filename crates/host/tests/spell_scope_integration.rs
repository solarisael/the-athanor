//! Two-room Host -> AKASHA integration proof for #44 spell scope policy:
//! - Room-scoped `spell_casts_list` returns only the calling room's casts.
//! - House-scoped `spell_casts_list` returns casts across rooms.
//! - `spell_cast_record` refuses `House` target scope and binds the caller's room.
//! - `spell_tier_chains_resolve` applies room-over-house precedence per room.

use akasha::spirits::{SpiritRecord, begin_summon};
use chrono::Utc;
use futures_util::{SinkExt, StreamExt};
use host::{HostConfig, HouseConfig, KnockAutonomy, RoomSource, fresh_room_state, start};
use serde_json::{Value, json};
use sqlx::postgres::PgPoolOptions;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use tokio_tungstenite::tungstenite::{Message, client::IntoClientRequest};

const TOKEN: &str = "spell-scope-test-token";

fn room_config(house: &HouseConfig, root: &Path, record: &SpiritRecord) -> HostConfig {
    HostConfig {
        bind: house.bind,
        bearer_token: house.bearer_token.clone(),
        room_dir: root.join(&record.room),
        state_dir: root.join(&record.room).join("host"),
        house_dir: None,
        house_id: house.house_id.clone(),
        room: record.room.clone(),
        spirit: record.spirit.clone(),
        session: format!("app:{}", record.room),
        database_url: house.database_url.clone(),
        nats_url: None,
        nats_auth: None,
        knock_autonomy: KnockAutonomy::Off,
        operator: Some(record.operator.clone()),
    }
}

fn room_folder(root: &Path, record: &SpiritRecord) {
    let state = root
        .join(&record.room)
        .join(".omp/runtime/athanor-house-state.json");
    std::fs::create_dir_all(state.parent().unwrap()).unwrap();
    std::fs::write(
        state,
        fresh_room_state(&record.room, &record.spirit, &record.operator).to_string(),
    )
    .unwrap();
}

async fn wait_health(client: &reqwest::Client, url: &str) {
    for _ in 0..100 {
        if let Ok(res) = client.get(url).send().await
            && res.status().as_u16() == 200
        {
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("{url} never became healthy");
}

async fn organ_call(
    addr: std::net::SocketAddr,
    record: &SpiritRecord,
    operation: &str,
    target_scope: &str,
    params: Value,
) -> Value {
    let mut req = format!("ws://{addr}/room/{}/athanor/v1/ws", record.room)
        .into_client_request()
        .unwrap();
    req.headers_mut()
        .insert("authorization", format!("Bearer {TOKEN}").parse().unwrap());
    let (mut socket, _) = tokio_tungstenite::connect_async(req).await.unwrap();
    let msg_id = format!("m-{}", uuid::Uuid::new_v4());
    let session = format!("sess-{}", record.room);
    let now = Utc::now();
    let command = json!({
        "schema_version": 1,
        "command_or_event_type": "athanor.organ.call",
        "message_id": msg_id,
        "correlation_id": msg_id,
        "causation_id": msg_id,
        "idempotency_key": msg_id,
        "source_record_refs": [],
        "house_id": "solarisael",
        "sender_room": record.room,
        "sender_spirit": record.spirit,
        "sender_session": session,
        "recipient": "house-host",
        "reply_target": session,
        "scope": format!("room:{}:recall_policy", record.room),
        "visibility": "operator",
        "authority_class": "room_state",
        "max_hops": 1,
        "projection_id": "organ",
        "created_at": now.to_rfc3339(),
        "expires_at": (now + chrono::Duration::minutes(5)).to_rfc3339(),
        "organ_request": {
            "operation": operation,
            "target_scope": target_scope,
            "params": params
        }
    });
    socket
        .send(Message::text(serde_json::to_string(&command).unwrap()))
        .await
        .unwrap();
    let reply = socket.next().await.unwrap().unwrap().into_text().unwrap();
    let _ = socket.close(None).await;
    serde_json::from_str(&reply).unwrap()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires ATHANOR_SUBSTRATE_TEST_DATABASE_URL; creates and drops one isolated schema"]
async fn two_room_host_to_akasha_spell_scope_contract() {
    let url = std::env::var("ATHANOR_SUBSTRATE_TEST_DATABASE_URL")
        .expect("spell scope integration requires ATHANOR_SUBSTRATE_TEST_DATABASE_URL");
    assert!(!url.contains("solarisael_memory") && !url.contains("solarisael-house"));

    let schema = format!("athanor_spells_{}", uuid::Uuid::new_v4().simple());
    let admin = PgPoolOptions::new().max_connections(1).connect(&url).await.unwrap();
    sqlx::query(&format!("CREATE SCHEMA {schema}"))
        .execute(&admin)
        .await
        .unwrap();
    let separator = if url.contains('?') { '&' } else { '?' };
    let scoped = format!("{url}{separator}options[search_path]={schema},public");
    let pool = PgPoolOptions::new().max_connections(2).connect(&scoped).await.unwrap();
    akasha::migrations::run_migrations(&pool).await.unwrap();

    let root: PathBuf =
        std::env::temp_dir().join(format!("athanor-spell-scope-{}", uuid::Uuid::new_v4()));
    let alpha = SpiritRecord {
        room: "alpha".into(),
        spirit: "Alpha".into(),
        operator: "sol".into(),
    };
    let beta = SpiritRecord {
        room: "beta".into(),
        spirit: "Beta".into(),
        operator: "sol".into(),
    };
    room_folder(&root, &alpha);
    room_folder(&root, &beta);

    let house = HouseConfig {
        bind: "127.0.0.1:0".parse().unwrap(),
        bearer_token: TOKEN.into(),
        house_id: "solarisael".into(),
        database_url: Some(scoped.clone()),
        nats_url: None,
        nats_auth: None,
    };
    let seed = vec![room_config(&house, &root, &alpha)];
    let (factory_house, factory_root) = (house.clone(), root.clone());
    let factory =
        Arc::new(move |record: &SpiritRecord| room_config(&factory_house, &factory_root, record));
    let runtime = start(house, RoomSource::Spirits { seed, factory }).unwrap();
    let addr = runtime.address();
    let client = reqwest::Client::new();

    wait_health(&client, &format!("http://{addr}/room/alpha/health")).await;
    begin_summon(&pool, &beta, "test").await.unwrap().commit().await.unwrap();
    wait_health(&client, &format!("http://{addr}/room/beta/health")).await;

    // Seed house-level tier chain + beta room override.
    let tc_house = organ_call(
        addr,
        &alpha,
        "spell_tier_chain_upsert",
        "house",
        json!({ "tier": "swarm-cheap", "chain": ["test/house-model"], "strictModels": true }),
    )
    .await;
    assert_eq!(tc_house["result"]["ok"], json!(true), "{tc_house}");

    let tc_beta = organ_call(
        addr,
        &beta,
        "spell_tier_chain_upsert",
        "room",
        json!({ "tier": "swarm-cheap", "chain": ["test/beta-model"], "strictModels": true }),
    )
    .await;
    assert_eq!(tc_beta["result"]["ok"], json!(true), "{tc_beta}");

    let alpha_chains = organ_call(
        addr,
        &alpha,
        "spell_tier_chains_resolve",
        "room",
        json!({}),
    )
    .await;
    assert_eq!(
        alpha_chains["result"]["chains"]["swarm-cheap"]["chain"],
        json!(["test/house-model"]),
        "{alpha_chains}"
    );
    let beta_chains = organ_call(
        addr,
        &beta,
        "spell_tier_chains_resolve",
        "room",
        json!({}),
    )
    .await;
    assert_eq!(
        beta_chains["result"]["chains"]["swarm-cheap"]["chain"],
        json!(["test/beta-model"]),
        "{beta_chains}"
    );

    // Record one cast from alpha and one cast from beta.
    let cast_payload = |id: &str| {
        json!({
            "castId": id,
            "spellId": "locust-swarm",
            "spellVersion": "1",
            "gitSha": "abcdef0",
            "harness": "omp",
            "outcome": "delivered",
            "modelHonesty": "primary",
            "manifestCount": 1,
            "coveredCount": 1,
            "notCoveredCount": 0,
            "bounces": 0,
            "receipt": { "cast": id }
        })
    };
    let rec_a = organ_call(
        addr,
        &alpha,
        "spell_cast_record",
        "room",
        cast_payload("cast-alpha-1"),
    )
    .await;
    assert_eq!(rec_a["result"]["cast"]["room"], json!("alpha"), "{rec_a}");

    let rec_b = organ_call(
        addr,
        &beta,
        "spell_cast_record",
        "room",
        cast_payload("cast-beta-1"),
    )
    .await;
    assert_eq!(rec_b["result"]["cast"]["room"], json!("beta"), "{rec_b}");

    // SpellCastRecord with House scope must be refused.
    let rec_house = organ_call(
        addr,
        &alpha,
        "spell_cast_record",
        "house",
        cast_payload("cast-house-bad"),
    )
    .await;
    assert_eq!(
        rec_house["failure"]["code"],
        json!("invalid_params"),
        "{rec_house}"
    );

    // Room-scoped spell_casts_list isolates each room's casts.
    let alpha_casts = organ_call(
        addr,
        &alpha,
        "spell_casts_list",
        "room",
        json!({ "limit": 20 }),
    )
    .await;
    let alpha_ids: Vec<&str> = alpha_casts["result"]["casts"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["castId"].as_str().unwrap())
        .collect();
    assert_eq!(alpha_ids, vec!["cast-alpha-1"], "{alpha_casts}");

    let beta_casts = organ_call(
        addr,
        &beta,
        "spell_casts_list",
        "room",
        json!({ "limit": 20 }),
    )
    .await;
    let beta_ids: Vec<&str> = beta_casts["result"]["casts"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["castId"].as_str().unwrap())
        .collect();
    assert_eq!(beta_ids, vec!["cast-beta-1"], "{beta_casts}");

    // Legacy allRooms bypass must be rejected.
    let bypass = organ_call(
        addr,
        &alpha,
        "spell_casts_list",
        "room",
        json!({ "allRooms": true, "limit": 20 }),
    )
    .await;
    assert_eq!(
        bypass["failure"]["code"],
        json!("invalid_params"),
        "{bypass}"
    );

    // Explicit House scope returns casts across rooms.
    let house_casts = organ_call(
        addr,
        &alpha,
        "spell_casts_list",
        "house",
        json!({ "limit": 20 }),
    )
    .await;
    let mut house_ids: Vec<&str> = house_casts["result"]["casts"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["castId"].as_str().unwrap())
        .collect();
    house_ids.sort_unstable();
    assert_eq!(house_ids, vec!["cast-alpha-1", "cast-beta-1"], "{house_casts}");

    tokio::task::spawn_blocking(move || runtime.shutdown())
        .await
        .unwrap()
        .unwrap();
    pool.close().await;
    sqlx::query(&format!("DROP SCHEMA {schema} CASCADE"))
        .execute(&admin)
        .await
        .unwrap();
    let _ = std::fs::remove_dir_all(root);
}

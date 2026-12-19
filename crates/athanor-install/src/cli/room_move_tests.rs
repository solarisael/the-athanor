use super::*;
use crate::cli::status::health_answer;
use crate::installer::RuntimeSecrets;
use crate::supervisor::RuntimeConfig;
use akasha::spirits::{SpiritRecord, begin_summon};
use std::time::{Duration, Instant};

const TOKEN: &str = "room-move-test";

fn write(path: &Path, text: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

fn vault_room(vault: &Path, room: &str) {
    let folder = vault.join(room);
    write(&folder.join(MARKER), &format!("{{\"room\":\"{room}\",\"localOnly\":true}}\n"));
    write(
        &folder.join(".omp/runtime/athanor-house-state.json"),
        &host::fresh_room_state(room, "Kintsu", "sol").to_string(),
    );
    write(&folder.join(".omp/runtime/restart-capability"), "secret\n");
    write(
        &folder.join("AGENTS.md"),
        "# Room\n- @active_spirit.md — who\n- @../house/ORGANS.md — organs\n- @notes.md — library\n",
    );
    write(&folder.join("active_spirit.md"), "# Active Spirit: Kintsu\n");
    write(&folder.join("presence-pulse.md"), "pulse\n");
    write(&folder.join("notes.md"), "LIBRARY\n");
    write(&folder.join("orihon/2026-11-22.md"), "transcript\n");
    write(&folder.join("memory/a.md"), "memory\n");
}

fn config(vault: &Path, operator: &Path) -> RuntimeConfig {
    RuntimeConfig {
        database_mode: "external".into(),
        database_host: "127.0.0.1".into(),
        database_port: 5432,
        nats_host: "127.0.0.1".into(),
        // Nothing listens here: the Host serves rooms without a broker.
        nats_port: 9,
        host_port: 0,
        schema_version: 2,
        house_id: "solarisael".into(),
        rooms_root: vault.to_owned(),
        operator_state_root: operator.to_owned(),
        default_room: "kintsu".into(),
        rooms: Vec::new(),
        omp_config_path: None,
        client_config_path: None,
    }
}

async fn eventually(what: &str, mut check: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(20);
    while !check() {
        assert!(Instant::now() < deadline, "{what} never happened");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

fn files(folder: &Path) -> Vec<(PathBuf, Vec<u8>)> {
    let mut found = Vec::new();
    let mut pending = vec![folder.to_owned()];
    while let Some(next) = pending.pop() {
        for entry in fs::read_dir(&next).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                pending.push(path);
            } else {
                found.push((path.strip_prefix(folder).unwrap().to_owned(), fs::read(&path).unwrap()));
            }
        }
    }
    found.sort();
    found
}

// Kills: a summoned room that looks for the House page beside its own folder
// under <dataRoot>/rooms and so loses every House grant.
#[test]
fn a_summoned_room_reads_the_house_page_of_the_rooms_root() {
    let root = tempfile::tempdir().unwrap();
    let (vault, layout) = (
        root.path().join("vault"),
        InstallLayout { program: root.path().join("program"), data: root.path().join("data") },
    );
    write(&vault.join("house/.athanor-house.json"), r#"{"jevGiga":{"mode":"active"}}"#);
    write(&layout.rooms().join("hati").join(MARKER), r#"{"room":"hati"}"#);
    let secrets = RuntimeSecrets {
        host_token: TOKEN.into(),
        postgres_password: String::new(),
        external_database_url: Some("postgres://unused@127.0.0.1:9/none".into()),
        host_nats_auth: None,
        akasha_nats_auth: None,
    };
    let (_, source) =
        crate::app::host_rooms(&layout, &config(&vault, root.path()), &secrets).unwrap();
    let host::RoomSource::Spirits { factory, .. } = source else {
        panic!("the install reads its rooms from the spirit record");
    };

    let hati = factory(&SpiritRecord { room: "hati".into(), spirit: "Hati".into(), operator: "sol".into() });
    assert_eq!(hati.room_dir, layout.rooms().join("hati"));
    let marker = akasha::room_marker::read_room_marker(&hati.room_dir, hati.house_dir.as_deref());
    assert_eq!(marker["jevGiga"]["mode"], "active");
    assert_eq!(marker["room"], "hati");
}

// Kills: `athanor move` leaving mid-sentence `@` references relative when OMP
// expands them, or rewriting non-file `@` prose/emails.
#[test]
fn move_rewrites_mid_sentence_references_that_resolve_in_the_vault() {
    let root = tempfile::tempdir().unwrap();
    let (vault, rooms, host_state) = (
        root.path().join("vault"),
        root.path().join("data/rooms"),
        root.path().join("data/state/host"),
    );
    let room = "kodo";
    let library = vault.join(room);
    let organs = vault.join("house").join("ORGANS.md");
    let extra = vault.join("house").join("EXTRA.md");

    write(&organs, "ORGANS\n");
    write(&extra, "EXTRA\n");
    write(&library.join(MARKER), "{\"room\":\"kodo\"}\n");
    write(&library.join("kodo_identity.md"), "IDENTITY\n");
    write(&library.join("notes.md"), "LIBRARY\n");
    write(
        &library.join(INSTRUCTIONS),
        concat!(
            "1. Read @kodo_identity.md first.\n",
            "2. Read @notes.md and @../house/EXTRA.md when needed.\n",
            "4. Read @../house/ORGANS.md. It holds the shared organ purposes.\n",
            "Contact @solarisael or user@example.com.\n",
        ),
    );

    let names = carried(&library, &["AGENTS.md".into(), "kodo_identity.md".into()]).unwrap();
    let planned = instructions(&library, &names).unwrap().unwrap();
    let places = Places {
        rooms: rooms.clone(),
        vault: vault.clone(),
        host_state,
        omp_sessions: None,
        host_port: 0,
        host_token: TOKEN.into(),
    };
    let mut journal = Journal::default();
    place(&mut journal, &places, room, &names, Some(&planned), None).unwrap();

    let moved_agents = fs::read_to_string(rooms.join(room).join(INSTRUCTIONS)).unwrap();
    let expected_organs = organs.display().to_string();
    let expected_extra = extra.display().to_string();
    let expected_notes = library.join("notes.md").display().to_string();

    assert!(moved_agents.contains("1. Read @kodo_identity.md first.\n"), "{moved_agents}");
    assert!(
        moved_agents.contains(&format!("2. Read @{expected_notes} and @{expected_extra} when needed.\n")),
        "{moved_agents}"
    );
    assert!(
        moved_agents.contains(&format!(
            "4. Read @{expected_organs}. It holds the shared organ purposes.\n"
        )),
        "{moved_agents}"
    );
    assert!(moved_agents.contains("Contact @solarisael or user@example.com.\n"), "{moved_agents}");
    assert_eq!(planned.rewrites.len(), 3, "{:?}", planned.rewrites);

    // Every rewritten reference resolves to a real file from the moved room.
    for entry in &planned.rewrites {
        let target = Path::new(entry["to"].as_str().unwrap());
        assert!(target.is_file(), "rewritten path does not exist: {}", target.display());
    }
    assert!(rooms.join(room).join("kodo_identity.md").is_file());
}

// Kills: session-folder name mismatch against OMP's `Ko(cwd)` for home, tmp,
// and outside-home paths.
#[test]
fn session_dir_encoding_matches_omp_for_home_tmp_and_absolute_paths() {
    let home = Path::new("/home/solarisael");
    let tmp = Path::new("/tmp");

    assert_eq!(
        encode_session_dir(Path::new("/home/solarisael/Obsidian/obsidian/kodo"), Some(home), Some(tmp)),
        "-Obsidian-obsidian-kodo"
    );
    assert_eq!(
        encode_session_dir(
            Path::new("/home/solarisael/.local/state/athanor/rooms/kodo"),
            Some(home),
            Some(tmp)
        ),
        "-.local-state-athanor-rooms-kodo"
    );
    assert_eq!(
        encode_session_dir(Path::new("/tmp/athanor-test/kodo"), Some(home), Some(tmp)),
        "-tmp-athanor-test-kodo"
    );
    assert_eq!(
        encode_session_dir(Path::new("/var/lib/athanor/rooms/kodo"), Some(home), Some(tmp)),
        "--var-lib-athanor-rooms-kodo--"
    );
    assert_eq!(
        legacy_session_dir(Path::new("C:\\Projects\\kodo")),
        "--C--Projects-kodo--"
    );
}

// Kills: `athanor move` leaving OMP session history at the old cwd folder,
// failing to undo the rename on a later failure, or failing on a legacy folder.
#[test]
fn move_renames_omp_session_folder_and_undoes_on_failure() {
    let root = tempfile::tempdir().unwrap();
    let (vault, rooms, host_state, sessions) = (
        root.path().join("vault"),
        root.path().join("data/rooms"),
        root.path().join("data/state/host"),
        root.path().join("omp/sessions"),
    );
    let room = "kodo";
    let library = vault.join(room);
    let target = rooms.join(room);
    let tmp = std::env::temp_dir();

    write(&library.join(MARKER), "{\"room\":\"kodo\"}\n");
    write(&library.join(".omp/runtime/athanor-house-state.json"), "{}\n");

    let old_session_dir = sessions.join(encode_session_dir(&library, None, Some(&tmp)));
    let new_session_dir = sessions.join(encode_session_dir(&target, None, Some(&tmp)));
    write(&old_session_dir.join("2026-11-22_abc.jsonl"), "{\"type\":\"session\"}\n");

    let planned = plan_session_move(&sessions, &library, &target, None, Some(&tmp))
        .unwrap()
        .expect("existing session folder must be planned");
    assert_eq!(planned, (old_session_dir.clone(), new_session_dir.clone()));

    let names = carried(&library, &[]).unwrap();
    let places = Places {
        rooms: rooms.clone(),
        vault: vault.clone(),
        host_state: host_state.clone(),
        omp_sessions: Some(sessions.clone()),
        host_port: 0,
        host_token: TOKEN.into(),
    };
    let mut journal = Journal::default();
    let moved = place(&mut journal, &places, room, &names, None, Some(&planned)).unwrap();

    assert!(!old_session_dir.exists(), "old session folder stayed behind");
    assert_eq!(
        fs::read_to_string(new_session_dir.join("2026-11-22_abc.jsonl")).unwrap(),
        "{\"type\":\"session\"}\n"
    );
    assert!(
        moved.iter().any(|item| item["from"] == json!(old_session_dir) && item["to"] == json!(new_session_dir)),
        "{moved:?}"
    );

    // Simulating a post-place failure (e.g. DB COMMIT failure) must undo the rename.
    journal.undo().unwrap();

    assert!(!new_session_dir.exists(), "undo left renamed session folder behind");
    assert_eq!(
        fs::read_to_string(old_session_dir.join("2026-11-22_abc.jsonl")).unwrap(),
        "{\"type\":\"session\"}\n"
    );
    assert!(library.join(MARKER).is_file(), "undo did not restore room marker");
}

// Kills: overwriting or merging into an existing destination OMP session folder,
// or crashing when a room has no OMP session folder yet.
#[test]
fn move_refuses_omp_session_clash_and_allows_absent_or_legacy_sessions() {
    let root = tempfile::tempdir().unwrap();
    let (library, target, sessions) = (
        root.path().join("vault/tuner"),
        root.path().join("data/rooms/tuner"),
        root.path().join("omp/sessions"),
    );
    let tmp = std::env::temp_dir();

    fs::create_dir_all(&library).unwrap();
    fs::create_dir_all(&sessions).unwrap();

    // Absent session folder is a clean no-op.
    assert!(plan_session_move(&sessions, &library, &target, None, Some(&tmp)).unwrap().is_none());

    // Legacy `--<abs>--` folder migrates to the new encoded name.
    let legacy_dir = sessions.join(legacy_session_dir(&canonical_or_lexical(&library)));
    let new_dir = sessions.join(encode_session_dir(&target, None, Some(&tmp)));
    write(&legacy_dir.join("old.jsonl"), "legacy\n");

    let planned = plan_session_move(&sessions, &library, &target, None, Some(&tmp))
        .unwrap()
        .expect("legacy session folder must be planned");
    assert_eq!(planned, (legacy_dir.clone(), new_dir.clone()));

    // Name clash at destination refuses loudly without touching either folder.
    write(&new_dir.join("existing.jsonl"), "keep\n");
    let error = format!(
        "{:#}",
        plan_session_move(&sessions, &library, &target, None, Some(&tmp)).unwrap_err()
    );
    assert!(error.contains("already exists"), "{error}");
    assert!(legacy_dir.join("old.jsonl").is_file());
    assert!(new_dir.join("existing.jsonl").is_file());
}

// Kills: a move that the Host serves only after a restart, a move that leaves
// the runtime or the Host state behind or touches the library, a second run
// that moves again, and a failed move that leaves any file out of place.
// ATHANOR_MOVE_TEST_VAULT_PARENT on another filesystem (for example /dev/shm)
// proves the copy path of a move across filesystems.
// The forced failure locks a folder with Unix permission bits.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires ATHANOR_SUBSTRATE_TEST_DATABASE_URL; creates and drops one isolated schema"]
async fn a_served_vault_room_moves_into_the_installation_folder() {
    let database = std::env::var("ATHANOR_SUBSTRATE_TEST_DATABASE_URL")
        .expect("the move proof requires a dedicated PostgreSQL URL");
    assert!(!database.contains("solarisael_memory") && !database.contains("solarisael-house"));
    let schema = format!("athanor_move_{}", uuid::Uuid::new_v4().simple());
    let admin = PgPoolOptions::new().max_connections(1).connect(&database).await.unwrap();
    sqlx::query(&format!("CREATE SCHEMA {schema}")).execute(&admin).await.unwrap();
    let separator = if database.contains('?') { '&' } else { '?' };
    let scoped = format!("{database}{separator}options[search_path]={schema},public");
    let pool = PgPoolOptions::new().max_connections(2).connect(&scoped).await.unwrap();
    akasha::migrations::run_migrations(&pool).await.unwrap();

    let directory = tempfile::tempdir().unwrap();
    let vault_parent = std::env::var_os("ATHANOR_MOVE_TEST_VAULT_PARENT")
        .map_or_else(|| directory.path().to_owned(), PathBuf::from);
    let vault_root = tempfile::tempdir_in(&vault_parent).unwrap();
    let vault = vault_root.path().join("vault");
    let layout = InstallLayout { program: directory.path().join("program"), data: directory.path().join("data") };
    write(&vault.join("house/ORGANS.md"), "ORGANS\n");
    for room in ["kintsu", "hati"] {
        vault_room(&vault, room);
        let record = SpiritRecord { room: room.into(), spirit: "Kintsu".into(), operator: "sol".into() };
        begin_summon(&pool, &record, "test").await.unwrap().commit().await.unwrap();
    }
    let secrets = RuntimeSecrets {
        host_token: TOKEN.into(),
        postgres_password: String::new(),
        external_database_url: Some(scoped),
        host_nats_auth: None,
        akasha_nats_auth: None,
    };
    let (house, source) =
        crate::app::host_rooms(&layout, &config(&vault, directory.path()), &secrets).unwrap();
    let runtime = host::start(house, source).unwrap();
    let port = runtime.address().port();
    let places = Places {
        rooms: layout.rooms(),
        vault: vault.clone(),
        host_state: layout.host_state(),
        omp_sessions: Some(directory.path().join("omp-sessions")),
        host_port: port,
        host_token: TOKEN.into(),
    };
    for room in ["kintsu", "hati"] {
        eventually("the vault room opens", || {
            health_answer(port, room, TOKEN).is_ok_and(|(status, _)| status == 200)
                && layout.host_state().join(room).is_dir()
        })
        .await;
    }
    let library_before: Vec<_> = files(&vault.join("kintsu"))
        .into_iter()
        .filter(|(path, _)| ["notes.md", "orihon", "memory"].iter().any(|kept| path.starts_with(kept)))
        .collect();
    let request = |room: &str| Request {
        room: room.into(),
        files: ["AGENTS.md", "active_spirit.md", "presence-pulse.md"].map(PathBuf::from).to_vec(),
        offline: false,
    };

    let answer = move_room(&pool, &places, &request("kintsu")).await.unwrap();

    assert_eq!(answer["change"], "moved", "{answer}");
    let folder = layout.rooms().join("kintsu");
    let marker: Value = serde_json::from_slice(&fs::read(folder.join(MARKER)).unwrap()).unwrap();
    assert_eq!(marker["library"], json!(vault.join("kintsu")));
    assert!(folder.join(".omp/runtime/restart-capability").is_file());
    assert!(folder.join(HOST_STATE).is_dir());
    assert!(!layout.host_state().join("kintsu").exists());
    let agents = fs::read_to_string(folder.join(INSTRUCTIONS)).unwrap();
    assert!(agents.contains("- @active_spirit.md — who"), "{agents}");
    assert!(agents.contains(&format!("- @{} — organs", vault.join("house/ORGANS.md").display())), "{agents}");
    assert!(agents.contains(&format!("- @{} — library", vault.join("kintsu/notes.md").display())), "{agents}");
    assert!(agents.ends_with(&format!("The library of this room stays in {}/.\n", vault.join("kintsu").display())));
    assert_eq!(answer["rewrites"].as_array().unwrap().len(), 2, "{answer}");
    for gone in [MARKER, RUNTIME, "AGENTS.md", "active_spirit.md", "presence-pulse.md"] {
        assert!(!vault.join("kintsu").join(gone).exists(), "{gone} stayed in the vault");
    }
    let library_after: Vec<_> = files(&vault.join("kintsu"));
    assert_eq!(library_after, library_before, "the library changed");
    // The rebuilt room writes its session ledger into the new state folder.
    let poll = format!(r#"{{"action":"poll","instanceId":"{}","conversationId":"x"}}"#, uuid::Uuid::new_v4());
    eventually("the Host serves the moved room from its new folders", || {
        let _ = host_answer(port, "POST", "/room/kintsu/session", TOKEN, &poll);
        folder.join(HOST_STATE).join("portable-sessions.json").is_file()
    })
    .await;
    assert_eq!(health_answer(port, "kintsu", TOKEN).unwrap().0, 200);
    assert!(!layout.host_state().join("kintsu").exists(), "the old state folder came back");
    let again = move_room(&pool, &places, &request("kintsu")).await.unwrap();
    assert_eq!(again["change"], "unchanged");

    // A Host state folder that cannot move fails the move midway.
    let before = files(&vault.join("hati"));
    let state_before = files(&layout.host_state().join("hati"));
    let mut locked = fs::metadata(layout.host_state()).unwrap().permissions();
    std::os::unix::fs::PermissionsExt::set_mode(&mut locked, 0o555);
    fs::set_permissions(layout.host_state(), locked).unwrap();
    let failed = move_room(&pool, &places, &request("hati")).await;
    let mut open = fs::metadata(layout.host_state()).unwrap().permissions();
    std::os::unix::fs::PermissionsExt::set_mode(&mut open, 0o755);
    fs::set_permissions(layout.host_state(), open).unwrap();

    let error = format!("{:#}", failed.unwrap_err());
    assert!(error.contains("were undone"), "{error}");
    assert_eq!(files(&vault.join("hati")), before);
    assert_eq!(files(&layout.host_state().join("hati")), state_before);
    assert!(!layout.rooms().join("hati").exists());
    assert!(!layout.rooms().join(".hati.moving").exists());
    assert_eq!(health_answer(port, "hati", TOKEN).unwrap().0, 200);

    tokio::task::spawn_blocking(move || runtime.shutdown()).await.unwrap().unwrap();
    pool.close().await;
    sqlx::query(&format!("DROP SCHEMA {schema} CASCADE")).execute(&admin).await.unwrap();
}

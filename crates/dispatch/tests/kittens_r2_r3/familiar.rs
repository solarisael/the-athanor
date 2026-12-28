use super::{ask, ask_err, backend, install};
use anyhow::Result;
use dispatch::HouseBackend;
use hearth_ids::RoomKey;
use protocol::{ClientCommand, FailureClass};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use sqlx::{PgPool, postgres::PgPoolOptions};
use std::sync::Arc;
use tokio::{sync::Barrier, task::JoinSet};

const KEYS: [&str; 5] = ["cisma", "Cisma", "cisma-kitten", "Archivist", "Census"];

fn familiar() -> Value {
    json!({"id":"cisma","name":"Archivist","aliases":["census"],"ompAgent":"cisma-kitten",
        "modelRole":"@cisma","description":"Census.","lane":"smol-scout","persistent":true})
}

fn chapter(f: Value) -> Value {
    json!({"version":1,"collective":"kittens","familiars":[f]})
}

async fn setup(pool: &PgPool) -> Result<HouseBackend> {
    install(pool).await?;
    sqlx::query("INSERT INTO spellbook_pages(scope_key,body_json) VALUES ('house',$1)")
        .bind(chapter(familiar()))
        .execute(pool)
        .await?;
    backend(pool, "alpha", "op_a")
}

async fn run(h: &HouseBackend, cmd: Value) -> Result<Value> {
    Ok(serde_json::to_value(ask(h, "alpha", cmd).await?)?)
}

fn note(key: &str, text: &str) -> Value {
    json!({"type":"library","action":"familiar_continuity_write","familiar_id":key,"kind":"craft","body":text})
}

fn read(key: &str) -> Value {
    json!({"type":"library","action":"familiar_continuity_read","familiar_id":key})
}
fn prune(key: &str) -> Value {
    json!({"type":"library","action":"familiar_continuity_prune","familiar_id":key})
}
fn propose(key: &str, book: &str) -> Value {
    json!({"type":"research","action":"familiar_propose","familiar_id":key,"book_id":book,"summary":"discovery"})
}
fn wake(key: &str) -> Value {
    json!({"type":"prepare_context","query":"map","familiar":key,"max_bytes":8192})
}
fn page(doc: Value) -> Value {
    json!({"type":"library","action":"spellbook_write","scope":"alpha","page":doc})
}

#[sqlx::test(migrations = false)]
async fn a_dropped_familiar_keeps_notes_the_room_can_read_and_prune(pool: PgPool) -> Result<()> {
    let h = setup(&pool).await?;
    run(&h, note("cisma-kitten", "left behind")).await?;
    run(&h, page(json!({"familiars":[]}))).await?;

    let kept = run(&h, read("cisma")).await?;
    assert_eq!(kept["persistent"], false);
    assert_eq!(kept["notes"][0]["body"], "left behind");
    assert_eq!(run(&h, prune("cisma")).await?["deleted"], 1);
    assert_eq!(run(&h, read("cisma")).await?["notes"], json!([]));
    Ok(())
}
#[sqlx::test(migrations = false)]
async fn room_opt_out_replaces_the_house_entry(pool: PgPool) -> Result<()> {
    let h = setup(&pool).await?;
    let mut renamed = familiar();
    renamed["name"] = json!("Other");
    renamed["ompAgent"] = json!("other-route");
    renamed["aliases"] = json!(["other-alias"]);
    renamed["persistent"] = json!(false);
    for (doc, enabled) in [
        (json!({}), true),
        (json!({"familiars":[]}), false),
        (chapter(renamed.clone()), false),
        (chapter(familiar()), true),
    ] {
        run(&h, page(doc)).await?;
        for key in KEYS {
            let r = run(&h, read(key)).await?;
            assert_eq!(r["persistent"], enabled, "{key}");
            if enabled {
                run(&h, note(key, "awake")).await?;
                assert!(
                    run(&h, wake(key)).await?["text"]
                        .as_str()
                        .unwrap()
                        .contains("awake")
                );
            } else {
                assert_eq!(
                    ask_err(&h, "alpha", note(key, "blocked")).await.class(),
                    FailureClass::Forbidden
                );
                assert_eq!(run(&h, wake(key)).await?["text"], "");
            }
        }
    }
    renamed.as_object_mut().unwrap().remove("persistent");
    run(&h, page(chapter(renamed))).await?;
    assert_eq!(run(&h, read("cisma")).await?["persistent"], false);
    assert!(
        run(&h, prune("other-alias")).await?["deleted"]
            .as_u64()
            .unwrap()
            > 0
    );
    // Stored (rather than request-time) corruption must not resurrect the House opt-in.
    run(&h, page(json!({}))).await?;
    let private = "Rotate the seed trays at dusk.";
    let receipt = run(&h, note("cisma", private)).await?;
    run(&h,json!({"type":"remember_write","kind":"lesson","family":"project","project":"garden","slug":"caretaking","title":"Keep seedlings warm","body":"Water in the morning"})).await?;
    let mut w = wake("cisma");
    w["project"] = json!("garden");
    let before = run(&h, w.clone()).await?;
    assert!(before["text"].as_str().unwrap().contains(private));

    sqlx::query("UPDATE spellbook_pages SET body_json=$1 WHERE scope_key='alpha'")
        .bind(json!({"familiars":null}))
        .execute(&pool)
        .await?;
    for command in [
        read("cisma"),
        note("cisma", "blocked"),
        prune("cisma"),
        propose("cisma", "book"),
    ] {
        assert_eq!(
            ask_err(&h, "alpha", command).await.code(),
            "room_spellbook_invalid"
        );
    }
    let rendered = run(&h, w).await?;
    let text = rendered["text"].as_str().unwrap();
    assert!(text.contains("Keep seedlings warm"));
    assert!(!text.contains(private));

    run(&h, page(json!({}))).await?;
    let restored = run(&h, read("cisma")).await?;
    assert_eq!(restored["notes"][0]["id"], receipt["id"]);
    assert_eq!(restored["notes"][0]["body"], private);
    Ok(())
}

#[sqlx::test(migrations = false)]
async fn spellings_share_one_notebook_and_proposal_identity(pool: PgPool) -> Result<()> {
    let h = setup(&pool).await?;
    for (i, writer) in KEYS.iter().enumerate() {
        let body = format!("craft from {writer}");
        run(&h, note(writer, &body)).await?;
        for reader in KEYS {
            let page = run(&h, read(reader)).await?;
            assert_eq!(page["notes"][0]["body"], body);
            assert_eq!(page["more"], false);
            assert!(
                run(&h, wake(reader)).await?["text"]
                    .as_str()
                    .unwrap()
                    .contains(&body)
            );
        }
        run(&h, propose(writer, &format!("book-{i}"))).await?;
        assert_eq!(
            run(&h, prune(KEYS[(i + 1) % KEYS.len()])).await?["deleted"],
            1
        );
    }
    let owners: Vec<String> =
        sqlx::query_scalar("SELECT DISTINCT familiar_id FROM familiar_proposals")
            .fetch_all(&pool)
            .await?;
    assert_eq!(owners, ["cisma"]);
    let unknown = run(&h, propose("unlisted", "elsewhere")).await?;
    let name: String =
        sqlx::query_scalar("SELECT familiar_id FROM familiar_proposals WHERE candidate_id=$1")
            .bind(unknown["candidate_id"].as_i64().unwrap())
            .fetch_one(&pool)
            .await?;
    assert_eq!(name, "unlisted");
    Ok(())
}

#[sqlx::test(migrations = false)]
async fn identity_precedence_and_ties_do_not_depend_on_order(pool: PgPool) -> Result<()> {
    // A House entry would keep its original slot when overridden by the room.
    install(&pool).await?;
    let h = backend(&pool, "alpha", "op_a")?;
    let mut first = familiar();
    first["ompAgent"] = json!("other");
    first["persistent"] = json!(false);
    let mut second = familiar();
    second["id"] = json!("other");
    second["name"] = json!("Else");
    second["aliases"] = json!([]);
    let mut third = second.clone();
    third["id"] = json!("third");
    third["name"] = json!("Third");
    for entries in [[&first, &second, &third], [&third, &second, &first]] {
        run(
            &h,
            page(json!({"version":1,"collective":"kittens","familiars":entries})),
        )
        .await?;
        assert_eq!(run(&h, read("other")).await?["persistent"], true);
        assert_eq!(run(&h, read("cisma")).await?["persistent"], false);
        for cmd in [
            read("CISMA-KITTEN"),
            note("cisma-kitten", "ambiguous"),
            prune("cisma-kitten"),
            propose("cisma-kitten", "book"),
        ] {
            assert_eq!(ask_err(&h, "alpha", cmd).await.code(), "ambiguous_familiar");
        }
    }
    Ok(())
}

#[sqlx::test(migrations = false)]
async fn wake_filters_before_limiting_and_skips_oversize_notes(pool: PgPool) -> Result<()> {
    let h = setup(&pool).await?;
    run(&h, note("cisma", "global hint")).await?;
    let mut p = note("cisma", "garden hint");
    p["project"] = json!("garden");
    run(&h, p).await?;
    for i in 0..8 {
        let mut x = note("cisma", &format!("other {i}"));
        x["project"] = json!("other");
        run(&h, x).await?;
    }
    run(&h, note("cisma", &"𝄞".repeat(8192))).await?;
    let w = wake("cisma-kitten");
    for (project, include) in [(None, false), (Some("garden"), true)] {
        let mut w = w.clone();
        if let Some(p) = project {
            w["project"] = json!(p);
        }
        let rendered = run(&h, w).await?;
        let text = rendered["text"].as_str().unwrap();
        assert!(text.contains("global hint"));
        assert_eq!(text.contains("garden hint"), include);
        assert!(!text.contains("other"));
        assert!(!text.contains('𝄞'));
        assert!(text.len() <= 8192);
    }
    Ok(())
}

#[sqlx::test(migrations = false)]
async fn busy_wake_keeps_notes_and_each_lesson_group_inside_one_budget(pool: PgPool) -> Result<()> {
    let h = setup(&pool).await?;
    run(&h, note("cisma", "Keep the garden map")).await?;
    sqlx::raw_sql(
        r#"INSERT INTO lessons(family,scope,slug,title,rule,body,trigger_spec) VALUES
           ('coding','house','shared','Shared','Keep it safe',repeat('灯',120),
            '{"tags":["familiar-role:shared"]}'),
           ('coding','alpha','map','Map','Keep the scale',repeat('灯',250),
            '{"tags":["type-workflow"]}');
           INSERT INTO lessons(family,scope,slug,title,project,body)
           SELECT 'project','house','distractor-' || i,'General advice','garden',repeat('x',80)
           FROM generate_series(1,50) AS i;
           INSERT INTO lessons(family,scope,slug,title,project,body)
           VALUES ('project','alpha','paths','Map paths','garden','Follow the green path')"#,
    )
    .execute(&pool)
    .await?;
    let mut request = wake("Census");
    request["project"] = json!("garden");
    request["max_bytes"] = json!(400);
    let response = run(&h, request).await?;
    let text = response["text"].as_str().unwrap();

    assert!(text.len() <= 400, "{text}");
    assert!(text.contains("Keep the garden map"), "{text}");
    assert!(text.contains("Keep it safe"), "{text}");
    assert!(text.contains("Keep the scale"), "{text}");
    assert!(text.contains("Follow the green path"), "{text}");
    assert!(!text.contains('灯'), "{text}");
    Ok(())
}

#[sqlx::test(migrations = false)]
async fn worker_topics_distinguish_language_lessons_from_pattern_fences(
    pool: PgPool,
) -> Result<()> {
    install(&pool).await?;
    let h = backend(&pool, "alpha", "op_a")?;
    sqlx::raw_sql(
        r#"INSERT INTO lessons(family,scope,slug,title,body,trigger_spec) VALUES
           ('coding','house','engine','Engine','Check scene bindings.',
            '{"tags":["type-landmine"],"trigger":{"language_keys":["rust"],"condition":["gdext"]}}'),
           ('coding','house','hypermedia','Hypermedia','Check swaps.',
            '{"trigger":{"language_keys":["typescript"],"ast_condition":["swap($A)"]}}'),
           ('coding','house','ownership','Ownership','Check lifetimes.',
            '{"tags":["rust"],"trigger":{"language_keys":["rust"],"condition":["borrow"]}}'),
           ('coding','house','typing','Typing','Narrow unions.',
            '{"trigger":{"language_keys":["typescript"],"condition":[],"ast_condition":[],"urgency":"remind"}}')"#,
    )
    .execute(&pool)
    .await?;

    let mut request = wake("worker");
    request["query"] = json!("Inspect src/parser.rs and src/parser.ts");
    let response = run(&h, request).await?;
    let text = response["text"].as_str().unwrap();
    assert!(
        text.contains("Check lifetimes.") && text.contains("Narrow unions."),
        "{text}"
    );
    assert!(
        !text.contains("Check scene bindings.") && !text.contains("Check swaps."),
        "{text}"
    );
    Ok(())
}

#[sqlx::test(migrations = false)]
async fn worker_stances_add_to_task_project_stage_and_shared_lessons(pool: PgPool) -> Result<()> {
    install(&pool).await?;
    let h = backend(&pool, "alpha", "op_a")?;
    sqlx::raw_sql(
        r#"INSERT INTO lessons(family,scope,slug,title,body,trigger_spec) VALUES
           ('coding','house','taste','Glint','Polish','{"tags":["type-taste"]}'),
           ('coding','house','flow','Glint','Workflow','{"tags":["type-workflow"]}'),
           ('coding','house','shared','Shared','Check scope','{"tags":["familiar-role:shared"]}'),
           ('coding','alpha','domain','Domain','Glint edge','{"tags":["type-domain-trap"]}'),
           ('coding','house','ffi','Boundary','Check lifetimes','{"tags":["type-landmine","rust"]}'),
           ('coding','house','joins','Unrelated','Glint: check locks',
            '{"tags":["type-landmine","sql","stage-prove","familiar-role:shared"]}'),
           ('coding','alpha','direct','Proof','Check outputs','{"stage":"prove"}'),
           ('coding','house','tagged','Repeat','Check twice','{"stage":"build","tags":["stage-prove"]}'),
           ('coding','house','review','Review',E'Find evidence.\nAccept clean work.',
            '{"tags":["familiar-role:verifier"]}'),
           ('design','house','composition','Composition',E'Find contrast.\nControl rhythm.',
            '{"tags":["specialty-design"]}'),
           ('coding','house','volume','Volume',E'Find depth.\nControl scale.',
            '{"tags":["specialty-3d"]}');
           INSERT INTO lessons(family,scope,project,slug,title,body)
           VALUES ('project','alpha','garden','beds','Beds','Check soil')"#,
    )
    .execute(&pool)
    .await?;

    let mut request = json!({"type":"prepare_context","query":"glint src/lib.rs:7 stage-prove",
        "familiar":"antigravity:42","max_bytes":8192,"project":"garden","stage":"prove"});
    for (specialty, stance) in [
        ("verifier", "Find evidence.\\nAccept clean work."),
        ("design", "Find contrast.\\nControl rhythm."),
        ("3d", "Find depth.\\nControl scale."),
    ] {
        request["specialty"] = json!(specialty);
        let response = run(&h, request.clone()).await?;
        let text = response["text"].as_str().unwrap();
        assert_eq!(text.matches("\n- [lesson ").count(), 8, "{text}");
        assert!(
            text.lines().nth(2).unwrap().contains("Check lifetimes"),
            "{text}"
        );
        for expected in [
            stance,
            "Check soil",
            "Check scope",
            "Check outputs",
            "Check twice",
            "Glint edge",
            "Workflow",
        ] {
            assert!(text.contains(expected), "{text}");
        }
        assert!(
            !text.contains("check locks") && !text.contains("Polish"),
            "{text}"
        );
    }

    request.as_object_mut().unwrap().remove("specialty");
    let response = run(&h, request).await?;
    let text = response["text"].as_str().unwrap();
    assert!(
        text.contains("Polish") && text.contains("Check lifetimes"),
        "{text}"
    );
    assert!(
        !text.contains("check locks") && !text.contains("Find "),
        "{text}"
    );

    sqlx::raw_sql(
        r#"INSERT INTO lessons(family,scope,slug,title,body,trigger_spec)
           SELECT 'coding','house','trap-' || i,'Glint','Domain detail',
                  '{"tags":["familiar-role:verifier","type-domain-trap"]}'::jsonb
           FROM generate_series(1,9) i"#,
    )
    .execute(&pool)
    .await?;
    let response = run(
        &h,
        json!({"type":"prepare_context","query":"glint","familiar":"explore",
            "specialty":"verifier","max_bytes":8192}),
    )
    .await?;
    let text = response["text"].as_str().unwrap();
    assert!(
        text.contains("Accept clean work.") && text.contains("Domain detail"),
        "{text}"
    );
    assert!(
        !text.contains("Workflow") && !text.contains("Polish"),
        "{text}"
    );
    Ok(())
}

#[sqlx::test(migrations = false)]
async fn priority_bytes_go_to_whole_hazard_advice_before_taste(pool: PgPool) -> Result<()> {
    install(&pool).await?;
    let h = backend(&pool, "alpha", "op_a")?;
    sqlx::raw_sql(
        r#"INSERT INTO lessons(family,scope,slug,title,body,rule,trigger_spec) VALUES
           ('coding','house','accent','Hue','Glint',NULL,'{"tags":["type-taste"]}'),
           ('coding','alpha','danger','Risk',repeat('灯',19),'Check scope',
            '{"tags":["type-landmine","glint"]}')"#,
    )
    .execute(&pool)
    .await?;
    for budget in [130, 105, 65] {
        let response = run(
            &h,
            json!({"type":"prepare_context","query":"glint",
                "familiar":"worker-alpha","max_bytes":budget}),
        )
        .await?;
        let text = response["text"].as_str().unwrap();
        assert!(text.len() <= budget && text.contains("Risk"), "{text}");
        assert_eq!(
            text.matches('灯').count(),
            if budget == 130 { 19 } else { 0 },
            "{text}"
        );
        assert_eq!(text.contains("Check scope"), budget == 105, "{text}");
    }
    Ok(())
}

#[sqlx::test(migrations = false)]
async fn primary_stage_matches_metadata_and_tags_without_a_task_hit(pool: PgPool) -> Result<()> {
    install(&pool).await?;
    let h = backend(&pool, "alpha", "op_a")?;
    sqlx::raw_sql(
        r#"INSERT INTO lessons(family,scope,slug,title,body,trigger_spec) VALUES
           ('coding','house','direct','Proof','Private body','{"stage":"prove"}'),
           ('coding','alpha','tagged','Repeat','Private body','{"stage":"build","tags":["stage-prove"]}'),
           ('coding','house','other','Release','glint','{"stage":"ship"}')"#,
    )
    .execute(&pool)
    .await?;
    run(
        &h,
        json!({"type":"library","action":"recall_policy_set","mode":"work"}),
    )
    .await?;
    let response = run(
        &h,
        json!({"type":"prepare_context","query":"glint","stage":"prove","max_bytes":8192}),
    )
    .await?;
    let text = response["text"].as_str().unwrap();
    assert!(text.contains("Proof") && text.contains("Repeat"), "{text}");
    assert!(
        !text.contains("Release") && !text.contains("Private body"),
        "{text}"
    );
    Ok(())
}

#[sqlx::test(migrations = false)]
async fn byte_bounded_pages_resume_and_null_will_not_prune(pool: PgPool) -> Result<()> {
    let h = setup(&pool).await?;
    let body = "𝄞".repeat(8192);
    let mut expected = Vec::new();
    for _ in 0..24 {
        expected.push(run(&h, note("cisma", &body)).await?["id"].as_i64().unwrap());
    }
    for (base, key) in [
        (prune("cisma"), "keep_latest"),
        (read("cisma"), "limit"),
        (read("cisma"), "before"),
    ] {
        assert_eq!(
            serde_json::to_value(serde_json::from_value::<ClientCommand>(base.clone())?)?,
            base
        );
        let mut invalid = base;
        invalid[key] = Value::Null;
        assert!(serde_json::from_value::<ClientCommand>(invalid).is_err());
    }
    let mut request = read("Census");
    request["limit"] = json!(65535);
    let mut ids = Vec::new();
    let mut pages = 0;
    loop {
        let r = run(&h, request.clone()).await?;
        assert!(serde_json::to_vec(&r)?.len() < 1024 * 1024);
        let notes = r["notes"].as_array().unwrap();
        assert!(!notes.is_empty());
        ids.extend(notes.iter().map(|n| n["id"].as_i64().unwrap()));
        pages += 1;
        if r["more"] == false {
            break;
        }
        request["before"] = json!(ids.last());
        assert!(pages <= expected.len());
    }
    expected.reverse();
    assert_eq!(ids, expected);
    assert!(pages > 1);
    Ok(())
}

#[sqlx::test(migrations = false)]
async fn longest_proposal_preserves_summary_and_decodes_as_giga(pool: PgPool) -> Result<()> {
    let h = setup(&pool).await?;
    let key = "猫".repeat(128);
    let book = "𝄞".repeat(128);
    let project = "p".repeat(128);
    let summary = format!("{}END", "𝄞".repeat(1797));
    let mut p = propose(&key, &book);
    p["summary"] = json!(summary);
    p["project"] = json!(project);
    let mut proofs = Vec::new();
    for evidence in [None, None, Some("Observed at turn 7: 灯")] {
        let mut request = p.clone();
        if let Some(text) = evidence {
            request["evidence"] = json!(text);
        }
        let id = run(&h, request).await?["candidate_id"].as_i64().unwrap();
        let (owner, b, pr, payload, draft): (String, String, String, Value, Value) =
            sqlx::query_as(
                "SELECT f.familiar_id,f.book_id,f.project,e.payload,
                    jsonb_build_object('proof_ids',c.proof_ids,'summary',c.summary)
             FROM familiar_proposals f JOIN giga_candidates c USING(candidate_id,room)
             JOIN giga_events e USING(event_id,room) WHERE candidate_id=$1",
            )
            .bind(id)
            .fetch_one(&pool)
            .await?;
        assert_eq!((&owner, &b, &pr), (&key, &book, &project));
        let sources: Vec<giga::Source> = serde_json::from_value(payload)?;
        let draft: giga::CandidateDraft = serde_json::from_value(draft)?;
        assert!(draft.summary.as_str().ends_with(&summary));
        assert_eq!(sources.len(), 1);
        let expected = evidence.unwrap_or(&summary);
        assert!(matches!(sources[0].role, giga::SourceRole::Assistant));
        assert_eq!(sources[0].text, expected);
        assert_eq!(
            sources[0].sha256.as_str(),
            format!("{:x}", Sha256::digest(expected))
        );
        assert_eq!(draft.proof_ids, [sources[0].id.clone()]);
        let proof = sources[0].id.as_str();
        assert!(proof.len() <= 256);
        proofs.push(proof.to_owned());
    }
    assert_ne!(proofs[0], proofs[1]);
    Ok(())
}

#[sqlx::test(migrations = false)]
async fn fifty_competing_aliases_cannot_exceed_one_book_cap(pool: PgPool) -> Result<()> {
    let h = setup(&pool).await?;
    run(
        &h,
        page(chapter(json!({"id":"scribe","name":"Scribe",
        "lane":"smol-scout","description":"Records decisions."}))),
    )
    .await?;
    let db = PgPoolOptions::new()
        .max_connections(8)
        .after_connect(|conn, _| {
            Box::pin(async move {
                sqlx::query("SET default_transaction_isolation='repeatable read'")
                    .execute(conn)
                    .await?;
                Ok(())
            })
        })
        .connect_with((*pool.connect_options()).clone())
        .await?;
    let room = RoomKey::parse("alpha")?;
    let start = Arc::new(Barrier::new(51));
    let mut workers = JoinSet::new();
    for i in 0..50 {
        let pool = db.clone();
        let room = room.clone();
        let barrier = Arc::clone(&start);
        workers.spawn(async move {
            barrier.wait().await;
            familiar_continuity::propose_candidate(
                &pool,
                &room,
                KEYS[i % KEYS.len()],
                "same-book",
                "Discovery",
                None,
                None,
            )
            .await
        });
    }
    start.wait().await;
    let mut remaining = Vec::new();
    let mut refused = 0;
    while let Some(done) = workers.join_next().await {
        match done? {
            Ok((_, n)) => remaining.push(n),
            Err(familiar_continuity::Error::ProposalCapReached) => refused += 1,
            Err(e) => return Err(e.into()),
        }
    }
    remaining.sort();
    assert_eq!(remaining, [0, 1, 2]);
    assert_eq!(refused, 47);
    let owners: Vec<String> = sqlx::query_scalar("SELECT familiar_id FROM familiar_proposals")
        .fetch_all(&pool)
        .await?;
    assert_eq!(owners, ["cisma", "cisma", "cisma"]);
    db.close().await;
    assert_eq!(
        ask_err(&h, "alpha", propose("scribe", "same-book"))
            .await
            .class(),
        FailureClass::PreconditionFailed
    );
    assert_eq!(
        run(&h, propose("scribe", "new-book")).await?["remaining_for_book"],
        2
    );
    Ok(())
}

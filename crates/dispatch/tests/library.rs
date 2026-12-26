use anyhow::{Result, bail};
use dispatch::{HouseBackend, PgHouse, RoomIdentity, VaultHouse};
use hearth::machines::{authority::RecordAuthority, spirits::SpiritLifecycle};
use hearth_ids::{OperatorKey, RoomKey, Slug};
use protocol::{
    ClientEnvelope, Failure, FailureClass, ServerResponse,
    commands::library::{
        CanonEntity, DesignDoc, DesignDocCount, RecallMode, Reply, WorkerNotebookEntry,
    },
};
use serde_json::{Value, json};
use sqlx::PgPool;
use std::time::Duration;
use uuid::Uuid;

fn open(pool: &PgPool, room: &str, operator: &str) -> Result<HouseBackend> {
    let identity = RoomIdentity {
        room: RoomKey::parse(room)?,
        operator: Some(OperatorKey::parse(operator)?),
    };
    Ok(HouseBackend::Postgres(PgHouse::new(
        pool.clone(),
        identity,
        Slug::parse("stacks")?,
        [7; 32],
    )))
}

async fn setup(pool: &PgPool) -> Result<HouseBackend> {
    sqlx::raw_sql(include_str!("../../../substrate/schema_v1.sql"))
        .execute(pool)
        .await?;
    akasha::install(pool).await?;
    insula::install(pool).await?;
    sqlx::raw_sql(
        "INSERT INTO operators(operator_key,display_name) VALUES ('reader','Reader'),('rival','Rival');
         INSERT INTO spirits(room,operator_key,spirit_name)
         VALUES ('north','reader','North'),('south','rival','South')",
    )
    .execute(pool)
    .await?;

    open(pool, "north", "reader")
}

fn frame(backend: &HouseBackend, command: Value) -> Result<ClientEnvelope> {
    Ok(serde_json::from_value(json!({
        "meta":{"room":backend.identity().room,"request_id":Uuid::new_v4()},"command":command
    }))?)
}

fn library(backend: &HouseBackend, mut command: Value) -> Result<ClientEnvelope> {
    command["type"] = json!("library");
    frame(backend, command)
}

/// Every accepted reply must also survive the strict wire decoder.
async fn ask(backend: &HouseBackend, command: Value) -> Result<Reply> {
    let reply = backend.execute(&library(backend, command)?).await?;
    let decoded: ServerResponse = serde_json::from_str(&serde_json::to_string(&reply)?)?;
    assert_eq!(decoded, reply);

    let ServerResponse::Library(reply) = reply else {
        bail!("wrong family: {reply:?}")
    };
    Ok(reply)
}

async fn refused(backend: &HouseBackend, command: Value) -> Result<Failure> {
    match backend.execute(&library(backend, command.clone())?).await {
        Err(failure) => Ok(failure),
        Ok(reply) => bail!("{command} was accepted: {reply:?}"),
    }
}

async fn entities(
    backend: &HouseBackend,
    selector: Value,
    history: bool,
) -> Result<Vec<CanonEntity>> {
    let command = json!({"action":"canon_read","selector":selector,"include_history":history});
    let Reply::CanonRead { entities } = ask(backend, command).await? else {
        bail!("missing canon")
    };
    Ok(entities)
}

async fn canon(
    backend: &HouseBackend,
    name: &str,
    scope: &str,
    supersedes: Option<i64>,
) -> Result<i64> {
    let command = json!({"type":"canon_write","owner":backend.identity().room,"name":name,
        "entity_type":"landmark","summary":"shore light","scope":{"scope":scope},"supersedes":supersedes});
    let ServerResponse::CanonWrite { id } = backend.execute(&frame(backend, command)?).await?
    else {
        bail!("missing canon receipt")
    };
    Ok(id)
}

async fn designs(
    backend: &HouseBackend,
    mut filter: Value,
) -> Result<(Vec<DesignDoc>, Vec<DesignDocCount>)> {
    filter["action"] = json!("design_doc_read");
    filter["system"] = json!("coast");
    let Reply::DesignDocRead {
        documents,
        taxonomy,
    } = ask(backend, filter).await?
    else {
        bail!("missing catalogue")
    };
    Ok((documents, taxonomy))
}

fn draft(name: &str, supersedes: Option<i64>) -> Value {
    json!({"action":"design_doc_write","system":"coast","doc_type":"token","name":name,"group":"light",
        "values":{"strength":2,"ratio":0.5,"tones":["warm",null,true],"nested":{"on":false}},
        "body":"The lantern flashes twice","provenance":{"source":"chart"},"tags":["shore"],
        "supersedes":supersedes})
}

async fn write_design(backend: &HouseBackend, command: Value) -> Result<i64> {
    let Reply::DesignDocWrite { id } = ask(backend, command).await? else {
        bail!("missing design receipt")
    };
    Ok(id)
}

#[sqlx::test(migrations = false)]
async fn design_pages_honor_manual_limits(pool: PgPool) -> Result<()> {
    let north = setup(&pool).await?;
    for i in 0..102 {
        write_design(&north, draft(&format!("Lamp {i}"), None)).await?;
    }
    assert_eq!(designs(&north, json!({})).await?.0.len(), 12);
    assert_eq!(designs(&north, json!({"limit":101})).await?.0.len(), 101);
    Ok(())
}

fn familiar(id: &str, name: &str) -> Value {
    json!({"id":id,"name":name,"lane":"smol-scout","description":"Maps the shore"})
}

fn page(scope: &str, page: Value) -> Value {
    json!({"action":"spellbook_write","scope":scope,"page":page})
}

#[sqlx::test(migrations = false)]
async fn canon_reads_by_every_selector_and_never_leaks_private_lineage(pool: PgPool) -> Result<()> {
    let north = setup(&pool).await?;
    let old = canon(&north, "Beacon", "company", None).await?;
    let new = canon(&north, "Lighthouse", "private", Some(old)).await?;
    let shared: i64 = sqlx::query_scalar(
        "INSERT INTO named_entities(owner,term_key,entity_type,summary)
         VALUES ('house','Harbor','place','commons') RETURNING id",
    )
    .fetch_one(&pool)
    .await?;

    let ids = |rows: Vec<CanonEntity>| rows.into_iter().map(|row| row.id).collect::<Vec<_>>();
    let by_name = |name: &str| json!({"by":"name","name":name});
    assert_eq!(
        ids(entities(&north, by_name("LIGHTHOUSE"), false).await?),
        [new]
    );
    assert!(entities(&north, by_name("Beacon"), false).await?.is_empty());
    assert_eq!(
        ids(entities(&north, by_name("Beacon"), true).await?),
        [old, new]
    );
    assert_eq!(
        ids(entities(&north, json!({"by":"id","id":new}), true).await?),
        [old, new]
    );

    let harbor = entities(&north, by_name("harbor"), false).await?;
    assert_eq!((harbor[0].id, harbor[0].owner.as_str()), (shared, "house"));

    let person = json!({"by":"subject","subject":"reader"});
    assert_eq!(ids(entities(&north, person, false).await?), [new]);
    let named = json!({"by":"subject","subject":"reader","name":"beacon"});
    assert!(entities(&north, named, false).await?.is_empty());

    // The same room passes to another operator, who may see only the company row.
    sqlx::query("UPDATE spirits SET operator_key='rival' WHERE room='north'")
        .execute(&pool)
        .await?;
    let rival = open(&pool, "north", "rival")?;
    let seen = entities(&rival, json!({"by":"id","id":old}), true).await?;
    assert_eq!(seen.len(), 1);
    assert_eq!(seen[0].authority, RecordAuthority::Superseded);
    assert_eq!(seen[0].superseded_by, None);
    Ok(())
}

#[sqlx::test(migrations = false)]
async fn design_documents_supersede_within_one_identity(pool: PgPool) -> Result<()> {
    let north = setup(&pool).await?;
    let first = write_design(&north, draft("Lantern glow", None)).await?;
    assert_eq!(
        refused(&north, draft("Lantern glow", None)).await?.class(),
        FailureClass::Conflict
    );
    assert_eq!(
        refused(&north, draft("Fog horn", Some(first)))
            .await?
            .class(),
        FailureClass::NotPermitted
    );

    let second = write_design(&north, draft("Lantern glow", Some(first))).await?;
    let (current, taxonomy) = designs(&north, json!({"query":"lantern","group":"light"})).await?;
    assert_eq!(current.len(), 1);
    assert_eq!(current[0].id, second);
    assert_eq!(
        serde_json::to_value(&current[0].values)?,
        draft("", None)["values"]
    );
    assert_eq!(taxonomy.len(), 1);
    assert_eq!(taxonomy[0].count, 1);

    let (history, _) = designs(&north, json!({"include_superseded":true})).await?;
    let old = history
        .iter()
        .find(|row| row.id == first)
        .expect("retained");
    assert_eq!(old.superseded_by, Some(second));
    assert!(
        designs(&north, json!({"query":"volcano"}))
            .await?
            .0
            .is_empty()
    );
    assert!(
        designs(&north, json!({"doc_type":"contract"}))
            .await?
            .0
            .is_empty()
    );

    let mut renamed = draft("Fog horn", Some(second));
    renamed["allow_identity_change"] = json!(true);
    let third = write_design(&north, renamed).await?;
    let (current, _) = designs(&north, json!({"limit":1})).await?;
    assert_eq!(current[0].id, third);

    let south = open(&pool, "south", "rival")?;
    assert!(designs(&south, json!({})).await?.0.is_empty());
    assert_eq!(
        refused(&south, draft("Fog horn", Some(third)))
            .await?
            .class(),
        FailureClass::NotFound
    );

    let edges: Vec<String> = sqlx::query_scalar(
        "SELECT subject_id FROM insula_transitions WHERE event_name='supersede' ORDER BY id",
    )
    .fetch_all(&pool)
    .await?;
    assert_eq!(edges, [first.to_string(), second.to_string()]);
    Ok(())
}

#[sqlx::test(migrations = false)]
async fn imported_catalogue_is_shared_until_a_room_replaces_it(pool: PgPool) -> Result<()> {
    let north = setup(&pool).await?;
    // The importer keeps the whole legacy row, under a room that is retired afterwards.
    sqlx::raw_sql(
        r#"INSERT INTO spirits(room,operator_key,spirit_name) VALUES ('legacy-house-1','rival','House');
           INSERT INTO design_documents(id,room,slug,title,body_json) VALUES
           (2301,'legacy-house-1','legacy-2301','Lantern glow','{"id":2301,"system":"coast","doc_type":"token",
             "name":"Lantern glow","group_name":null,"values":{"strength":1},"body":"Single flash","provenance":{},
             "tags":[],"superseded_by":null,"created_at":"2024-01-01T00:00:00Z","updated_at":"2024-01-01T00:00:00Z"}');
           UPDATE spirits SET status='retired',retired_at=now() WHERE room='legacy-house-1'"#,
    )
    .execute(&pool)
    .await?;
    let south = open(&pool, "south", "rival")?;

    for backend in [&north, &south] {
        let (rows, _) = designs(backend, json!({"name":"Lantern glow"})).await?;
        assert_eq!(rows.len(), 1);
        assert_eq!(
            (rows[0].id, rows[0].room.as_str()),
            (2301, "legacy-house-1")
        );
    }

    sqlx::query("SELECT setval('design_documents_id_seq', 2301)")
        .execute(&pool)
        .await?;
    let own = write_design(&north, draft("Lantern glow", None)).await?;
    let (rows, taxonomy) = designs(&north, json!({})).await?;
    assert_eq!(rows.iter().map(|row| row.id).collect::<Vec<_>>(), [own]);
    assert_eq!(taxonomy[0].count, 1);
    assert_eq!(designs(&south, json!({})).await?.0[0].id, 2301);
    assert_eq!(
        designs(&north, json!({"include_superseded":true}))
            .await?
            .0
            .len(),
        2
    );
    Ok(())
}

#[sqlx::test(migrations = false)]
async fn spellbook_page_is_judged_over_the_house_page(pool: PgPool) -> Result<()> {
    let north = setup(&pool).await?;
    let shared = json!({"version":1,"collective":"Shore crew","guide":"Ask first",
        "familiars":[familiar("gull","Gull"),familiar("crab","Crab")]});
    sqlx::query("INSERT INTO spellbook_pages(scope_key,body_json) VALUES ('house',$1)")
        .bind(sqlx::types::Json(&shared))
        .execute(&pool)
        .await?;

    let own = json!({"collectiveAliases":["crew"],"familiars":[familiar("gull","Herring gull")]});
    let Reply::SpellbookWrite { effective, .. } = ask(&north, page("north", own.clone())).await?
    else {
        bail!("missing spellbook")
    };
    assert_eq!(effective.guide.as_deref(), Some("Ask first"));
    let names: Vec<_> = effective
        .familiars
        .iter()
        .flatten()
        .map(|f| f.name.as_str())
        .collect();
    assert_eq!(names, ["Herring gull", "Crab"]);
    let status = json!({"action":"familiar_status"});
    assert_eq!(
        ask(&north, status.clone()).await?,
        Reply::FamiliarStatus { effective }
    );
    let south = open(&pool, "south", "rival")?;
    assert_eq!(
        ask(&south, status.clone()).await?,
        Reply::FamiliarStatus {
            effective: serde_json::from_value(shared.clone())?,
        }
    );

    let mut route = familiar("tern", "Tern");
    route["ompAgent"] = json!("scout");
    let mut role = route.clone();
    role["modelRole"] = json!("Loud");
    for (bad, reason) in [
        (json!({"version":2}), "version"),
        (json!({"collective":""}), "collective"),
        (json!({"familiars":[route]}), "together"),
        (json!({"familiars":[role]}), "@lowercase_role"),
        (json!({"familiars":[familiar("tern","CRAB")]}), "belongs"),
        (
            json!({"familiars":[familiar("tern","Tern"),familiar("tern","Tern")]}),
            "repeated",
        ),
    ] {
        let failure = refused(&north, page("north", bad)).await?;
        assert_eq!(failure.code(), "invalid_spellbook");
        assert!(failure.message().contains(reason), "{}", failure.message());
    }
    for scope in ["house", "south"] {
        assert_eq!(
            refused(&north, page(scope, json!({}))).await?.class(),
            FailureClass::Forbidden
        );
    }
    assert!(library(&north, page("north", json!({"guide":null}))).is_err());

    // Refusals left both stored pages as they were, in their stored spelling.
    let stored: Vec<sqlx::types::Json<Value>> =
        sqlx::query_scalar("SELECT body_json FROM spellbook_pages ORDER BY scope_key")
            .fetch_all(&pool)
            .await?;
    assert_eq!(stored[0].0, shared);
    assert_eq!(stored[1].0["collectiveAliases"], own["collectiveAliases"]);
    assert_eq!(stored[1].0.get("guide"), None);

    // An explicit empty chapter clears the inherited one.
    let Reply::SpellbookWrite { effective, .. } =
        ask(&north, page("north", json!({"familiars":[]}))).await?
    else {
        bail!("missing spellbook")
    };
    assert_eq!(effective.familiars, Some(Vec::new()));
    assert_eq!(
        ask(&north, status).await?,
        Reply::FamiliarStatus { effective }
    );
    Ok(())
}

#[sqlx::test(migrations = false)]
async fn room_state_renames_without_waiting_on_its_own_lock(pool: PgPool) -> Result<()> {
    let north = setup(&pool).await?;
    let set = json!({"action":"room_state_set","embodied_spirit":"Aurora"});
    let Reply::RoomStateSet { state } =
        tokio::time::timeout(Duration::from_secs(10), ask(&north, set)).await??
    else {
        bail!("missing receipt")
    };
    assert_eq!(state.embodied_spirit.as_deref(), Some("Aurora"));
    assert_eq!(state.operator_name.as_deref(), Some("Reader"));

    ask(
        &north,
        json!({"action":"room_state_set","operator_name":"Keeper"}),
    )
    .await?;
    let Reply::RoomStateRead { state } = ask(&north, json!({"action":"room_state_read"})).await?
    else {
        bail!("missing state")
    };
    assert_eq!(state.room.as_str(), "north");
    assert_eq!(
        state.operator.as_ref().map(OperatorKey::as_str),
        Some("reader")
    );
    assert_eq!(state.operator_name.as_deref(), Some("Keeper"));
    assert_eq!(state.embodied_spirit.as_deref(), Some("Aurora"));
    assert_eq!(state.lifecycle, SpiritLifecycle::Active);
    assert_eq!(
        refused(&north, json!({"action":"room_state_set"}))
            .await?
            .class(),
        FailureClass::InvalidInput
    );

    let Reply::RecallPolicyRead { policy } =
        ask(&north, json!({"action":"recall_policy_read"})).await?
    else {
        bail!("missing policy")
    };
    assert_eq!(policy.requested_mode, RecallMode::Auto);
    assert!(policy.max_candidates > 0);

    let Reply::RecallPolicySet { policy: quiet } =
        ask(&north, json!({"action":"recall_policy_set","mode":"quiet"})).await?
    else {
        bail!("missing set policy")
    };
    assert_eq!(quiet.requested_mode, RecallMode::Quiet);
    let Reply::RecallPolicyRead { policy: reread } =
        ask(&north, json!({"action":"recall_policy_read"})).await?
    else {
        bail!("missing reread policy")
    };
    assert_eq!(reread.requested_mode, RecallMode::Quiet);
    ask(&north, json!({"action":"recall_policy_set","mode":"auto"})).await?;

    let others: Vec<String> =
        sqlx::query_scalar("SELECT spirit_name FROM spirits WHERE room='south'")
            .fetch_all(&pool)
            .await?;
    assert_eq!(others, ["South"]);
    Ok(())
}

async fn notebook(
    backend: &HouseBackend,
    mut args: Value,
) -> Result<(Vec<WorkerNotebookEntry>, bool)> {
    args["action"] = json!("worker_notebook_read");
    let Reply::WorkerNotebookRead { entries, more } = ask(backend, args).await? else {
        bail!("missing notebook page")
    };
    Ok((entries, more))
}

#[sqlx::test(migrations = false)]
async fn notebooks_are_scoped_to_the_room_and_book_across_install(pool: PgPool) -> Result<()> {
    let north = setup(&pool).await?;
    // Recreate the pre-notebook House, then reapply the extension with data in place.
    sqlx::query("DROP TABLE worker_notebooks")
        .execute(&pool)
        .await?;
    worker_store::install(&pool).await?;
    let append = json!({"action":"worker_notebook_append","book_id":"watch",
        "familiar":"gull","body":"First light"});
    let Reply::WorkerNotebookAppend { entry_id } = ask(&north, append).await? else {
        bail!("missing notebook receipt")
    };
    worker_store::install(&pool).await?;
    let watch = json!({"book_id":"watch"});
    let south = open(&pool, "south", "rival")?;
    assert_eq!(notebook(&south, watch.clone()).await?, (vec![], false));
    for (backend, book) in [(&north, "tides"), (&south, "watch")] {
        ask(
            backend,
            json!({"action":"worker_notebook_append","book_id":book,"body":"High tide"}),
        )
        .await?;
        let (page, more) = notebook(backend, json!({"book_id":book})).await?;
        assert!(!more);
        assert_eq!(page.len(), 1);
        assert_eq!(page[0].familiar, None);
        assert_eq!(page[0].body, "High tide");
    }
    let (page, more) = notebook(&north, watch).await?;
    assert!(!more);
    assert_eq!(page.len(), 1);
    assert_eq!(page[0].entry_id, entry_id);
    assert_eq!(page[0].familiar.as_deref(), Some("gull"));
    assert_eq!(page[0].body, "First light");
    Ok(())
}

#[sqlx::test(migrations = false)]
async fn notebook_cursor_is_exclusive_and_limit_lookahead_is_widened(pool: PgPool) -> Result<()> {
    let north = setup(&pool).await?;
    sqlx::query(
        "INSERT INTO worker_notebooks(room,book_id,body)
         SELECT 'north','log',n::text FROM generate_series(1,152) AS g(n) ORDER BY g.n",
    )
    .execute(&pool)
    .await?;
    let (first, more) = notebook(&north, json!({"book_id":"log"})).await?;
    assert!(more);
    assert_eq!(first.len(), 50);
    let after = first[49].entry_id;
    let request = json!({"book_id":"log","after":after,"limit":101});
    let (next, more) = notebook(&north, request).await?;
    assert!(more);
    assert_eq!(next.len(), 101);
    for (n, row) in first.iter().chain(&next).enumerate() {
        assert_eq!(row.body, (n + 1).to_string());
    }
    let tail = json!({"book_id":"log","after":next[100].entry_id,"limit":u16::MAX});
    let (last, more) = notebook(&north, tail).await?;
    assert!(!more);
    assert_eq!(last.len(), 1);
    assert_eq!(last[0].body, "152");
    let exact = json!({"book_id":"log","after":next[100].entry_id,"limit":1});
    assert_eq!(notebook(&north, exact).await?, (last, false));
    Ok(())
}

#[tokio::test]
async fn notebooks_reject_invalid_fields_and_require_postgres() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let vault = HouseBackend::Vault(VaultHouse::open(
        dir.path(),
        RoomIdentity {
            room: RoomKey::parse("north")?,
            operator: None,
        },
    )?);
    for command in [
        json!({"action":"worker_notebook_append","book_id":"watch","body":"First light"}),
        json!({"action":"worker_notebook_read","book_id":"watch"}),
    ] {
        assert_eq!(
            refused(&vault, command.clone()).await?.code(),
            "postgres_required"
        );
        let mut forged = command;
        forged["room"] = json!("south");
        assert!(library(&vault, forged).is_err());
    }
    for invalid in [
        json!({"action":"worker_notebook_read","book_id":"a".repeat(129)}),
        json!({"action":"worker_notebook_read","book_id":"watch","after":null}),
        json!({"action":"worker_notebook_read","book_id":"watch","after":0}),
        json!({"action":"worker_notebook_read","book_id":"watch","limit":0}),
        json!({"action":"worker_notebook_read","book_id":"watch","limit":65536}),
        json!({"action":"worker_notebook_append","book_id":"watch","body":" "}),
        json!({"action":"worker_notebook_append","book_id":"watch","body":"a","familiar":""}),
    ] {
        assert!(library(&vault, invalid).is_err());
    }
    Ok(())
}

#[sqlx::test(migrations = false)]
async fn wrong_operator_and_retired_room_are_refused_everywhere(pool: PgPool) -> Result<()> {
    let north = setup(&pool).await?;
    let doors = [
        json!({"action":"canon_read","selector":{"by":"name","name":"Beacon"}}),
        json!({"action":"design_doc_read","system":"coast"}),
        draft("Lantern glow", None),
        page("north", json!({"version":1})),
        json!({"action":"familiar_status"}),
        json!({"action":"worker_notebook_append","book_id":"watch","body":"Intruder"}),
        json!({"action":"worker_notebook_read","book_id":"watch"}),
        json!({"action":"room_state_read"}),
        json!({"action":"room_state_set","embodied_spirit":"Intruder","operator_name":"Intruder"}),
        json!({"action":"recall_policy_read"}),
        json!({"action":"recall_policy_set","mode":"quiet"}),
    ];

    // The stranger is trusted by the host but does not hold this room.
    let stranger = open(&pool, "north", "rival")?;
    for door in &doors {
        assert_eq!(
            refused(&stranger, door.clone()).await?.class(),
            FailureClass::Forbidden,
            "{door}"
        );
        let mut forged = library(&north, door.clone())?;
        forged.meta.operator = Some(OperatorKey::parse("rival")?);
        assert_eq!(
            north.execute(&forged).await.unwrap_err().class(),
            FailureClass::Forbidden,
            "{door}"
        );
    }

    let retire = json!({"type":"spirit_step","target_room":"north","event":"retire"});
    north.execute(&frame(&north, retire)?).await?;
    for door in &doors {
        assert_eq!(
            refused(&north, door.clone()).await?.class(),
            FailureClass::Forbidden,
            "{door}"
        );
    }

    let untouched: bool = sqlx::query_scalar(
        "SELECT NOT EXISTS (SELECT FROM design_documents)
            AND NOT EXISTS (SELECT FROM spellbook_pages)
            AND NOT EXISTS (SELECT FROM worker_notebooks)
            AND NOT EXISTS (SELECT FROM spirits WHERE spirit_name='Intruder')
            AND NOT EXISTS (SELECT FROM operators WHERE display_name='Intruder')",
    )
    .fetch_one(&pool)
    .await?;
    assert!(untouched);
    Ok(())
}

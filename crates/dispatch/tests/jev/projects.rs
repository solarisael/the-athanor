use super::*;

async fn work(house: &HouseBackend, session: &str, query: &str) -> Result<String> {
    let command =
        json!({"type":"prepare_context", "session_id":session, "query":query, "max_bytes":2048});
    let R::ContextPrepared { text } = ask(house, command).await? else {
        bail!("missing context")
    };
    Ok(text)
}

async fn project(house: &HouseBackend, session: &str, mut command: Value) -> Result<Value> {
    command["type"] = "commons".into();
    command["session_id"] = session.into();
    Ok(serde_json::to_value(ask(house, command).await?)?)
}

#[sqlx::test(migrations = false)]
async fn project_choices_are_live_scoped_and_fail_closed(pool: PgPool) -> Result<()> {
    install(&pool).await?;
    sqlx::raw_sql(
        r#"INSERT INTO lessons(family,scope,project,slug,title,body,trigger_spec) VALUES
        ('project','north','quay','routes','Routes','Walk the whole pier.',
          '{"stage":"start","tags":["type-project-map"]}'),
        ('project','house','quay','drill','Drill','Do not preload this.', '{"stage":"prove"}'),
        ('project','house','island','ferry','Ferry','Tide schedule', '{"stage":"ship"}'),
        ('project','south','private','secret','Secret','Never visible',NULL)"#,
    )
    .execute(&pool)
    .await?;
    let mut mock = MockJev::start().await?;
    let identity = RoomIdentity {
        room: RoomKey::parse("north")?,
        operator: Some(OperatorKey::parse("reader")?),
    };
    let pg = PgHouse::new(pool.clone(), identity, Slug::parse("harbour")?, [9; 32]);
    let local = HouseBackend::Postgres(pg.clone());
    let house = HouseBackend::Postgres(pg.with_jev_client(Some(mock.client(250, 1000)?)));
    let status = json!({"action":"active_project"});
    let pin = |slug: &str| json!({"action":"set_active_project","project":slug});
    let first = work(&house, "desk", "fix the parser").await?;
    let sent = mock.take("jev-project.v1");
    let choices = sent["questions"]["project"]["criteria"]
        .as_object()
        .unwrap();
    assert_eq!(
        choices.keys().collect::<Vec<_>>(),
        ["island", "none", "quay", "same"]
    );
    assert!(
        first.contains("## Project: quay") && first.contains("(prove) Drill"),
        "{first}"
    );
    assert!(first.contains("Walk the whole pier.") && !first.contains("Do not preload this."));
    assert_eq!(
        project(&local, "desk", status.clone()).await?["active_project"],
        "quay"
    );
    assert!(
        !work(&local, "desk", "fix the parser")
            .await?
            .contains("## Project:")
    );
    assert!(
        !work(&local, "desk", "how are you today?")
            .await?
            .contains("Drill")
    );

    for (fault, session) in [
        (ModeFault::Slow, "late"),
        (ModeFault::Unauthorized, "offline"),
        (ModeFault::Malformed, "invalid"),
    ] {
        mock.set(fault);
        let fallback = work(&house, session, "fix the parser").await?;
        assert!(
            fallback.contains("Turn (Work)") && !fallback.contains("## Project:"),
            "{fallback}"
        );
        mock.take("jev-project.v1");
        assert!(project(&local, session, status.clone()).await?["active_project"].is_null());
    }
    assert!(
        work(&house, "desk", "fix island")
            .await?
            .contains("(ship) Ferry")
    );
    assert!(mock.received.is_empty(), "exact match must bypass Jev");
    assert!(project(&local, "desk", pin("private")).await.is_err());
    let pinned = project(&local, "desk", pin("quay")).await?;
    assert_eq!(pinned["projects"], json!(["island", "quay"]));
    assert!(
        work(&local, "desk", "fix island")
            .await?
            .contains("(start) Routes")
    );
    for (surface, expected) in [
        (json!({"name":"read","path":"/work/island/a.rs"}), "island"),
        (
            json!({"name":"bash","text":"ssh builder 'cd ~/work/quay && cargo test'"}),
            "quay",
        ),
        (
            json!({"name":"read","path":"ssh://builder/~/island/lib.rs"}),
            "island",
        ),
    ] {
        let mut input = surface;
        input["surface"] = "tool".into();
        let reply = project(
            &local,
            "desk",
            json!({"action":"lessons_evaluate","surfaces":[input]}),
        )
        .await?;
        assert_eq!(reply["active_project"], expected);
        assert_eq!(
            project(&local, "desk", status.clone()).await?["active_project"],
            expected
        );
    }
    let worker = project(
        &local,
        "worker",
        json!({"action":"lessons_evaluate","project_session_id":"desk",
        "surfaces":[{"surface":"tool","name":"bash","text":"cargo test"}]}),
    )
    .await?;
    assert_eq!(worker["active_project"], "island");
    let other = project(
        &local,
        "worker",
        json!({"action":"lessons_evaluate","project_session_id":"desk",
        "surfaces":[{"surface":"tool","name":"read","path":"/work/quay/input.rs"}]}),
    )
    .await?;
    assert_eq!(other["active_project"], "quay");
    assert_eq!(
        project(&local, "desk", status.clone()).await?["active_project"],
        "island"
    );
    project(
        &local,
        "desk",
        json!({"action":"set_active_project","project":null}),
    )
    .await?;
    assert!(project(&local, "desk", status).await?["active_project"].is_null());
    Ok(())
}

#[sqlx::test(migrations = false)]
async fn project_paths_only_fall_back_for_dev_directories(pool: PgPool) -> Result<()> {
    install(&pool).await?;
    sqlx::raw_sql(
        "INSERT INTO lessons(family,scope,project,slug,title,body) VALUES
        ('project','house','the-athanor','routes','Routes','Map the ship.'),
        ('project','house','quay','ferry','Ferry','Check the tides.'),
        ('project','house','quay-dev','drill','Drill','Walk the pier.'),
        ('project','house','solarisael','charts','Charts','Read the charts.')",
    )
    .execute(&pool)
    .await?;
    let identity = RoomIdentity {
        room: RoomKey::parse("north")?,
        operator: Some(OperatorKey::parse("reader")?),
    };
    let house = HouseBackend::Postgres(PgHouse::new(
        pool,
        identity,
        Slug::parse("harbour")?,
        [9; 32],
    ));
    let bash = |text: &str| json!({"surface":"tool", "name":"bash", "text":text});
    let read = |path: &str| json!({"surface":"tool", "name":"read", "path":path});

    for (index, (surface, expected)) in [
        (
            bash("ssh tower 'cd ~/Projects/the-athanor-dev/clean-core && git status'"),
            Some("the-athanor"),
        ),
        (
            bash("ssh tower 'cd ~/Projects/the-athanor-dev && git status'"),
            Some("the-athanor"),
        ),
        (
            bash(r#"cd -- "/work/the-athanor-dev""#),
            Some("the-athanor"),
        ),
        (
            read("ssh://tower:2222/work/quay-dev/src/lib.rs"),
            Some("quay-dev"),
        ),
        (read("/work/quay-dev-dev/"), Some("quay-dev")),
        (read("/work/quay/the-athanor-dev/src/lib.rs"), Some("quay")),
        (
            bash("rg needle /work/the-athanor-dev/lib.rs /work/quay/lib.rs"),
            Some("quay"),
        ),
        (read("/work/the-athanor-devel/src/lib.rs"), None),
        (read("/work/not-the-athanor-dev/src/lib.rs"), None),
        (read("/work/the-athanor-dev-dev/src/lib.rs"), None),
        (read("/work/the-athanor-dev"), None),
        (read("/work/quay-dev"), None),
        (bash("cat /work/the-athanor-dev"), None),
        (bash("ssh the-athanor-dev 'pwd'"), None),
        (read("ssh://the-athanor-dev/work/lib.rs"), None),
        (read("ssh://quay-dev/work/lib.rs"), None),
        (
            read("/home/solarisael/Projects/solarisael/src/lib.rs"),
            Some("solarisael"),
        ),
        (
            read("/home/solarisael/Projects/the-athanor-dev/clean-core/src/lib.rs"),
            Some("the-athanor"),
        ),
        (
            read("/home/solarisael/.local/state/athanor/rooms/kintsu/session.json"),
            None,
        ),
        (read("/home/solarisael-dev/notes.txt"), None),
        (
            bash("cargo test --manifest-path=/home/solarisael/src/Cargo.toml"),
            None,
        ),
        (
            bash("git -C /home/solarisael/Projects/quay status"),
            Some("quay"),
        ),
        (read("/Users/solarisael/notes.txt"), None),
        (
            read("/Users/solarisael/Projects/quay-dev/src/lib.rs"),
            Some("quay-dev"),
        ),
        (read(r"C:\Users\solarisael\notes.txt"), None),
        (
            read(r"C:\Users\solarisael\Projects\the-athanor-dev\lib.rs"),
            Some("the-athanor"),
        ),
        (read("d:/Users/solarisael/notes.txt"), None),
        (read("ssh://tower/home/solarisael/notes.txt"), None),
        (
            read("ssh://tower/home/solarisael/Projects/the-athanor-dev/clean-core/lib.rs"),
            Some("the-athanor"),
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let reply = project(
            &house,
            &format!("path-case-{index}"),
            json!({"action":"lessons_evaluate","surfaces":[surface]}),
        )
        .await?;
        assert_eq!(reply["active_project"], json!(expected), "{surface}");
    }
    Ok(())
}

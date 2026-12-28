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
    work(&local, "unassigned", "fix /home/quay/other/lib.rs").await?;
    assert!(project(&local, "unassigned", status.clone()).await?["active_project"].is_null());
    let pinned = project(&local, "desk", pin("quay")).await?;
    assert_eq!(pinned["projects"], json!(["island", "quay"]));
    assert!(
        work(&local, "desk", "fix island")
            .await?
            .contains("(start) Routes")
    );
    for (surface, expected) in [
        (json!({"name":"read","path":"/work/island/a.rs"}), "quay"),
        (
            json!({"name":"bash","text":"ssh builder 'cd ~/work/island && cargo test'"}),
            "quay",
        ),
        (
            json!({"name":"read","path":"ssh://builder/~/island/lib.rs"}),
            "quay",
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
    project(
        &local,
        "desk",
        json!({"action":"lessons_evaluate","project":"island",
        "surfaces":[{"surface":"tool","name":"read","path":"/home/quay/site/lib.rs"}]}),
    )
    .await?;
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
        json!({"action":"lessons_evaluate","project_session_id":"desk","project":"quay",
        "surfaces":[{"surface":"tool","name":"read","path":"/work/site/input.rs"}]}),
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

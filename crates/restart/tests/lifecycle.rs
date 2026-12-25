use hearth::machines::restart::RestartState as State;
use hearth_ids::{NonEmptyText, RoomKey};
use restart::{Capability, provision_capability};
use restart::{Error, Issued, Keeper, Lease, Move, Session, advance, install, request, status};
use restart::{active_for_workspace, preflight};
use sqlx::PgPool;
use uuid::Uuid;

type TestResult = Result<(), Box<dyn std::error::Error>>;

async fn setup(pool: &PgPool) -> TestResult {
    sqlx::raw_sql(include_str!("../../../substrate/schema_v1.sql"))
        .execute(pool)
        .await?;
    install(pool).await?;
    install(pool).await?;
    sqlx::raw_sql(
        "INSERT INTO operators (operator_key,display_name) VALUES ('op','Operator');
        INSERT INTO spirits (room,spirit_name,operator_key) VALUES ('room-one','Spirit','op');",
    )
    .execute(pool)
    .await?;
    let identity = Identity::new();
    for (scope, token) in [
        (Capability::Request(&identity.room), "request-key"),
        (Capability::Exit(&identity.room), "exit-key"),
        (Capability::Verify(&identity.room), "verify-key"),
        (Capability::Keeper(&identity.workspace), "keeper-key"),
    ] {
        provision_capability(pool, scope, token).await?;
    }
    Ok(())
}

struct Identity {
    room: RoomKey,
    workspace: NonEmptyText<4096>,
    session: NonEmptyText<256>,
    instance: NonEmptyText<256>,
}

impl Identity {
    fn new() -> Self {
        Self {
            room: RoomKey::parse("room-one").unwrap(),
            workspace: NonEmptyText::parse("work").unwrap(),
            session: NonEmptyText::parse("same session").unwrap(),
            instance: NonEmptyText::parse("old process").unwrap(),
        }
    }

    fn caller(&self) -> Session<'_> {
        Session {
            room: &self.room,
            workspace: &self.workspace,
            session: &self.session,
            instance: &self.instance,
        }
    }

    fn keeper(&self) -> Keeper<'_> {
        Keeper {
            workspace: &self.workspace,
            capability: "keeper-key",
        }
    }
}

#[sqlx::test(migrations = false)]
async fn only_current_keeper_child_can_verify_and_audit_is_atomic(pool: PgPool) -> TestResult {
    setup(&pool).await?;
    let identity = Identity::new();
    let caller = identity.caller();
    let keeper = identity.keeper();
    let id = Uuid::new_v4();
    let reason = NonEmptyText::parse("Operator's requested restart")?;
    assert!(matches!(
        request(&pool, id, caller, "exit-key", &reason, true).await,
        Err(Error::Unauthorized)
    ));
    request(&pool, id, caller, "request-key", &reason, true).await?;
    assert!(matches!(
        request(&pool, Uuid::new_v4(), caller, "request-key", &reason, true).await,
        Err(Error::WorkspaceBusy)
    ));
    assert!(matches!(
        request(&pool, id, caller, "request-key", &reason, false).await,
        Err(Error::WorkspaceBusy)
    ));
    assert!(matches!(
        advance(&pool, id, Move::Claim(keeper)).await,
        Err(Error::IllegalTransition)
    ));

    let new_instance = NonEmptyText::parse("new process")?;
    let child = Session {
        instance: &new_instance,
        ..caller
    };
    assert!(matches!(
        advance(
            &pool,
            id,
            Move::Arm {
                caller: child,
                capability: "exit-key"
            }
        )
        .await,
        Err(Error::Unauthorized)
    ));
    advance(
        &pool,
        id,
        Move::Arm {
            caller,
            capability: "exit-key",
        },
    )
    .await?;
    let (claim, duplicate) = tokio::join!(
        advance(&pool, id, Move::Claim(keeper)),
        advance(&pool, id, Move::Claim(keeper))
    );
    let claim = match (claim, duplicate) {
        (Ok(claim), Err(Error::IllegalTransition)) | (Err(Error::IllegalTransition), Ok(claim)) => {
            claim
        }
        _ => panic!("exactly one keeper must receive the lease"),
    };
    let Issued::Lease(token) = claim.issued else {
        panic!("claim must issue a lease")
    };
    let epoch = claim.receipt.claim_epoch;
    let lease = Lease {
        keeper,
        epoch,
        token: &token,
    };
    assert!(matches!(
        advance(
            &pool,
            id,
            Move::Fail {
                lease: Lease {
                    epoch: epoch - 1,
                    ..lease
                },
                attempt: 0,
            }
        )
        .await,
        Err(Error::Unauthorized)
    ));

    assert!(matches!(
        advance(
            &pool,
            id,
            Move::Fail {
                lease: Lease {
                    token: "wrong",
                    ..lease
                },
                attempt: 0,
            }
        )
        .await,
        Err(Error::Unauthorized)
    ));
    let first = advance(
        &pool,
        id,
        Move::Relaunch {
            lease,
            previous_attempt: 0,
        },
    )
    .await?;
    let Issued::SuccessorProof(old) = first.issued else {
        panic!("first attempt must issue a proof")
    };
    let second = advance(
        &pool,
        id,
        Move::Relaunch {
            lease,
            previous_attempt: first.receipt.attempt,
        },
    )
    .await?;
    let Issued::SuccessorProof(current) = second.issued else {
        panic!("retry must issue a proof")
    };
    // A failed first child can report after its replacement is running.
    assert!(matches!(
        advance(
            &pool,
            id,
            Move::Fail {
                lease,
                attempt: first.receipt.attempt
            }
        )
        .await,
        Err(Error::StaleAttempt)
    ));

    for sql in [
        "UPDATE restart_intents SET claim_epoch=claim_epoch+1 WHERE intent_id=$1",
        "UPDATE restart_intents SET requester_instance='other' WHERE intent_id=$1",
        "UPDATE restart_intents SET lease_hash=gen_random_bytes(32) WHERE intent_id=$1",
        "UPDATE restart_intents SET successor_proof_hash=gen_random_bytes(32) WHERE intent_id=$1",
        "UPDATE restart_intents SET relaunch_attempt=1 WHERE intent_id=$1",
    ] {
        let err = sqlx::query(sql).bind(id).execute(&pool).await.unwrap_err();
        assert_eq!(
            err.as_database_error().unwrap().code().as_deref(),
            Some("P0001"),
            "{sql}"
        );
    }

    let verify = |who, proof| Move::Verify {
        caller: who,
        capability: "verify-key",
        epoch,
        attempt: second.receipt.attempt,
        proof,
    };
    assert!(matches!(
        advance(&pool, id, verify(child, &old)).await,
        Err(Error::Unauthorized)
    ));
    assert!(matches!(
        advance(&pool, id, verify(caller, &current)).await,
        Err(Error::Unauthorized)
    ));
    assert!(matches!(
        advance(
            &pool,
            id,
            Move::Relaunch {
                lease,
                previous_attempt: first.receipt.attempt
            }
        )
        .await,
        Err(Error::StaleAttempt)
    ));
    assert_eq!(
        advance(&pool, id, verify(child, &current))
            .await?
            .receipt
            .state,
        State::Verified
    );
    assert!(matches!(
        advance(&pool, id, verify(child, &current)).await,
        Err(Error::Unauthorized)
    ));
    assert_eq!(
        request(&pool, id, caller, "request-key", &reason, true)
            .await?
            .state,
        State::Verified
    );
    assert_eq!(
        status(&pool, id, caller.workspace).await?.state,
        State::Verified
    );
    assert!(matches!(
        status(&pool, id, &NonEmptyText::parse("other")?).await,
        Err(Error::Missing)
    ));

    let verified: (String, bool) = sqlx::query_as(
        "SELECT successor_instance, lease_hash IS NULL AND successor_proof_hash IS NULL
         FROM restart_intents WHERE intent_id=$1",
    )
    .bind(id)
    .fetch_one(&pool)
    .await?;
    assert_eq!(verified.0, new_instance.as_str());
    assert!(verified.1);

    let events: Vec<(String, i32)> = sqlx::query_as("SELECT state,relaunch_attempt FROM restart_intent_events WHERE intent_id=$1 ORDER BY sequence").bind(id).fetch_all(&pool).await?;
    let events: Vec<_> = events
        .iter()
        .map(|(state, attempt)| (state.as_str(), *attempt))
        .collect();
    assert_eq!(
        events,
        [
            ("requested", 0),
            ("exiting", 0),
            ("claimed", 0),
            ("relaunching", 1),
            ("relaunching", 2),
            ("verified", 2)
        ]
    );
    assert!(
        sqlx::query("DELETE FROM restart_intent_events WHERE intent_id=$1")
            .bind(id)
            .execute(&pool)
            .await
            .is_err()
    );
    Ok(())
}

#[sqlx::test(migrations = false)]
async fn expiry_releases_workspace_and_storm_refuses_fourth_exit(pool: PgPool) -> TestResult {
    setup(&pool).await?;
    let identity = Identity::new();
    let caller = identity.caller();
    let keeper = identity.keeper();
    let reason = NonEmptyText::parse("restart")?;
    let id = Uuid::new_v4();
    request(&pool, id, caller, "request-key", &reason, false).await?;
    assert!(matches!(
        advance(&pool, id, Move::Expire(keeper)).await,
        Err(Error::Deadline)
    ));
    sqlx::query("UPDATE restart_intents SET deadline_at=clock_timestamp()-interval '1 second' WHERE intent_id=$1")
        .bind(id).execute(&pool).await?;
    assert!(matches!(
        advance(
            &pool,
            id,
            Move::Arm {
                caller,
                capability: "exit-key"
            }
        )
        .await,
        Err(Error::Deadline)
    ));
    assert_eq!(
        advance(&pool, id, Move::Expire(keeper))
            .await?
            .receipt
            .state,
        State::Expired
    );

    for _ in 0..3 {
        let id = Uuid::new_v4();
        request(&pool, id, caller, "request-key", &reason, true).await?;
        advance(
            &pool,
            id,
            Move::Arm {
                caller,
                capability: "exit-key",
            },
        )
        .await?;
        assert_eq!(
            advance(
                &pool,
                id,
                Move::Cancel {
                    caller,
                    capability: "exit-key"
                }
            )
            .await?
            .receipt
            .state,
            State::Failed
        );
    }
    let id = Uuid::new_v4();
    request(&pool, id, caller, "request-key", &reason, true).await?;
    assert!(matches!(
        advance(
            &pool,
            id,
            Move::Arm {
                caller,
                capability: "exit-key"
            }
        )
        .await,
        Err(Error::Storm)
    ));
    assert_eq!(
        status(&pool, id, caller.workspace).await?.state,
        State::Requested
    );
    sqlx::query("UPDATE spirits SET status='retired', retired_at=clock_timestamp() WHERE room=$1")
        .bind(caller.room.as_str())
        .execute(&pool)
        .await?;
    assert!(matches!(
        advance(
            &pool,
            id,
            Move::Cancel {
                caller,
                capability: "exit-key"
            }
        )
        .await,
        Err(Error::Unauthorized)
    ));
    Ok(())
}

#[sqlx::test(migrations = false)]
async fn replay_expires_once_and_lost_keeper_cannot_block_the_workspace(
    pool: PgPool,
) -> TestResult {
    setup(&pool).await?;
    let identity = Identity::new();
    let caller = identity.caller();
    let keeper = identity.keeper();
    let reason = NonEmptyText::parse("restart")?;
    let submit = |id| request(&pool, id, caller, "request-key", &reason, false);
    let lapse = |id: Uuid| {
        sqlx::query("UPDATE restart_intents SET deadline_at=clock_timestamp() WHERE intent_id=$1")
            .bind(id)
            .execute(&pool)
    };

    let original = Uuid::new_v4();
    submit(original).await?;
    lapse(original).await?;
    let (a, b) = tokio::join!(submit(original), submit(original));
    assert_eq!(a?.state, State::Expired);
    assert_eq!(b?.state, State::Expired);
    let history: Vec<String> = sqlx::query_scalar(
        "SELECT state FROM restart_intent_events WHERE intent_id=$1 ORDER BY sequence",
    )
    .bind(original)
    .fetch_all(&pool)
    .await?;
    assert_eq!(history, ["requested", "expired"]);

    let lost = Uuid::new_v4();
    submit(lost).await?;
    advance(
        &pool,
        lost,
        Move::Arm {
            caller,
            capability: "exit-key",
        },
    )
    .await?;
    let claim = advance(&pool, lost, Move::Claim(keeper)).await?;
    let Issued::Lease(token) = claim.issued else {
        panic!("missing lease")
    };
    let lease = Lease {
        keeper,
        epoch: claim.receipt.claim_epoch,
        token: &token,
    };
    let launch = advance(
        &pool,
        lost,
        Move::Relaunch {
            lease,
            previous_attempt: 0,
        },
    )
    .await?;
    let Issued::SuccessorProof(proof) = launch.issued else {
        panic!("missing proof")
    };

    let next = Uuid::new_v4();
    assert!(matches!(submit(next).await, Err(Error::WorkspaceBusy)));
    lapse(lost).await?;
    let replacement = submit(next).await?;
    assert_eq!(replacement.state, State::Requested);
    let expiry = replacement.transition.unwrap();
    assert_eq!(expiry.subject_id, lost.to_string());
    assert_eq!(expiry.event, "expire");
    assert_eq!(
        status(&pool, lost, caller.workspace).await?.state,
        State::Expired
    );

    let session = NonEmptyText::parse("fresh session")?;
    let instance = NonEmptyText::parse("new process")?;
    let child = Session {
        session: &session,
        instance: &instance,
        ..caller
    };
    let verify = Move::Verify {
        caller: child,
        capability: "verify-key",
        epoch: lease.epoch,
        attempt: launch.receipt.attempt,
        proof: &proof,
    };
    assert!(matches!(
        advance(&pool, lost, verify).await,
        Err(Error::Unauthorized)
    ));
    assert_eq!(
        status(&pool, next, caller.workspace).await?.state,
        State::Requested
    );
    Ok(())
}

#[sqlx::test(migrations = false)]
async fn preflight_cannot_replace_credentials_or_arm_an_exit(pool: PgPool) -> TestResult {
    setup(&pool).await?;
    let identity = Identity::new();
    let caller = identity.caller();
    let id = Uuid::new_v4();
    let reason = NonEmptyText::parse("restart")?;
    request(&pool, id, caller, "request-key", &reason, false).await?;
    provision_capability(&pool, Capability::Exit(caller.room), "exit-key").await?;
    assert!(matches!(
        provision_capability(&pool, Capability::Exit(caller.room), "replacement").await,
        Err(Error::Unauthorized)
    ));
    for token in ["replacement", "request-key", "exit-keY"] {
        assert!(matches!(
            preflight(&pool, id, caller, token).await,
            Err(Error::Unauthorized)
        ));
    }
    let other = NonEmptyText::parse("other process")?;
    assert!(matches!(
        preflight(
            &pool,
            id,
            Session {
                instance: &other,
                ..caller
            },
            "exit-key"
        )
        .await,
        Err(Error::Unauthorized)
    ));
    preflight(&pool, id, caller, "exit-key").await?;
    let live = active_for_workspace(&pool, caller.workspace)
        .await?
        .unwrap();
    assert_eq!(live.intent_id, id);
    assert_eq!(live.state, State::Requested);
    assert!(
        active_for_workspace(&pool, &NonEmptyText::parse("another workspace")?)
            .await?
            .is_none()
    );

    advance(
        &pool,
        id,
        Move::Arm {
            caller,
            capability: "exit-key",
        },
    )
    .await?;
    let keeper = identity.keeper();
    let claim = advance(&pool, id, Move::Claim(keeper)).await?;
    assert!(matches!(
        preflight(&pool, id, caller, "exit-key").await,
        Err(Error::Unauthorized)
    ));
    let Issued::Lease(token) = claim.issued else {
        panic!("missing lease")
    };
    let lease = Lease {
        keeper,
        epoch: claim.receipt.claim_epoch,
        token: &token,
    };
    let launch = |previous_attempt| {
        advance(
            &pool,
            id,
            Move::Relaunch {
                lease,
                previous_attempt,
            },
        )
    };
    let first = launch(0).await?;
    assert_eq!(first.receipt.transition.unwrap().event, "begin_relaunch");
    let retry = launch(first.receipt.attempt).await?;
    assert!(retry.receipt.transition.is_none());
    let exhausted = launch(retry.receipt.attempt).await?;
    assert_eq!(exhausted.receipt.transition.unwrap().event, "fail");
    assert!(matches!(exhausted.issued, Issued::None));
    assert_eq!(
        status(&pool, id, caller.workspace).await?.state,
        State::Failed
    );
    assert!(
        active_for_workspace(&pool, caller.workspace)
            .await?
            .is_none()
    );
    assert!(matches!(
        launch(retry.receipt.attempt).await,
        Err(Error::Unauthorized)
    ));
    Ok(())
}

#[sqlx::test(migrations = false)]
async fn upgrade_preserves_unbound_history_without_granting_authority(pool: PgPool) -> TestResult {
    sqlx::raw_sql(include_str!("../../../substrate/schema_v1.sql"))
        .execute(&pool)
        .await?;
    sqlx::raw_sql("INSERT INTO operators(operator_key,display_name) VALUES ('op','Operator');
        INSERT INTO spirits(room,spirit_name,operator_key) VALUES ('room-one','Spirit','op');
        INSERT INTO restart_intents(intent_id,room,reason) VALUES (gen_random_uuid(),'room-one','legacy');
        UPDATE restart_intents SET state='failed';
        INSERT INTO restart_intents(intent_id,room,reason) VALUES (gen_random_uuid(),'room-one','pending');").execute(&pool).await?;
    install(&pool).await?;
    install(&pool).await?;
    let states: Vec<String> = sqlx::query_scalar(
        "SELECT state FROM restart_intents WHERE workspace IS NULL ORDER BY state",
    )
    .fetch_all(&pool)
    .await?;
    assert_eq!(states, ["failed", "requested"]);
    let err = sqlx::query("UPDATE restart_intents SET state='exiting' WHERE reason='pending'")
        .execute(&pool)
        .await
        .unwrap_err();
    assert_eq!(
        err.as_database_error().unwrap().code().as_deref(),
        Some("P0001")
    );
    Ok(())
}

#[sqlx::test(migrations = false)]
async fn queued_claim_cannot_use_pre_lock_time(pool: PgPool) -> TestResult {
    use std::time::Duration;

    setup(&pool).await?;
    let identity = Identity::new();
    let caller = identity.caller();
    let keeper = identity.keeper();
    let id = Uuid::new_v4();
    request(
        &pool,
        id,
        caller,
        "request-key",
        &NonEmptyText::parse("restart")?,
        true,
    )
    .await?;
    advance(
        &pool,
        id,
        Move::Arm {
            caller,
            capability: "exit-key",
        },
    )
    .await?;

    let mut lock = pool.begin().await?;
    sqlx::query("SELECT 1 FROM restart_intents WHERE intent_id=$1 FOR UPDATE")
        .bind(id)
        .execute(&mut *lock)
        .await?;

    let release = async {
        tokio::time::timeout(Duration::from_secs(3), async {
            loop {
                let queued: bool = sqlx::query_scalar("SELECT EXISTS (
                    SELECT 1 FROM pg_stat_activity WHERE datname=current_database()
                    AND wait_event_type='Lock' AND query LIKE 'SELECT state, claim_epoch,%FOR UPDATE')")
                    .fetch_one(&pool).await?;
                if queued { return Ok::<_, sqlx::Error>(()); }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        }).await??;
        sqlx::query("UPDATE restart_intents SET deadline_at=clock_timestamp() WHERE intent_id=$1")
            .bind(id)
            .execute(&mut *lock)
            .await?;
        lock.commit().await?;
        Ok::<_, Box<dyn std::error::Error>>(())
    };
    let (claim, release) = tokio::join!(advance(&pool, id, Move::Claim(keeper)), release);
    release?;
    assert!(matches!(claim, Err(Error::Deadline)));
    assert!(matches!(
        advance(
            &pool,
            id,
            Move::Cancel {
                caller,
                capability: "exit-key"
            }
        )
        .await,
        Err(Error::Deadline)
    ));
    assert_eq!(
        status(&pool, id, caller.workspace).await?.state,
        State::Exiting
    );
    assert_eq!(
        advance(&pool, id, Move::Expire(keeper))
            .await?
            .receipt
            .state,
        State::Expired
    );
    Ok(())
}

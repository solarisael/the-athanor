use hearth::machines::restart::RestartState as State;
use hearth_ids::{NonEmptyText, RoomKey};
use restart::{Error, Issued, Keeper, Lease, Move, Session, advance, install, request, status};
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
        INSERT INTO spirits (room,spirit_name,operator_key) VALUES ('room-one','Spirit','op');
        INSERT INTO restart_capabilities (principal,room,operation,digest) VALUES
        ('room-one','room-one','request',sha256(convert_to('request-key','UTF8'))),
        ('room-one','room-one','exit',sha256(convert_to('exit-key','UTF8'))),
        ('room-one','room-one','verify',sha256(convert_to('verify-key','UTF8'))),
        ('work',NULL,'keeper',sha256(convert_to('keeper-key','UTF8')));",
    )
    .execute(pool)
    .await?;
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
            Move::Fail(Lease {
                epoch: epoch - 1,
                ..lease
            })
        )
        .await,
        Err(Error::Unauthorized)
    ));

    assert!(matches!(
        advance(
            &pool,
            id,
            Move::Fail(Lease {
                token: "wrong",
                ..lease
            })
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

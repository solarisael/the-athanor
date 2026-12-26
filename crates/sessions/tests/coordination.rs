use hearth::machines::{
    chat_say::SayPhase,
    knock_turn::{
        COMPLETION_SETTLE_LIMIT_MS, KnockTurnAction as Action, KnockTurnFailure as Reason,
        START_SETTLE_LIMIT_MS, TURN_START_LIMIT_MS,
    },
};
use hearth_ids::{NonEmptyText, RoomKey, UuidLower};
use protocol::{
    FailureClass, PortableReply, PortableRequest as Request, RecallHit, ServerBody, ServerEvent,
    ServerResponse, SubscriptionTopic as Topic, commands::runtime::ChatSay,
};
use sessions::{KnockObservation as O, KnockTurn, SayTurn, Sessions};
use std::future::pending;
use tokio::{
    sync::broadcast::error::TryRecvError,
    time::{Duration, Instant, advance},
};

type Test = Result<(), Box<dyn std::error::Error>>;
const TURN: &str = "550e8400-e29b-41d4-a716-446655440001";

#[tokio::test]
async fn only_admitted_operator_lines_reach_the_snapshot_and_recovered_inbox() -> Test {
    let dir = tempfile::tempdir()?;
    let room = RoomKey::parse("orchard")?;
    let sessions = Sessions::open(dir.path(), &room)?;
    let instance_id = UuidLower::parse("550e8400-e29b-41d4-a716-446655440000")?;
    let turn_id = UuidLower::parse(TURN)?;
    let line = ChatSay {
        turn_id,
        text: NonEmptyText::parse("Five apples")?,
    };
    let (_, mut chat) = sessions.subscribe(Topic::Chat)?;

    let (refused, edges) = sessions.say(&line).await;
    assert!(matches!(refused, Err(e) if e.class() == FailureClass::PreconditionFailed));
    assert_eq!(edges.last().map(|edge| edge.to), Some("refused"));

    sessions
        .portable(Request::Attach {
            instance_id,
            chat_recipient: true,
        })
        .await?;
    let (expired, edges) = sessions
        .clone()
        .with_delivery_timeout(Duration::ZERO)
        .say(&line)
        .await;
    assert!(matches!(expired, Err(e) if e.class() == FailureClass::Timeout));
    assert_eq!(edges.last().map(|edge| edge.to), Some("timed_out"));
    assert_eq!(chat.try_recv(), Err(TryRecvError::Empty));

    let (accepted, edges) = sessions.say(&line).await;
    assert_eq!(
        accepted?,
        ServerResponse::ChatSay {
            turn_id,
            phase: SayPhase::Settled
        }
    );
    assert_eq!(edges.last().map(|edge| edge.to), Some("settled"));
    let duplicate = ChatSay {
        turn_id,
        text: NonEmptyText::parse("altered text")?,
    };
    assert!(
        matches!(sessions.say(&duplicate).await.0, Err(e) if e.class() == FailureClass::Conflict)
    );

    let expected = ServerEvent::ChatDelta {
        turn_id,
        phase: SayPhase::Settled,
        text: "Five apples".into(),
    };
    assert!(
        matches!(chat.try_recv()?.body, ServerBody::Event { event, meta } if event == expected && meta.sequence == 1)
    );
    assert_eq!(
        sessions.subscribe(Topic::Chat)?.0,
        ServerResponse::Subscribed {
            topic: Topic::Chat,
            sequence: 1,
            snapshot: vec![expected]
        }
    );
    drop(sessions);

    let reopened = Sessions::open(dir.path(), &room)?;
    assert_eq!(
        reopened
            .portable(Request::ChatDelivery { instance_id })
            .await?,
        PortableReply::ChatDelivery {
            messages: vec![line],
            controls: vec![]
        }
    );
    Ok(())
}

#[tokio::test(start_paused = true)]
async fn a_stalled_stream_times_out_and_cannot_be_settled_late() -> Test {
    let mut turn = SayTurn::new(UuidLower::parse(TURN)?);
    let deadline = Instant::now() + Duration::from_secs(4);
    let result = turn.stream_until(deadline, pending()).await;

    assert!(matches!(result, Err(e) if e.class() == FailureClass::Timeout));
    assert_eq!(turn.phase(), SayPhase::TimedOut);
    let replay = turn
        .stream_until(Instant::now() + Duration::from_secs(1), async { Ok(()) })
        .await;
    assert!(matches!(replay, Err(e) if e.class() == FailureClass::IllegalTransition));
    let edges = turn.into_transitions();
    assert_eq!(
        edges.last().map(|edge| (edge.from, edge.to)),
        Some(("streaming", "timed_out"))
    );
    Ok(())
}

#[tokio::test(start_paused = true)]
async fn late_knock_observations_cannot_bypass_their_phase_deadlines() -> Test {
    let cases: &[(&[O], u64, O, Reason)] = &[
        (
            &[],
            START_SETTLE_LIMIT_MS,
            O::StartSettled,
            Reason::StartSettleTimeout,
        ),
        (
            &[O::StartSettled],
            TURN_START_LIMIT_MS,
            O::TurnStarted,
            Reason::TurnStartTimeout,
        ),
        (
            &[O::StartSettled, O::TurnStarted],
            120_000,
            O::TurnEnded,
            Reason::TurnExpiredBeforeEnd,
        ),
        (
            &[O::TurnStarted, O::StartSettled, O::TurnEnded],
            COMPLETION_SETTLE_LIMIT_MS,
            O::CompletionSettled,
            Reason::CompletionSettleTimeout,
        ),
    ];

    for &(observations, limit, late, reason) in cases {
        let mut turn = KnockTurn::new(Instant::now() + Duration::from_secs(120));
        turn.observe(O::Delivered)?;
        for &observation in observations {
            turn.observe(observation)?;
        }

        advance(Duration::from_millis(limit - 1)).await;
        assert!(!matches!(turn.action(), Some(Action::Fail { .. })));
        advance(Duration::from_millis(1)).await;
        assert_eq!(turn.observe(late)?, Some(Action::Fail { reason }));
        assert_eq!(turn.action(), Some(Action::Fail { reason }));
    }
    Ok(())
}

#[tokio::test(start_paused = true)]
async fn fast_turn_still_requires_both_acknowledgements_in_order() -> Test {
    let mut turn = KnockTurn::new(Instant::now() + Duration::from_secs(5));
    assert_eq!(turn.action(), Some(Action::Deliver {}));
    assert_eq!(turn.observe(O::Delivered)?, Some(Action::SettleStarted {}));
    assert!(turn.observe(O::TurnEnded).is_err());
    turn.observe(O::TurnStarted)?;
    assert_eq!(
        turn.observe(O::TurnEnded)?,
        Some(Action::SettleStartedAndCompleted {})
    );
    assert!(turn.observe(O::CompletionSettled).is_err());
    assert_eq!(
        turn.observe(O::StartSettled)?,
        Some(Action::SettleCompleted {})
    );
    assert_eq!(turn.observe(O::CompletionSettled)?, None);
    assert!(turn.observe(O::Delivered).is_err());
    Ok(())
}

#[test]
fn a_late_subscription_sees_its_snapshot_then_only_new_deltas_for_that_topic() -> Test {
    let root = tempfile::tempdir()?;
    let sessions = Sessions::open(root.path(), &RoomKey::parse("orchard")?)?;
    let recall = |score| ServerEvent::RecallDelta {
        hits: vec![RecallHit {
            amendments: Vec::new(),
            neighbors: Vec::new(),
            id: "note".into(),
            title: "Title".into(),
            excerpt: "Body".into(),
            score,
        }],
    };
    sessions.publish(recall(0.2))?;
    sessions.publish(recall(0.4))?;
    let (snapshot, mut changes) = sessions.subscribe(Topic::Recall)?;
    let (_, mut receipts) = sessions.subscribe(Topic::Receipts)?;

    let receipt = ServerEvent::ReceiptDelta {
        request_id: UuidLower::parse(TURN)?,
        operation: "remember".into(),
    };
    sessions.publish(receipt.clone())?;
    assert!(sessions.publish(recall(f64::NAN)).is_err());
    sessions.publish(recall(0.6))?;

    assert_eq!(
        snapshot,
        ServerResponse::Subscribed {
            topic: Topic::Recall,
            sequence: 2,
            snapshot: vec![recall(0.4)]
        }
    );
    assert!(
        matches!(changes.try_recv()?.body, ServerBody::Event{meta,event} if meta.sequence==3 && event==recall(0.6))
    );
    assert!(
        matches!(receipts.try_recv()?.body, ServerBody::Event{meta,event} if meta.sequence==1 && event==receipt)
    );
    assert_eq!(receipts.try_recv(), Err(TryRecvError::Empty));
    Ok(())
}

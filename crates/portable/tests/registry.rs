use hearth_ids::{NonEmptyText, RoomKey, UuidLower};
use portable::Registry;
use protocol::{
    FailureClass, PortableControl as Control, PortableReply as Reply, PortableRequest as Request,
    commands::runtime::ChatSay,
};
use std::{error::Error, fs};
use tokio::time::Instant;

type Test = Result<(), Box<dyn Error>>;

fn ids() -> Result<(UuidLower, UuidLower), Box<dyn Error>> {
    Ok((
        UuidLower::parse("b8fb3c3a-ab48-463a-a63a-bffe0a1bf587")?,
        UuidLower::parse("9e5438dd-9821-45d0-921c-e86077db40a7")?,
    ))
}

fn claim(instance_id: UuidLower) -> Request {
    Request::Attach {
        instance_id,
        chat_recipient: true,
    }
}

fn say() -> Result<ChatSay, Box<dyn Error>> {
    Ok(ChatSay {
        turn_id: UuidLower::parse("626ce148-ff49-42c5-b74e-6ab23fc487c9")?,
        text: NonEmptyText::parse("Where is the ledger?")?,
    })
}

#[tokio::test]
async fn competing_opens_share_one_lease_and_detach_fences_the_old_holder() -> Test {
    let root = tempfile::tempdir()?;
    let room = RoomKey::parse("desk")?;
    let left = Registry::open(root.path(), &room)?;
    let right = Registry::open(root.path(), &room)?;
    let (a, b) = ids()?;
    let (first, second) = tokio::join!(left.apply(claim(a)), right.apply(claim(b)));

    let (winner, other, refusal) = match (first, second) {
        (Ok(_), Err(error)) => (a, b, error),
        (Err(error), Ok(_)) => (b, a, error),
        result => return Err(format!("expected one owner, got {result:?}").into()),
    };
    assert_eq!(refusal.class(), FailureClass::Conflict);
    assert_eq!(
        right.apply(Request::Status {}).await?,
        Reply::Status {
            instances: vec![winner],
            chat_recipient: Some(winner)
        }
    );
    left.apply(Request::Heartbeat {
        instance_id: winner,
    })
    .await?;
    right
        .apply(Request::Detach {
            instance_id: winner,
        })
        .await?;
    left.apply(claim(other)).await?;

    let recovered = Registry::open(root.path(), &room)?;
    assert!(
        recovered
            .apply(Request::Heartbeat {
                instance_id: winner
            })
            .await
            .is_err()
    );
    assert!(
        recovered
            .apply(Request::Detach {
                instance_id: winner
            })
            .await
            .is_err()
    );
    assert!(
        recovered
            .apply(Request::Attach {
                instance_id: winner,
                chat_recipient: false
            })
            .await
            .is_err()
    );
    assert_eq!(
        recovered.apply(Request::Status {}).await?,
        Reply::Status {
            instances: vec![other],
            chat_recipient: Some(other)
        }
    );

    Ok(())
}

#[tokio::test]
async fn recovered_inboxes_are_exact_once_polled_and_do_not_revive_consumed_turns() -> Test {
    let root = tempfile::tempdir()?;
    let room = RoomKey::parse("desk")?;
    let (recipient, adapter) = ids()?;
    let registry = Registry::open(root.path(), &room)?;
    let message = say()?;
    registry
        .apply(Request::Attach {
            instance_id: adapter,
            chat_recipient: false,
        })
        .await?;
    assert!(registry.deliver(&message).await.is_err());
    registry.apply(claim(recipient)).await?;
    assert!(
        matches!(registry.deliver_until(&message, Instant::now()).await, Err(error) if error.class() == FailureClass::Timeout)
    );
    registry.deliver(&message).await?;

    let controls = vec![
        Control::Deliver {
            text: NonEmptyText::parse("read this first")?,
        },
        Control::Interrupt {},
        Control::Compact {},
        Control::Close {},
        Control::Restart {},
    ];

    for control in &controls {
        registry
            .apply(Request::Control {
                instance_id: adapter,
                control: control.clone(),
            })
            .await?;
    }

    drop(registry);
    let recovered = Registry::open(root.path(), &room)?;
    assert_eq!(
        recovered
            .apply(Request::ChatDelivery {
                instance_id: adapter
            })
            .await?,
        Reply::ChatDelivery {
            messages: vec![],
            controls
        }
    );
    assert_eq!(
        recovered
            .apply(Request::ChatDelivery {
                instance_id: recipient
            })
            .await?,
        Reply::ChatDelivery {
            messages: vec![message.clone()],
            controls: vec![]
        }
    );
    drop(recovered);

    let after_poll = Registry::open(root.path(), &room)?;
    assert!(
        matches!(after_poll.deliver(&message).await, Err(error) if error.class() == FailureClass::Conflict)
    );

    for instance_id in [adapter, recipient] {
        assert_eq!(
            after_poll
                .apply(Request::ChatDelivery { instance_id })
                .await?,
            Reply::ChatDelivery {
                messages: vec![],
                controls: vec![]
            }
        );
    }

    Ok(())
}

#[tokio::test]
async fn expired_checkpoint_releases_ownership_without_forwarding_private_work() -> Test {
    let root = tempfile::tempdir()?;
    let room = RoomKey::parse("desk")?;
    let (old, new) = ids()?;
    let registry = Registry::open(root.path(), &room)?;
    registry.apply(claim(old)).await?;
    registry.deliver(&say()?).await?;
    drop(registry);

    // Advance beyond expiry by aging the saved lease, without sleeping or changing the host clock.
    let path = root.path().join("desk/sessions.ledger");
    let mut data: serde_json::Value = serde_json::from_slice(&fs::read(&path)?)?;
    data["instances"][old.to_string()]["expires"] = serde_json::to_value(std::time::UNIX_EPOCH)?;
    fs::write(path, serde_json::to_vec(&data)?)?;

    let recovered = Registry::open(root.path(), &room)?;
    assert!(
        recovered
            .apply(Request::Heartbeat { instance_id: old })
            .await
            .is_err()
    );
    assert!(recovered.apply(claim(old)).await.is_err());
    recovered.apply(claim(new)).await?;
    assert_eq!(
        recovered
            .apply(Request::ChatDelivery { instance_id: new })
            .await?,
        Reply::ChatDelivery {
            messages: vec![],
            controls: vec![]
        }
    );
    assert_eq!(
        recovered.apply(Request::Status {}).await?,
        Reply::Status {
            instances: vec![new],
            chat_recipient: Some(new)
        }
    );

    Ok(())
}

#[tokio::test]
async fn corrupted_or_wrong_room_checkpoint_is_never_reset_or_acknowledged() -> Test {
    let root = tempfile::tempdir()?;
    let desk = RoomKey::parse("desk")?;
    let garden = RoomKey::parse("garden")?;
    let registry = Registry::open(root.path(), &desk)?;
    let (a, b) = ids()?;
    registry.apply(claim(a)).await?;
    let other = Registry::open(root.path(), &garden)?;
    other.apply(claim(b)).await?;
    let path = root.path().join("desk/sessions.ledger");

    for damaged in [
        fs::read(root.path().join("garden/sessions.ledger"))?,
        b"{broken".to_vec(),
    ] {
        fs::write(&path, &damaged)?;
        assert!(
            matches!(Registry::open(root.path(), &desk), Err(error) if error.class() == FailureClass::Unavailable)
        );
        assert!(
            matches!(registry.deliver(&say()?).await, Err(error) if error.class() == FailureClass::Unavailable)
        );
        assert_eq!(fs::read(&path)?, damaged);
    }

    Ok(())
}

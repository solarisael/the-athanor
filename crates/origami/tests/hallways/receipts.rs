use super::*;
use hearth_ids::PositiveId;
use std::num::NonZeroU16;

async fn bridge(sender: &Room<'_>, recipient: &Room<'_>) -> Result<HallwayPost> {
    setup(sender.pool).await?;
    let hallway = Slug::parse("bridge")?;
    create(
        sender,
        &HallwayCreate {
            hallway: hallway.clone(),
            allowed_rooms: vec![recipient.key.clone()],
        },
    )
    .await?;
    join(recipient, &hallway).await?;
    Ok(HallwayPost {
        hallway,
        thread: Some(Slug::parse("shared")?),
        body: NonEmptyText::parse("same text")?,
        reply_to: None,
    })
}

#[sqlx::test(migrations = false)]
async fn reply_skips_only_its_parent_even_across_page_boundaries(pool: PgPool) -> Result<()> {
    let keys = [RoomKey::parse("sender")?, RoomKey::parse("recipient")?];
    let [sender, recipient] = keys.each_ref().map(|key| Room { pool: &pool, key });
    let mut letter = bridge(&sender, &recipient).await?;
    let early = post(&sender, id(1)?, &letter).await?;
    let parent = post(&sender, id(2)?, &letter).await?;
    let newer = post(&sender, id(3)?, &letter).await?;
    post(&recipient, id(4)?, &letter).await?;
    assert_eq!(inbox(&recipient).await?[0].unread, 3);
    letter.reply_to = Some(PositiveId::parse(parent.sequence)?);
    let answer = post(&recipient, id(5)?, &letter).await?;
    assert_eq!(
        post(&recipient, id(5)?, &letter).await?.sequence,
        answer.sequence
    );
    letter.reply_to = Some(PositiveId::parse(newer.sequence)?);
    assert!(post(&recipient, id(5)?, &letter).await.is_err());
    assert_eq!(inbox(&recipient).await?[0].unread, 2);

    let mut request = unread(&letter.hallway);
    request.limit = NonZeroU16::new(1);
    request.acknowledge = true;
    let page = read(&recipient, &request).await?;
    assert!(page.more);
    assert_eq!(page.messages[0].sequence, early.sequence);
    let page = read(&recipient, &request).await?;
    assert!(!page.more);
    assert_eq!(page.messages[0].sequence, newer.sequence);
    assert_eq!(inbox(&recipient).await?[0].unread, 0);
    let mut history = unread(&letter.hallway);
    history.after = Some(0);
    let page = read(&recipient, &history).await?;
    assert_eq!(page.messages[1].sequence, parent.sequence);
    assert_eq!(page.messages[4].sequence, answer.sequence);

    letter.hallway = Slug::parse("other")?;
    create(
        &recipient,
        &HallwayCreate {
            hallway: letter.hallway.clone(),
            allowed_rooms: vec![sender.key.clone()],
        },
    )
    .await?;
    assert!(post(&recipient, id(6)?, &letter).await.is_err());
    assert!(
        read(&recipient, &unread(&letter.hallway))
            .await?
            .messages
            .is_empty()
    );
    Ok(())
}

#[sqlx::test(migrations = false)]
async fn only_completed_delivery_receipts_hide_the_linked_letter(pool: PgPool) -> Result<()> {
    let keys = [
        RoomKey::parse("sender")?,
        RoomKey::parse("recipient")?,
        RoomKey::parse("outsider")?,
    ];
    let [sender, recipient, outsider] = keys.each_ref().map(|key| Room { pool: &pool, key });
    let mut letter = bridge(&sender, &recipient).await?;
    let early = post(&sender, id(1)?, &letter).await?;
    let linked = post(&sender, id(2)?, &letter).await?;
    let other = post(&recipient, id(3)?, &letter).await?;
    let mut command = HallwayKnockCreate {
        target_room: outsider.key.clone(),
        prompt: NonEmptyText::parse("please answer")?,
        ttl_secs: NonZeroU32::new(60).context("TTL")?,
        message_sequence: Some(PositiveId::parse(linked.sequence)?),
    };
    let mut swept = Vec::new();
    set_knock_admission(&outsider, sender.key, true).await?;
    assert!(
        create_knock(&sender, id(4)?, &command, &mut swept)
            .await
            .is_err()
    );
    set_knock_admission(&recipient, sender.key, true).await?;
    command.target_room = recipient.key.clone();
    command.message_sequence = Some(PositiveId::parse(other.sequence)?);
    assert!(
        create_knock(&sender, id(4)?, &command, &mut swept)
            .await
            .is_err()
    );
    let mut latest = Vec::new();
    for (n, event) in [
        (5, KnockEvent::SettleFailed),
        (6, KnockEvent::SettleCompleted),
    ] {
        command.message_sequence = Some(PositiveId::parse(linked.sequence)?);
        let knock_id = create_knock(&sender, id(n)?, &command, &mut swept).await?;
        command.message_sequence = Some(PositiveId::parse(early.sequence)?);
        assert!(
            create_knock(&sender, knock_id, &command, &mut swept)
                .await
                .is_err()
        );
        let claim = claim_knock(&recipient, Some(knock_id), &mut swept)
            .await?
            .context("claim")?;
        assert_eq!(
            claim.letter.context("linked letter")?.sequence,
            linked.sequence
        );
        let mut step = HallwayKnockStep {
            knock_id,
            event: KnockEvent::SettleStarted,
        };
        settle_knock(&recipient, claim.claim_token, &step, &mut swept).await?;
        assert_eq!(inbox(&recipient).await?[0].unread, i64::try_from(n)? - 3);
        latest.push(post(&sender, id(n + 10)?, &letter).await?.sequence);
        step.event = event;
        settle_knock(&recipient, claim.claim_token, &step, &mut swept).await?;
    }
    assert_eq!(inbox(&recipient).await?[0].unread, 3);
    letter.reply_to = Some(PositiveId::parse(linked.sequence)?);
    post(&recipient, id(7)?, &letter).await?;
    let page = read(&recipient, &unread(&letter.hallway)).await?;
    assert_eq!(
        page.messages.iter().map(|m| m.sequence).collect::<Vec<_>>(),
        [early.sequence, latest[0], latest[1]]
    );
    assert_eq!(inbox(&recipient).await?[0].unread, 3);
    Ok(())
}

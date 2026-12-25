use super::*;

pub(super) async fn settle(
    tx: &mut Tx<'_>,
    req: &Request<'_>,
    id: PositiveId,
    item: PositiveId,
    verdict: AcceptanceVerdict,
) -> Result<Receipt, Error> {
    let mut quest = Quest::lock(tx, id).await?;
    let attempt_id = req.review_attempt.ok_or(Error::Conflict)?.get();
    let reviewer = req.actor.room.as_str();

    if verdict == AcceptanceVerdict::Pending {
        return Err(Error::InvalidTransition);
    }

    sqlx::query("SELECT FROM docket_visible_quests($1) WHERE quest_id=$2")
        .bind(reviewer)
        .bind(id.get())
        .fetch_optional(&mut **tx)
        .await?
        .ok_or(Error::Unauthorized)?;

    let event = match verdict {
        AcceptanceVerdict::Rejected => QuestEvent::RejectSubmission,
        _ => QuestEvent::SettleAccepted,
    };
    let prior: Option<(bool, Option<i64>)> = sqlx::query_as(
        "SELECT v.closes_attempt,s.quest_id FROM docket_verdicts v
         JOIN docket_attempts a USING (attempt_id)
         LEFT JOIN docket_quests s ON s.predecessor_id=a.quest_id
         WHERE a.quest_id=$1 AND a.claim_epoch=$2 AND a.attempt_id=$3 AND v.item_id=$4
           AND v.reviewer=$5 AND v.session_id=$6 AND v.retry_key=$7 AND v.verdict=$8",
    )
    .bind(id.get())
    .bind(quest.claim_epoch)
    .bind(attempt_id)
    .bind(item.get())
    .bind(reviewer)
    .bind(req.actor.session.as_str())
    .bind(req.retry_key.as_str())
    .bind(verdict.as_str())
    .fetch_optional(&mut **tx)
    .await?;

    if let Some((closed, successor)) = prior {
        if !closed {
            return Ok(Receipt::Reviewed {
                transition: None,
                successor: None,
            });
        }

        return Ok(Receipt::Reviewed {
            transition: Some(replay(id.get(), QuestState::Submitted, event)?),
            successor,
        });
    }
    if quest.state()? != QuestState::Submitted {
        return Err(Error::InvalidTransition);
    }

    let attempt = lease::Attempt::current(tx, &quest).await?;

    if attempt.attempt_id != attempt_id {
        return Err(Error::Conflict);
    }
    if attempt.room == reviewer {
        return Err(Error::Unauthorized);
    }

    let closed: bool = sqlx::query_scalar(
        "INSERT INTO docket_verdicts (attempt_id,item_id,reviewer,session_id,retry_key,verdict,closes_attempt)
         SELECT $1,i.item_id,$4,$5,$6,$7,$8 OR NOT EXISTS (
             SELECT FROM docket_items other
             WHERE other.quest_id=i.quest_id AND other.item_id<>i.item_id AND NOT EXISTS (
                 SELECT FROM docket_verdicts v WHERE v.attempt_id=$1 AND v.item_id=other.item_id
             )
         ) FROM docket_items i WHERE i.quest_id=$2 AND i.item_id=$3
         ON CONFLICT DO NOTHING RETURNING closes_attempt",
    )
    .bind(attempt_id).bind(id.get()).bind(item.get()).bind(reviewer)
    .bind(req.actor.session.as_str()).bind(req.retry_key.as_str()).bind(verdict.as_str())
    .bind(verdict == AcceptanceVerdict::Rejected)
    .fetch_optional(&mut **tx).await?.ok_or(Error::Conflict)?;

    if !closed {
        return Ok(Receipt::Reviewed {
            transition: None,
            successor: None,
        });
    }

    let transition = quest.step(tx, event).await?;
    attempt.step(tx, AttemptEvent::Settle).await?;
    let successor = rearm(tx, &quest).await?;

    Ok(Receipt::Reviewed {
        transition: Some(transition),
        successor,
    })
}

async fn rearm(tx: &mut Tx<'_>, quest: &Quest) -> Result<Option<i64>, Error> {
    // Lock the goal through successor creation; completion/archive cannot race the decision.
    let goal = plan::Goal::lock(tx, quest.goal_id).await?;

    if !goal.recurrent || !can_rearm_recurrent(goal.status()?, quest.state()?) {
        return Ok(None);
    }

    let id: i64 = sqlx::query_scalar("INSERT INTO docket_quests (goal_id,room,slug,title,predecessor_id)
        SELECT goal_id,room,'rearm-'||gen_random_uuid()::text,title,quest_id FROM docket_quests WHERE quest_id=$1 RETURNING quest_id")
        .bind(quest.quest_id).fetch_one(&mut **tx).await?;
    let mut successor =
        Quest::lock(tx, PositiveId::parse(id).map_err(|_| Error::InvalidState)?).await?;
    sqlx::query("INSERT INTO docket_items (quest_id,criterion) SELECT $2,criterion FROM docket_items WHERE quest_id=$1 ORDER BY item_id")
        .bind(quest.quest_id).bind(id).execute(&mut **tx).await?;
    successor.step(tx, QuestEvent::Offer).await?;
    Ok(Some(id))
}

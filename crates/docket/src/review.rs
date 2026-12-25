use super::*;

pub(super) async fn settle(
    tx: &mut Tx<'_>,
    req: &Request<'_>,
    id: PositiveId,
    item: PositiveId,
    verdict: AcceptanceVerdict,
) -> Result<Receipt, Error> {
    let mut quest = Quest::lock(tx, id).await?;

    if quest.state()? != QuestState::Submitted || verdict == AcceptanceVerdict::Pending {
        return Err(Error::InvalidTransition);
    }

    let attempt = lease::Attempt::current(tx, &quest).await?;
    if Some(attempt.attempt_id) != req.review_attempt.map(PositiveId::get) {
        return Err(Error::Conflict);
    }
    let reviewer = req.actor.room.as_str();
    if attempt.room == reviewer {
        return Err(Error::Unauthorized);
    }

    let written = sqlx::query("INSERT INTO docket_verdicts (attempt_id,item_id,reviewer,verdict)
        SELECT $1,item_id,$4,$5 FROM docket_items WHERE quest_id=$2 AND item_id=$3 ON CONFLICT DO NOTHING")
        .bind(attempt.attempt_id).bind(id.get()).bind(item.get()).bind(reviewer).bind(verdict.as_str())
        .execute(&mut **tx).await?;

    if written.rows_affected() == 0 {
        return Err(Error::Conflict);
    }

    let event = if verdict == AcceptanceVerdict::Rejected {
        QuestEvent::RejectSubmission
    } else {
        let outstanding: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM docket_items i WHERE i.quest_id=$1
            AND NOT EXISTS (SELECT 1 FROM docket_verdicts v WHERE v.attempt_id=$2 AND v.item_id=i.item_id))")
            .bind(id.get()).bind(attempt.attempt_id).fetch_one(&mut **tx).await?;

        if outstanding {
            return Ok(Receipt::Reviewed {
                transition: None,
                successor: None,
            });
        }

        QuestEvent::SettleAccepted
    };

    let transition = quest.step(tx, event).await?;
    attempt.step(tx, AttemptEvent::Settle).await?;
    let successor = if event == QuestEvent::SettleAccepted {
        rearm(tx, &quest).await?
    } else {
        None
    };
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

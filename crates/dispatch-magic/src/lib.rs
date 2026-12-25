//! Spell registry and ledger doors. Rooms read House bindings but write only their own.
//! Upserts and eval rows are not state machine edges, so nothing here reaches Insula.
mod views;

use dispatch_context::{Context, refuse, sql, storage};
use hearth::machines::spells::EvalDecisionInput;
use hearth_ids::{CommonsOrRoomKey, NonEmptyText, Slug, UuidLower};
use protocol::{
    Failure, FailureClass,
    commands::magic::{Command, EvalScorecard, JsonObjectText, Reply, Scope, SpellDefinition},
};
use serde_json::{Map, Value};

type F<T> = Result<T, Failure>;

pub async fn execute(ctx: &Context<'_>, command: &Command) -> F<Reply> {
    match command {
        Command::SpellList { scope } => {
            let rows = spells::list_effective_spells(ctx.pool, &readable(ctx, *scope))
                .await
                .map_err(failure)?;
            Ok(Reply::SpellList {
                spells: views::all(rows, views::spell)?,
            })
        }
        Command::SpellUpsert {
            scope,
            definition,
            enabled,
        } => upsert(ctx, *scope, definition, *enabled).await,
        Command::SpellCastsList {
            scope,
            spell_id,
            limit,
        } => {
            let room = match scope {
                Scope::Room => Some(&ctx.actor.room),
                Scope::House => None,
            };
            let rows = spells::list_recent_casts(
                ctx.pool,
                &ctx.actor.operator,
                room,
                spell_id.as_ref(),
                i64::from(limit.get()),
            )
            .await
            .map_err(failure)?;
            Ok(Reply::SpellCastsList {
                casts: views::all(rows, views::cast)?,
            })
        }
        Command::SpellTierChainsList { scope } => {
            let rows = spells::resolve_tier_chains(ctx.pool, &readable(ctx, *scope))
                .await
                .map_err(failure)?;
            Ok(Reply::SpellTierChainsList {
                chains: views::all(rows, views::chain)?,
            })
        }
        Command::SpellTierChainUpsert {
            scope,
            tier,
            chain,
            strict_models,
        } => {
            let scope = writable(ctx, *scope)?;
            let row = spells::upsert_tier_chain(ctx.pool, &scope, tier, chain, *strict_models)
                .await
                .map_err(failure)?;
            Ok(Reply::SpellTierChainUpsert {
                chain: views::chain(row)?,
            })
        }
        Command::SpellEvalRecord {
            scope,
            eval_id,
            spell_id,
            git_sha,
            scorecard,
        } => {
            let scope = writable(ctx, *scope)?;
            record_eval(ctx, &scope, *eval_id, spell_id, git_sha, scorecard).await
        }
        Command::SpellEvalLatest {
            scope,
            spell_id,
            git_sha,
        } => {
            let sha = git_sha.as_ref().map(NonEmptyText::as_str);
            let row = spells::latest_eval_run(ctx.pool, &readable(ctx, *scope), spell_id, sha)
                .await
                .map_err(failure)?;
            Ok(Reply::SpellEvalLatest {
                eval: row.map(views::eval).transpose()?,
            })
        }
    }
}

// Only the registry uses JSON maps. Project the validated tree, never reparse
// the caller's schema text or store it as a JSON string.
fn registry_object(text: &JsonObjectText) -> F<Map<String, Value>> {
    text.fields()
        .iter()
        .map(|(key, value)| Ok((key.clone(), serde_json::to_value(value).map_err(storage)?)))
        .collect()
}

async fn upsert(
    ctx: &Context<'_>,
    scope: Scope,
    definition: &SpellDefinition<JsonObjectText>,
    enabled: bool,
) -> F<Reply> {
    let scope = writable(ctx, scope)?;
    let definition = definition
        .clone()
        .try_map_schemas(|schema| registry_object(&schema))?;

    let row = spells::upsert_spell(ctx.pool, &scope, &definition, enabled)
        .await
        .map_err(failure)?;
    Ok(Reply::SpellUpsert {
        spell: views::spell(row)?,
    })
}

async fn record_eval(
    ctx: &Context<'_>,
    scope: &CommonsOrRoomKey,
    id: UuidLower,
    spell: &Slug,
    git_sha: &NonEmptyText<40>,
    card: &EvalScorecard<JsonObjectText>,
) -> F<Reply> {
    let run = spells::EvalRun {
        id,
        spell,
        git_sha: git_sha.as_str(),
        decision: EvalDecisionInput {
            fidelity_ok: card.fidelity_ok,
            coverage_ok: card.coverage_ok,
            fallback_ok: card.fallback_ok,
            trials: card.trials,
            min_trials: card.min_trials,
            recall_bps: card.recall_bps,
            base_recall_bps: card.base_recall_bps,
            fp_bps: card.fp_bps,
            base_fp_bps: card.base_fp_bps,
        },
        evidence: &registry_object(&card.evidence)?,
    };

    let row = spells::record_eval_run(ctx.pool, scope, &run)
        .await
        .map_err(failure)?;
    Ok(Reply::SpellEvalRecord {
        eval: views::eval(row)?,
    })
}

fn readable(ctx: &Context<'_>, scope: Scope) -> CommonsOrRoomKey {
    match scope {
        Scope::Room => CommonsOrRoomKey::Room(ctx.actor.room.clone()),
        Scope::House => CommonsOrRoomKey::Commons,
    }
}

/// The commons grant belongs to the Host; no wire field can claim it.
fn writable(ctx: &Context<'_>, scope: Scope) -> F<CommonsOrRoomKey> {
    match scope {
        Scope::Room => Ok(readable(ctx, scope)),
        Scope::House => Err(refuse(
            FailureClass::Forbidden,
            "commons_authority_required",
            "A room can write only its own spells, tiers and evals.",
        )),
    }
}

fn failure(error: spells::Error) -> Failure {
    match error {
        spells::Error::Invalid(reason) => {
            refuse(FailureClass::InvalidInput, "invalid_spell_request", reason)
        }
        // Only eval rows reference the registry.
        spells::Error::Database(cause)
            if cause
                .as_database_error()
                .is_some_and(|e| e.is_foreign_key_violation()) =>
        {
            refuse(
                FailureClass::NotFound,
                "spell_not_registered",
                "Register the spell in this room before recording its evals.",
            )
        }
        spells::Error::Database(cause) => sql(cause),
        other => storage(other),
    }
}

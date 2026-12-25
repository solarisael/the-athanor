//! A room page is laid over the House page and must be valid there before it is stored.
use std::collections::{HashMap, HashSet};

use akasha::documents;
use dispatch_context::{Context, refuse};
use hearth_ids::{CommonsOrRoomKey, NonEmptyText};
use protocol::{
    Failure, FailureClass,
    commands::library::{Familiar, Reply, SpellbookPage},
};
use serde_json::Value;

use crate::F;

/// As with Canon, an ordinary room command cannot take commons authority.
pub(crate) async fn write(
    ctx: &Context<'_>,
    scope: &CommonsOrRoomKey,
    page: &SpellbookPage,
) -> F<Reply> {
    if scope.as_str() != ctx.actor.room.as_str() {
        return Err(refuse(
            FailureClass::Forbidden,
            "spellbook_scope",
            "A room writes only its own spellbook page",
        ));
    }

    let house = stored_page(ctx, &CommonsOrRoomKey::Commons).await?;
    let mut errors = repeated_ids(page);
    let effective = over(page.clone(), house);
    errors.extend(problems(&effective));

    if !errors.is_empty() {
        return Err(Failure::new(
            FailureClass::InvalidInput,
            "invalid_spellbook",
            "dispatch",
            errors.join(" "),
        ));
    }

    documents::write_spellbook(ctx.pool, scope, page)
        .await
        .map_err(dispatch_context::akasha)?;

    Ok(Reply::SpellbookWrite {
        scope: scope.clone(),
        effective,
    })
}

pub(crate) async fn status(ctx: &Context<'_>) -> F<Reply> {
    let scope = CommonsOrRoomKey::Room(ctx.actor.room.clone());
    let room = stored_page(ctx, &scope).await?;
    let house = stored_page(ctx, &CommonsOrRoomKey::Commons).await?;
    Ok(Reply::FamiliarStatus {
        effective: over(room, house),
    })
}

async fn stored_page(ctx: &Context<'_>, scope: &CommonsOrRoomKey) -> F<SpellbookPage> {
    let stored = documents::spellbook::<Value>(ctx.pool, scope)
        .await
        .map_err(dispatch_context::akasha)?;

    let Some(stored) = stored else {
        return Ok(SpellbookPage::default());
    };
    serde_json::from_value(stored).map_err(|_| {
        let code = match scope {
            CommonsOrRoomKey::Commons => "house_spellbook_invalid",
            CommonsOrRoomKey::Room(_) => "room_spellbook_invalid",
        };
        refuse(
            FailureClass::PreconditionFailed,
            code,
            "The stored spellbook page is not valid",
        )
    })
}

fn over(room: SpellbookPage, house: SpellbookPage) -> SpellbookPage {
    SpellbookPage {
        version: room.version.or(house.version),
        collective: room.collective.or(house.collective),
        collective_aliases: room.collective_aliases.or(house.collective_aliases),
        spellbook_aliases: room.spellbook_aliases.or(house.spellbook_aliases),
        guide: room.guide.or(house.guide),
        familiars: familiars(room.familiars, house.familiars),
    }
}

/// A room familiar replaces the House familiar with its id. An explicit empty list
/// clears the chapter.
fn familiars(room: Option<Vec<Familiar>>, house: Option<Vec<Familiar>>) -> Option<Vec<Familiar>> {
    match (room, house) {
        (Some(room), Some(house)) if !room.is_empty() => Some(overlay(house, room)),
        (room, house) => room.or(house),
    }
}

fn overlay(mut house: Vec<Familiar>, room: Vec<Familiar>) -> Vec<Familiar> {
    for familiar in room {
        match house.iter_mut().find(|known| known.id == familiar.id) {
            Some(known) => *known = familiar,
            None => house.push(familiar),
        }
    }
    house
}

fn repeated_ids(page: &SpellbookPage) -> Vec<String> {
    let mut seen = HashSet::new();

    page.familiars
        .iter()
        .flatten()
        .filter(|familiar| !seen.insert(&familiar.id))
        .map(|familiar| format!("Familiar id '{}' is repeated.", familiar.id.as_str()))
        .collect()
}

fn problems(page: &SpellbookPage) -> Vec<String> {
    let mut errors = Vec::new();
    let familiars = page.familiars.as_deref().unwrap_or_default();
    let unnamed = page
        .collective
        .as_deref()
        .is_none_or(|name| name.trim().is_empty());

    if page.version != Some(1) {
        errors.push("Spellbook version must be 1.".to_owned());
    }
    if unnamed && !familiars.is_empty() {
        errors.push("A spellbook with familiars needs a collective name.".to_owned());
    }

    errors.extend(familiars.iter().filter_map(route_problem));
    errors.extend(contested_keys(familiars));
    errors
}

fn route_problem(familiar: &Familiar) -> Option<String> {
    let id = familiar.id.as_str();
    let role = familiar.model_role.as_ref().map(NonEmptyText::as_str);

    if familiar.omp_agent.is_some() != role.is_some() {
        return Some(format!(
            "Familiar '{id}' must give ompAgent and modelRole together."
        ));
    }
    role.filter(|role| !valid_role(role))
        .map(|_| format!("Familiar '{id}' modelRole must be spelled @lowercase_role."))
}

fn valid_role(role: &str) -> bool {
    role.strip_prefix('@').is_some_and(|name| {
        name.starts_with(|first: char| first.is_ascii_lowercase())
            && name
                .bytes()
                .all(|byte| matches!(byte, b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_'))
    })
}

/// Dispatch finds a familiar by id, name or alias without regard to case.
fn contested_keys(familiars: &[Familiar]) -> Vec<String> {
    let mut owners = HashMap::new();
    let mut errors = Vec::new();

    for familiar in familiars {
        let id = familiar.id.as_str();
        let names = std::iter::once(&familiar.name).chain(&familiar.aliases);

        for key in std::iter::once(id).chain(names.map(NonEmptyText::as_str)) {
            let key = key.to_lowercase();
            let owner = *owners.entry(key.clone()).or_insert(id);

            if owner != id {
                errors.push(format!(
                    "Familiar key '{key}' of '{id}' already belongs to '{owner}'."
                ));
            }
        }
    }
    errors
}

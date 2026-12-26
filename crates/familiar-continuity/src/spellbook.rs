use crate::Error;
use akasha::documents;
use hearth_ids::{CommonsOrRoomKey, RoomKey, Slug};
use protocol::commands::library::{Familiar, SpellbookPage};
use sqlx::PgPool;

pub async fn stored_page(pool: &PgPool, scope: &CommonsOrRoomKey) -> Result<SpellbookPage, Error> {
    let stored = documents::spellbook::<serde_json::Value>(pool, scope).await?;
    let Some(value) = stored else {
        return Ok(SpellbookPage::default());
    };
    serde_json::from_value(value).map_err(|_| {
        Error::InvalidPage(match scope {
            CommonsOrRoomKey::Commons => "house_spellbook_invalid",
            CommonsOrRoomKey::Room(_) => "room_spellbook_invalid",
        })
    })
}

pub async fn effective(pool: &PgPool, room: &RoomKey) -> Result<SpellbookPage, Error> {
    let local = stored_page(pool, &CommonsOrRoomKey::Room(room.clone())).await?;
    let house = stored_page(pool, &CommonsOrRoomKey::Commons).await?;
    Ok(over(local, house))
}

pub fn over(room: SpellbookPage, house: SpellbookPage) -> SpellbookPage {
    SpellbookPage {
        version: room.version.or(house.version),
        collective: room.collective.or(house.collective),
        collective_aliases: room.collective_aliases.or(house.collective_aliases),
        spellbook_aliases: room.spellbook_aliases.or(house.spellbook_aliases),
        guide: room.guide.or(house.guide),
        familiars: familiars(room.familiars, house.familiars),
    }
}

// A present empty chapter clears the House list; a nonempty one replaces entries by id.
fn familiars(room: Option<Vec<Familiar>>, house: Option<Vec<Familiar>>) -> Option<Vec<Familiar>> {
    match (room, house) {
        (Some(room), Some(mut house)) if !room.is_empty() => {
            for familiar in room {
                match house.iter_mut().find(|known| known.id == familiar.id) {
                    Some(known) => *known = familiar,
                    None => house.push(familiar),
                }
            }
            Some(house)
        }
        (room, house) => room.or(house),
    }
}

pub(crate) struct Identity {
    pub id: Slug,
    pub persistent: bool,
}

pub(crate) async fn resolve(
    pool: &PgPool,
    room: &RoomKey,
    name: &str,
) -> Result<Option<Identity>, Error> {
    let page = effective(pool, room).await?;
    let familiars = page.familiars.unwrap_or_default();
    let needle = name.to_lowercase();
    let matches = |key: &str| {
        if key.is_ascii() {
            key.eq_ignore_ascii_case(&needle)
        } else {
            key.to_lowercase() == needle
        }
    };
    // Only ties at the winning tier are ambiguous. A route must never shadow a canonical id.
    for tier in [Key::Id, Key::Route, Key::Name, Key::Alias] {
        let mut found = familiars.iter().filter(|f| match tier {
            Key::Id => matches(f.id.as_str()),
            Key::Route => f
                .omp_agent
                .as_ref()
                .is_some_and(|route| matches(route.as_str())),
            Key::Name => matches(f.name.as_str()),
            Key::Alias => f.aliases.iter().any(|alias| matches(alias.as_str())),
        });
        if let Some(f) = found.next() {
            if found.next().is_some() {
                return Err(Error::Ambiguous);
            }
            return Ok(Some(Identity {
                id: f.id.clone(),
                persistent: f.persistent,
            }));
        }
    }
    Ok(None)
}

enum Key {
    Id,
    Route,
    Name,
    Alias,
}

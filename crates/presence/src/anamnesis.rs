//! Validate Cabinet plans before storage. Commons is an explicit write destination.
use core::num::NonZeroU32;
use hearth_ids::{CalendarDate, CommonsOrRoomKey, NonEmptyText, RoomKey};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReadMode {
    Wake,
    Consult,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Read<'a> {
    pub room: &'a RoomKey,
    pub limit: NonZeroU32,
    mode: ReadMode,
    query: Option<&'a str>,
}

impl<'a> Read<'a> {
    pub fn new(
        room: &'a RoomKey,
        mode: ReadMode,
        query: Option<&'a str>,
        limit: u32,
    ) -> Result<Self, &'static str> {
        let limit = NonZeroU32::new(limit).ok_or("Anamnesis requires a positive limit")?;
        let query = match query.map(str::trim) {
            None | Some("") => None,
            text => text,
        };

        if mode == ReadMode::Consult && query.is_none() {
            return Err("a consult needs a query");
        }

        Ok(Self {
            room,
            mode,
            query,
            limit,
        })
    }

    pub fn mode(&self) -> ReadMode {
        self.mode
    }

    pub fn query(&self) -> Option<&'a str> {
        self.query
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Pillar,
    Cycle,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fidelity {
    Record,
    RawMaterial,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Activation {
    Wake,
    Fork,
}

pub struct Repetition {
    pub number: NonZeroU32,
    pub occurred_on: Option<CalendarDate>,
    pub how_it_went: NonEmptyText<4096>,
    pub portal_pull: NonEmptyText<4096>,
    pub lighter: NonEmptyText<4096>,
}

pub struct Drawer<'a> {
    pub kind: Kind,
    pub activation: Activation,
    pub fidelity: Fidelity,
    pub ramp: &'a str,
    pub verify_note: Option<&'a str>,
    pub seed: Option<&'a Repetition>,
    pub allow_empty_cycle: bool,
}

impl Drawer<'_> {
    fn validate(&self) -> Result<(), &'static str> {
        if self.ramp.trim().is_empty() {
            return Err("a drawer needs a ramp");
        }

        match (self.kind, self.seed, self.allow_empty_cycle) {
            (Kind::Pillar, Some(_), _) => return Err("pillars cannot have a seed repetition"),
            (Kind::Cycle, None, false) => return Err("a cycle needs a seed repetition"),
            _ => {}
        }

        if self.kind == Kind::Cycle
            && self.activation == Activation::Wake
            && self.verify_note.unwrap_or_default().trim().is_empty()
        {
            return Err("a wake cycle needs a verification note");
        }

        Ok(())
    }
}

pub enum Write<'a> {
    Add(Drawer<'a>),
    Append(&'a Repetition),
}

pub struct WritePlan<'a> {
    pub owner: &'a CommonsOrRoomKey,
    pub title: &'a str,
    pub source_paths: &'a [&'a str],
    pub operation: Write<'a>,
}

impl WritePlan<'_> {
    pub fn validate(&self) -> Result<(), &'static str> {
        if self.title.trim().is_empty() {
            return Err("a drawer needs a title");
        }
        if self.source_paths.iter().any(|path| path.trim().is_empty()) {
            return Err("empty Anamnesis source path");
        }
        if let Write::Add(drawer) = &self.operation {
            drawer.validate()?;
        }

        Ok(())
    }
}

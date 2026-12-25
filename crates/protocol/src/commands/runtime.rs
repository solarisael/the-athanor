//! Chat, Orihon, Spells, Worker Lifecycle, and Spirit registry commands.

use hearth::machines::{
    orihon::OrihonMode,
    spells::{CastPhase, ModelHonesty},
    spirits::SpiritEvent,
    worker_lifecycle::InstanceEvent,
};
use hearth_ids::{NonEmptyText, RoomKey, Sha256Hex, Slug, UuidLower};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ChatSay {
    pub turn_id: UuidLower,
    pub text: NonEmptyText<32_768>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrihonModeSet {
    pub mode: OrihonMode,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawSpellCastRecord {
    cast_id: UuidLower,
    spell_id: Slug,
    honesty: ModelHonesty,
    phase: CastPhase,
    bounces: i32,
    target_digest: Sha256Hex,
}

/// Validated terminal spell cast record enforcing Bend2 honesty-vs-outcome laws at construction.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "RawSpellCastRecord")]
pub struct SpellCastRecord {
    cast_id: UuidLower,
    spell_id: Slug,
    honesty: ModelHonesty,
    phase: CastPhase,
    bounces: i32,
    target_digest: Sha256Hex,
}

impl SpellCastRecord {
    pub fn new(
        cast_id: UuidLower,
        spell_id: Slug,
        honesty: ModelHonesty,
        phase: CastPhase,
        bounces: i32,
        target_digest: Sha256Hex,
    ) -> Result<Self, &'static str> {
        let honesty_ok = match phase {
            CastPhase::Delivered => honesty == ModelHonesty::Primary,
            CastPhase::Degraded => honesty != ModelHonesty::SilentFallback,
            CastPhase::Refused => true,
            CastPhase::Running | CastPhase::Retrying => false,
        };
        if bounces < 0 || !honesty_ok {
            return Err("spell_cast_record violates Bend2 honesty/terminal-phase/bounces law");
        }
        Ok(Self { cast_id, spell_id, honesty, phase, bounces, target_digest })
    }

    pub const fn cast_id(&self) -> UuidLower { self.cast_id }
    pub fn spell_id(&self) -> &Slug { &self.spell_id }
    pub const fn honesty(&self) -> ModelHonesty { self.honesty }
    pub const fn phase(&self) -> CastPhase { self.phase }
    pub const fn bounces(&self) -> i32 { self.bounces }
    pub fn target_digest(&self) -> &Sha256Hex { &self.target_digest }
}

impl TryFrom<RawSpellCastRecord> for SpellCastRecord {
    type Error = &'static str;
    fn try_from(raw: RawSpellCastRecord) -> Result<Self, Self::Error> {
        Self::new(raw.cast_id, raw.spell_id, raw.honesty, raw.phase, raw.bounces, raw.target_digest)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorkerStep {
    pub instance_id: UuidLower,
    pub event: InstanceEvent,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SpiritStep {
    pub target_room: RoomKey,
    pub event: SpiritEvent,
}

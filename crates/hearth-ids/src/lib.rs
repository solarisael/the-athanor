//! Validated edge primitives shared across every Athanor crate.
//! Pure, zero-I/O, parse-don't-validate types: invalid values cannot be constructed.

mod error;
mod ident;
mod origin;
mod values;

pub use error::DomainError;
pub use ident::{
    CommonsOrRoomKey, LessonTag, OperatorKey, RoomKey, Slug, Specialty, ToolName, WorkStage,
};
pub use origin::{HarnessSession, TurnOrigin};
pub use values::{
    CalendarDate, Elevation, NonEmptyText, PositiveId, Rfc3339Timestamp, Sha256Hex, UnitFraction,
    UuidLower, VisibilityScope,
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn room_key_rejects_reserved_and_malformed() {
        assert!(RoomKey::parse("kintsu").is_ok());
        assert!(RoomKey::parse("tuner-2").is_ok());
        assert!(RoomKey::parse("house").is_err());
        assert!(RoomKey::parse("all").is_err());
        assert!(RoomKey::parse("Kintsu").is_err());
        assert!(RoomKey::parse("a--b").is_err());
        assert!(RoomKey::parse("1room").is_err());
        assert_eq!(
            CommonsOrRoomKey::parse("house").unwrap(),
            CommonsOrRoomKey::Commons
        );
        assert_eq!(CommonsOrRoomKey::parse("kodo").unwrap().as_str(), "kodo");
    }

    #[test]
    fn serde_rejects_invalid_and_subtle_edge_cases() {
        assert!(serde_json::from_str::<RoomKey>("\"../etc\"").is_err());
        for invalid in ["A".repeat(64), "a".repeat(63), "a".repeat(65)] {
            assert!(serde_json::from_value::<Sha256Hex>(invalid.into()).is_err());
        }
        assert!(serde_json::from_str::<CalendarDate>("\"9999-99-99\"").is_err());
        assert!(serde_json::from_str::<CalendarDate>("\"0000-01-01\"").is_err());
        assert!(serde_json::from_str::<Rfc3339Timestamp>("\"0000-01-01T00:00:00Z\"").is_err());
        assert!(serde_json::from_str::<CalendarDate>("\"-2026-1-05\"").is_err());
        assert!(serde_json::from_str::<CalendarDate>("\"2026- 1- 5\"").is_err());
        assert!(serde_json::from_str::<PositiveId>("0").is_err());
        assert!(serde_json::from_str::<PositiveId>("-5").is_err());
        assert!(serde_json::from_str::<UnitFraction>("1.5").is_err());
        assert!(UnitFraction::parse(-0.0).is_err());
        assert!(UnitFraction::parse(f64::NAN).is_err());
        assert!(NonEmptyText::<16>::parse("hello\0world").is_err());
        assert!(NonEmptyText::<16>::parse("\x1b[31mred").is_err());
        assert!(NonEmptyText::<16>::parse("\u{200B}").is_err());
        assert!(NonEmptyText::<32>::parse("line 1\n\tline 2").is_ok());
        assert!(Elevation::parse(-1).is_err());
        assert!(serde_json::from_str::<Elevation>("40000").is_err());
        // Struct variants enforce deny_unknown_fields on Private/Company
        assert!(
            serde_json::from_str::<VisibilityScope>(r#"{"scope":"private","min_elevation":5}"#)
                .is_err()
        );
        assert!(
            serde_json::from_str::<VisibilityScope>(r#"{"scope":"company","junk":1}"#).is_err()
        );
    }

    #[test]
    fn a_tag_tells_apart_sessions_that_started_together() {
        let tag = |session: &str| {
            let origin = TurnOrigin {
                harness: Slug::parse("omp").unwrap(),
                harness_session_id: NonEmptyText::parse(session).unwrap(),
                source_turn_id: None,
                model: None,
                said_at: Some(Rfc3339Timestamp::parse("2026-12-26T10:55:31-03:00").unwrap()),
            };
            origin.tag(origin.time(None))
        };
        // Both IDs start with the same clock value.
        assert_eq!(
            tag("019b5c00-1111-7222-8333-0000bbbb2222"),
            "[via omp · session bbbb2222 · 2026-12-26 13:55Z]"
        );
        assert_eq!(
            tag("019b5c00-1111-7222-8333-0000cccc3333"),
            "[via omp · session cccc3333 · 2026-12-26 13:55Z]"
        );
        assert_eq!(
            tag("a]\n[via"),
            "[via omp · session avia · 2026-12-26 13:55Z]"
        );
        assert_eq!(tag("記憶"), "[via omp · 2026-12-26 13:55Z]");
    }

    #[test]
    fn valid_primitives_round_trip_cleanly() {
        let hex = "a".repeat(64);
        let digest: Sha256Hex = serde_json::from_str(&format!("\"{hex}\"")).unwrap();
        assert_eq!(digest.as_str(), hex);

        let uid: UuidLower =
            serde_json::from_str("\"550e8400-e29b-41d4-a716-446655440000\"").unwrap();
        assert_eq!(uid.to_string(), "550e8400-e29b-41d4-a716-446655440000");

        let dt: Rfc3339Timestamp = serde_json::from_str("\"2026-12-25T14:00:00Z\"").unwrap();
        assert_eq!(String::from(dt), "2026-12-25T14:00:00+00:00");

        let date: CalendarDate = serde_json::from_str("\"2026-12-25\"").unwrap();
        assert_eq!(String::from(date), "2026-12-25");

        let scope: VisibilityScope =
            serde_json::from_str(r#"{"scope":"up","min_elevation":2}"#).unwrap();
        assert_eq!(scope.sql_scope(), "up");
        assert_eq!(scope.min_elevation().map(Elevation::get), Some(2));
        let priv_scope: VisibilityScope = serde_json::from_str(r#"{"scope":"private"}"#).unwrap();
        assert_eq!(priv_scope, VisibilityScope::Private {});
    }
}

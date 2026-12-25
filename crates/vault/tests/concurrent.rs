use hearth_ids::RoomKey;
use std::{sync::Barrier, thread};
use vault::VaultHouse;

#[test]
fn recall_keeps_published_notes_during_remember() -> Result<(), Box<dyn std::error::Error>> {
    let root = tempfile::tempdir()?;
    let house = VaultHouse::open(root.path(), &RoomKey::parse("study")?)?;
    let stable = house.remember("Lantern", "beacon")?;
    let start = Barrier::new(2);

    let last = thread::scope(|scope| {
        let writer = scope.spawn(|| {
            start.wait();
            for _ in 0..64 {
                house.remember("Draft", "sunrise")?;
            }
            house.remember("Published", "sunset")
        });

        start.wait();
        for _ in 0..32 {
            let result = house.recall("beacon", 10)?;
            assert!(result.warnings.is_empty(), "{:?}", result.warnings);
            assert_eq!(result.hits[0].id, stable);
        }
        writer.join().unwrap()
    })?;

    assert_eq!(house.recall("sunset", 1)?.hits[0].id, last);
    Ok(())
}

#[cfg(unix)]
#[test]
fn invalid_filename_warns_without_hiding_valid_notes() -> Result<(), Box<dyn std::error::Error>> {
    use std::{ffi::OsStr, fs, os::unix::ffi::OsStrExt};

    let root = tempfile::tempdir()?;
    let house = VaultHouse::open(root.path(), &RoomKey::parse("study")?)?;
    let note = house.remember("Lantern", "beacon")?;
    let invalid = OsStr::from_bytes(b"bad-\xff.md");
    fs::write(root.path().join("study").join(invalid), "beacon")?;

    let result = house.recall("beacon", 10)?;
    assert_eq!(result.hits.len(), 1);
    assert_eq!(result.hits[0].id, note);
    assert_eq!(result.warnings.len(), 1);
    assert!(result.warnings[0].contains("invalid UTF-8 filename"));
    Ok(())
}

use hearth::machines::worker_lifecycle::{
    INSTANCE_MACHINE, InstanceEvent::*, InstancePhase, SWARM_MACHINE,
};
use hearth_ids::{RoomKey, UuidLower};
use protocol::commands::runtime::WorkerStep;
#[cfg(unix)]
use std::os::unix::fs::{MetadataExt, symlink};
use std::{fs, sync::Barrier, thread};
use vault::{Error, VaultHouse};

type Result = std::result::Result<(), Box<dyn std::error::Error>>;
const ID: &str = "164ea800-997a-4d83-bbd1-12c7b341acf4";

#[test]
fn reopened_room_indexes_only_its_notes_not_worker_records() -> Result {
    let root = tempfile::tempdir()?;
    let study = RoomKey::parse("study")?;
    let first = VaultHouse::open(root.path(), &study)?;
    let other = VaultHouse::open(root.path(), &RoomKey::parse("garden")?)?;
    let note = first.remember("Lantern", "bind_session at dawn")?;
    first.worker_step(&WorkerStep {
        instance_id: UuidLower::parse(ID)?,
        event: BindSession,
    })?;
    other.remember("Hedge", "bind_session at dusk")?;
    drop(first);

    let reopened = VaultHouse::open(root.path(), &study)?;
    let hits = reopened.recall("bind_session", 10)?.hits;
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].id, note);
    assert_eq!(hits[0].title, "Lantern");
    assert!(hits[0].excerpt.contains("dawn"));
    assert_eq!(other.recall("bind_session", 10)?.hits[0].title, "Hedge");

    fs::write(
        root.path().join("study").join(note),
        "# Lantern\n\nSnowfall",
    )?;
    assert_eq!(reopened.recall("snowfall", 1)?.hits[0].title, "Lantern");
    assert!(reopened.recall("dawn", 1)?.hits.is_empty());

    Ok(())
}

#[test]
#[cfg(unix)]
fn titles_and_directory_swaps_cannot_redirect_writes() -> Result {
    let root = tempfile::tempdir()?;
    let study = RoomKey::parse("study")?;
    let house = VaultHouse::open(root.path(), &study)?;
    let room = root.path().join("study");
    let original = root.path().join("original");
    let outside = tempfile::tempdir()?;

    for title in ["../escape", "..\\escape", "/escape", "bad\n# title"] {
        assert!(matches!(
            house.remember(title, "body"),
            Err(Error::InvalidNote)
        ));
    }
    assert!(VaultHouse::open(&room.join(".."), &study).is_err());
    assert_eq!(fs::read_dir(&room)?.count(), 0);

    fs::rename(&room, &original)?;
    symlink(outside.path(), &room)?;
    assert!(VaultHouse::open(root.path(), &study).is_err());
    let id = house.remember("Lantern", "beacon")?;
    assert_eq!(
        fs::read_to_string(original.join(id))?,
        "# Lantern\n\nbeacon"
    );
    assert_eq!(house.recall("beacon", 1)?.hits[0].title, "Lantern");

    symlink(outside.path(), original.join(".internal"))?;
    let bind = WorkerStep {
        instance_id: UuidLower::parse(ID)?,
        event: BindSession,
    };
    assert!(matches!(house.worker_step(&bind), Err(Error::Io(_))));
    assert_eq!(fs::read_dir(outside.path())?.count(), 0);

    Ok(())
}

#[test]
fn replay_refuses_illegal_moves_and_only_retirement_compacts() -> Result {
    let root = tempfile::tempdir()?;
    let study = RoomKey::parse("study")?;
    let instance_id = UuidLower::parse(ID)?;
    let journal = root.path().join(format!("study/.internal/{ID}.jsonl"));
    let advance = |event| {
        VaultHouse::open(root.path(), &study)?.worker_step(&WorkerStep { instance_id, event })
    };

    assert!(matches!(advance(Retire), Err(Error::UnknownWorker)));
    advance(BindSession)?;
    let bound = fs::read(&journal)?;
    #[cfg(unix)]
    let inode = fs::metadata(&journal)?.ino();
    assert!(matches!(advance(Settle), Err(Error::Instance(_))));
    assert_eq!(fs::read(&journal)?, bound);

    advance(BeginWork)?;
    advance(RequestHandoff)?;
    assert_eq!(advance(Settle)?.0, InstancePhase::Settled);
    let settled = fs::read_to_string(&journal)?;
    #[cfg(unix)]
    assert_eq!(fs::metadata(&journal)?.ino(), inode);
    assert!(settled.as_bytes().starts_with(&bound));
    assert_eq!(settled.lines().count(), 4);

    let (phase, changes) = advance(Retire)?;
    assert_eq!(phase, InstancePhase::Retired);
    assert_eq!(changes.len(), 2);
    assert_eq!(changes[0].machine, INSTANCE_MACHINE);
    assert_eq!(changes[1].machine, SWARM_MACHINE);
    assert_eq!(changes[1].subject_id, ID);
    #[cfg(unix)]
    assert_ne!(fs::metadata(&journal)?.ino(), inode);
    assert_eq!(fs::read_to_string(&journal)?.lines().count(), 1);
    assert!(matches!(advance(BindSession), Err(Error::Disposed)));

    Ok(())
}

#[test]
fn disposal_requires_a_single_tombstone_or_a_retired_history_and_no_tail() -> Result {
    let root = tempfile::tempdir()?;
    let house = VaultHouse::open(root.path(), &RoomKey::parse("study")?)?;
    let path = root.path().join(format!("study/.internal/{ID}.jsonl"));
    let instance_id = UuidLower::parse(ID)?;
    let advance = |event| house.worker_step(&WorkerStep { instance_id, event });

    advance(BindSession)?;
    let bound = fs::read_to_string(&path)?;
    advance(Retire)?;
    let tombstone = fs::read_to_string(&path)?;

    for damaged in [
        format!("{bound}{tombstone}"),
        format!("{tombstone}{{garbage\n"),
        format!("{tombstone}{bound}"),
        format!("{tombstone}{tombstone}"),
    ] {
        fs::write(&path, &damaged)?;
        assert!(matches!(advance(BindSession), Err(Error::InvalidJournal)));
        assert_eq!(fs::read_to_string(&path)?, damaged);
    }

    let retired = bound.replace("\"bind_session\"", "\"retire\"");
    fs::write(&path, format!("{bound}{retired}{tombstone}"))?;
    assert!(matches!(advance(BindSession), Err(Error::Disposed)));

    Ok(())
}

#[test]
fn damaged_or_foreign_journals_never_become_an_empty_swarm() -> Result {
    let root = tempfile::tempdir()?;
    let study = VaultHouse::open(root.path(), &RoomKey::parse("study")?)?;
    let garden = VaultHouse::open(root.path(), &RoomKey::parse("garden")?)?;
    let path = root.path().join(format!("study/.internal/{ID}.jsonl"));
    let bind = WorkerStep {
        instance_id: UuidLower::parse(ID)?,
        event: BindSession,
    };
    let begin = WorkerStep {
        event: BeginWork,
        ..bind
    };
    study.worker_step(&bind)?;

    // The journal belongs to this room and can advance as soon as the alias is gone.
    let bound = fs::read(&path)?;
    let alias = root.path().join("alias.jsonl");
    fs::hard_link(&path, &alias)?;
    assert!(matches!(
        study.worker_step(&begin),
        Err(Error::InvalidJournal)
    ));
    assert_eq!(fs::read(&path)?, bound);
    assert_eq!(fs::read(&alias)?, bound);
    fs::remove_file(&alias)?;
    assert_eq!(study.worker_step(&begin)?.0, InstancePhase::Working);

    garden.worker_step(&bind)?;
    let foreign = root.path().join(format!("garden/.internal/{ID}.jsonl"));
    fs::copy(&foreign, &path)?;
    assert!(matches!(
        study.worker_step(&begin),
        Err(Error::InvalidJournal)
    ));
    fs::write(&path, "{\"event\":")?;
    assert!(matches!(
        study.worker_step(&bind),
        Err(Error::InvalidJournal)
    ));
    assert_eq!(fs::read_to_string(&path)?, "{\"event\":");

    fs::write(&path, "{\"event\":\n")?;
    assert!(matches!(
        study.worker_step(&bind),
        Err(Error::JournalJson(_))
    ));
    assert_eq!(fs::read_to_string(&path)?, "{\"event\":\n");

    fs::remove_file(&path)?;
    #[cfg(unix)]
    {
        symlink(&foreign, &path)?;
        assert!(matches!(study.worker_step(&begin), Err(Error::Io(_))));
        fs::remove_file(&path)?;
    }

    assert_eq!(garden.worker_step(&begin)?.0, InstancePhase::Working);

    Ok(())
}

#[test]
fn independent_handles_cannot_both_begin_work() -> Result {
    let root = tempfile::tempdir()?;
    let room = RoomKey::parse("study")?;
    let first = VaultHouse::open(root.path(), &room)?;
    let second = VaultHouse::open(root.path(), &room)?;
    let instance_id = UuidLower::parse(ID)?;
    first.worker_step(&WorkerStep {
        instance_id,
        event: BindSession,
    })?;
    let start = Barrier::new(2);
    let begin = |house: &VaultHouse| {
        start.wait();
        house.worker_step(&WorkerStep {
            instance_id,
            event: BeginWork,
        })
    };

    let (left, right) = thread::scope(|scope| {
        let left = scope.spawn(|| begin(&first));
        let right = begin(&second);
        (left.join(), right)
    });
    let left = left.map_err(|_| "worker panicked")?;
    assert!(matches!(
        (left, right),
        (Ok(_), Err(Error::Instance(_))) | (Err(Error::Instance(_)), Ok(_))
    ));
    let retired = second.worker_step(&WorkerStep {
        instance_id,
        event: BudgetExhausted,
    })?;
    assert_eq!(retired.0, InstancePhase::Retired);
    assert!(matches!(
        first.worker_step(&WorkerStep {
            instance_id,
            event: Settle
        }),
        Err(Error::Disposed)
    ));

    Ok(())
}

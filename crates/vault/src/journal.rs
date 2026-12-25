//! One append-only journal per single-worker swarm. A room lock survives replacement
//! of the journal by its tombstone and serializes independent opens.

use crate::{
    Error, Publish,
    directory::{self, Directory},
};
use hearth::machines::{
    Transition,
    worker_lifecycle::{
        InstanceEvent, InstancePhase, SwarmEvent, SwarmState, step_instance, step_swarm,
    },
};
use hearth_ids::{RoomKey, UuidLower};
use protocol::commands::runtime::WorkerStep;
use serde::{Deserialize, Serialize};
use std::{
    fs::File,
    io::{self, Read, Write},
};

// The acyclic lifecycle has at most five events, each with a bounded room and UUID.
const MAX_JOURNAL_BYTES: u64 = 4096;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Entry {
    room: RoomKey,
    instance_id: UuidLower,
    event: Event,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Event {
    Instance(InstanceEvent),
    Swarm(SwarmEvent),
}

pub(super) fn advance(
    directory: &Directory,
    room: &RoomKey,
    step: &WorkerStep,
) -> Result<(InstancePhase, Vec<Transition>), Error> {
    let journals = directory::lock_journals(directory)?;
    let id = step.instance_id;
    let name = format!("{id}.jsonl");
    let file = directory::journal(&journals, &name)?;
    let from = match &file {
        Some(file) => replay(file, room, id)?,
        None if step.event == InstanceEvent::BindSession => InstancePhase::Reserved,
        None => return Err(Error::UnknownWorker),
    };
    let (phase, change) = step_instance(id, from, step.event)?;
    let mut changes = vec![change];

    if phase == InstancePhase::Retired {
        drop(file);
        let event = SwarmEvent::Dispose;
        let (_, disposal) = step_swarm(id, SwarmState::Open, event)?;
        changes.push(disposal);
        let tombstone = line(room, id, Event::Swarm(event))?;
        directory::publish(
            &journals,
            &name,
            format_args!("{tombstone}"),
            Publish::Replace,
        )?;
    } else {
        let record = line(room, id, Event::Instance(step.event))?;
        append(&journals, &name, file, &record)?;
    }

    Ok((phase, changes))
}

fn replay(file: &File, room: &RoomKey, id: UuidLower) -> Result<InstancePhase, Error> {
    let mut records = String::new();
    let size = file
        .take(MAX_JOURNAL_BYTES + 1)
        .read_to_string(&mut records)?;

    if size as u64 > MAX_JOURNAL_BYTES || !records.ends_with('\n') {
        return Err(Error::InvalidJournal);
    }

    let mut phase = InstancePhase::Reserved;
    let mut lines = records.lines().enumerate();
    while let Some((index, line)) = lines.next() {
        let entry: Entry = serde_json::from_str(line)?;

        if entry.room != *room || entry.instance_id != id {
            return Err(Error::InvalidJournal);
        }

        match entry.event {
            Event::Instance(event) => phase = step_instance(id, phase, event)?.0,
            Event::Swarm(event) => {
                // Compaction removes the entire history. Otherwise L8 requires retirement.
                if index != 0 && phase != InstancePhase::Retired {
                    return Err(Error::InvalidJournal);
                }
                if lines.next().is_some() {
                    return Err(Error::InvalidJournal);
                }

                step_swarm(id, SwarmState::Open, event)?;
                return Err(Error::Disposed);
            }
        }
    }

    Ok(phase)
}

fn line(room: &RoomKey, instance_id: UuidLower, event: Event) -> Result<String, Error> {
    let mut line = serde_json::to_string(&Entry {
        room: room.clone(),
        instance_id,
        event,
    })?;
    line.push('\n');

    Ok(line)
}

fn append(journals: &Directory, name: &str, file: Option<File>, record: &str) -> io::Result<()> {
    match file {
        Some(mut file) => {
            file.write_all(record.as_bytes())?;
            file.sync_all()
        }
        None => directory::publish(journals, name, format_args!("{record}"), Publish::New),
    }
}

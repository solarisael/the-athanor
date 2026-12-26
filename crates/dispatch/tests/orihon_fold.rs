//! Orihon recording, folding and recall through the real House doors, on both archive backends.
use anyhow::{Context, Result, bail};
use dispatch::{HouseBackend, PgHouse, RoomIdentity, VaultHouse};
use hearth::machines::orihon::{OrihonMode as Mode, OrihonViewMode};
use hearth_ids::{OperatorKey, RoomKey, Sha256Hex, Slug};
use protocol::{
    ClientEnvelope, Failure, FailureClass, ServerResponse,
    commands::research::{OrihonEntry, OrihonSpan, Reply},
};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use sqlx::PgPool;
use std::collections::BTreeMap;
use tempfile::TempDir;
use uuid::Uuid;

const SECRET: &str = "hunter2";
const MASK: &str = "[REDACTED]";
const SUMMARY_CAP: usize = 512;
const TAIL: u64 = 4;
// Twelve capped summaries stay below BUDGET, so folding starts uncompacted. Any cut up to 60
// folds into four nodes, so TARGET is always reachable and still leaves several summaries.
const BUDGET: usize = 6_400;
const TARGET: usize = 2_304;
const ROOMY: usize = 65_536;

enum House {
    Vault(TempDir),
    Postgres(PgPool),
}

struct Room {
    key: RoomKey,
    backend: HouseBackend,
}

#[derive(Debug, PartialEq)]
struct Frontier {
    cut: u64,
    prefix: String,
    spans: Vec<OrihonSpan>,
    transitions: u32,
}

impl House {
    fn vault() -> Result<Self> {
        Ok(Self::Vault(tempfile::tempdir()?))
    }

    async fn postgres(pool: PgPool) -> Result<Self> {
        sqlx::raw_sql(include_str!("../../../substrate/schema_v1.sql"))
            .execute(&pool)
            .await?;
        akasha::install(&pool).await?;
        insula::install(&pool).await?;
        lessons::install(&pool).await?;
        orihon::install(&pool).await?;
        sqlx::raw_sql(
            "INSERT INTO operators(operator_key,display_name) VALUES ('reader','Reader');
             INSERT INTO spirits(room,operator_key,spirit_name)
             VALUES ('north','reader','North'),('south','reader','South')",
        )
        .execute(&pool)
        .await?;
        Ok(Self::Postgres(pool))
    }

    /// Each handle starts cold, as after a Host restart.
    fn open(&self, room: &str) -> Result<Room> {
        let key = RoomKey::parse(room)?;
        let mut identity = RoomIdentity {
            room: key.clone(),
            operator: None,
        };
        let backend = match self {
            Self::Vault(root) => HouseBackend::Vault(VaultHouse::open(root.path(), identity)?),
            Self::Postgres(pool) => {
                identity.operator = Some(OperatorKey::parse("reader")?);
                HouseBackend::Postgres(PgHouse::new(
                    pool.clone(),
                    identity,
                    Slug::parse("library")?,
                    [5; 32],
                ))
            }
        };
        Ok(Room { key, backend })
    }
}

impl Room {
    async fn send(&self, command: Value) -> Result<Result<ServerResponse, Failure>> {
        let frame: ClientEnvelope = serde_json::from_value(json!({
            "meta": {"room": self.key, "request_id": Uuid::new_v4()},
            "command": command,
        }))?;
        let answer = self.backend.execute(&frame).await;

        // Every answer in this file passes here, so no door can leak the credential unnoticed.
        let wire = serde_json::to_string(&answer)?;
        assert!(!wire.contains(SECRET), "credential left the House: {wire}");
        Ok(answer)
    }

    async fn ask(&self, mut command: Value) -> Result<Reply> {
        command["type"] = json!("research");
        match self.send(command).await?? {
            ServerResponse::Research(reply) => Ok(reply),
            other => bail!("unexpected response {other:?}"),
        }
    }

    async fn refusal(&self, mut command: Value) -> Result<Failure> {
        command["type"] = json!("research");
        match self.send(command).await? {
            Err(failure) => Ok(failure),
            Ok(reply) => bail!("expected a refusal, got {reply:?}"),
        }
    }

    async fn mode(&self) -> Result<Mode> {
        let Reply::OrihonStatus { mode, .. } = self.ask(json!({"action":"orihon_status"})).await?
        else {
            bail!("missing Orihon status");
        };
        Ok(mode)
    }

    async fn set(&self, mode: Mode) -> Result<()> {
        let answer = self
            .send(json!({"type":"orihon_mode_set","mode":mode}))
            .await??;
        assert_eq!(answer, ServerResponse::OrihonModeSet { mode });
        assert_eq!(self.mode().await?, mode);
        Ok(())
    }

    async fn read(&self, mut bounds: Value) -> Result<Vec<OrihonEntry>> {
        bounds["action"] = json!("orihon_read");
        let Reply::OrihonRead { entries, .. } = self.ask(bounds).await? else {
            bail!("missing Orihon page");
        };
        undated(entries)
    }

    async fn units(&self) -> Result<Vec<OrihonEntry>> {
        self.read(json!({"mode":"range","start":0,"limit":64}))
            .await
    }

    async fn search(&self, query: &str, limit: u16) -> Result<Vec<(u64, String)>> {
        self.read(json!({"mode":"search","query":query,"limit":limit}))
            .await?
            .into_iter()
            .map(|entry| match entry {
                OrihonEntry::Unit { seq, text, .. } => Ok((seq, text)),
                fold => bail!("search returned a fold: {fold:?}"),
            })
            .collect()
    }

    async fn prepare(&self, query: &str, max_bytes: u16) -> Result<String> {
        let command = json!({"type":"prepare_context","query":query,"max_bytes":max_bytes});
        let ServerResponse::ContextPrepared { text } = self.send(command).await?? else {
            bail!("missing context");
        };
        Ok(text)
    }

    /// The query is echoed above the notes, so only text below the heading counts as recalled.
    async fn notes(&self, query: &str) -> Result<String> {
        let text = self.prepare(query, 4096).await?;
        let (_, notes) = text
            .split_once("## Past conversation notes")
            .with_context(|| format!("no past notes in {text}"))?;
        Ok(notes.to_owned())
    }

    /// Any view covers the archive once: contiguous folds up to `cut`, then every original.
    async fn frontier(&self, units: &[String], budget: usize, target: usize) -> Result<Frontier> {
        let Reply::OrihonFoldView {
            view_mode,
            end,
            cut,
            prefix,
            tail,
            folded_spans: spans,
            transitions,
        } = self.ask(fold_view(budget, target)).await?
        else {
            bail!("missing fold view");
        };
        assert_eq!(view_mode, OrihonViewMode::Growing);
        assert_eq!(end, units.len() as u64);
        assert_eq!(undated(tail)?, originals(units, usize::try_from(cut)?));
        let raw = end - cut;
        assert!(raw <= 2 * TAIL, "{raw} raw turns outgrew two strides");
        assert!(cut == 0 || raw >= TAIL, "only {raw} raw turns remain");

        let mut next = 0;
        for span in &spans {
            let last = next + (1 << span.level) - 1;
            assert_eq!(
                (span.first, span.last),
                (next, last),
                "gap or overlap in {spans:?}"
            );
            next = span.last + 1;
        }
        assert_eq!(next, cut, "folds stop short of the cut: {spans:?}");
        assert!(prefix.len() <= budget);

        Ok(Frontier {
            cut,
            prefix,
            spans,
            transitions,
        })
    }

    /// True when the whole frontier outgrew the budget and had to be merged.
    async fn compacted(&self, units: &[String], now: &Frontier) -> Result<bool> {
        let whole = self.frontier(units, ROOMY, ROOMY).await?;
        assert_eq!((whole.cut, whole.transitions), (now.cut, 0));
        if whole.prefix.len() <= BUDGET {
            assert_eq!(*now, whole, "folded before the budget required it");
            return Ok(false);
        }
        assert_eq!(now.transitions, 2, "expected growing, compacting, growing");
        assert!(now.prefix.len() <= TARGET, "{} bytes", now.prefix.len());
        Ok(true)
    }

    /// The stored summary of exactly one fold.
    async fn summary(&self, level: u8, first: u64) -> Result<String> {
        let end = first + (1 << level);
        let page = self
            .read(json!({"mode":"view","start":first,"end":end}))
            .await?;
        match page.as_slice() {
            [
                OrihonEntry::Fold {
                    level: found, text, ..
                },
            ] if *found == level => {
                check_summary(text);
                Ok(text.clone())
            }
            other => bail!("no single level {level} fold at {first}: {other:?}"),
        }
    }

    /// Open folds through the door until only original units remain.
    async fn unfold(&self, folds: &[(u8, u64)]) -> Result<Vec<OrihonEntry>> {
        let mut pending: Vec<_> = folds.iter().rev().copied().collect();
        let mut units = Vec::new();
        while let Some((level, first)) = pending.pop() {
            let children = self
                .read(json!({"mode":"unfold","level":level,"first":first}))
                .await
                .with_context(|| format!("level {level} fold at {first}"))?;
            for child in children.into_iter().rev() {
                match child {
                    OrihonEntry::Fold {
                        level: below,
                        first,
                        text,
                        ..
                    } => {
                        assert_eq!(below + 1, level);
                        check_summary(&text);
                        pending.push((below, first));
                    }
                    unit => units.push(unit),
                }
            }
        }
        Ok(units)
    }
}

fn check_summary(text: &str) {
    assert!(
        (1..=SUMMARY_CAP).contains(&text.len()),
        "{}-byte summary: {text:?}",
        text.len()
    );
}

fn record(text: &str) -> Value {
    json!({"action":"orihon_record","text":text})
}

fn fold_view(budget: usize, target: usize) -> Value {
    json!({
        "action":"orihon_fold_view",
        "budget_bytes":budget,
        "target_bytes":target,
        "tail_units":TAIL,
    })
}

/// Only turns 3 and 40 mention a lantern, and only turn 3 a heliotrope one.
fn turn(seq: u64, credential: &str) -> String {
    let topic = match seq {
        3 => "We hang the heliotrope lantern on the brass hook.",
        40 => "We move the lantern to the pantry shelf.",
        _ => "We keep the harbor survey in order.",
    };
    format!(
        "User: {topic} This is note {seq} of the season.\n\
         Assistant: Decision {seq}: berth {seq} stays open until the gauge reads {seq} fathoms and the pilot signs the page.\n\
         crates/harbor/src/berth_{seq}.rs records the gauge, the pilot and the hour of every arrival on quay {seq}.\n\
         DB_PASSWORD={credential}\n\
         Next: ask the pilot if berth {seq} needs a deeper mooring before the spring tide, then write answer {seq} down."
    )
}

/// Every original says when it was stored. The time itself differs in each run.
fn undated(mut entries: Vec<OrihonEntry>) -> Result<Vec<OrihonEntry>> {
    for entry in &mut entries {
        if let OrihonEntry::Unit { recorded_at, .. } = entry {
            recorded_at.take().context("undated original")?;
        }
    }
    Ok(entries)
}

fn originals(units: &[String], from: usize) -> Vec<OrihonEntry> {
    let unit = |(seq, text): (usize, &String)| OrihonEntry::Unit {
        seq: seq as u64,
        text: text.clone(),
        origin: None,
        recorded_at: None,
    };
    units.iter().enumerate().skip(from).map(unit).collect()
}

/// The receipt digests what was stored, never the raw credential.
fn receipt(seq: u64, stored: &str, folded_nodes: u32) -> Result<Reply> {
    Ok(Reply::OrihonRecord {
        seq,
        digest: Sha256Hex::parse(format!("{:x}", Sha256::digest(stored)))?,
        folded_nodes,
        replayed: false,
    })
}

/// Complete folds over `units` originals: one per unit, one per pair, one per four...
fn nodes(units: u64) -> u32 {
    (0..u64::BITS).map(|level| (units >> level) as u32).sum()
}

/// The widest complete folds over `units` originals. Opening them visits every fold.
fn cover(units: u64) -> Vec<(u8, u64)> {
    let mut first = 0;
    let mut folds = Vec::new();
    for level in (0..16).rev().filter(|level| (units >> level) & 1 == 1) {
        folds.push((level, first));
        first += 1 << level;
    }
    folds
}

async fn sixty_turns(house: House) -> Result<()> {
    let stored: Vec<String> = (0..60).map(|seq| turn(seq, MASK)).collect();
    let mut north = house.open("north")?;
    let south = house.open("south")?;

    assert_eq!(north.mode().await?, Mode::Off);
    let refused = north.refusal(record(&turn(0, SECRET))).await?;
    assert_eq!(refused.code(), "orihon_off");
    let unfolded = north.refusal(fold_view(BUDGET, TARGET)).await?;
    assert_eq!(unfolded.code(), "orihon_not_in_fold_mode");
    assert_eq!(north.units().await?, []);
    let empty = north.prepare("heliotrope lantern", 512).await?;
    assert!(empty.contains("room north"), "{empty}");

    north.set(Mode::Log).await?;
    assert_eq!(south.mode().await?, Mode::Off);
    for seq in 0..15 {
        let reply = north.ask(record(&turn(seq, SECRET))).await?;
        assert_eq!(reply, receipt(seq, &stored[seq as usize], 0)?);
    }
    south.set(Mode::Log).await?;
    let foreign = "We keep the cobalt sextant in the cedar chest.";
    let reply = south.ask(record(foreign)).await?;
    assert_eq!(reply, receipt(0, foreign, 0)?);

    north = house.open("north")?;
    assert_eq!(north.mode().await?, Mode::Log);
    assert_eq!(north.units().await?, originals(&stored[..15], 0));
    let early = north.refusal(fold_view(BUDGET, TARGET)).await?;
    assert_eq!(early.class(), FailureClass::PreconditionFailed);
    assert_eq!(early.code(), "orihon_not_in_fold_mode");
    let leaf = json!({"action":"orihon_read","mode":"unfold","level":0,"first":0});
    assert_eq!(north.refusal(leaf).await?.code(), "fold_absent");

    // Nothing but the switch itself runs before the backlog must open.
    north.set(Mode::Fold).await?;
    let backlog = north.unfold(&cover(15)).await?;
    assert_eq!(backlog, originals(&stored[..15], 0));
    let inverted = north.refusal(fold_view(TARGET, TARGET + 1)).await?;
    assert_eq!(inverted.code(), "invalid_fold_budget");

    let last = forty_five_folds(&house, north, &stored).await?;
    north = house.open("north")?;
    unfold_frontier(&north, &stored, &last).await?;
    early_turns_stay_in_their_room(&north, &south).await?;

    north.set(Mode::Off).await?;
    let late = north.refusal(record("One turn too many.")).await?;
    assert_eq!(late.code(), "orihon_off");
    assert_eq!(north.units().await?, originals(&stored, 0));
    Ok(())
}

/// The cached prefix may change only when the cut moves, one whole stride at a time.
async fn forty_five_folds(house: &House, mut north: Room, stored: &[String]) -> Result<Frontier> {
    let mut last = north.frontier(&stored[..15], BUDGET, TARGET).await?;
    let mut held = BTreeMap::from([(last.cut, 1)]);
    let (mut grown, mut compacted) = (0, 0);

    for seq in 15..60 {
        // Reopen inside a stride: the prefix must not depend on a warm handle.
        if seq == 37 {
            north = house.open("north")?;
            assert_eq!(north.mode().await?, Mode::Fold);
        }
        let reply = north.ask(record(&turn(seq, SECRET))).await?;
        let built = nodes(seq + 1) - nodes(seq);
        assert_eq!(reply, receipt(seq, &stored[seq as usize], built)?);

        let units = &stored[..=seq as usize];
        let now = north.frontier(units, BUDGET, TARGET).await?;
        *held.entry(now.cut).or_insert(0) += 1;
        if now.cut == last.cut {
            assert_eq!(now, last, "turn {seq} disturbed the cached prefix");
            continue;
        }
        assert_eq!(now.cut, last.cut + TAIL, "turn {seq}");
        if north.compacted(units, &now).await? {
            compacted += 1;
        } else {
            grown += 1;
            assert!(
                now.prefix.starts_with(&last.prefix),
                "turn {seq} rewrote folds below the budget"
            );
        }
        last = now;
    }

    assert!(
        grown > 0 && compacted > 0,
        "the run must cross the budget: {grown} grown, {compacted} compacted"
    );
    let strides: Vec<u64> = held.into_values().collect();
    let whole = &strides[1..strides.len() - 1];
    assert!(whole.iter().all(|turns| *turns == TAIL), "{strides:?}");
    Ok(last)
}

async fn unfold_frontier(north: &Room, stored: &[String], view: &Frontier) -> Result<()> {
    assert!(view.spans.len() > 1, "{:?}", view.spans);
    assert!(view.spans.iter().any(|span| span.level > 0));

    // The spans must describe the prefix, or unfolding would open something else.
    let mut rest = view.prefix.as_str();
    for span in &view.spans {
        let summary = north.summary(span.level, span.first).await?;
        let (gap, after) = rest
            .split_once(summary.as_str())
            .with_context(|| format!("{span:?} is missing from the prefix"))?;
        assert_eq!(gap.trim(), "", "text outside every fold before {span:?}");
        rest = after;
    }
    assert_eq!(rest.trim(), "", "text after the last fold");

    let folds: Vec<_> = view.spans.iter().map(|s| (s.level, s.first)).collect();
    let folded = &stored[..usize::try_from(view.cut)?];
    assert_eq!(north.unfold(&folds).await?, originals(folded, 0));
    Ok(())
}

async fn early_turns_stay_in_their_room(north: &Room, south: &Room) -> Result<()> {
    for (query, limit, expected) in [
        // Both terms outrank one term in a much later turn. Equal matches go newest first.
        ("Heliotrope LANTERN", 5, vec![3, 40]),
        ("lantern", 5, vec![40, 3]),
        ("lantern", 1, vec![40]),
        ("cobalt sextant", 5, vec![]),
        ("the and of", 5, vec![]),
        ("%", 5, vec![]),
    ] {
        let hits = north.search(query, limit).await?;
        let found: Vec<u64> = hits.iter().map(|(seq, _)| *seq).collect();
        assert_eq!(found, expected, "{query}: {hits:?}");
    }
    let (_, excerpt) = north.search("heliotrope", 1).await?.remove(0);
    assert!(excerpt.contains("brass hook"), "{excerpt}");
    assert_eq!(south.search("heliotrope lantern", 5).await?, []);
    assert_eq!(south.search("cobalt sextant", 5).await?.len(), 1);

    let lantern = "Where did we hang the heliotrope lantern?";
    let sextant = "Where do we keep the cobalt sextant?";
    assert!(north.notes(lantern).await?.contains("brass hook"));
    assert!(south.notes(sextant).await?.contains("cedar chest"));
    assert!(!south.prepare(lantern, 4096).await?.contains("brass hook"));
    assert!(!north.prepare(sextant, 4096).await?.contains("cedar chest"));
    for bound in [1, 64, 300, 1_000] {
        let text = north.prepare(lantern, bound).await?;
        assert!(text.len() <= usize::from(bound), "{bound}: {text}");
    }
    Ok(())
}

#[tokio::test]
async fn vault_keeps_sixty_turns_through_off_log_and_fold() -> Result<()> {
    sixty_turns(House::vault()?).await
}

#[sqlx::test(migrations = false)]
async fn postgres_keeps_sixty_turns_through_off_log_and_fold(pool: PgPool) -> Result<()> {
    sixty_turns(House::postgres(pool).await?).await
}

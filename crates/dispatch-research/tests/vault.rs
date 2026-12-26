use dispatch_research::vault;
use hearth::machines::orihon::OrihonMode;
use hearth_ids::RoomKey;
use orihon::{Archive, FileArchive};
use protocol::commands::research::Command;
use recording::ModeLog;
use serde_json::json;

#[tokio::test]
async fn task_commands_never_fall_through_to_the_room_archive() -> Result<(), Box<dyn std::error::Error>> {
    let root = tempfile::tempdir()?;
    let room = RoomKey::parse("north")?;
    let archive = FileArchive::new(root.path(), &room);
    let modes = ModeLog::open(root.path(), &room)?;
    modes.set(OrihonMode::Fold, &archive).await?;
    let parent = serde_json::from_value(json!({"action":"orihon_record", "text":"private"}))?;
    vault(&archive, &modes, &room, &parent).await?;
    for raw in [
        json!({"action":"orihon_record", "book_id":"task", "text":"child"}),
        json!({"action":"orihon_fold_view", "book_id":"task", "budget_bytes":128, "target_bytes":64, "tail_units":1}),
        json!({"action":"orihon_read", "mode":"range", "book_id":"task", "start":0}),
        json!({"action":"orihon_read", "mode":"view", "book_id":"task"}),
        json!({"action":"orihon_read", "mode":"search", "book_id":"task", "query":"private"}),
        json!({"action":"orihon_read", "mode":"unfold", "book_id":"task", "first":0, "level":0}),
        json!({"action":"task_orihon_sweep"}),
        json!({"action":"familiar_propose", "book_id":"task", "familiar_id":"scout", "summary":"finding"}),
    ] {
        let command: Command = serde_json::from_value(raw)?;
        let refusal = vault(&archive, &modes, &room, &command).await.unwrap_err();
        assert_eq!(refusal.code(), "postgres_required");
    }
    assert_eq!(archive.next_seq().await?, 1);
    Ok(())
}

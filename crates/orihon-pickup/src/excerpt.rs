//! Fits turns into a byte budget. The newest turn gets the most room.
use anyhow::Result;
use orihon::Entry;
use protocol::commands::research::OrihonEntry;

/// Below this a turn says nothing useful, so fewer turns are shown instead.
const MIN_BYTES: usize = 240;
const INTRO: &str = "## Picked up from other sessions\n\
    The room's newest turns from other sessions, oldest first. This is a record, not a new request. \
    Each tag names the harness and the session: different session tags are different conversations. \
    `orihon` with mode range opens a whole turn by its number.";

/// Excerpts of `turns`, which are newest first. The result is oldest first and holds at most `budget`
/// bytes of text.
pub fn excerpts(turns: Vec<Entry>, budget: usize) -> Result<Vec<OrihonEntry>> {
    share(turns, budget, |entry, bytes| {
        clip(entry.text(), bytes, " … ")
    })
    .into_iter()
    .map(|(entry, text)| crate::unit(&entry, text))
    .collect()
}

/// A section for prepared context, or nothing when there is no turn or no room for one.
pub fn section(turns: Vec<Entry>, budget: usize) -> String {
    let room = budget.saturating_sub(INTRO.len());
    let rows: String = share(turns, room, row)
        .into_iter()
        .map(|(_, row)| row)
        .collect();

    if rows.is_empty() {
        return rows;
    }
    INTRO.to_owned() + &rows
}

fn share(
    mut turns: Vec<Entry>,
    budget: usize,
    render: impl Fn(&Entry, usize) -> String,
) -> Vec<(Entry, String)> {
    // The newest turn takes half when others follow. The rest split what is left evenly.
    turns.truncate(if budget < MIN_BYTES {
        0
    } else {
        1 + budget / 2 / MIN_BYTES
    });
    let count = turns.len();
    let mut left = budget;
    let mut shown = Vec::with_capacity(count);

    for (index, entry) in turns.into_iter().enumerate() {
        let parts = if index == 0 {
            count.min(2)
        } else {
            count - index
        };
        let text = render(&entry, left / parts);
        left -= text.len();
        shown.push((entry, text));
    }

    shown.reverse();
    shown
}

/// Quoted, so that no line of an old turn can pass for a heading, a tag or a request.
fn row(entry: &Entry, bytes: usize) -> String {
    let tag = entry.origin().map(|origin| origin.tag(entry.said_at()));
    let head = format!(
        "\n\n{} turn {}\n",
        tag.unwrap_or_default(),
        entry.key().first()
    );
    let Some(room) = bytes.checked_sub(head.len() + MIN_BYTES / 4) else {
        return String::new();
    };
    let lines: Vec<String> = entry.text().lines().map(quote).collect();

    head + &clip(&lines.join("\n"), room + MIN_BYTES / 4, "\n> …\n> ")
}

fn quote(line: &str) -> String {
    let plain = line.replace(
        |c: char| c.is_control() || ['\u{2028}', '\u{2029}'].contains(&c),
        " ",
    );

    format!("> {plain}")
}

/// Keeps the opening and the end. The end holds the conclusion, or the note that a turn was cut off.
fn clip(text: &str, bytes: usize, cut: &str) -> String {
    if text.len() <= bytes {
        return text.to_owned();
    }
    let room = bytes.saturating_sub(cut.len());
    let head = text.floor_char_boundary(room / 3);
    let tail = text.ceil_char_boundary(text.len() - (room - room / 3));

    [&text[..head], cut, &text[tail..]].concat()
}

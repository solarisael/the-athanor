//! A profile describes a single turn. None for requested mode means Auto.
use alloc::vec::Vec;
use hearth_ids::UnitFraction;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Conversation,
    Work,
    Mixed,
    Quiet,
}

impl Mode {
    pub(crate) fn parse(tag: &str) -> Result<Self, &'static str> {
        const TAGS: [(&str, Mode); 4] = [
            ("conversation", Mode::Conversation),
            ("work", Mode::Work),
            ("mixed", Mode::Mixed),
            ("quiet", Mode::Quiet),
        ];
        TAGS.iter()
            .find(|(name, _)| *name == tag)
            .map(|(_, mode)| *mode)
            .ok_or("unknown recall-mode tag")
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub enum Intent {
    TechnicalProject,
    Lookup,
    #[default]
    General,
}

#[derive(Default)]
pub struct RecallProfile {
    pub requested: Option<Mode>,
    pub intent: Intent,
    pub active_project: bool,
    pub tool_evidence: bool,
    pub judged: Option<Mode>,
    /// The first conversational turn after project work stays Mixed.
    pub leaving_work: bool,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Plan<'a> {
    pub mode: Mode,
    pub query: &'a str,
    limit: usize,
}

impl Plan<'_> {
    pub fn limit(&self) -> usize {
        self.limit
    }
}

impl RecallProfile {
    pub fn plan<'a>(&self, query: &'a str) -> Plan<'a> {
        let query = query.trim();
        let mode = self.requested.unwrap_or_else(|| self.automatic());
        let limit = match (mode, query, self.requested) {
            (Mode::Quiet, _, _) | (_, "", _) => 0,
            (_, _, Some(Mode::Conversation)) => MAX_CANDIDATES,
            _ if acknowledgement(query) => 0,
            _ => MAX_CANDIDATES,
        };

        Plan { mode, query, limit }
    }

    fn automatic(&self) -> Mode {
        match (
            self.intent,
            self.active_project,
            self.tool_evidence,
            self.judged,
        ) {
            (Intent::TechnicalProject, ..) => Mode::Work,
            (Intent::Lookup, true, ..) => Mode::Mixed,
            (Intent::Lookup, false, ..) => Mode::Conversation,
            (_, _, true, _) => Mode::Work,
            (_, _, _, Some(mode)) => mode,
            (_, true, ..) if self.leaving_work => Mode::Mixed,
            _ => Mode::Conversation,
        }
    }
}

pub const MAX_CANDIDATES: usize = 5;

fn acknowledgement(query: &str) -> bool {
    const ACK: &[&str] = &[
        "",
        "ok",
        "okay",
        "yes",
        "yeah",
        "yep",
        "yup",
        "no",
        "nah",
        "nope",
        "thanks",
        "thank",
        "you",
        "great",
        "sure",
        "alright",
        "alrighty",
        "understood",
        "hello",
        "hi",
        "hey",
        "good",
        "morning",
        "evening",
        "night",
        "owo",
        "uwu",
        "yipee",
        "yippee",
        "yay",
        "inshallah",
        "welp",
        "nodders",
        "sorry",
        "lol",
        "lmao",
    ];
    query
        .split(|c: char| !c.is_alphanumeric())
        .all(|word| ACK.iter().any(|ack| word.eq_ignore_ascii_case(ack)))
}

/// Scores here are judge probabilities, never lexical or embedding scores.
/// Exact matches stay in the baseline and cannot also occupy a reranked slot.
pub fn judged_order(scores: &[UnitFraction], exact: &[usize]) -> Vec<usize> {
    let mut order: Vec<_> = (0..scores.len().min(64)).collect();
    order.retain(|index| scores[*index].get() >= 0.5 && !exact.contains(index));
    order.sort_by(|a, b| scores[*b].get().total_cmp(&scores[*a].get()));
    order.truncate(8);

    order
}

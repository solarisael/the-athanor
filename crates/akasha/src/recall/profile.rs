/// Optional ranking bias. It changes order, never visibility or eligibility.
#[derive(Clone, Copy, Debug, Default)]
pub enum RankingProfile {
    #[default]
    Flat,
    Conversation,
    Work,
}

impl RankingProfile {
    pub(super) fn memory_kinds(self) -> &'static [&'static str] {
        match self {
            Self::Flat => &[],
            Self::Conversation => &["narrative", "relationship"],
            Self::Work => &["decision", "technical"],
        }
    }

    pub(super) fn canon_kinds(self) -> &'static [&'static str] {
        match self {
            Self::Flat => &[],
            Self::Conversation => &["person", "ritual", "mythology", "alter"],
            Self::Work => &["project", "role", "preference"],
        }
    }

    pub(super) fn recency(self) -> f64 {
        match self {
            Self::Conversation => 1.1,
            Self::Flat | Self::Work => 1.0,
        }
    }
}

/// Optional ranking bias. It changes order, never visibility or eligibility.
#[derive(Clone, Copy, Debug, Default)]
pub enum RankingProfile {
    #[default]
    Flat,
    Conversation,
    Work,
}

pub(super) struct Bias {
    pub memory_kinds: &'static [&'static str],
    pub canon_kinds: &'static [&'static str],
    pub recency: f64,
}

impl RankingProfile {
    pub(super) fn bias(self) -> Bias {
        match self {
            Self::Flat => Bias {
                memory_kinds: &[],
                canon_kinds: &[],
                recency: 1.0,
            },
            Self::Conversation => Bias {
                memory_kinds: &["narrative", "relationship"],
                canon_kinds: &["person", "ritual", "mythology", "alter"],
                recency: 1.1,
            },
            Self::Work => Bias {
                memory_kinds: &["decision", "technical"],
                canon_kinds: &["project", "role", "preference"],
                recency: 1.0,
            },
        }
    }
}

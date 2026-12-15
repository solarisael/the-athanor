use super::lessons::{LessonPlanRequest, normalized_project, rule};
use super::*;
use protocol::RecallResolvedMode;

pub(super) struct Lesson {
    pub id: i64,
    pub family: String,
    pub body: String,
}

struct Entry {
    modes: Vec<RecallResolvedMode>,
    lesson: Option<Lesson>,
    pinned: bool,
    guard: Option<Value>,
}

#[derive(Default)]
pub(super) struct Selection<'a> {
    pub pinned: Vec<&'a Lesson>,
    pub contextual: Vec<&'a Lesson>,
}

#[derive(Clone)]
pub(super) struct LessonPlan {
    pub token: String,
    pub turn_id: String,
    pub deadline: u64,
    pub requires_credential: bool,
    mode: RecallResolvedMode,
    entries: Arc<[Entry]>,
    warnings: Vec<String>,
}

impl LessonPlan {
    pub(super) fn new(
        request: LessonPlanRequest,
        rows: Vec<akasha::LessonRecord>,
        mode: RecallResolvedMode,
        requires_credential: bool,
    ) -> Self {
        let mut entries = Vec::with_capacity(rows.len());
        let mut warnings = Vec::new();

        for row in rows {
            match Entry::from_row(row, &request) {
                Ok(entry) => entries.push(entry),
                Err(message) => warnings.push(message),
            }
        }

        if !request.manager_available {
            warnings.push("native OMP TTSR manager unavailable".into());
        }

        Self {
            token: new_id(),
            turn_id: request.turn_id,
            deadline: request.deadline.min(now_ms() + CONTEXT_BUDGET_MS),
            requires_credential,
            mode,
            entries: entries.into(),
            warnings,
        }
    }

    pub(super) fn response(&self) -> Value {
        json!({
            "token":self.token, "turnId":self.turn_id, "deadline":self.deadline,
            "requiresCredential":self.requires_credential, "warnings":self.warnings,
            "rules":self.rules(self.mode),
        })
    }

    pub(super) fn for_mode(&self, mode: RecallResolvedMode) -> Selection<'_> {
        let mut selected = Selection::default();

        for entry in &*self.entries {
            let Some(lesson) = &entry.lesson else {
                continue;
            };

            if !entry.admits(mode, mode == RecallResolvedMode::Work) {
                continue;
            }

            if entry.pinned {
                selected.pinned.push(lesson);
            } else {
                selected.contextual.push(lesson);
            }
        }

        selected
    }

    // Workers stop after planning. A parent can resolve Auto differently during preparation.
    pub(super) fn corrected_rules(&self, mode: RecallResolvedMode) -> Option<Value> {
        (mode != self.mode).then(|| self.rules(mode))
    }

    fn rules(&self, mode: RecallResolvedMode) -> Value {
        Value::Array(
            self.entries
                .iter()
                .filter(|entry| entry.admits(mode, true))
                .filter_map(|entry| entry.guard.clone())
                .collect(),
        )
    }
}

impl Entry {
    fn from_row(row: akasha::LessonRecord, request: &LessonPlanRequest) -> Result<Self, String> {
        let modes = row
            .tags
            .iter()
            .filter_map(|tag| tag.strip_prefix("recall-mode:"))
            .map(|mode| {
                serde_json::from_value(json!(mode)).map_err(|_| {
                    format!(
                        "{} lesson {}: unknown Recall mode {mode}",
                        row.family, row.id
                    )
                })
            })
            .collect::<Result<Vec<_>, _>>()?;
        let project = request.active_project.as_deref();
        let guard = if row.tags.iter().any(|tag| tag == "ttsr-approved") {
            rule(&json!(&row), project).map(
                |rule| json!({"rule":rule,"block":row.interrupt_mode.as_deref() != Some("remind")}),
            )
        } else {
            None
        };
        let in_project = row.project.as_deref().is_none_or(|key| {
            project.is_some_and(|active| normalized_project(key) == normalized_project(active))
        });
        let proactive = row.always_on || row.tags.iter().any(|tag| tag == "contextual");
        let lesson =
            (request.capabilities.top_level && in_project && proactive).then_some(Lesson {
                id: row.id,
                family: row.family,
                body: row.lesson,
            });

        Ok(Self {
            modes,
            lesson,
            pinned: row.always_on,
            guard,
        })
    }

    fn admits(&self, mode: RecallResolvedMode, untagged: bool) -> bool {
        if self.modes.is_empty() {
            return untagged;
        }

        self.modes.contains(&mode)
    }
}

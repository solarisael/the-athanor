use super::lessons::{LessonPlanRequest, rule};
use super::*;
use protocol::RecallResolvedMode;

struct Entry {
    family: String,
    modes: Vec<RecallResolvedMode>,
    guard: Option<Value>,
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

    // Workers stop after planning. A parent can resolve Auto differently during preparation.
    pub(super) fn corrected_rules(&self, mode: RecallResolvedMode) -> Option<Value> {
        (mode != self.mode).then(|| self.rules(mode))
    }

    fn rules(&self, mode: RecallResolvedMode) -> Value {
        Value::Array(
            self.entries
                .iter()
                .filter(|entry| entry.admits_guard(mode))
                .filter_map(|entry| entry.guard.clone())
                .collect(),
        )
    }
}

fn is_engineering_family(family: &str) -> bool {
    matches!(family, "coding" | "project" | "design")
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

        Ok(Self {
            family: row.family,
            modes,
            guard,
        })
    }

    fn admits_guard(&self, mode: RecallResolvedMode) -> bool {
        let non_engineering_mode = matches!(
            mode,
            RecallResolvedMode::Conversation | RecallResolvedMode::Quiet
        );

        // Engineering TTSR triggers never fire during conversation or quiet modes,
        // even if untagged or mislabeled.
        if non_engineering_mode && is_engineering_family(&self.family) {
            return false;
        }

        if self.modes.is_empty() {
            return !non_engineering_mode;
        }

        self.modes.contains(&mode)
    }
}

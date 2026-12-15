//! One project, one slug: stored names drift ("The Athanor" beside
//! "the-athanor"), so every project fence in the registry compares slugs,
//! never raw names. Trigger matching and lesson delivery both read them here.

/// The column side of the slug. It folds single spaces only; trimming and
/// whitespace runs fold on the caller side, in `project_slug`.
pub(super) const PROJECT_SLUG_SQL: &str = "lower(replace(project, ' ', '-'))";

/// The caller side of the slug: trimmed, lowercased, inner whitespace folded
/// to dashes. A blank name is no project at all.
pub(super) fn project_slug(project: &str) -> Option<String> {
    let project = project.trim();

    if project.is_empty() {
        return None;
    }

    Some(
        project
            .to_lowercase()
            .split_whitespace()
            .collect::<Vec<_>>()
            .join("-"),
    )
}

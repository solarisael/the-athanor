//! A source check needs neither a lesson ledger nor access to the caller's filesystem.
use crate::F;
use protocol::commands::commons::{Reply, StructuralCheck};
use std::sync::Arc;
use structural_check::{Limits, check, regressions};

pub async fn structural_check(request: &Arc<StructuralCheck>) -> F<Reply> {
    let request = Arc::clone(request);

    tokio::task::spawn_blocking(move || report(&request))
        .await
        .map_err(dispatch_context::storage)
}

fn report(request: &StructuralCheck) -> Reply {
    let path = request.path.as_str();
    let defaults = Limits::default();
    let limits = Limits {
        function_lines: request
            .function_lines
            .map_or(defaults.function_lines, |n| usize::from(n.get())),
        file_lines: request
            .file_lines
            .map_or(defaults.file_lines, |n| usize::from(n.get())),
    };
    let findings = match &request.before {
        Some(before) => regressions(path, before, &request.source, limits),
        None => check(path, &request.source, limits),
    };
    let retry = findings.iter().any(|finding| finding.retry);
    let mut message = String::new();

    if !findings.is_empty() {
        let project = request
            .project
            .as_ref()
            .map_or("the active project", |p| p.as_str());
        let action = if retry {
            "Retry now: fix the violation before moving on."
        } else {
            "Review this function before adding more branches."
        };
        message = format!(
            "{path}: {action}\nCheck the full lessons of {project} with the `lessons` tool (family: project). \
             Judge which workflow stage/step you are on: scouting, designing, implementing, verifying, or shipping."
        );
        // A large file can have thousands of findings. Show the hard failures first.
        let ordered = findings
            .iter()
            .filter(|f| f.retry)
            .chain(findings.iter().filter(|f| !f.retry));

        for finding in ordered.take(12) {
            message.push('\n');
            message.push_str(&finding.message);
        }
    }

    Reply::StructuralCheck { retry, message }
}

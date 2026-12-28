//! Deterministic checks over a complete source snapshot. No file or repository access.
mod metrics;
mod source;

use metrics::{Decisions, Flags};
pub use source::supports_path;
use std::collections::{BTreeSet, HashMap};
use tree_sitter::Node;

#[derive(Clone, Copy, Debug)]
pub struct Limits {
    pub function_lines: usize,
    pub file_lines: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            function_lines: 150,
            file_lines: 700,
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub struct Finding {
    pub retry: bool,
    pub message: String,
}

pub fn check(path: &str, source: &str, limits: Limits) -> Vec<Finding> {
    analyze(path, source, limits)
        .into_iter()
        .map(|issue| issue.finding)
        .collect()
}

/// Match by enclosing symbol and rule, not line numbers. Consume each baseline
/// at most once so a second offending definition cannot inherit the first's pass.
pub fn regressions(path: &str, before: &str, after: &str, limits: Limits) -> Vec<Finding> {
    if before == after {
        return Vec::new();
    }

    let issues = analyze(path, after, limits);
    if issues.is_empty() {
        return Vec::new();
    }

    let mut previous = HashMap::<_, BTreeSet<_>>::new();
    for (id, old) in analyze(path, before, limits).into_iter().enumerate() {
        previous.entry(old.key).or_default().insert((old.value, id));
    }

    issues
        .into_iter()
        .filter(|issue| {
            previous
                .get_mut(&issue.key)
                .and_then(|values| {
                    // Fixing a shorter run must not make a later unchanged wall look worse.
                    let debt = values.range((issue.value, 0)..).next().copied()?;
                    values.take(&debt)
                })
                .is_none()
        })
        .map(|issue| issue.finding)
        .collect()
}

struct Issue {
    key: (String, &'static str),
    value: usize,
    finding: Finding,
}

const FUNCTIONS: &[&str] = &[
    "function_item",
    "function_declaration",
    "function_expression",
    "generator_function_declaration",
    "generator_function",
    "arrow_function",
    "method_definition",
    "function_definition",
    "lambda",
];

struct Scope<'tree, 'src> {
    node: Node<'tree>,
    decisions: Decisions,
    flags: Flags<'src>,
    excluded_lines: usize,
    nested_lines: usize,
}

impl<'tree, 'src> Scope<'tree, 'src> {
    fn new(node: Node<'tree>) -> Self {
        Self {
            node,
            decisions: Decisions::default(),
            flags: Flags::default(),
            excluded_lines: 0,
            nested_lines: 0,
        }
    }

    fn visit(&mut self, node: Node<'tree>, source: &'src str, rust: bool) {
        self.decisions.count(node, &source[node.byte_range()], rust);

        if ["assignment_expression", "assignment"].contains(&node.kind()) {
            self.flags.observe(node, self.node, source);
        }
    }
}

// An iterative walk keeps deeply nested post-edit input off the Host stack.
fn analyze(path: &str, source: &str, limits: Limits) -> Vec<Issue> {
    let Some(tree) = source::parse(path, source) else {
        return Vec::new();
    };
    let mut cursor = tree.walk();
    let root = cursor.node();
    let rust = root.kind() == "source_file";
    let mut scope = Scope::new(root);
    let mut parents = Vec::new();
    let mut report = Report {
        source,
        limits,
        issues: Vec::new(),
    };

    loop {
        let node = cursor.node();
        let skipped = source::skip_tests(&mut cursor, source);

        if skipped > 0 {
            scope.excluded_lines += skipped;
        } else {
            if FUNCTIONS.contains(&node.kind()) {
                parents.push(std::mem::replace(&mut scope, Scope::new(node)));
            }
            scope.visit(node, source, rust);

            if cursor.goto_first_child() {
                continue;
            }
        }

        loop {
            if cursor.node() == scope.node {
                let Some(mut parent) = parents.pop() else {
                    report.module(scope);
                    return report.issues;
                };
                report.function(&scope);
                parent.decisions.include(&scope.decisions);
                parent.excluded_lines += scope.excluded_lines;
                parent.nested_lines +=
                    scope.node.end_position().row - scope.node.start_position().row;
                scope = parent;
            }

            if cursor.goto_next_sibling() {
                break;
            }
            cursor.goto_parent();
        }
    }
}

struct Report<'a> {
    source: &'a str,
    limits: Limits,
    issues: Vec<Issue>,
}

impl Report<'_> {
    fn module(&mut self, scope: Scope<'_, '_>) {
        let lines = self
            .source
            .lines()
            .count()
            .saturating_sub(scope.excluded_lines);
        let points = scope.decisions.module_total();

        if lines > self.limits.file_lines {
            self.record(scope.node, "lines", lines, self.limits.file_lines, "lines");
        }
        if points > 60 {
            self.record(scope.node, "points", points, 60, "decision points");
        }
    }

    fn function(&mut self, scope: &Scope<'_, '_>) {
        let node = scope.node;
        let lines = source::last_line(node)
            .saturating_sub(node.start_position().row + scope.excluded_lines + scope.nested_lines);
        let points = scope.decisions.total();
        let flags = scope.flags.cluster();

        if points > 10 {
            self.record(node, "points", points, 15, "decision points");
        }
        if lines > self.limits.function_lines {
            self.record(node, "lines", lines, self.limits.function_lines, "lines");
        }
        for run in metrics::wall(node, self.source) {
            self.record(
                node,
                "wall",
                run,
                0,
                "lines with 0 blank lines; separate read, guard and act (Lesson #200)",
            );
        }
        if flags >= 2 {
            self.record(node, "flags", flags, 0, "state flags written across branches; check explicit transitions and preserve terminal choices (Lessons #687 and #114)");
        }
    }

    fn record(
        &mut self,
        node: Node<'_>,
        rule: &'static str,
        value: usize,
        limit: usize,
        unit: &str,
    ) {
        let (symbol, start) = match node.parent() {
            None => ("module".to_owned(), 1),
            Some(_) => (symbol(node, self.source), node.start_position().row + 1),
        };
        let end = source::last_line(node);
        let suffix = match rule {
            "flags" | "wall" => String::new(),
            _ if value <= limit => format!(" (preferred limit 10, hard limit {limit})"),
            _ => format!(" (limit {limit})"),
        };
        let message = format!("{symbol} lines {start}-{end}: {value} {unit}{suffix}");
        self.issues.push(Issue {
            key: (symbol, rule),
            value,
            finding: Finding {
                retry: value > limit,
                message,
            },
        });
    }
}

fn symbol(node: Node<'_>, source: &str) -> String {
    let mut names = std::iter::successors(Some(node), |n| n.parent())
        .filter_map(|n| {
            let name = match n.kind() {
                "impl_item" => n.child_by_field_name("type"),
                "pair" => n.child_by_field_name("key"),
                "arguments" | "argument_list" => n.parent()?.child_by_field_name("function"),
                "assignment_expression" | "assignment" => n.child_by_field_name("left"),
                _ => n.child_by_field_name("name"),
            }?;
            Some(&source[name.byte_range()])
        })
        .collect::<Vec<_>>();
    names.reverse();
    let name = names.join("::").replace(['\n', '\r'], " ");
    format!("fn {}", if name.is_empty() { node.kind() } else { &name })
}

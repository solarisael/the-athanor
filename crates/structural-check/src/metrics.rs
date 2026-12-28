use std::collections::BTreeSet;
use tree_sitter::Node;

const DECISIONS: &[&str] = &[
    "if",
    "elif",
    "while",
    "loop",
    "&&",
    "||",
    "and",
    "or",
    "??",
    "ternary_expression",
    "case",
    "catch",
    "except",
];

#[derive(Default)]
pub struct Decisions {
    branches: usize,
    arms: usize,
    matches: usize,
    nested: usize,
}

impl Decisions {
    pub fn count(&mut self, node: Node<'_>, text: &str, rust: bool) {
        let kind = node.kind();
        let branch = match kind {
            "for" => node.parent().is_none_or(|p| p.kind() != "impl_item"),
            "let_declaration" => node.child_by_field_name("alternative").is_some(),
            "macro_invocation" => text
                .split_once('!')
                .is_some_and(|(name, _)| name.trim_end().rsplit("::").next() == Some("matches")),
            "closure_parameters" => text == "||",
            _ => DECISIONS.contains(&kind),
        };
        self.branches += usize::from(branch);
        self.arms += usize::from(rust && kind == "=>");
        self.matches += usize::from(kind == "match");
    }

    pub fn include(&mut self, child: &Self) {
        self.nested += child.module_total();
    }

    pub fn module_total(&self) -> usize {
        self.total() + self.nested
    }

    pub fn total(&self) -> usize {
        self.branches + self.arms.saturating_sub(self.matches)
    }
}

// Require writes to different flags in different branches, not declarations,
// comparisons, a single status, or unrelated string assignments.
#[derive(Default)]
pub struct Flags<'a> {
    names: BTreeSet<&'a str>,
    branches: BTreeSet<usize>,
}

impl<'a> Flags<'a> {
    pub fn observe(&mut self, node: Node<'_>, function: Node<'_>, source: &'a str) -> Option<()> {
        let name = &source[node.child_by_field_name("left")?.byte_range()];
        let value = node.child_by_field_name("right")?;

        if !is_flag(name, value.kind()) {
            return None;
        }

        let mut child = node;
        while let Some(parent) = child.parent().filter(|p| *p != function) {
            if BRANCHES.contains(&parent.kind()) {
                let branch = match parent.kind() {
                    "switch_case" | "switch_default" | "case_clause" | "match_arm" => parent,
                    _ => child,
                };
                self.branches.insert(branch.id());
                self.names.insert(name);
                break;
            }
            child = parent;
        }
        Some(())
    }

    pub fn cluster(&self) -> usize {
        self.names.len() * usize::from(self.branches.len() > 1)
    }
}

const BRANCHES: &[&str] = &[
    "if_expression",
    "if_statement",
    "elif_clause",
    "match_arm",
    "case_clause",
    "switch_case",
    "switch_default",
    "ternary_expression",
];

fn is_flag(name: &str, kind: &str) -> bool {
    match kind {
        "boolean_literal" | "true" | "false" => true,
        "string_literal" | "raw_string_literal" | "string" | "template_string" => {
            let name = name.to_ascii_lowercase();
            ["state", "status", "mode", "phase", "stage", "step"]
                .iter()
                .any(|suffix| name.ends_with(suffix))
        }
        _ => false,
    }
}

const READS: &[&str] = &[
    "let_declaration",
    "lexical_declaration",
    "variable_declaration",
    "assignment",
    "assignment_expression",
];
const GUARDS: &[&str] = &[
    "if_expression",
    "if_statement",
    "match_expression",
    "switch_statement",
    "match_statement",
];

// A sequence of admission checks followed only by a return (e.g. a Rust
// tail expression) is not a second phase. Look for actual work after a guard.
const ACTIONS: &[&str] = &[
    "expression_statement",
    "for_statement",
    "for_in_statement",
    "while_statement",
    "try_statement",
    "with_statement",
    "macro_invocation",
];

pub fn wall(function: Node<'_>, source: &str) -> bool {
    let Some(body) = function.child_by_field_name("body") else {
        return false;
    };

    if source[body.byte_range()]
        .lines()
        .any(|line| line.trim().is_empty())
    {
        return false;
    }

    let mut cursor = body.walk();
    let mut statements = body.named_children(&mut cursor).map(|n| {
        let mut kind = n.kind();
        if kind == "expression_statement" {
            let inner = n.named_child(0).unwrap_or(n).kind();

            if GUARDS.contains(&inner) || READS.contains(&inner) {
                kind = inner;
            }
        }
        kind
    });

    statements.any(|kind| READS.contains(&kind))
        && statements.any(|kind| GUARDS.contains(&kind))
        && statements.any(|kind| READS.contains(&kind) || ACTIONS.contains(&kind))
}

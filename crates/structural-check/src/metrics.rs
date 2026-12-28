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
    "assert_statement",
    "if_expression",
    "if_statement",
    "match_expression",
    "switch_statement",
    "match_statement",
];

enum Phase {
    Read,
    Guard,
    Act,
}

fn phase(statement: Node<'_>, source: &str) -> Phase {
    let node = match statement.kind() {
        "expression_statement" => statement.named_child(0).unwrap_or(statement),
        _ => statement,
    };

    let guard_macro = node.child_by_field_name("macro").is_some_and(|name| {
        let ident = source[name.byte_range()]
            .rsplit("::")
            .next()
            .unwrap_or_default();
        ["ensure", "bail"].contains(&ident) || ident.starts_with("assert")
    });

    if guard_macro
        || GUARDS.contains(&node.kind())
        || node.child_by_field_name("alternative").is_some()
    {
        return Phase::Guard;
    }

    if READS.contains(&node.kind()) {
        return Phase::Read;
    }

    Phase::Act
}

// Count direct statements, never the fields, arguments or branches inside one.
// A statement spanning a blank line participates once on each side.
pub fn wall(function: Node<'_>, source: &str) -> Vec<usize> {
    let Some(body) = function
        .child_by_field_name("body")
        .filter(|body| ["block", "statement_block"].contains(&body.kind()))
    else {
        return Vec::new();
    };

    let python = function.kind() == "function_definition";
    let first = body.start_position().row;
    let end = body.end_position().row + usize::from(python);

    let mut cursor = body.walk();
    let mut statements = body
        .named_children(&mut cursor)
        .filter(|node| !node.is_extra())
        .filter(|node| !["attribute_item", "empty_statement"].contains(&node.kind()))
        .peekable();

    let mut walls = Vec::new();
    let mut start = first + usize::from(!python);

    let boundaries = (first..end)
        .zip(source[body.byte_range()].lines())
        .filter_map(|(row, line)| line.trim().is_empty().then_some(row))
        .chain([end]);

    for row in boundaries {
        let length = row.saturating_sub(start);
        if length >= 4 {
            while statements
                .peek()
                .is_some_and(|n| n.end_position().row < start)
            {
                statements.next();
            }

            let mut count = 0;
            let mut phases = 0u8;

            while let Some(&node) = statements.peek().filter(|n| n.start_position().row < row) {
                count += 1;
                phases |= 1 << phase(node, source) as u8;

                if node.end_position().row >= row {
                    break;
                }

                statements.next();
            }

            if count >= 4 || phases.count_ones() >= 2 {
                walls.push(length);
            }
        }

        start = row + 1;
    }

    walls
}

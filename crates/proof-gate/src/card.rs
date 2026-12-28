use crate::{
    Receipt, Snapshot, Verdict,
    policy::{MUTATION, Requirement, VERIFIER},
};

pub struct Card {
    pub line: String,
    pub passed: bool,
    pub has_evidence: bool,
}

impl Card {
    pub fn evaluate(tree: &Snapshot, rules: &[Requirement], receipts: &[Receipt]) -> Self {
        let mut passed = tree.violations.is_empty();
        let mut has_evidence = false;
        let mut parts = vec![
            format!("tree {:.12}", tree.git_tree_sha),
            format!("structure(#179) {}", mark(passed)),
        ];
        let mut kinds: Vec<_> = rules.iter().map(|rule| &rule.kind).collect();
        kinds.extend(receipts.iter().map(|receipt| &receipt.record.proof_kind));
        kinds.sort_unstable();
        kinds.dedup();

        for kind in kinds {
            let proof = receipts.iter().find(|item| {
                item.record.proof_kind == *kind
                    && item.record.git_tree_sha == tree.git_tree_sha
                    && item.record.repo_key == tree.repo_key
            });
            let mut required = rules.iter().filter(|rule| rule.kind == *kind).peekable();
            let mandatory = required.peek().is_some();
            let green = proof.is_some_and(|item| {
                valid_for(tree, item, mandatory)
                    && required.all(|rule| rule.satisfied(item, &tree.root))
            });
            has_evidence |= green;
            passed &= !mandatory || green;
            let pairing = if green && proof.is_some_and(|item| item.red_to_green) {
                " (red→green)"
            } else {
                ""
            };
            parts.push(format!("{kind} {}{pairing}", mark(green)));
        }

        Self {
            line: parts.join(" · "),
            passed,
            has_evidence,
        }
    }
}

fn valid_for(tree: &Snapshot, proof: &Receipt, mandatory: bool) -> bool {
    let record = &proof.record;
    let diff_scoped = matches!(record.proof_kind.as_str(), VERIFIER | MUTATION);

    // Diff evidence attests to both ends. A clean status can still show a prior review.
    if diff_scoped && !tree.paths.is_empty() && record.base_tree_sha != tree.base_tree_sha {
        return false;
    }
    // Mandatory receipts also check the contract's artifact list in Requirement::satisfied.
    record.verdict == Verdict::Pass
        && (mandatory
            || record
                .artifact_paths
                .iter()
                .all(|path| tree.root.join(path).is_file()))
}

fn mark(passed: bool) -> &'static str {
    if passed { "✓" } else { "✗" }
}

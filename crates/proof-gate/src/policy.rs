//! Which proofs a set of changed paths needs, and whether a receipt supplies one.

mod contract;
#[cfg(test)]
mod tests;

use crate::{Receipt, Verdict};
use contract::Contract;
use std::path::Path;

pub const MUTATION: &str = "mutation";
pub const VERIFIER: &str = "verifier";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Requirement {
    pub kind: String,
    /// `None` covers the whole diff, so only a receipt without a surface counts.
    pub surface: Option<String>,
    pub artifact_paths: Vec<String>,
    /// Unexpanded argv. A literal `{diff}` stands for the diff file.
    pub command: Option<Vec<String>>,
}

impl Requirement {
    /// Whether the receipt speaks to this requirement, passing or not.
    fn covers(&self, receipt: &Receipt) -> bool {
        let record = &receipt.record;
        record.proof_kind == self.kind
            && (record.surface.is_none() || record.surface == self.surface)
    }

    /// Artifact paths are files, relative to `root` unless absolute.
    pub fn satisfied(&self, receipt: &Receipt, root: &Path) -> bool {
        let record = &receipt.record;
        let passed = record.verdict == Verdict::Pass && record.exit_code.unwrap_or(0) == 0;
        let same_command = self
            .command
            .as_deref()
            .is_none_or(|argv| record.command == encode_command(argv));
        let recorded: Vec<_> = record.artifact_paths.iter().map(|p| root.join(p)).collect();
        self.covers(receipt)
            && passed
            && same_command
            && self
                .artifact_paths
                .iter()
                .all(|declared| recorded.contains(&root.join(declared)))
            && recorded.iter().all(|artifact| artifact.is_file())
    }
}

/// The `Record::command` text for a contract command: its argv template as
/// JSON, with `{diff}` left unexpanded so a temporary path cannot change it.
pub fn encode_command(argv: &[String]) -> String {
    serde_json::json!(argv).to_string()
}

/// A change cannot remove its own review requirement by deleting the contract.
pub fn for_tree(tree: &crate::Snapshot) -> anyhow::Result<Vec<Requirement>> {
    let mut rules = requirements(tree.contract.as_deref(), &tree.paths)?;
    if tree.base_contract.is_some() && tree.base_contract != tree.contract {
        rules.push(Requirement {
            kind: VERIFIER.into(),
            surface: None,
            artifact_paths: Vec::new(),
            command: None,
        });
    }
    Ok(rules)
}

/// Validates the whole contract, including surfaces the paths do not touch.
pub fn requirements(contract: Option<&str>, paths: &[String]) -> anyhow::Result<Vec<Requirement>> {
    contract.map_or_else(
        || Ok(Vec::new()),
        |text| Ok(Contract::parse(text)?.requirements(paths)),
    )
}

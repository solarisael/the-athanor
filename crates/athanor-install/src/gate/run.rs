use super::Evidence;
use anyhow::{Context, Result, ensure};
use proof_gate::{Snapshot, Target, Verdict, policy, snapshot, worktree_sha};
use std::process::Command;
use tempfile::NamedTempFile;

pub(super) fn execute(proof: Evidence, mut argv: Vec<String>) -> Result<()> {
    let tree = snapshot(&Target::Worktree)?;
    if argv.is_empty() {
        ensure!(proof.kind == policy::MUTATION, "supply a command after --");
        argv = policy::requirements(tree.contract.as_deref(), &tree.paths)?
            .into_iter()
            .find_map(|rule| rule.command)
            .context("no mutation command for this diff")?;
    }
    let command = policy::encode_command(&argv);
    let mut child = Command::new(&argv[0]);
    let _diff = if proof.kind == policy::MUTATION {
        child.current_dir(&tree.root);
        expand_diff(&tree, &mut argv)?
    } else {
        None
    };
    let result = child.args(&argv[1..]).status();
    let success = result.as_ref().is_ok_and(|status| status.success());
    let code = result.as_ref().ok().and_then(|status| status.code());
    let verdict = if success {
        Verdict::Pass
    } else {
        Verdict::Fail
    };

    ensure!(
        worktree_sha()? == tree.git_tree_sha,
        "tree changed during proof; no receipt recorded"
    );
    proof.submit(tree, verdict, command, code)?;
    ensure!(
        result.context("cannot execute proof command")?.success(),
        "proof command failed"
    );
    Ok(())
}

fn expand_diff(tree: &Snapshot, argv: &mut [String]) -> Result<Option<NamedTempFile>> {
    if !argv.iter().any(|arg| arg == "{diff}") {
        return Ok(None);
    }
    let file = NamedTempFile::new()?;
    let result = Command::new("git")
        .current_dir(&tree.root)
        .args([
            "diff",
            "--no-ext-diff",
            "--no-textconv",
            &tree.base_tree_sha,
            &tree.git_tree_sha,
            "--",
        ])
        .stdout(file.reopen()?)
        .status()?;
    ensure!(result.success(), "cannot produce mutation diff");
    for arg in argv.iter_mut().filter(|arg| *arg == "{diff}") {
        *arg = file
            .path()
            .to_str()
            .context("non-UTF8 diff path")?
            .to_owned();
    }
    Ok(Some(file))
}

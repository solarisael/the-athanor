mod host;
mod run;

use anyhow::{Result, ensure};
use clap::{Args, Subcommand};
use proof_gate::{Card, Query, Receipt, Record, Snapshot, Target, Verdict, policy, snapshot};
use std::{env, fs, path::PathBuf, process::Command};

#[derive(Subcommand)]
pub enum Gate {
    /// Execute a proof against the working tree. Mutation may use the contract command.
    Run {
        #[command(flatten)]
        proof: Evidence,
        #[arg(last = true)]
        command: Vec<String>,
    },
    /// Attest to an external review or artifact.
    Record {
        #[command(flatten)]
        proof: Evidence,
        #[arg(long, value_parser = ["pass", "fail"])]
        verdict: String,
        #[arg(long)]
        tree: Option<String>,
        #[arg(long, default_value = "")]
        command: String,
        #[arg(long, allow_negative_numbers = true)]
        exit_code: Option<i32>,
    },
    /// Block structural regressions and missing required proofs.
    Check(Selection),
    /// Show exact-tree evidence. Dirty trees without evidence exit nonzero.
    Status(Selection),
    /// Create a pre-commit hook without replacing an existing hook.
    InstallHook,
}

#[derive(Args)]
pub struct Evidence {
    #[arg(long)]
    kind: String,
    #[arg(long)]
    surface: Option<String>,
    #[arg(long = "artifact")]
    artifacts: Vec<String>,
}

#[derive(Args)]
#[group(multiple = false)]
pub struct Selection {
    #[arg(long)]
    staged: bool,
    #[arg(long)]
    worktree: bool,
    #[arg(long)]
    tree: Option<String>,
}

impl Selection {
    fn target(self) -> Target {
        if self.staged {
            return Target::Staged;
        }
        self.tree.map_or(Target::Worktree, Target::Tree)
    }
}

pub fn execute(command: Gate) -> Result<()> {
    match command {
        Gate::InstallHook => install_hook(),
        Gate::Check(_) if env::var("ATHANOR_GATE_BYPASS").as_deref() == Ok("1") => {
            eprintln!("WARNING: ATHANOR_GATE_BYPASS=1 — skipping all proof and structural checks!");
            Ok(())
        }
        Gate::Check(selection) => inspect(selection.target(), false),
        Gate::Status(selection) => inspect(selection.target(), true),
        Gate::Run { proof, command } => run::execute(proof, command),
        Gate::Record {
            proof,
            verdict,
            tree,
            command,
            exit_code,
        } => {
            let target = tree.map_or(Target::Worktree, Target::Tree);
            let verdict = if verdict == "pass" {
                Verdict::Pass
            } else {
                Verdict::Fail
            };
            proof.submit(snapshot(&target)?, verdict, command, exit_code)
        }
    }
}

impl Evidence {
    fn submit(
        self,
        tree: Snapshot,
        verdict: Verdict,
        command: String,
        exit_code: Option<i32>,
    ) -> Result<()> {
        let record = Record {
            repo_key: tree.repo_key,
            git_tree_sha: tree.git_tree_sha,
            base_tree_sha: tree.base_tree_sha,
            base_commit_sha: tree.base_commit_sha,
            proof_kind: self.kind,
            surface: self.surface,
            artifact_paths: self.artifacts,
            verdict,
            command,
            exit_code,
        };
        record.validate()?;
        let stamped: Receipt = host::post("record", &record)?;
        println!("{}", serde_json::to_string(&stamped)?);
        Ok(())
    }
}

fn inspect(target: Target, status: bool) -> Result<()> {
    let tree = snapshot(&target)?;
    let rules = policy::for_tree(&tree)?;
    let query = Query {
        repo_key: tree.repo_key.clone(),
        git_tree_sha: tree.git_tree_sha.clone(),
        base_commit_sha: None,
    };
    let proofs: Result<Vec<Receipt>> = if status || !rules.is_empty() {
        host::post("status", &query)
    } else {
        Ok(Vec::new())
    };

    let card = Card::evaluate(&tree, &rules, proofs.as_deref().unwrap_or_default());
    println!("{}", card.line);
    for violation in &tree.violations {
        eprintln!("{violation}");
    }

    // A clean checkout has no edits to warn about, even if its past receipts are offline.
    if let Err(error) = proofs {
        if !tree.paths.is_empty() {
            return Err(error);
        }
        eprintln!("Clean tree; past proof receipts unavailable: {error}");
    }
    ensure!(card.passed, "proof gate refused this tree");
    if status && !tree.paths.is_empty() && rules.is_empty() {
        ensure!(card.has_evidence, "unverified edits");
    }
    Ok(())
}

fn install_hook() -> Result<()> {
    let output = Command::new("git")
        .args(["rev-parse", "--path-format=absolute", "--git-path", "hooks"])
        .output()?;
    ensure!(
        output.status.success(),
        "cannot resolve Git hooks directory"
    );
    let dir = PathBuf::from(std::str::from_utf8(&output.stdout)?.trim_end());
    fs::create_dir_all(&dir)?;
    let hook = tempfile::NamedTempFile::new_in(&dir)?;
    fs::write(hook.path(), "#!/bin/sh\nexec athanor gate check --staged\n")?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(hook.path(), fs::Permissions::from_mode(0o755))?;
    }
    hook.persist_noclobber(dir.join("pre-commit"))?;
    Ok(())
}

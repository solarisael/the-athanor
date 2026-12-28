//! The exact Git tree a proof covers, and the structural regressions (#179) in it.
//! Reads the repository at the current directory. Never writes its index, runs its hooks or moves a ref.
mod changes;
mod git;

use std::{
    collections::BTreeSet,
    fs,
    io::ErrorKind,
    path::{Path, PathBuf},
};

use anyhow::{Context, Result};
use git::{git, resolve, text};

const CONTRACT: &str = ".athanor-proof.toml";

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Target {
    /// Everything `git add -A` would stage on top of `HEAD`.
    Worktree,
    /// The index. In a commit hook, the index of that commit.
    Staged,
    /// A commit compares with its first parent, any other tree with `HEAD`.
    Tree(String),
}

#[derive(Clone, Debug)]
pub struct Snapshot {
    /// The canonical common Git directory. Linked worktrees share it.
    pub repo_key: String,
    pub root: PathBuf,
    pub git_tree_sha: String,
    /// All zeroes when there is no base commit. The base tree is then the empty tree.
    pub base_commit_sha: String,
    pub base_tree_sha: String,
    /// Sorted. Includes deleted paths and the old path of a rename.
    pub paths: Vec<String>,
    pub contract: Option<String>,
    /// The contract before this change. A difference can remove or weaken a requirement.
    pub base_contract: Option<String>,
    pub violations: Vec<String>,
}

pub fn snapshot(target: &Target) -> Result<Snapshot> {
    let common = text(&mut git(&[
        "rev-parse",
        "--path-format=absolute",
        "--git-common-dir",
    ]))?;
    let repo_key = fs::canonicalize(common)?
        .into_os_string()
        .into_string()
        .ok()
        .context("the Git directory path is not UTF-8")?;
    let root = text(&mut git(&["rev-parse", "--show-toplevel"]))?.into();

    let (tree, base) = select(target)?;
    let changes = changes::between(&base.tree, &tree)?;
    let paths = changes
        .iter()
        .flat_map(|change| [&change.from, &change.path])
        .cloned()
        .collect::<BTreeSet<_>>();

    Ok(Snapshot {
        repo_key,
        root,
        contract: contract(&tree)?,
        base_contract: contract(&base.tree)?,
        violations: changes::violations(&changes)?,
        paths: paths.into_iter().collect(),
        git_tree_sha: tree,
        base_commit_sha: base.commit,
        base_tree_sha: base.tree,
    })
}

/// The `git_tree_sha` of a `Target::Worktree` snapshot, without the diff or the structural check.
pub fn worktree_sha() -> Result<String> {
    worktree_tree(&Base::of(head()?)?)
}

struct Base {
    commit: String,
    tree: String,
}

impl Base {
    fn of(commit: Option<String>) -> Result<Self> {
        if let Some(commit) = commit {
            let tree = tree_of(&commit)?;

            return Ok(Self { commit, tree });
        }

        let tree = text(&mut git(&["hash-object", "-t", "tree", "--stdin"]))?;

        Ok(Self {
            commit: "0".repeat(tree.len()),
            tree,
        })
    }
}

fn head() -> Result<Option<String>> {
    resolve("HEAD^{commit}")
}

fn tree_of(revision: &str) -> Result<String> {
    resolve(&format!("{revision}^{{tree}}"))?.with_context(|| format!("no Git tree at {revision}"))
}

fn select(target: &Target) -> Result<(String, Base)> {
    let head = head()?;

    let Target::Tree(revision) = target else {
        let base = Base::of(head)?;
        let tree = match target {
            Target::Staged => staged_tree()?,
            _ => worktree_tree(&base)?,
        };

        return Ok((tree, base));
    };

    let tree = tree_of(revision)?;
    let mut commit = resolve(&format!("{revision}^{{commit}}"))?;

    // The tree of HEAD has no changes against HEAD. Without this, its bare SHA would pass unchecked.
    if let (None, Some(head)) = (&commit, &head)
        && tree_of(head)? == tree
    {
        commit = Some(head.clone());
    }

    let base = match commit {
        Some(commit) => resolve(&format!("{commit}^"))?,
        None => head,
    };

    Ok((tree, Base::of(base)?))
}

/// Starts from `HEAD`, not from a copy of the index: cached timestamps and assume-unchanged flags
/// can hide an edit, and this tree must change with every byte.
fn worktree_tree(base: &Base) -> Result<String> {
    let scratch = tempfile::tempdir()?;
    let index = scratch.path().join("index");

    text(git(&["read-tree", &base.tree]).env("GIT_INDEX_FILE", &index))?;
    text(git(&["add", "-A"]).env("GIT_INDEX_FILE", &index))?;

    write_tree(&index)
}

/// `write-tree` locks and can rewrite its index, so it gets a copy. `--git-path` follows a hook's
/// `GIT_INDEX_FILE`.
fn staged_tree() -> Result<String> {
    let scratch = tempfile::tempdir()?;
    let index = scratch.path().join("index");
    let live = text(&mut git(&[
        "rev-parse",
        "--path-format=absolute",
        "--git-path",
        "index",
    ]))?;

    match fs::copy(live, &index) {
        // A new repository has no index until the first `git add`.
        Err(error) if error.kind() == ErrorKind::NotFound => {}
        copied => {
            copied.context("cannot read the Git index")?;
        }
    }

    write_tree(&index)
}

fn write_tree(index: &Path) -> Result<String> {
    text(git(&["write-tree"]).env("GIT_INDEX_FILE", index))
}

fn contract(tree: &str) -> Result<Option<String>> {
    let Some(blob) = resolve(&format!("{tree}:{CONTRACT}"))? else {
        return Ok(None);
    };
    let bytes = git::bytes(&mut git(&["cat-file", "blob", &blob]))?;

    String::from_utf8(bytes)
        .map(Some)
        .with_context(|| format!("{CONTRACT} is not UTF-8"))
}

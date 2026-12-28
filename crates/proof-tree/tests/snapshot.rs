//! Each snapshot runs in a child process, because the API reads the current directory and a hook's
//! environment.
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};

use proof_tree::{Target, snapshot, worktree_sha};
use serde_json::{Value, json};
use tempfile::TempDir;

#[test]
#[ignore = "child process of the other tests"]
fn child() {
    let target = match std::env::var("TEST_PROOF_TARGET").unwrap().as_str() {
        "worktree" => Target::Worktree,
        "staged" => Target::Staged,
        revision => Target::Tree(revision.to_owned()),
    };
    let result = match snapshot(&target) {
        Ok(s) => json!({
            "repo": s.repo_key, "root": s.root, "tree": s.git_tree_sha,
            "base": s.base_commit_sha, "base_tree": s.base_tree_sha, "paths": s.paths,
            "contract": s.contract, "base_contract": s.base_contract, "violations": s.violations,
            "worktree_sha": worktree_sha().unwrap(),
        }),
        Err(error) => json!({ "error": format!("{error:#}") }),
    };
    fs::write(
        std::env::var_os("TEST_PROOF_OUT").unwrap(),
        result.to_string(),
    )
    .unwrap();
}

struct Repo {
    dir: TempDir,
    root: PathBuf,
}

impl Repo {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap().join("repo");
        fs::create_dir(&root).unwrap();
        let repo = Self { dir, root };
        repo.git(&["init", "-q", "-b", "main"]);
        repo
    }

    fn command(&self, program: &Path, dir: &Path) -> Command {
        let mut command = Command::new(program);
        command.current_dir(dir);
        // These tests can run inside a commit hook of this repository.
        for (name, _) in std::env::vars_os() {
            if name.to_string_lossy().starts_with("GIT_") {
                command.env_remove(name);
            }
        }
        command
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_SYSTEM", "/dev/null");
        for role in ["AUTHOR", "COMMITTER"] {
            command
                .env(format!("GIT_{role}_NAME"), "Test")
                .env(format!("GIT_{role}_EMAIL"), "test@example.com");
        }
        command
    }

    fn git(&self, args: &[&str]) -> String {
        let output = self
            .command(Path::new("git"), &self.root)
            .args(args)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout).unwrap().trim().to_owned()
    }

    fn write(&self, path: &str, content: &str) {
        let path = self.root.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, content).unwrap();
    }

    fn commit(&self) -> String {
        self.git(&["add", "-A"]);
        self.git(&["commit", "-qm", "test"]);
        self.git(&["rev-parse", "HEAD"])
    }

    fn snapshot(&self, target: &str) -> Value {
        self.snapshot_in(&self.root, target)
    }

    fn snapshot_in(&self, dir: &Path, target: &str) -> Value {
        let out = self.dir.path().join("snapshot.json");
        let output = self
            .command(&std::env::current_exe().unwrap(), dir)
            .args(["--exact", "child", "--ignored"])
            .env("TEST_PROOF_TARGET", target)
            .env("TEST_PROOF_OUT", &out)
            .output()
            .unwrap();
        assert!(output.status.success(), "{output:?}");
        serde_json::from_slice(&fs::read(out).unwrap()).unwrap()
    }

    #[cfg(unix)]
    fn hook(&self, name: &str, script: &str) {
        use std::os::unix::fs::PermissionsExt;

        let path = self.root.join(".git/hooks").join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, format!("#!/bin/sh\n{script}\n")).unwrap();
        fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
    }
}

/// One decision point for each `if`. The hard limit for a function is 15.
fn branches(count: usize) -> String {
    format!(
        "fn tangled(x: u8) {{\n{}}}\n",
        "    if x > 1 {}\n\n".repeat(count)
    )
}

fn violations(snapshot: &Value) -> Vec<&str> {
    snapshot["violations"]
        .as_array()
        .unwrap_or_else(|| panic!("no snapshot: {snapshot}"))
        .iter()
        .map(|violation| violation.as_str().unwrap())
        .collect()
}

#[test]
fn one_byte_changes_only_the_tree_that_holds_it() {
    let repo = Repo::new();
    repo.write("a.txt", "one\n");
    let head = repo.commit();
    repo.write("a.txt", "two\n");
    repo.write(".athanor-proof.toml", "staged");
    repo.git(&["add", "-A"]);
    // An index flag must not hide an edit from the proof.
    repo.git(&["update-index", "--assume-unchanged", "a.txt"]);
    let index = fs::read(repo.root.join(".git/index")).unwrap();

    let proved = repo.snapshot("worktree");
    assert_eq!(proved["tree"], repo.snapshot("staged")["tree"]);
    assert_eq!(proved["base"], head);

    repo.write("a.txt", "twp\n");
    repo.write(".athanor-proof.toml", "edited");
    let edited = repo.snapshot("worktree");
    let staged = repo.snapshot("staged");

    assert_ne!(edited["tree"], proved["tree"]);
    assert_eq!(edited["worktree_sha"], edited["tree"]);
    assert_eq!(edited["contract"], "edited");
    assert_eq!(staged["tree"], proved["tree"]);
    assert_eq!(staged["contract"], "staged");
    assert_eq!(staged["base_contract"], Value::Null);
    assert_eq!(fs::read(repo.root.join(".git/index")).unwrap(), index);

    repo.git(&["update-index", "--no-assume-unchanged", "a.txt"]);
    repo.commit();
    assert_eq!(edited["tree"], repo.git(&["rev-parse", "HEAD^{tree}"]));

    fs::remove_file(repo.root.join(".athanor-proof.toml")).unwrap();
    let removed = repo.snapshot("worktree");
    assert_eq!(removed["contract"], Value::Null);
    assert_eq!(removed["base_contract"], "edited");
}

#[test]
fn structural_regressions_need_no_contract() {
    let repo = Repo::new();
    repo.write("src/debt.rs", &branches(20));
    repo.write("src/moved.rs", &branches(20));
    repo.write("tests/fixture.rs", &branches(20));
    repo.commit();

    // Inherited debt can stay, also in a file that moves.
    repo.write("src/debt.rs", &format!("{}// note\n", branches(20)));
    repo.git(&["mv", "src/moved.rs", "src/new_place.rs"]);
    let inherited = repo.snapshot("worktree");
    assert_eq!(inherited["contract"], Value::Null);
    assert!(violations(&inherited).is_empty(), "{inherited}");
    assert_eq!(
        inherited["paths"],
        json!(["src/debt.rs", "src/moved.rs", "src/new_place.rs"])
    );

    repo.write("src/debt.rs", &branches(21));
    repo.write("src/fresh.rs", &branches(16));
    repo.write("src/allowed.rs", &branches(15));
    repo.git(&["mv", "tests/fixture.rs", "src/promoted.rs"]);
    repo.git(&["add", "-A"]);

    for target in ["worktree", "staged"] {
        let snapshot = repo.snapshot(target);
        let found = violations(&snapshot);
        assert_eq!(found.len(), 3, "{target}: {found:?}");
        for (finding, expected) in found.iter().zip([
            "src/debt.rs: fn tangled lines 1-44: 21 decision points",
            "src/fresh.rs: fn tangled lines 1-34: 16 decision points",
            "src/promoted.rs: fn tangled lines 1-42: 20 decision points",
        ]) {
            assert!(finding.starts_with(expected), "{finding}");
        }
    }
}

#[test]
fn a_committed_tree_is_checked_against_its_parent() {
    let repo = Repo::new();
    repo.write("a.txt", "one\n");
    let parent = repo.commit();
    repo.write("src/bad.rs", &branches(16));
    let staged = {
        repo.git(&["add", "-A"]);
        repo.snapshot("staged")
    };
    repo.commit();
    let tree = repo.git(&["rev-parse", "HEAD^{tree}"]);
    repo.git(&["tag", "-am", "release", "v1"]);

    for target in ["HEAD", "v1", &tree] {
        let snapshot = repo.snapshot(target);
        assert_eq!(snapshot["base"], parent, "{target}");
        assert_eq!(snapshot["tree"], staged["tree"], "{target}");
        assert_eq!(snapshot["paths"], json!(["src/bad.rs"]), "{target}");
        assert_eq!(snapshot["violations"], staged["violations"], "{target}");
        assert_eq!(violations(&snapshot).len(), 1, "{target}");
    }

    for missing in ["--all", "no-such-branch", "HEAD:a.txt"] {
        let snapshot = repo.snapshot(missing);
        assert!(snapshot["error"].is_string(), "{missing}: {snapshot}");
    }
}

#[test]
fn the_first_commit_compares_with_the_empty_tree() {
    let repo = Repo::new();
    let empty = "4b825dc642cb6eb9a060e54bf8d69288fbee4904";
    assert_eq!(repo.snapshot("staged")["tree"], empty);

    repo.write("src/bad.rs", &branches(16));
    assert_eq!(repo.snapshot("staged")["paths"], json!([]));
    let unborn = repo.snapshot("worktree");
    repo.commit();
    let root = repo.snapshot("HEAD");

    for snapshot in [&unborn, &root] {
        assert_eq!(snapshot["base"], "0".repeat(40));
        assert_eq!(snapshot["base_tree"], empty);
        assert_eq!(snapshot["paths"], json!(["src/bad.rs"]));
        assert_eq!(violations(snapshot).len(), 1);
    }
    assert_eq!(unborn["tree"], root["tree"]);
}

#[test]
fn linked_worktrees_and_subdirectories_share_one_repository() {
    let repo = Repo::new();
    repo.write("deep/a.txt", "one\n");
    repo.commit();
    repo.git(&["worktree", "add", "-q", "../linked"]);
    repo.write("top.txt", "outside the subdirectory\n");

    let main = repo.snapshot_in(&repo.root.join("deep"), "worktree");
    let linked = repo.snapshot_in(&repo.dir.path().join("linked"), "worktree");

    assert_eq!(main["paths"], json!(["top.txt"]));
    assert_eq!(main["root"], json!(repo.root));
    assert_eq!(linked["paths"], json!([]));
    assert_eq!(linked["repo"], main["repo"]);
    assert_ne!(linked["root"], main["root"]);
}

#[cfg(unix)]
#[test]
fn a_commit_hook_sees_the_index_of_its_own_commit() {
    let repo = Repo::new();
    repo.write("a.txt", "one\n");
    repo.write("b.txt", "one\n");
    repo.commit();
    repo.write("a.txt", "two\n");
    repo.write("b.txt", "two\n");
    repo.git(&["add", "b.txt"]);

    let out = repo.dir.path().join("hook.json");
    repo.hook(
        "pre-commit",
        &format!(
            "TEST_PROOF_TARGET=staged TEST_PROOF_OUT='{}' exec '{}' --exact child --ignored",
            out.display(),
            std::env::current_exe().unwrap().display()
        ),
    );

    // A partial commit and `-a` each use a temporary index, not .git/index.
    for args in [
        ["commit", "-qm", "partial", "a.txt"].as_slice(),
        &["commit", "-qam", "all"],
    ] {
        repo.git(args);
        let snapshot: Value = serde_json::from_slice(&fs::read(&out).unwrap()).unwrap();
        assert_eq!(snapshot["tree"], repo.git(&["rev-parse", "HEAD^{tree}"]));
        fs::remove_file(&out).unwrap();
    }
}

#[cfg(unix)]
#[test]
fn unusual_paths_are_listed_and_repository_commands_never_run() {
    let repo = Repo::new();
    repo.write("gone.rs", &branches(1));
    repo.commit();
    fs::remove_file(repo.root.join("gone.rs")).unwrap();
    repo.write("-A new\nline.rs", &branches(16));
    std::os::unix::fs::symlink("-A new\nline.rs", repo.root.join("link.rs")).unwrap();

    let ran = repo.dir.path().join("ran");
    let script = format!("touch '{}'", ran.display());
    repo.hook("post-index-change", &script);
    repo.hook("monitor", &script);
    repo.git(&["config", "core.fsmonitor", ".git/hooks/monitor"]);

    let snapshot = repo.snapshot("worktree");
    repo.snapshot("staged");
    assert!(!ran.exists());
    assert_eq!(
        snapshot["paths"],
        json!(["-A new\nline.rs", "gone.rs", "link.rs"])
    );
    let found = violations(&snapshot);
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(found[0].starts_with("-A new\\nline.rs: fn tangled"));

    // The fixture itself must work: plain Git does run the hook.
    repo.git(&["add", "-A"]);
    assert!(ran.exists());
}

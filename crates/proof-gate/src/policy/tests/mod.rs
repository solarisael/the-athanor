use super::{Requirement, encode_command, requirements};
use crate::{Receipt, Record, Verdict};
use std::path::Path;

const CONTRACT: &str = r#"
[[surfaces]]
name = "logic"
paths = ["*.rs", "*.ts"]
require = ["tests"]

[[surfaces]]
name = "ui"
paths = ["*.css", "*.astro"]
require = ["ui"]
artifact_paths = ["src/policy.rs"]

[verifier]
min_files = 3
core_paths = ["crates/host/**"]
"#;

const MUTATION: &str = r#"
[mutation]
command = ["cargo", "mutants", "--in-diff", "{diff}"]
required = true
"#;

/// Files of this crate stand in for artifacts, so no test writes to disk.
fn root() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR"))
}

fn needed(contract: &str, paths: &[&str]) -> Vec<Requirement> {
    let paths: Vec<_> = paths.iter().map(|path| path.to_string()).collect();
    requirements(Some(contract), &paths).unwrap()
}

fn kinds(contract: &str, paths: &[&str]) -> Vec<(String, Option<String>)> {
    needed(contract, paths)
        .into_iter()
        .map(|need| (need.kind, need.surface))
        .collect()
}

fn pair(kind: &str, surface: Option<&str>) -> (String, Option<String>) {
    (kind.into(), surface.map(Into::into))
}

fn receipt(kind: &str, surface: Option<&str>, artifacts: &[&str]) -> Receipt {
    Receipt {
        record: Record {
            repo_key: "repo".into(),
            git_tree_sha: "tree".into(),
            proof_kind: kind.into(),
            verdict: Verdict::Pass,
            command: "tsc --noEmit".into(),
            surface: surface.map(Into::into),
            exit_code: Some(0),
            artifact_paths: artifacts.iter().map(|path| path.to_string()).collect(),
            base_commit_sha: "base".into(),
            base_tree_sha: "base-tree".into(),
        },
        red_to_green: false,
        recorded_at: chrono::DateTime::UNIX_EPOCH,
    }
}

#[test]
fn evidence_must_still_exist_and_reviews_must_cover_the_diff() {
    let mut tree = crate::Snapshot {
        repo_key: "repo".into(),
        root: root().into(),
        git_tree_sha: "tree".into(),
        base_commit_sha: "base".into(),
        base_tree_sha: "different-base".into(),
        paths: vec!["crates/host/lib.rs".into()],
        contract: Some(CONTRACT.into()),
        base_contract: Some(CONTRACT.into()),
        violations: vec![],
    };
    let proofs = [receipt("tests", None, &[]), receipt("verifier", None, &[])];
    let rules = super::for_tree(&tree).unwrap();
    assert!(!crate::Card::evaluate(&tree, &rules, &proofs).passed);
    tree.base_tree_sha = "base-tree".into();
    assert!(crate::Card::evaluate(&tree, &rules, &proofs).passed);

    let missing = receipt("ui", None, &["Cargo.toml/missing.png"]);
    let card = crate::Card::evaluate(&tree, &[], &[missing]);
    assert!(!card.has_evidence);
    assert!(card.line.contains("ui ✗"));
}

#[test]
fn a_tsc_receipt_does_not_prove_css_or_astro() {
    for path in ["src/styles/main.css", "src/pages/index.astro"] {
        let needs = needed(CONTRACT, &[path]);
        assert_eq!(needs.len(), 1);
        let ui = &needs[0];
        assert!(!ui.satisfied(&receipt("tests", None, &["src/policy.rs"]), root()));
        assert!(!ui.satisfied(&receipt("tests", Some("logic"), &[]), root()));
        assert!(ui.satisfied(&receipt("ui", Some("ui"), &["src/policy.rs"]), root()));
    }
}

#[test]
fn a_receipt_counts_for_its_own_surface_or_globally() {
    let need = &needed(CONTRACT, &["src/app.ts"])[0];
    assert!(need.satisfied(&receipt("tests", None, &[]), root()));
    assert!(need.satisfied(&receipt("tests", Some("logic"), &[]), root()));
    assert!(!need.satisfied(&receipt("tests", Some("ui"), &[]), root()));
}

#[test]
fn a_failed_verdict_or_exit_code_never_passes() {
    let need = &needed(CONTRACT, &["src/app.ts"])[0];
    let mut failed = receipt("tests", None, &[]);
    failed.record.verdict = Verdict::Fail;
    assert!(!need.satisfied(&failed, root()));

    let mut nonzero = receipt("tests", None, &[]);
    nonzero.record.exit_code = Some(1);
    assert!(!need.satisfied(&nonzero, root()));
}

#[test]
fn artifacts_must_be_listed_and_present() {
    let ui = &needed(CONTRACT, &["main.css"])[0];
    let accepts = |artifacts: &[&str]| ui.satisfied(&receipt("ui", None, artifacts), root());
    assert!(accepts(&["./src/policy.rs", "Cargo.toml"]));
    assert!(!accepts(&[]));
    assert!(!accepts(&["Cargo.toml"]));
    assert!(!accepts(&["src/policy.rs", "missing.png"]));
    assert!(!accepts(&["src/policy.rs", "src"]));

    let absent = CONTRACT.replace("src/policy.rs", "missing.png");
    let ui = &needed(&absent, &["main.css"])[0];
    assert!(!ui.satisfied(&receipt("ui", None, &["missing.png"]), root()));
}

#[test]
fn verifier_is_needed_at_the_file_threshold_or_on_a_core_path() {
    assert!(kinds(CONTRACT, &["a.md", "b.md"]).is_empty());
    assert_eq!(
        kinds(CONTRACT, &["a.md", "b.md", "c.md"]),
        [pair("verifier", None)]
    );
    assert_eq!(
        kinds(CONTRACT, &["crates/host/README.md"]),
        [pair("verifier", None)]
    );

    let need = &needed(CONTRACT, &["crates/host/README.md"])[0];
    assert!(need.satisfied(&receipt("verifier", None, &[]), root()));
    assert!(!need.satisfied(&receipt("verifier", Some("logic"), &[]), root()));
}

#[test]
fn required_mutation_accepts_only_its_own_command_template() {
    let need = &needed(MUTATION, &["src/lib.rs"])[0];
    let mut proof = receipt("mutation", None, &[]);
    assert!(!need.satisfied(&proof, root()));

    proof.record.command = r#"["cargo","mutants","--in-diff","{diff}"]"#.into();
    assert_eq!(
        proof.record.command,
        encode_command(need.command.as_deref().unwrap())
    );
    assert!(need.satisfied(&proof, root()));
}

#[test]
fn optional_mutation_applies_only_to_surfaces_that_require_it() {
    let optional = MUTATION.replace("true", "false");
    assert!(kinds(&optional, &["src/lib.rs"]).is_empty());

    let scoped = format!(
        "{optional}\n[[surfaces]]\nname = \"rust\"\npaths = [\"*.rs\"]\nrequire = [\"mutation\"]"
    );
    assert!(kinds(&scoped, &["main.css"]).is_empty());
    let need = &needed(&scoped, &["src/lib.rs"])[0];
    assert_eq!(need.surface.as_deref(), Some("rust"));
    assert_eq!(need.command.as_ref().unwrap().len(), 4);
}

#[test]
fn nothing_is_needed_without_a_contract_or_changes() {
    assert!(requirements(None, &["main.css".into()]).unwrap().is_empty());
    assert!(kinds(&format!("{CONTRACT}{MUTATION}"), &[]).is_empty());
}

#[test]
fn contracts_that_would_disable_a_rule_are_refused() {
    let surface = |body: &str| format!("[[surfaces]]\nname = \"a\"\n{body}\n");
    let valid = surface("paths = [\"*.rs\"]\nrequire = [\"tests\"]");
    assert!(requirements(Some(&valid), &[]).is_ok());

    let refused = [
        "surface = []".into(),
        surface("paths = [\"*.rs\"]\nrequires = [\"tests\"]"),
        surface("paths = [\"*.rs\"]\nrequire = []"),
        surface("paths = []\nrequire = [\"tests\"]"),
        surface("paths = [\"[\"]\nrequire = [\"tests\"]"),
        surface("paths = [\"*.rs\"]\nrequire = [\"mutation\"]"),
        valid.replace("\"a\"", "\" \""),
        valid.repeat(2),
        "[verifier]".into(),
        "[verifier]\nmin_files = 0".into(),
        "[mutation]\nrequired = true".into(),
        "[mutation]\ncommand = []\nrequired = true".into(),
        "[mutation]\ncommand = [\"cargo\"]".into(),
    ];
    for contract in refused {
        assert!(requirements(Some(&contract), &[]).is_err(), "{contract}");
    }
}

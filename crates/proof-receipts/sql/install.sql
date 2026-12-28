CREATE TABLE IF NOT EXISTS proof_receipts (
    repo_key text NOT NULL,
    git_tree_sha text NOT NULL,
    proof_kind text NOT NULL,
    verdict text NOT NULL CHECK (verdict IN ('pass', 'fail')),
    command text NOT NULL,
    surface text,
    exit_code integer,
    artifact_paths text[] NOT NULL,
    base_commit_sha text NOT NULL,
    base_tree_sha text NOT NULL,
    red_to_green boolean NOT NULL,
    recorded_at timestamptz NOT NULL,
    PRIMARY KEY (repo_key, git_tree_sha, proof_kind),
    CHECK (NOT red_to_green OR (verdict = 'pass' AND git_tree_sha <> base_tree_sha))
);

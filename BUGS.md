# Bug reports

Use the [issue tracker](https://github.com/solarisael/the-athanor/issues) for current status. Earlier reports describe different implementations; a rewrite alone is not evidence that a defect is fixed.

## Before filing

- For missing memories, check the room, operator, backend and [visibility rules](docs/RETRIEVAL.md). Compare an explicit `recall` with `prepare_context`; they have different budgets.
- For missed lesson triggers, record the project, surface, Recall policy and whether the Host answered. For a false block, include a minimal, non-sensitive input and the lesson ID.
- For latency or session drift, separate Host time from model time. Include corpus size, embedding configuration, session length and a repeatable query. Do not compare a cold start with a warm run.
- For installation or adapter failures, give the OS, architecture, version, install method, harness and exact failing step.

Include the expected and observed results, revision, minimal reproduction and redacted error. Never attach a real room archive, bearer token or database URL. For security issues follow [private reporting guidance](docs/SECURITY.md#report-a-vulnerability).

[Known boundaries](docs/LIMITATIONS.md) · [Verification recipes](docs/EVIDENCE.md) · [Roadmap](docs/ROADMAP.md)

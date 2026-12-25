# Athanor workspace search

This optional Node adapter searches local repository files with `@zvec/zvec-grep` and local Ollama Nemotron embeddings.
It does not query or modify Vault, AKASHA, canon, or the Athanor Host.

## Requirements

- Node.js `24` or later.
- Local Ollama serving `http://127.0.0.1:11434/api/embed` with this model installed:

```text
hf.co/zenmagnets/Nemotron-3-Embed-1B-Q4_K_M-GGUF:latest
```

To index with the GPU of another machine, open a tunnel to its Ollama and set `ATHANOR_WORKSPACE_SEARCH_OLLAMA_PORT` to the local port of the tunnel.
The host is always `127.0.0.1`. Both machines must have the same model.

## Build and run (cross-platform)

Install dependencies and compile TypeScript from `adapters/workspace-search`:

```sh
cd adapters/workspace-search
npm ci
npm run build
```

Run CLI commands with Node directly:

```sh
node dist/cli.js index --root /path/to/my-repository
node dist/cli.js search --root /path/to/my-repository --query "Which module owns request cancellation?"
node dist/cli.js status --root /path/to/my-repository
node dist/cli.js server
```

Equivalent `npm` scripts are `npm run index`, `npm run search`, `npm run status`, and `npm start` (which runs `node dist/cli.js server`).

## Install for OMP on Windows

On Windows, run the installer from the repository root:

```powershell
pwsh -NoProfile -File adapters/workspace-search/install.ps1
```

The installer builds the package, stores a SHA-256 archive under `~/.omp/tools/athanor-workspace-search/archives`, installs pinned dependencies, and writes the `zvec_grep` stdio entry (`args: [<cli.js>, "server"]`) into `~/.omp/agent/mcp.json`.
Restart OMP after installation to load the server.

## CLI subcommands

Every subcommand except `server` and `help` prints one JSON object to stdout.
Exit codes are `0` for success, `1` for operation failure, and `2` for invalid arguments.

| Subcommand | Purpose |
|---|---|
| `index` | Build or update the index for one absolute `--root`. Progress logs go to stderr. |
| `search` | Run hybrid, lexical (`--fts`), or semantic (`--vector`) queries against an existing index. |
| `status` | Show index identity, model match, and filesystem freshness counts with small samples. |
| `server` | Start the MCP server on stdio. Takes no arguments; errors write to stderr. |
| `help` | Print command usage and flag syntax (`--help` after any command shows its flags). |

Warning: `index --rebuild` discards the existing derived index and rebuilds it from scratch.
Use `--rebuild` only when you explicitly need a fresh index.

## Behavior and limits

- **Explicit indexing.** `search` never creates an index. A missing index returns `INDEX_MISSING`. There is no daemon or background file watcher.
- **Freshness.** Ordinary searches do not scan the workspace. Each returned item reports `fresh` or `possibly_stale`. Pass `--auto-update` (or `autoUpdate: true`) to refresh inline before searching; this blocks and holds a write lock.
- **Result bounds.** `search` returns 5 hits per query group by default (`--limit` up to `50`). Each excerpt caps at `2000` characters and sets `contentTruncated` when clipped.
- **Embedding profile.** Nemotron runs with `2048` dimensions, a `4096`-token context window, `query: ` and `passage: ` prefixes, batch size `16`, and a `1024`-token chunk budget. `truncate: false` ensures oversized inputs fail visibly instead of clipping silently.
- **Discovery workflow.** Use workspace search to locate files and symbols, then use native grep and file reads for exact inspection.

## MCP tools

The `server` subcommand exposes three stdio MCP tools (`src/mcp.ts`).
Each tool runs in an isolated worker process (`src/worker.ts`) so native file handles release cleanly on failure.

| Tool | Purpose |
|---|---|
| `zvec_grep_search` | Search an indexed absolute root and return ranked file and line evidence. |
| `zvec_grep_index` | Build or update an index on disk (blocking; use the CLI for long initial builds). |
| `zvec_grep_status` | Return index identity, model status, and freshness counts. |

## Test

Run the Node test suite from `adapters/workspace-search`:

```sh
cd adapters/workspace-search
npm test
```

Licensed under Apache-2.0; see [NOTICE](./NOTICE).

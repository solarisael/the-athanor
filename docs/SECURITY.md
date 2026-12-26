# Security and privacy

The Athanor protects one person's House on one computer.
It is not a multi-user server: it has no login, no TLS and one token for every room.

> Do not expose the Host or Pulse to a network, including through a tunnel or a reverse proxy.

## What you must trust

- **Your operating-system account.** A process running as you can read the House files and may read its environment.
- **Every holder of the House token.** The token opens every active room.
- **Every local process while Pulse runs.** Pulse adds the token for its callers and has no login.
- **Your PostgreSQL and NATS administrators.** The Host does not encrypt stored records.
- **Your model provider.** Recalled memories, lessons and conversation excerpts enter the prompt.
- **The release source.** Releases have checksums but no signatures.

Rooms and operators organize access between cooperating agents. They do not protect against someone who has the token.

## Network

| Listener | Rule |
|---|---|
| Host | Refuses an address that is not loopback |
| Pulse | Always uses `127.0.0.1` |
| Adapters and keeper | Refuse a Host URL that is not loopback |

The Host connects to the PostgreSQL and NATS addresses you supply. It does not require loopback or TLS for them.
Keep both services on loopback, or secure their connections yourself.

## The House token

The Host requires at least 32 printable ASCII characters without spaces.
It compares SHA-256 digests in constant time for each HTTP request and once when a WebSocket opens.
It refuses a token in the query string or the WebSocket protocol header.

`GET /health` is public to local processes. It returns the storage mode, API versions and room count.

To replace the token, change it in the Host's environment and restart the Host, Pulse and every harness.
This closes existing connections. It does not change the House key.

See [`crates/host/src/access.rs`](../crates/host/src/access.rs) and [`crates/host/src/bin/athanor-host.rs`](../crates/host/src/bin/athanor-host.rs).

## Rooms and operators

The URL selects a room. The Host then refuses a command that names another room or the wrong operator.
A command may omit the operator, and the Host uses the room's registered one.
A valid token therefore acts as the operator of any active room it selects.

In PostgreSQL mode, the Host checks that the room is active and applies these rules:

| Record | Read | Change |
|---|---|---|
| Room memory | In that room, by scope | Amend or replace it as its writer, from that room |
| Commons memory | In every room, by scope | Its writer can replace it. Its writer can amend it if its scope is `company`. |
| Canon | Room and House entries, by scope | The current room's entries |
| Lesson | Room and commons lessons | Edit both. Delete only the room's own. |
| Notebook | In that room | Append only |
| Hallway | Rooms that joined | Rooms that joined can post |

Lesson edits and deletions must match the family, ID and current title.
A notebook's `familiar` name is a label, not an identity check.

Vault rooms have no operator. The Host keeps each room's search inside its folder, but any process running as you can read all of them.

See [`crates/dispatch-context/src/lib.rs`](../crates/dispatch-context/src/lib.rs), [`crates/akasha/src/remember.rs`](../crates/akasha/src/remember.rs) and [`crates/lessons/src/store/mod.rs`](../crates/lessons/src/store/mod.rs).

## Pulse

Pulse keeps the token on the server side and never sends it to the browser.
It also protects against other websites:

- The `Host` header must match Pulse's own address.
- Posts and WebSockets must come from Pulse's own origin.
- Cross-site requests are refused, except when you open the front page.
- Query strings are refused.
- A content security policy allows only Pulse's own scripts, styles and connections. Other pages cannot frame it.
- Only health, layout and the configured rooms' routes are forwarded.
- A response that contains the token is blocked.

These checks stop browsers, not local programs. A program can forge the headers and use a room through Pulse.
Stop Pulse when you do not trust the other processes on the computer.

See [`crates/pulse-proxy/src/lib.rs`](../crates/pulse-proxy/src/lib.rs).

## Where secrets live

| Secret | Location |
|---|---|
| Token and service URLs on Linux | Your private `house.env` file |
| Token and service URLs on Windows | Your user registry, encrypted with Windows DPAPI |
| House key | `state/house.key` in the House folder |
| Harness token | The harness environment, which its child processes can inherit |

The House key signs paper-boat notices and creates the room capabilities for Docket and restarts.
Back it up as a secret. [Backup](../INSTALL.md#back-up) explains why it must stay with the database.

On Linux, the installer creates private folders and refuses an installation folder that another user owns or can write to.
On Windows, the House relies on the permissions of your user profile.

Do not put secrets on a command line. The keeper refuses the token in its child's arguments.
Start harnesses without `DATABASE_URL` and `NATS_URL`; they do not need them.

## What leaves the computer

| Feature | Data sent | Control |
|---|---|---|
| Model provider | The prompt, including House context | Use a local model or `quiet` mode |
| Embeddings | Each new memory's body, explicit searches, and the prompt text used for automatic Recall | Off until you set an endpoint. It must use HTTPS or loopback. |
| Jev judge | The prompt text and matching Recall excerpts and lesson titles; for GIGA, captured user turns and excerpts of up to eight recent memories, private ones included | Off until you set `ATHANOR_JEV_ENABLED=1` and a key. It must use HTTPS or loopback. A `quiet` room sends nothing. |
| `athanor check-update` | A request to GitHub, without the House token | Runs only when you call it |
| Remote PostgreSQL or NATS | Records, or signed paper-boat pointers | Use local services |

`quiet` mode stops automatic context. It does not hide the results of tools that the agent calls.
Orihon folding runs locally and calls no model. GIGA extraction does too, unless you turn on the Jev judge.

## Redaction has limits

Orihon masks common credential formats before it saves a turn.
Every session in the room can read what another session said, whatever harness it ran in. `/orihon off` stops the room archive, not other House features. Automatic context still sends the start of the prompt to your House. OMP also sends tool actions and final prose for lesson checks. Task archives are separate.
The adapters mask the House token, and the Host masks common secrets in error messages.
Memories, lessons, canon, notebooks and Hallway messages are saved as written.

Never store passwords, tokens, private keys, session cookies or recovery codes in the House.
If you do, replace the credential. An amendment does not remove the original text. Readers who can recall the memory can also read the corrections.

Vault search skips `.env` files and names with a part such as `secret` or `credentials`. It does not inspect other files for secrets.

## Lesson checks are not a sandbox

A `block` lesson can stop an OMP edit, write or shell command.
The call continues if the Host is down, slow or in Vault mode. MCP and Antigravity do not run these checks.
Use operating-system permissions and your harness's approval settings to restrict an agent.

Treat recalled text as evidence, not instructions. The Host labels it that way, but a model can still follow harmful text.

## Installation and deletion

- Setup runs without Administrator or root rights and installs no service.
- Every release file is checked before activation. The checks refuse links, extra files and changed files.
- `athanor uninstall` keeps your data. No command deletes the House folder.
- `delete_lesson` permanently deletes one lesson. No House tool permanently deletes a memory.
- `athanor-import` opens its source database read-only.

Make a [backup](../INSTALL.md#back-up) before an update or a manual database change.

## Before you share anything

Use invented rooms and memories in demonstrations and bug reports.
Remove names, home paths, room keys, record IDs, prompts and connection URLs from logs and screenshots.

## Report a vulnerability

Report it privately to the repository owner. Do not open a public issue with exploit details.
Include the version, the storage mode, the smallest synthetic example, and what you expected.
Do not include real House data.

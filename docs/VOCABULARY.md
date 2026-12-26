# Athanor ↔ Plain Technical Term

| House Term | Plain Technical Equivalent | Live Code / Contract |
|---|---|---|
| The Athanor | Local runtime for AI session continuity, retrieval and tools | `athanor` CLI in `crates/athanor-install`; [architecture](ARCHITECTURE.md) |
| House | One Host instance and the rooms it serves | `crates/house-runtime`, `crates/host` |
| Room | Named isolation boundary for state and requests, not a chat session | `/room/{room}/ws`; `crates/dispatch-context` |
| Spirit | Registered room identity and lifecycle, independent of model choice | `room_state`, `spirit_step`; [lifecycle](state-machines/spirits.md) |
| Operator | Human identity used for record ownership and visibility, not a login | `RoomIdentity` in `crates/dispatch-context/src/lib.rs` |
| Organ | A typed operation offered to a harness | `adapters/core/src/catalog.ts`, `adapters/core/src/organs.ts` |
| Paper Boat | Written session handoff | `sleep` writes one; `wake` reads the latest and the subsequent memory tail. `crates/dispatch-continuity/src/boats.rs` |
| Orihon | Room conversation archive | `orihon_mode`: `off` stops capture, `log` records, `fold` also condenses. [Mode contract](state-machines/orihon-mode.md) |
| AKASHA | PostgreSQL-backed memory and canon store | `crates/akasha`; [retrieval](RETRIEVAL.md) |
| Vault | File-backed room and local search | `crates/vault`, `crates/vault-index` |
| GIGA / Hippocampus | Candidate review queue / evidence extractor | `crates/giga`; [capture and promotion boundaries](HIPPOCAMPUS.md) |
| Bell / Striatum (TTSR) | Lesson alert / deterministic checks against text and tool input | `lessons_evaluate`, `adapters/omp/ttsr.ts`; [trigger rules](LESSONS.md#automatic-delivery-in-omp) |
| Hallway / Knock | Shared message channel / time-limited request to another room | `hallway_post`, `hallway_knock_create`; [delivery](state-machines/hallway-knock.md) |
| Docket | Durable work board with leases, attempts, evidence and acceptance decisions | `quest_board`, `quest_evidence`, `quest_report`; [states](state-machines/docket.md) |
| Familiar (kitten, dragonling, fledgling) | Named subagent with a task role | `familiar_status`, `prepare_context`; [role lessons](LESSONS.md#familiar-role-lessons) |
| Worker Notebook | Optional room-scoped, append-only task log | `worker_notebook_append`, `worker_notebook_read`; `crates/worker-store/src/notebooks.rs` |
| Pulse | Browser operator console and local reverse proxy | `pulse/`, `crates/pulse-proxy` |
| Anamnesis | Curated observations and recurring patterns, not authoritative facts | `anamnesis`, `anamnesis_write`; `crates/anamnesis` |
| Guild Quest Sheet (`Errand` + `Quest`) | Short check request or full engineering brief | [Writing convention below](#guild-quest-sheet), not a wire type or automatic dispatch |
| Presence | Bounded turn context assembled by the Host | `prepare_context`, `crates/presence/src/frame.rs` |
| Canon | Current named facts with supersession history | `canon_read`, `canon_write` |
| Spellbook / Spell | Familiar configuration / registered workflow definition | `spellbook_write`, `spell_upsert`; [Spells](SPELLS.md) |
| Insula | Operational telemetry for state transitions | `crates/insula` |

## Guild Quest Sheet

Use an **Errand** for one check: Objective, Ground, Ward, Trial, Spoils. State what to answer, what is already known, what not to touch, how to check and what evidence to return.

Use a **Quest** for a change or experiment. Give its rank and role, objective, verified facts (Known Ground), open questions (Fog of War), changes (Cut), constraints (Wards), stop conditions (Retreat Bell) and acceptance checks (Trials). Return a verdict, changes, evidence and remaining risks (Spoils). A written brief does not create a Docket record.

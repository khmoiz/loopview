# ADR 0001: Hermes sessions as a loopview source

Status: proposed
Ticket: #151 (milestone v0.9.0)

## Decision

Read Hermes sessions with a bundled `rusqlite` in read-only mode. Query only session metadata columns. Gate every read on the `schema_version` value. Ship this in v0.10.0 if the owner accepts the size cost below.

## Context

The orchestrator ran about 80 Hermes workers. loopview showed none of them.

Hermes keeps sessions in a SQLite database named `state.db` in the Hermes home directory. The database runs in WAL mode. Its `schema_version` table holds one integer: 33, on the measured install. Hermes runs schema migrations on open, so the version changes across Hermes releases.

## Options

| Option | Binary cost | Build cost | Runtime need | Schema coupling | Verdict |
|---|---|---|---|---|---|
| A. Bundled `rusqlite` | +1.99 MB | about 28 s extra | none | direct: we read columns | **chosen** |
| B. `sqlite3` CLI process | none | none | `sqlite3` on PATH | direct: we parse CLI output | rejected |
| C. Hermes JSON export | none | none | `hermes` on PATH | none: Hermes owns the format | fallback |
| D. Do not support | none | none | none | none | rejected |

### A. Bundled rusqlite

- Measured on macOS, release profile, `cargo build --release`:
  - baseline (`loopview` 0.8.0): 3,162,720 bytes
  - with `rusqlite = { version = "*", features = ["bundled"] }` and one call: 5,149,376 bytes
  - delta: +1,986,656 bytes (+62.8%)
- Build time: the rusqlite build added about 28 s wall time with the other dependencies already cached. The baseline build (14.6 s) compiled ratatui cold, so the two build times are not directly comparable. A clean-cache comparison is not measured.
- Works on macOS, Linux and Windows with no user install. The bundled C source needs a C compiler. Rust toolchains supply one, but the Windows build is not tested here.
- Read-only open with `mode=ro` worked on the live database in this check.

### B. `sqlite3` CLI process

- Zero binary cost. Output parsing is fragile: a new column or a quoting change breaks it.
- `sqlite3` is present by default on macOS (`/usr/bin/sqlite3`, 3.51.0 here). It is not verified as default on Linux or Windows in this check. Users on those systems must install it.
- Spawns one process per refresh.

### C. Hermes JSON export

- `hermes sessions export --format jsonl -` writes JSONL to stdout. Filters exist (`--newer-than`, `--source`, `--cwd`, `--model`).
- Export includes message content by default. loopview needs metadata only. The export path reads more data than the viewer uses.
- Each refresh pays the cost of an export run. Hermes must be on PATH.
- Strength: the format belongs to Hermes. It does not break on schema change.
- Keep this as the fallback when the owner rejects the 2 MB cost.

### D. Do not support

- Leaves the orchestrator and worker sessions invisible. This is the gap the ticket names.

## Schema of `state.db` (names and types only)

This check ran `.schema` on a live database. It did not read row content.

- Tables: 50 or more, including `sessions`, `messages`, `schema_version`, `state_meta`, FTS tables, and gateway tables.
- `sessions`: `id TEXT`, `source TEXT`, `model TEXT`, `started_at REAL`, `ended_at REAL`, `title TEXT`, `cwd TEXT`, `message_count INTEGER`, `tool_call_count INTEGER`, `input_tokens INTEGER`, `output_tokens INTEGER`, `estimated_cost_usd REAL`, `last_activity_at REAL`, `archived INTEGER`, `hidden INTEGER`. The table has about 70 columns. The list above is the set loopview needs.
- `messages`: `id INTEGER`, `session_id TEXT`, `role TEXT`, `timestamp REAL`, `tool_name TEXT`, `tool_calls TEXT`, `active INTEGER`. Also `content`, `reasoning`, `api_content`, `system_prompt`. Never select these.
- `schema_version`: one column, `version INTEGER`.

## Stability

- Hermes changes the schema across releases. Triggers refuse some deletes after a downgrade.
- Gate: read `schema_version`. If the value is not in the list loopview knows, show "Hermes schema N not supported" and skip the source. Do not guess.
- Read-only open: `file:<path>?mode=ro`. This check showed the open works while Hermes runs. Do not use `immutable=1`. It ignores WAL content.

## Privacy

- Select metadata columns only. Never select `content`, `reasoning`, `api_content`, `system_prompt`, `tool_calls` argument text or `model_config`.
- Do not copy rows, ids, titles, paths or prompts into the repo, tests, fixtures, logs or PR text. Use invented fixtures.
- Do not print the Hermes database path in UI or logs. Show a label such as "Hermes" only.

## Consequences

- Adds one dependency (`rusqlite`, bundled) and about 2 MB to the binary.
- Adds a source module and a schema-version gate. Tests use an invented fixture database. The test builds it in a temp folder.
- Keeps the read-only promise. loopview opens the database `mode=ro` and never writes.
- Forces a re-check of the schema gate on every Hermes release that changes `schema_version`.

## Open items

- Owner call: accept +2 MB and the new dependency, or pick option C.
- Windows bundled build: not tested. The v0.10.0 CI runs it on Windows before release.
- Clean-cache build time: not measured. Measure in v0.10.0.

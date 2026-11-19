# loopview

Read-only terminal viewer for the loop health metrics. It shows whether the build loop is effective, where it fails, and whether it is green.

loopview reads two JSON files: the one that `python3 -m loop metrics` writes, and the one that `python3 -m loop flow --board <name>` writes (`runs/loop/flow/<board>.json`, for the Flow tab). It never runs Python, never reads the board database, the traces or `career/`, and never writes a file. It makes no network calls.

## Owner quick start

Run these commands from the repository root. Each one exits 0 when its data is complete.

```sh
.venv-career/bin/python -m loop usage --card t_xxxxxxxx   # token spans for one card; repeat per card. Exit 1 lists runs with no session data.
python3 -m loop metrics                                    # writes runs/loop/metrics/latest.json and a .md report
python3 -m loop flow --board jobhunter                     # writes runs/loop/flow/jobhunter.json (the Flow tab)
loopview/target/release/loopview                           # terminal viewer: ? shows the keys, q quits
loopview/target/release/loopview --plain                   # plain summary, then exit
loopview/target/release/loopview --json                    # the Flow data as one JSON object, then exit (the orchestrator's read)
```

`hermes loop view --json` runs the same `--json` command in the repository and returns its output and exit code.

| Metric | Red when | What it means | The one action |
|---|---|---|---|
| `pass_at_1` | Below 0.4 | Share of done cards whose first review passed. | Filter Cards to red (page 2), read the causes (page 4), and send each rework through the orchestrator. |
| `unhooked_actions` | Above 5 | Worker and reviewer actions after hook install that no hook recorded. | Run `hermes -p <profile> hooks doctor` for each worker and reviewer profile. If all are healthy, keep the count as the baseline. |
| `done_without_ack` | Above 0 | Done cards with a loop record and no ack. | Run `python3 -m loop --board jobhunter next <task id>` for each card in the baseline list, and fix its record. |

`escalation_rate` (green) and `schema_fault_rate` (unknown, no data) need no action now.

Known red baseline (run of 2026-11-16 03:00, overall red):
- `done_without_ack` is 6. Five legacy cards have no ack: CARD (t_xxxxxxxx), CARD (t_xxxxxxxx), CARD (t_xxxxxxxx), CARD (t_xxxxxxxx) and CARD (t_xxxxxxxx).
- The sixth, CARD (t_xxxxxxxx), was accepted without a loop ack at 02:25 on 2026-11-16.
- `unhooked_actions` is 84. It counts all actions since hook install. The owner has not chosen a time filter, so this red stays until then.
- `pass_at_1` read 0.152 (red) at 02:57 and 0.707 (green) at 03:00. The code in `loop/metrics.py` has uncommitted changes, so the value follows the working tree until they are committed.

## Build and run

Build once from the repository root. If `cargo` is not on `PATH`, run `source ~/.cargo/env` first.

```sh
cargo build --release --manifest-path loopview/Cargo.toml
```

Workers and reviewers build into their own target dir, never into `loopview/target/`:

```sh
CARGO_TARGET_DIR=runs/loop/<card id>/target cargo build --release --manifest-path loopview/Cargo.toml
runs/loop/<card id>/target/release/loopview --plain
```

Only the engine builds `loopview/target/release` after it commits a loopview change.

From the repository root, the default path works:

```sh
loopview/target/release/loopview                          # reads runs/loop/metrics/latest.json
loopview/target/release/loopview --plain                  # plain summary, then exit
```

From `loopview/`, pass the file. The default path is relative to the current folder:

```sh
./target/release/loopview --file ../runs/loop/metrics/latest.json
./target/release/loopview --file ../runs/loop/metrics/latest.json --plain
```

`loopview | cat` prints the plain summary, because stdout is not a terminal.


Toolchain: Rust 1.100. Crates (exact pins in `Cargo.toml`): ratatui 0.30.2 (crossterm backend), crossterm 0.29.0, clap 4.6.7, serde_json 1.0.154.

## Keys

| Key | Action |
|---|---|
| `1` to `9` | Jump to a page |
| `Tab` / `Shift-Tab` | Next or previous page |
| `Up` / `Down`, `j` / `k` | Move the selection (on Flow: scroll the page) |
| `g` (Flow) | Cycle the group: all groups, then each group (LOOP, P2, P3...) |
| `Enter` | Open the selected row (see below) |
| `Backspace` | Back to the previous page |
| `s` (Cards) | Sort: worst state or card id |
| `f` (Cards) | Cycle the filter: all, red, amber, green, open, then each role |
| `r` | Reload both files |
| `?` | Show the keys (`?` or `Esc` closes it) |
| `q` or `Esc` | Quit |

Enter rules: a card row opens Cards on that card. A role row opens Cards filtered to that role. A job row opens Resumes.

## Pages

1. **Flow**: the loop as a wire of boxes (see below).
2. **Health**: overall state, then each metric ranked worst first, with value, threshold and state. Data age turns amber after 24 h.
3. **Cards**: card list, and the selected card's trail (oldest first), tokens and cost. Cost shows `unknown` when the file has no actual cost.
4. **Roles**: executors and reviewers, and tokens per model.
5. **Failures**: rejection causes (bar chart), faults and audit counts, and the findings list.
6. **Tokens**: top 10 cards and jobs, tokens per role, model and job step, and tokens per try (sparkline).
7. **Resumes**: pass rate and review rounds per writer model, and tokens per job.
8. **Apps**: fill errors, application status per platform, accounts, mail and captcha solve rates.
9. **Models**: one row per served model from the metrics `models` section, with runs, cards, tokens and a Flags column. A flag such as `fallback from <model>` means the profile was configured for another model.

A section with no data shows one line that names the fix.

## Flow

The Flow tab reads `runs/loop/flow/<board>.json` (`--board`, default `jobhunter`; `--flow <path>` reads another file). It reloads the file every 5 seconds and never writes it. The header shows the board.

- **The wire**: nine boxes in order: orchestrator, release, worker, receipt, reviewer, verdict, refresh, ack, done. Each box shows its count and its cards, one line per card: `P3-F7 worker-haiku · claude-haiku-5-5 · 4m` (code, profile, served model, time in the stage). Long words break at hyphens and slashes, never inside a word.
- **Lit**: a box with work has double borders and bold text. The wire is lit up to the furthest lit box.
- **Pulse**: one bright `●` runs along the lit wire from the orchestrator to the furthest lit box, one cell per 250 ms tick.
- **Narrow terminals**: at 80 columns the boxes wrap to two rows, joined by a wire down the right side and back along the gap.
- **Side boxes**, not on the wire: engine (last cycle and last events), watch, advisor (Fable runs) and owner (cards waiting for you). Each lists its cards, or says `no cards`.
- **Groups**: one wire per group when the file has several. The default shows every group stacked. `g` then shows one group at a time, and a further `g` after the last group returns to all.
- **Scrolling**: when the page is taller than the screen, `Up`/`Down` scroll it.
- **Missing file**: one line that names the path and `python3 -m loop flow`. A failed reload keeps the last good read and says so.


## Colour

- Dark terminal. Text `#D4D7DC`, labels `#8B929C`, box lines `#3A3F47`.
- One accent: teal `#5FAFAF` for the selected tab and row.
- States only: ok `#87AF87`, warn `#D7AF5F`, danger `#E07070`. Colour is on the state symbol and word only.
- Every state has a symbol and a word: `● green`, `▲ amber`, `✕ red`. Missing data shows `· unknown` in dim text, not as a warning.
- Truecolor when `COLORTERM` is `truecolor` or `24bit`. Otherwise the nearest 256-colour entry.
- `NO_COLOR` (set and not empty) removes all colour codes. Symbols, words and reverse video stay.

## Gaps in the metrics file

The viewer shows what the file gives. These are not in the file yet:

- **Newest-activity sort.** The file has no time per card. `s` sorts by worst state or by card id.
- **Card titles.** The file has card ids only. The Cards list has no title column.
- **Rejection cause per card.** The file gives causes in total. The trail footer says `no data`.
- **Board name.** The file does not carry it. The header uses `--board` (default `jobhunter`) as a label.
- **Trail order.** Receipts and refreshes are rebuilt from counts. Verdict order is exact.

Adding a `last_activity` time and a card `title` to `loop/metrics.py` closes the first two gaps. That is a change outside this crate.

## Tests

```sh
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
```

- `tests/data.rs`: parsing (good file, missing section, truncated JSON), ranking, card states, trail, time parsing, the models block, the flow file, and the board name check.
- `tests/render.rs`: ratatui `TestBackend` renders. Health finds the overall state. Cards sort and filter keys. `NO_COLOR` leaves no colour. Every page renders at 80 columns. Enter and Backspace. Flow: the wire and its boxes, lit boxes, the pulse moving one cell per tick, side boxes, group keys, the 80-column two-row wire, scrolling, the missing-file and failed-reload lines. Models: the fallback row.
- `src/ui.rs` unit tests: word wrap, the column grid, and the wire at 130 and 80 columns.
- `tests/cli.rs`: `--plain`, piped output, `--help`, `--version`, and the one-line errors with exit 1.

Fixtures in `tests/fixtures/` use invented numbers and ids only.

## Exit codes

| Code | Meaning |
|---|---|
| 0 | Success |
| 1 | The file is missing or not a metrics file. One line on stderr names the path and the fix. |

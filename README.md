# loopview

Read-only terminal viewer for the loop health metrics. It shows whether the build loop is effective, where it fails, and whether it is green.

loopview reads one JSON file that `python3 -m loop metrics` writes. It never runs Python. It never reads the board, the traces or `career/`. It never writes a file. It makes no network calls.

## Build and run

```sh
cargo build --release
./target/release/loopview                      # reads runs/loop/metrics/latest.json
./target/release/loopview --file PATH          # read another metrics file
./target/release/loopview --plain              # plain summary, then exit
./target/release/loopview | cat                # stdout is not a terminal: plain summary
```

Toolchain: Rust 1.100. Crates (exact pins in `Cargo.toml`): ratatui 0.30.2 (crossterm backend), crossterm 0.29.0, clap 4.6.7, serde_json 1.0.154.

## Keys

| Key | Action |
|---|---|
| `1` to `7` | Jump to a page |
| `Tab` / `Shift-Tab` | Next or previous page |
| `Up` / `Down`, `j` / `k` | Move the selection |
| `Enter` | Open the selected row (see below) |
| `Backspace` | Back to the previous page |
| `s` (Cards) | Sort: worst state or card id |
| `f` (Cards) | Cycle the filter: all, red, amber, green, open, then each role |
| `r` | Reload the file |
| `?` | Show the keys (`?` or `Esc` closes it) |
| `q` or `Esc` | Quit |

Enter rules: a card row opens Cards on that card. A role row opens Cards filtered to that role. A job row opens Resumes.

## Pages

1. **Health**: overall state, then each metric ranked worst first, with value, threshold and state. Data age turns amber after 24 h.
2. **Cards**: card list, and the selected card's trail (oldest first), tokens and cost. Cost shows `unknown` when the file has no actual cost.
3. **Roles**: executors and reviewers, and tokens per model.
4. **Failures**: rejection causes (bar chart), faults and audit counts, and the findings list.
5. **Tokens**: top 10 cards and jobs, tokens per role, model and job step, and tokens per try (sparkline).
6. **Resumes**: pass rate and review rounds per writer model, and tokens per job.
7. **Apps**: fill errors, application status per platform, accounts, mail and captcha solve rates.

A section with no data shows one line that names the fix.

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
- **Board name.** The file does not carry it. The header uses `--board` (default `jobhunter-loop`) as a label.
- **Trail order.** Receipts and refreshes are rebuilt from counts. Verdict order is exact.

Adding a `last_activity` time and a card `title` to `loop/metrics.py` closes the first two gaps. That is a change outside this crate.

## Tests

```sh
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
```

- `tests/data.rs`: parsing (good file, missing section, truncated JSON), ranking, card states, trail, time parsing.
- `tests/render.rs`: ratatui `TestBackend` renders. Health finds the overall state. Cards sort and filter keys. `NO_COLOR` leaves no colour. Every page renders at 80 columns. Enter and Backspace.
- `tests/cli.rs`: `--plain`, piped output, `--help`, `--version`, and the one-line errors with exit 1.

Fixtures in `tests/fixtures/` use invented numbers and ids only.

## Exit codes

| Code | Meaning |
|---|---|
| 0 | Success |
| 1 | The file is missing or not a metrics file. One line on stderr names the path and the fix. |

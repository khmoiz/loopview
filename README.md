# loopview

[![ci](https://github.com/khmoiz/loopview/actions/workflows/ci.yml/badge.svg)](https://github.com/khmoiz/loopview/actions/workflows/ci.yml)
[![license: MIT](https://img.shields.io/badge/license-MIT-5FAFAF.svg)](LICENSE)

A terminal dashboard for a team of coding agents. It shows which task each agent holds, which tasks are stuck and why, what waits on you, and what the run costs in tokens.

![loopview showing the demo board: three lanes of cards moving from queue to done, then the token and queue pages](docs/demo.gif)

The recording uses the built-in demo board. Every name and number in it is made up.

## Try it

You need a recent stable Rust toolchain from [rustup.rs](https://rustup.rs). I build with Rust 1.100.

```sh
cargo install --git https://github.com/khmoiz/loopview
loopview --demo
```

`--demo` needs no data files. It writes three small JSON files to a new folder in your temp directory, opens them, and deletes the folder at exit. Press `?` for the keys and `q` to quit.

To run from a clone instead:

```sh
git clone https://github.com/khmoiz/loopview
cd loopview
cargo run --release -- --demo
```

### By machine

| Machine | Terminal | Notes |
|---|---|---|
| macOS | Terminal, iTerm2, Ghostty, kitty | Works as is. |
| Linux | any terminal with UTF-8 | `cargo` needs a C linker: `sudo apt install build-essential` on Debian and Ubuntu. |
| Windows | Windows Terminal | Use Windows Terminal, not the old console: the screen uses box-drawing and symbol characters. Install Rust with `rustup-init.exe`. |

Colour: loopview uses 24-bit colour when `COLORTERM` is `truecolor` or `24bit`, and the nearest 256-colour entry otherwise. Set `NO_COLOR=1` to remove colour; every state also has a symbol and a word, so nothing is lost.

No terminal at all (a script, a CI log, a pipe): `loopview --demo --plain` prints a text summary and exits, and `loopview --demo --json` prints the flow data as one JSON object.

CI builds and tests each commit on Linux, macOS and Windows.

## What it is for

I run a build loop where one large model plans the work as cards on a task board, cheaper models write the code, and reviewer models accept or reject each card. The loop runs for hours without me.

A task board shows me where the cards are. It does not show me the things I need to know when I come back:

- Is a worker running, or did it stop twenty minutes ago and nobody noticed?
- Which cards wait on a decision from me, and for how long?
- How often does a first try pass review, and what are the causes when it does not?
- Which model served each run? Did a profile fall back to another model without telling me?
- Where did the tokens go?

loopview answers these on one screen. It only reads. It cannot start, stop or change anything in the loop, so it is safe to leave open next to a running system.

[Use cases](docs/USE-CASES.md) has an example of each answer, and an honest comparison with four related tools: what they do better, and what only loopview shows.

## Pages

| Key | Page | Shows |
|---|---|---|
| `1` | Flow | One lane per card group, from queued to done. Running, stuck and owner-queue cards are marked on the lane and listed below with the reason and the next step. |
| `2` | Health | Each health metric with its value, its threshold and its state, worst first. Time to complete per role. |
| `3` | Cards | Every card with its tries and first-pass result. The selected card shows its trail, models, tokens and cost. |
| `4` | Roles | Workers and reviewers, and tokens per model. |
| `5` | Fails | Rejection causes as a bar chart, fault counts, and the list of findings. |
| `6` | Tokens | The most expensive cards, mean tokens per role and model, and tokens per try. |
| `7` | CVs | Specific to the project loopview was built for (see Limits). |
| `8` | Apps | Specific to the project loopview was built for (see Limits). |
| `9` | Models | One row per model that ran: runs, cache hit rate, estimated cost, and a flag when it was a fallback. |
| `0` | Queue | The owner queue, the depth and age of each role queue, and every open card. |

![The Flow page](docs/flow.png)

## Keys

| Key | Action |
|---|---|
| `1` to `9`, `0` | Jump to a page |
| `Tab` / `Shift-Tab` | Next or previous page |
| `Up` / `Down`, `j` / `k` | Move the selection |
| `Enter` | Open the selected row |
| `Backspace` | Clear the filter, else go back |
| `g` (Flow) | Show one lane, then the next, then all |
| `d` (Flow) | Show or hide the done list |
| `s` (Cards) | Sort by worst state or by card id |
| `f` (Cards) | Cycle the filter: all, red, amber, green, open, then each role |
| `r` | Reload the files |
| `?` | Show the keys |
| `q` or `Esc` | Quit |

## How it works

```mermaid
flowchart LR
    subgraph loop["Your agent loop (not part of this repo)"]
        O[Orchestrator] --> W[Workers] --> R[Reviewers] --> O
        E[Exporter]
    end
    E -- writes --> M[(metrics.json)]
    E -- writes --> F[(flow/board.json)]
    E -- writes --> Q[(queue.json)]
    M --> D
    F --> D
    Q --> D
    subgraph loopview
        D[data.rs<br/>parse, tolerate gaps] --> A[app.rs<br/>state, keys, reload]
        A --> U[ui.rs<br/>ratatui pages]
        A --> P[plain.rs<br/>--plain, --json]
    end
    U --> T([Terminal])
    P --> S([stdout])
```

The loop writes JSON files. loopview reads them. That is the whole interface, and it is why the viewer cannot break the thing it watches.

- **`data.rs`** parses the three files into plain structs. Every field is optional. A missing section becomes an empty page with one line that says what is missing, not a crash.
- **`app.rs`** holds the state: the page, the selection, the filter. It checks the files every 2 seconds and reloads when one changes. If a reload fails, it keeps the last good read and says so on screen.
- **`ui.rs`** draws the pages with [ratatui](https://ratatui.rs). The Flow layout is computed from the terminal width, so it works from 80 columns up.
- **`plain.rs`** prints the same data as text or JSON for scripts. loopview picks this path by itself when stdout is not a terminal.
- **`theme.rs`** picks truecolor, 256 colours or no colour from the environment.

Design choices I would defend:

- **Read only, no network.** The viewer has no way to change the loop. Its one write is an error log next to the flow file.
- **Files, not a socket.** The loop already kept its state on disk. Reading files means the viewer works on a finished run as well as a live one, and the tests need no server.
- **Colour never carries meaning alone.** Each state is a symbol, a word and a colour: `● green`, `▲ amber`, `✕ red`. Missing data is `· unknown` in dim text, never a warning.
- **Four dependencies, pinned.** ratatui, crossterm, clap, serde_json.

## Use it on your own loop

loopview reads these paths, relative to the folder you start it in:

| File | Flag | Feeds |
|---|---|---|
| `runs/loop/metrics/latest-live.json` if it exists, else `runs/loop/metrics/latest.json` | `--file <path>` | Health, Cards, Roles, Fails, Tokens, Models |
| `runs/loop/flow/<board>.json` | `--board <name>` or `--flow <path>` | Flow |
| `runs/loop/live/queue.json` | `--queue <path>` | Queue |

The files in [`demo/`](demo) are complete examples of each. Copy them, replace the values, and have your loop write them on each change. In the demo files, `__GENERATED__` stands for an ISO 8601 time such as `2026-12-01T18:30:00Z`.

A flow card needs only a few fields to appear on a lane:

```json
{
  "card": "t_api12",
  "code": "API-12",
  "group": "API",
  "title": "[dev] rate limit the search endpoint",
  "state": "run",
  "wire_stage": "worker",
  "in_stage_minutes": 70,
  "profile": "worker-haiku",
  "served_model": "claude-haiku-5-5"
}
```

A loop with other steps names them in the flow file. These two fields are optional:

| Field | Meaning |
|---|---|
| `stages` | A list of stage names, in column order, at most 16 (a longer list is cut to 16 and `--check` reports an error). The Flow page draws one column per name and places each card by its `wire_stage`. A card whose `wire_stage` is not in the list is shown in the first column, `--check` warns about it, and its stage in the table has a ` ?` after the name. An `advisor` card is a side box, not a column, so `--check` does not warn about its `wire_stage`. Without `stages`, the page has the five columns queued, plan, executor, reviewer and done. A `stages` that is not a list of names is ignored, with a `--check` warning. A name that appears twice in `stages` gets a `--check` warning (`stages-unique`) that names it, because only its first column gets cards. |
| `format` | The format of the file, as an integer. loopview reads format 1 (no `stages`) and format 2 (with `stages`). A higher number gives one warning line, and the viewer still shows what it can. Default 1. A `format` that is not a positive integer gets a `--check` warning and is read as 1. |

```json
{
  "format": 2,
  "board": "yourboard",
  "stages": ["queued", "plan", "build", "test", "review", "done"],
  "cards": [
    { "card": "t_api12", "code": "API-12", "group": "API", "state": "run", "wire_stage": "test", "stage": "test" }
  ]
}
```

A stage name is cut to its column when the column is narrow. At 80 columns with seven stages the wire shows a count in a chip too narrow for its card codes (`[▶ 1]`); the table under the wire still lists every running, stuck and owner-queue card with its stage name. `--check` uses the `stages` list for its `stage-known` check. A `stages` list that is empty counts as absent.

```sh
cd your-project
loopview --board yourboard
```

## Check the files

`loopview --check` reads the same three files, with the same flags, and prints one line per problem:

```
error metrics API-1 (total-tokens): total_tokens 111 is not tokens_in 100 + tokens_out 10 = 110
```

It exits 1 when there is an error and 0 when there are only warnings. It never writes your files and makes no network call. Run `loopview --demo --check` to see a file set that passes. That command writes the demo files to a temp folder and deletes them at exit.

It cannot catch:

- A value that is wrong but agrees with the other values in the file. It cannot know the true count.
- A card or a run that the exporter leaves out of every file.
- Wrong model names or wrong prices. loopview has no price table.
- Stale data, unless the `generated` time is in the future.

The major next step is to recount tokens from the Claude Code and Codex transcripts as a second source, and compare the two.

## Limits

loopview was built as the monitor for one system, my own agent loop, and it shows.

- The JSON format is that loop's export format. It has no version number and no written schema; the demo files and `tests/fixtures/` are the reference.
- The CVs and Apps pages show resume and job-application data, because that is what the loop was building. On any other project they stay empty.
- Some pages leave empty space on a tall terminal.
- I have used it daily on macOS only. Linux and Windows are covered by the test suite in CI, not by daily use.

What it does not do at all:

- **It does not find your agents by itself.** It reads no Claude Code or Codex transcripts. If your loop does not write the three files, loopview shows nothing.
- **It cannot act.** You can see that a card is stuck and what the next step is, but you retry or stop it in another terminal.
- **No chat.** You cannot talk to an agent or the orchestrator from it.
- **No process data.** No CPU, memory, child processes or leftover MCP servers.
- **No context window view.** It does not show how full an agent's context is.
- **No price table.** Cost is the number your loop wrote into the file. loopview does not price tokens.
- **No history.** It shows the latest export, not a trend over days.
- **No alerts.** It tells you nothing while it is closed.
- **One machine.** It reads local files only.

## Related tools

I ran the first three on the machine where my loop runs, and read the source of the fourth. [Use cases](docs/USE-CASES.md) has the detail.

- [agent-top](https://github.com/kannandreams/agent-top) and [agtop](https://github.com/ldegio/agtop) watch agent sessions. They need no setup, read the transcripts Claude Code and Codex already write, price the tokens, and show process and context data. They are the better choice when you run those tools by hand and want to see what each session is doing and spending.
- [agent-deck](https://github.com/asheshgoplani/agent-deck) starts and manages agent sessions, lists the ones waiting for you, and can run a conductor session that supervises the rest.
- [AgentBoard](https://github.com/ayandexyz/agent-board) is a Kanban board that runs an agent per ticket in its own git worktree.

loopview covers a different question. It shows work items going through a review pipeline: first-pass rate, rework and its cost, rejection causes, stuck cards with a reason, and what waits on you.

## Future work

- Actions on a stuck card (retry, nudge, stop), each one running a command you set in your own config file. An action with no command set does not appear.
- Stop signals from Claude Code and Codex hooks, shown when the hook is installed.
- Reading Claude Code and Codex transcripts directly, with a price table and context window use.
- Chat with an agent or the orchestrator is out of scope for now.
- A written, versioned schema for the three files, and one `--root <dir>` flag in place of three paths.
- Hide a page when the data has no section for it, so the two project-specific pages leave the tab bar.
- The rejection cause per card. The metrics file gives causes in total only, so the card detail says `no data`.
- Prebuilt binaries on the release page, so that nobody needs a Rust toolchain to try it.
- An adapter for a second task board, to prove the format is not tied to mine.

## Develop

```sh
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
```

184 tests. Most of them draw a page into ratatui's `TestBackend` at a fixed size and check the cells: every page at 80 columns, the Flow lanes at several terminal sizes, `NO_COLOR`, missing files, and failed reloads. The fixtures use made-up data.

To rebuild the recording, install [VHS](https://github.com/charmbracelet/vhs) and run `cargo build --release && vhs demo.tape`.

## How it was built

The agent loop wrote most of this code, the same loop that loopview watches. I set the design, picked between layout options, and reviewed the results; worker models wrote the Rust and reviewer models checked each card against its spec.

## License

[MIT](LICENSE)

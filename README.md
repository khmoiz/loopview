<p align="center"><img src="docs/brand/icon-128.png" width="88" alt="loopview icon"></p>

<h1 align="center"><img src="docs/brand/logo.png" width="720" alt="loopview"></h1>

<p align="center">
A terminal dashboard for a team of coding agents. It shows which task each agent holds,
what is stuck and why, what waits on you, and what the run costs in tokens.
</p>

<p align="center">
<a href="https://github.com/khmoiz/loopview/actions/workflows/ci.yml"><img src="https://github.com/khmoiz/loopview/actions/workflows/ci.yml/badge.svg" alt="ci"></a>
<a href="LICENSE"><img src="https://img.shields.io/badge/license-MIT-5FAFAF.svg" alt="license: MIT"></a>
</p>

![loopview on the demo board: the start banner, then the Flow page with three lanes of cards, then the Cards, Fails and Tokens pages](docs/demo.gif)

The recording uses the built-in demo board. Every name and number in it is made up.

## Three uses

- **Dashboard.** `loopview` draws the board in a terminal. Read only.
- **Scripts.** `loopview --json` prints the flow and session data as one JSON object. `loopview --watch --json` prints one line per session change.
- **Agents.** `loopview --mcp` serves four read-only MCP tools to an agent. The `--mcp` paragraph below lists them. For an orchestrator agent, see [the agent guide](docs/AGENT-GUIDE.md).

## Try it

Download a prebuilt binary (macOS arm64 and x86_64, Linux x86_64, Windows x86_64) from the [release page](https://github.com/khmoiz/loopview/releases). To build it yourself, use a recent stable Rust toolchain from [rustup.rs](https://rustup.rs). I build with Rust 1.100.

```sh
cargo install --git https://github.com/khmoiz/loopview --tag v0.16.0
loopview --demo
```

`--demo` needs no data files. It writes three small JSON files to a new folder in your temp directory, opens them, and removes the folder at exit. Press `?` for the keys and `q` to quit.

The job-hunter pages (CVs, Apps) and job fields are hidden by default. Add `--jobhunter` (or set `LOOPVIEW_JOBHUNTER=1`) to show them.

In a terminal, `loopview --help` and `loopview --version` print the banner above their text. The dashboard shows the banner for one second when it opens. Any key ends it. Setting `NO_COLOR` to a non-empty value suppresses the banner and splash.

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

Colour: loopview uses 24-bit colour when `COLORTERM` is `truecolor` or `24bit`, and the nearest 256-colour entry otherwise. Set `NO_COLOR` to a non-empty value to turn off colour. Every state also has a symbol and a word, so nothing is lost.

Claude Code transcripts: `loopview --claude-code [DIR]` reads `DIR/*/*.jsonl` and subagent files `DIR/*/<session>/subagents/*.jsonl` (default `~/.claude/projects`). Alone, it reads no metrics file. The `S` key opens the Sessions page: model, turns, tool calls, tool errors, peak prompt tokens, health and top tools per session. Enter lists the requests of a session. It shows tool names only, never prompt or tool text. Health uses agent processes and readable working folders, with the fallback described under [Limits](#limits). With `--file`, exporter peak-token values take precedence over transcript peaks. `--check` prints the count of malformed lines for each source, and exits 1 with one `looping` line when a session loops.

Codex CLI transcripts: `loopview --codex [DIR]` reads JSONL files under `DIR` (default `~/.codex/sessions`), through at most four subdirectory levels. It skips symlinks. Prompt tokens are `input_tokens`, which already holds cached input. A session's token total is the last running total in the rollout's `token_count` records, plus each compaction response once, plus any response after that total. A compaction response is the response before a `compacted` record. No running total includes it, in the middle or at the end of a file. After a compaction, the per-request rows can add up to less than that total. Give both flags to read both sources. A process named `codex` counts as an agent for session health.

Hermes sessions: `loopview --hermes [DB]` reads the Hermes state database (default `~/.hermes/state.db`) through the `sqlite3` command, read only (`mode=ro`), and selects ids, numbers, timestamps, provider and model only, never text columns. `--watch` and `--mcp` read it too, with `--hermes`. Tokens are input plus cache read plus cache write. The provider is `billing_provider`. When that is blank, the model prefix sets it (`claude-` is anthropic, `gpt-` and `codex` are openai), else it is null. A missing `sqlite3`, a missing db or a locked db prints one `loopview:` line and no session source. A db path that is not valid UTF-8 is refused with one line. It needs no crate.

Subagent sessions show under the session that started them. The parent row shows `+N`, where N counts all its descendants (children, grandchildren, and so on). Each child row starts with `├` or `└`. Each level below the first indents 2 columns more. `--plain` adds `children N` (all descendants, the same count as `+N`) to a parent line and `parent <id>` to a child line. `--json` gives each child its `parent_id`. Each session keeps its own usage and health. A request id in both a parent and a child file counts once, with the parent. Symlinked `subagents` folders and files are skipped.

```sh
loopview --claude-code                          # ~/.claude/projects
loopview --codex                                # ~/.codex/sessions
loopview --claude-code --codex                  # both sources
loopview --claude-code --plain --session <id-prefix>   # one session's requests, for agents
```

No terminal at all (a script, a CI log, a pipe): `loopview --demo --plain` prints a text summary and exits. `loopview --demo --json` prints the flow data as one JSON object. With `--plain`, `--session <ID_PREFIX>` prints the request rows of each session whose id starts with that prefix.

Agent sessions as JSON: add a session source to `--json`. The output gains `schema_version` (1) and a `sessions` array. Shape: `docs/schema/sessions.schema.json`. For a few recent sessions only, add `--since 1h --limit 20` (see [docs/AGENT-GUIDE.md](docs/AGENT-GUIDE.md#session-output)): `loopview --hermes --json --since 1h --limit 20`.

```sh
loopview --json --claude-code --codex --session 3f9a
```

Session changes as a stream: `loopview --watch --json --claude-code --codex --hermes` stays open after an initial baseline read. It emits session presence, health and reached-limit changes, not token, model or context-only changes. Events: `session_started`, `health_changed`, `session_gone`, `looping`, `rate_limit_reached`. Each line has `schema_version`, `time`, `event`, `session`, `source`, `from` and `to`. Shape: `docs/schema/events.schema.json`. Pipe it into your script (`loopview --watch --json --codex | your-script`). A closed pipe ends the watch with exit 0 on the next event write. Before the watch starts, each source folder must exist. A missing one exits 1 with `no folder <path>: run <agent> once, or pass the folder as an argument`, and loopview does not create it. `--hermes` watches the state db folder and reads on each write to `state.db` or `state.db-wal`, with no timer.

Saved work: each detail row of `--json` and `--mcp` carries `last_snapshot` (ref, branch, age_secs, event) when a monk snapshot names the session. Summary rows never do. Other repos are issue #384.

Agents as tools: `loopview --mcp --claude-code [DIR]` (or `--codex`, `--hermes [DB]`, or `--demo`) runs a stdio MCP server with four read-only tools. `list_sessions` (optional `source` `claude_code`, `codex` or `hermes`, `limit` 1 to 200, default 20) and `get_session` (`id` prefix, at most 5 sessions with requests) return the `--json` session schema, Hermes sessions included. `recent_errors` (`hours`, default 2, and `limit`) returns sessions in the `--json` schema. With `--scope self`, `health` is hidden. The agent sees the other three tools, and a call to `health` gets the unknown-tool reply. `health` returns its own shape: counts per health state (key `none` = no health value), and the ids of looping and stalled sessions. The three session tools also return `total` (all matches) and `returned`. `list_sessions` puts pinned sessions first and adds a `pinned` bool to each row. Requests carry token counts and tool names, never prompt or output text. Input lines over 1 MiB get an error reply. Each tool call rescans source directories and reads changed transcript data through retained caches. The flag is `--mcp`, not a `loopview mcp` subcommand, to keep the CLI flags-only.

```sh
claude mcp add loopview -- loopview --mcp --claude-code
```

Codex, in `~/.codex/config.toml`:

```toml
[mcp_servers.loopview]
command = "loopview"
args = ["--mcp", "--codex"]
```

| Field | Type | Meaning |
|---|---|---|
| `schema_version` | integer | `1`. Bumped only when a field is dropped or changes meaning. |
| `sessions[].id` | string | Session id from the transcript. |
| `sessions[].source` | `claude_code`, `codex` or `hermes` | The agent that wrote it. |
| `sessions[].model` | string or null | Last model seen. |
| `sessions[].cwd` | string or null | Project folder from the transcript. |
| `sessions[].started`, `last_record` | UTC time or null | Oldest and newest record. |
| `sessions[].turns`, `tool_calls`, `errors` | integer | Model responses, tool calls, tool errors. |
| `sessions[].peak_prompt_tokens` | integer | Largest prompt of one model call. Output does not count. |
| `sessions[].health` | `looping`, `limit_stopped`, `waiting`, `alive`, `stalled`, `gone`, `no data` or null | From the live agent processes and the hook sink. `looping` wins: one tool failed 3 times or more in a row at the end of a session with a record in the last 2 hours. `limit_stopped` comes next. The newest limit stop (Claude 429, Codex usage limit) has no normal turn after it. The record is in the last 2 hours. `limit_reason` gives `usage_limit` or `rate_limit`. `waiting` comes next: see [Agent hooks](#agent-hooks-opt-in). |
| `sessions[].top_tools` | array of `{name, calls}` | Up to 5 tools, most used first. |
| `sessions[].parent_id`, `repo`, `branch` | string or null | Parent session id, repository name and branch. Null when unavailable. |
| `sessions[].card` | string or null | Card id the session works on. Rule: the first known card id (Flow or metrics cards) that is a whole token in the worktree folder name, else in the branch. Examples: `t143`, `t-143`, `feat/x-t143`. A number that is no loaded card id never matches. Null when none matches. |
| `sessions[].context_percent` | number or null | Context fill in percent from the newest `--statusline` snapshot of the session. Null without one. |
| `sessions[].context_time` | integer or null | Epoch seconds of that snapshot. The newest snapshot by time wins. Null without one. |
| `sessions[].requests` | array or null | Null unless `--session` matched. Then one row per request: `time`, `model`, `prompt`, `output`, `error`, `tools`. |

`sessions` is absent when no session source is on. Unknown values are null, never missing. The output holds counts and names only: no prompt or tool text.

### Agent hooks (opt-in)

Transcripts do not show a session that waits for you, or an agent that exited. Agent hooks do. `loopview --hook` reads one hook JSON on stdin and adds one line to the events file. It always exits 0, prints nothing and writes nothing on bad input, so it never blocks the agent. Each line keeps the event name, session id, time, cwd, the tool name of a failure and the notification type. It never keeps prompt text, tool input or tool output.

Worktree build folders: `loopview --dry-clean [DIR]` lists the `target/` folder of each git worktree in DIR (default: this folder) that is safe to clean, with its size. It removes nothing. A folder is safe when its branch is merged into the default branch. The merge can be an ancestor, a squash, or a same tree. Its worktree must be clean. No live process may have it as cwd. The JSON field `merged_by` names the rule. Windows has no process check, so the list is empty there. Add `--json` for an object with sizes in bytes, or `--plain` for text. The dry run prints a code. `loopview --clean [DIR] --confirm <code>` removes those folders, and only when the list still gives the same code. Else it exits 4, removes nothing and prints the new list and code. A short gap remains between the last check and the removal. Only one clean runs at a time. `--clean` holds an OS file lock on `clean.lock`, next to the actions log, for the whole run. The OS frees the lock when the process exits. A crashed run leaves no stale lock. A second run exits 4 with `another clean is running`. It removes nothing and writes no log line. A `clean.lock` that is a symlink exits 4 and prints its path. Remove the symlink, then run again. A result line that cannot be written prints one warning on stderr that names the folder. The JSON then gets `"log": "result not written"`. See [docs/AGENT-GUIDE.md](docs/AGENT-GUIDE.md#worktree-build-folders).

Disk alert: `LOOPVIEW_DISK_LOW_GB` (whole GB, default 10) sets the threshold for the `disk_low` event of `--watch --json`. See [docs/AGENT-GUIDE.md](docs/AGENT-GUIDE.md#watch-events).

Events file: `LOOPVIEW_EVENTS` (a full file path), else `$XDG_STATE_HOME/loopview/events.jsonl` when `XDG_STATE_HOME` is set and absolute, else `~/.local/state/loopview/events.jsonl`. At 5 MiB it moves to `events.jsonl.1` (the old `.1` goes). On macOS and Linux a new events file gets mode 0600. If the events file is a symlink, `--hook` writes nothing.
`LOOPVIEW_CARD` in the hook's environment (1 to 64 chars: letters, digits, `-`, `_`) names the session's card. It counts first, before the folder and branch, but only when a loaded card has that id.

What loopview does with the lines (only the newest line at or after the session's last transcript record counts):

- `PermissionRequest`, or `Notification` with `notification_type` `permission_prompt`: an `alive` or `stalled` session is `waiting` (amber row). `looping` still wins. Other notification types (such as `idle_prompt`) do not set `waiting`.
- `SessionEnd`: a session with a health value becomes `gone`, unless it is `looping`. `--watch` emits the transition when it reads the hook event. `Stop` fires after every turn, so loopview does not use it.
- `StopFailure`, `PostToolUseFailure`, `PreCompact`, `PostCompact`: a `Hooks:` line at the foot of the session's request list (Enter on the Sessions page).

loopview never edits your agent config. Add the hooks yourself. Claude Code, in `~/.claude/settings.json`:

```json
{
  "hooks": {
    "PermissionRequest": [{ "hooks": [{ "type": "command", "command": "loopview --hook" }] }],
    "Notification": [{ "hooks": [{ "type": "command", "command": "loopview --hook" }] }],
    "StopFailure": [{ "hooks": [{ "type": "command", "command": "loopview --hook" }] }],
    "SessionEnd": [{ "hooks": [{ "type": "command", "command": "loopview --hook" }] }],
    "PostToolUseFailure": [{ "hooks": [{ "type": "command", "command": "loopview --hook" }] }],
    "PreCompact": [{ "hooks": [{ "type": "command", "command": "loopview --hook" }] }],
    "PostCompact": [{ "hooks": [{ "type": "command", "command": "loopview --hook" }] }]
  }
}
```

Codex CLI, in `~/.codex/hooks.json` (Codex has no `Notification`, `StopFailure` or `PostToolUseFailure` hook):

```json
{
  "hooks": {
    "PermissionRequest": [{ "hooks": [{ "type": "command", "command": "loopview --hook" }] }],
    "SessionEnd": [{ "hooks": [{ "type": "command", "command": "loopview --hook" }] }],
    "PreCompact": [{ "hooks": [{ "type": "command", "command": "loopview --hook" }] }],
    "PostCompact": [{ "hooks": [{ "type": "command", "command": "loopview --hook" }] }]
  }
}
```

If you already have a `hooks` block, merge these events into it. Use the full path to `loopview` when the agent's `PATH` does not have it. `--watch` watches the events folder (loopview makes the folder when it starts).

### Claude Code statusline (opt-in)

Context fill and the 5 h and 7 day limits of Claude Code come only to the statusline command. `loopview --statusline` reads that JSON on stdin and prints one short line, such as `ctx 42% · 5h 30% · wk 12%`. It also adds one line to the events file. That line keeps the session id, time, model id, context percent and the two limit windows (percent and reset time). It never keeps cost (use ccusage for cost) or workspace text. It always exits 0 and prints `loopview` on bad input.

With `--claude-code`, the header shows the newest Claude limits (`claude 5h 30% · wk 12%`) after the Codex limits. When both do not fit, the older snapshot goes first. `--json` fills `rate_limits.claude` in the same shape as `rate_limits.codex`. Context percent is per session: `sessions[].context_percent` in `--json`, a `Ctx` column on the Sessions page from 120 columns, and `ctx 42%` in the session detail title. A value older than 10 min shows in amber in the `Ctx` column and with its age in the title (`ctx 42% (12m ago)`). `--watch` and `--mcp` read the same snapshots: `--watch` sends `rate_limit_reached` for `claude`, and `--mcp` `list_sessions` returns `rate_limits` in the `--json` shape.

Add it yourself in `~/.claude/settings.json`:

```json
{
  "statusLine": { "type": "command", "command": "loopview --statusline" }
}
```

To keep your own statusline script, put it in `LOOPVIEW_STATUSLINE_CMD`. loopview then runs it with `sh -c`, gives it the same stdin, and prints its output instead of its own line. At the two-second deadline, loopview kills the child. It uses its own line unless stdout already completed, in which case it keeps that output. `--statusline` must be the first argument:

```json
{
  "statusLine": { "type": "command", "command": "LOOPVIEW_STATUSLINE_CMD=~/.claude/statusline.sh loopview --statusline" }
}
```

PR CI runs on Linux and checks Windows code with cross-target clippy. Manual runs, `release/*` builds and tags `v*` also build and test on macOS and Windows.

## What it is for

I run a build loop where one large model plans the work as cards on a task board. Cheaper models write the code, and reviewer models accept or reject each card. The loop runs for hours without me.

A task board shows me where the cards are. It does not show me the things I need to know when I come back:

- Is a worker running, or did it stop twenty minutes ago and nobody noticed?
- Which cards wait on a decision from me, and for how long?
- How often does a first try pass review, and what are the causes when it does not?
- Which model served each run? Did a profile fall back to another model without telling me?
- Where did the tokens go?

loopview answers these on one screen. It is read only by default: it starts, stops and changes nothing in the loop. You can turn on actions in your own config file, and then it can run the commands you set. See [Actions](#actions-opt-in).

[Use cases](docs/USE-CASES.md) has an example of each answer, and a comparison with four related tools: what they do better and what only loopview shows.

## Pages

| Key | Page | Shows |
|---|---|---|
| `1` | Flow | One lane per card group, from queued to done. Running, stuck and owner-queue cards are marked on the lane and listed below with the reason and the next step. |
| `2` | Health | Each health metric with its value, its threshold and its state, worst first. Time to complete for cards and profiles. |
| `3` | Cards | Every card with its tries and first-pass result. The selected card shows its trail, models, tokens and cost. |
| `4` | Roles | Workers and reviewers, and tokens per model. |
| `5` | Fails | Rejection causes as a bar chart, fault counts, and the list of findings. |
| `6` | Tokens | Top cards by tokens, mean tokens per role and model, and tokens per try. Transcript-only input shows session peaks. |
| `7` | CVs | Specific to the project loopview was built for (see Limits). |
| `8` | Apps | Specific to the project loopview was built for (see Limits). |
| `9` | Models | One row per model that ran: runs, cache hit rate, estimated cost, and a flag when it was a fallback. |
| `0` | Queue | The owner queue, role queue depth and age, and open cards that fit. A count reports hidden cards. |
| `S` | Sessions | Shown when at least one session loads from `--claude-code`, `--codex` or `--demo`. One row per transcript session: model, turns, tool calls, tool errors, peak prompt, health and top tools. Health is `looping` (one tool failed 3 times or more in a row at the end). A looping row is red, and `rep` marks its failed requests. Next is `waiting` (amber: a hook says it waits for you). Else health is `alive`, `stalled` (no record for more than 10 minutes), `gone`, `no data` (no process list, as on Windows) or `-` (no record in the last 2 hours). Enter opens its requests. |

<table>
<tr>
<td width="50%"><a href="docs/screens/flow.png"><img src="docs/screens/flow.png" alt="Flow page: one lane per card group. Stuck cards show the reason and next step."></a><br><b>Flow</b>: where each card is, and why the stuck ones are stuck</td>
<td width="50%"><a href="docs/screens/cards.png"><img src="docs/screens/cards.png" alt="Cards page: every card, worst first. Each card shows its trail, models, tokens and cost."></a><br><b>Cards</b>: tries, first-pass result and cost per card</td>
</tr>
<tr>
<td width="50%"><a href="docs/screens/fails.png"><img src="docs/screens/fails.png" alt="Fails page: rejection causes as a bar chart, fault counts and findings"></a><br><b>Fails</b>: why reviews reject work</td>
<td width="50%"><a href="docs/screens/tokens.png"><img src="docs/screens/tokens.png" alt="Tokens page: top cards by tokens, mean tokens per role and model, and tokens per try"></a><br><b>Tokens</b>: where the spend goes</td>
</tr>
</table>

<table>
<tr>
<td width="50%"><a href="docs/screens/sessions.png"><img src="docs/screens/sessions.png" alt="Sessions page: one row per agent session, with its health"></a><br><b>Sessions</b>: each agent session, with its health</td>
<td width="50%"><a href="docs/screens/session-detail.png"><img src="docs/screens/session-detail.png" alt="Session detail: the requests of one session, with time, model, tokens, errors and tools"></a><br><b>Session detail</b>: the requests of one session</td>
</tr>
</table>

Click a screen for full size.

## Keys

`--filter <text>` filters Cards and Flow by case-insensitive terms. A row matches any term. Other pages and JSON output ignore this filter.

| Key | Action |
|---|---|
| `1` to `9`, `0` | Jump to a page |
| `S` | Jump to Sessions (with transcript data) |
| `Tab` / `Shift-Tab` | Next or previous page |
| `Up` / `Down`, `j` / `k` | Move the selection |
| `Enter` | Open a selected card, actor, job or session row |
| `Backspace` | Clear the text filter, else return to the previous view |
| `g` (Flow) | Show one lane, then the next, then all |
| `d` (Flow) | Show or hide the done list |
| `s` (Cards) | Sort by worst state or by card id |
| `s` (Sessions list) | Sort by newest, peak prompt, errors or turns. Children stay under parents |
| `p` (Sessions list) | Pin or unpin the selected session. Pinned sessions sort first and show ` *`. Pins are saved in `pins.toml` beside the actions log, as session ids only. loopview never overwrites a bad pins file. Fix its content by hand. |
| `f` (Cards) | Cycle the filter: all, red, amber, green, open, then each worker and reviewer by name |
| `r` | Reload metrics, Flow and queue files |
| `?` | Show the keys |
| `q` or `Esc` | Quit. Esc first closes help or clears the text filter. During action confirmation, Esc always cancels. `q` cancels ordinary confirmation but enters text during typed confirmation |
| `Ctrl-C` | Quit. During action confirmation, the first press cancels confirmation |

## How it works

The TUI takes a startup snapshot of transcripts, request lists, session health, hook marks, statusline context, rate limits and git fields.
Timed refresh and `r` reload only metrics, Flow and queue files. They preserve loaded sessions and rate-limit snapshots.
Restart the TUI for fresh session data. Use `--watch` for supported state transitions, or `--mcp` for repeated source reads.
Context age uses the metrics generation time when available, otherwise the screen clock.

[![Architecture: the loop writes three JSON files. loopview reads them and draws the pages. The orchestrator reads the JSON back](docs/architecture.png)](docs/architecture.png)

Click the diagram for full size.

The exporter interface consists of JSON files. loopview reads these files without changing them.

- **`data.rs`** parses the three files into plain structs. Metrics requires `health.overall`. Optional missing sections produce empty views with a fix line.
- **`app.rs`** holds the state: the page, the selection, the filter. It checks metrics, Flow and queue files every 2 seconds and reloads changed files. Failed metrics reads retain data and log the error. Failed Flow reads retain data with a screen warning. Failed queue reads clear stale data.
- **`ui.rs`** draws the pages with [ratatui](https://ratatui.rs). The Flow layout is computed from the terminal width, so it works from 80 columns up.
- **`claude.rs`** and **`codex.rs`** read the transcripts for `--claude-code` and `--codex` into one session model.
- **`procs.rs`** reads the process list and gives each session its health.
- **`plain.rs`** prints the same data as text or JSON for scripts. loopview picks this path by itself when stdout is not a terminal. The orchestrator in my loop reads `loopview --json` this way.
- **`check.rs`** checks the three files for `--check`, one line per problem.
- **`banner.rs`** holds the logo banner for `--help`, `--version` and the one-second splash.
- **`theme.rs`** picks truecolor, 256 colours or no colour from the environment.

Design choices:

- **Read only by default, no network.** Without an actions config, the viewer changes nothing in the loop. Reload errors go to `runs/loop/flow/loopview.log`, including with custom `--flow`. Demo writes temporary files. Watch creates the events directory. Explicit hook and statusline modes append events. Configured actions run user commands and attempt to log each run. Alerts (`[alerts]`, opt-in) run one user command per `--watch` event and log each run.
- **Files, not a socket.** The loop already kept its state on disk. Reading files lets the viewer work on a finished run as well as a live one, and the tests need no server.
- **Colour never carries meaning alone.** Each state is a symbol, a word and a colour: `● green`, `▲ amber`, `✕ red`. Missing data is `· unknown` in dim text, never a warning.
- **Pinned dependencies.** Eight direct dependencies: seven in `[dependencies]` and `windows-sys`, which builds on Windows only. See `Cargo.toml`. notify gives `--watch` operating system file events (FSEvents, inotify, ReadDirectoryChangesW). Watch also schedules session-age checks. The TUI separately polls exporter files.

## Use it on your own loop

loopview reads these paths, relative to the folder you start it in:

| File | Flag | Feeds |
|---|---|---|
| `runs/loop/metrics/latest-live.json` if it exists, else `runs/loop/metrics/latest.json` | `--file <path>` | Health, Cards, Roles, Fails, Tokens, Models |
| `runs/loop/flow/<board>.json` | `--board <name>` or `--flow <path>` | Flow |
| `runs/loop/live/queue.json` | `--queue <path>` | Queue |

The files in [`demo/`](demo) are complete examples of each. Copy them, replace the values, and have your loop write them on each change. In the demo files, `__GENERATED__` stands for an ISO 8601 time such as `2026-12-01T18:30:00Z`. To make your loop write them, see the [adapter guide](docs/ADAPTER.md).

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

```sh
cd your-project
loopview --board yourboard
```

Optional top-level `stages`: an ordered list of stage names (at most 16 are read). Each name is one Flow column, and a card goes to the column whose name equals its `wire_stage` exactly.
A card whose `wire_stage` matches no name goes to the first column, and its table row shows the first column name and ` ?`, for example `queued ?`.
Without `stages`, the five default columns are drawn, and `worker` reads as `executor`.
Optional `format` integer: 1 or 2 is normal. Above 2, the Flow page shows one warning line and still draws the cards.
Optional top-level `thresholds`: `{"<metric>": {"good": 0.9, "bad": 0.5, "higher_is_better": true}}`. Health uses it for the State and bar colour of that metric, and the Threshold column shows it.
With `higher_is_better` false, a value at or below `good` is green and at or above `bad` is red. Without an entry the built-in limits apply.
Overall health is the worst of the file's `health.overall` and every metric state, so one red metric makes overall red.

## Actions (opt-in)

loopview runs no command by default. To let it run one, copy [`docs/actions.example.toml`](docs/actions.example.toml) to `~/.config/loopview/actions.toml`, then uncomment the block for your agent CLI. Set `LOOPVIEW_ACTIONS_CONFIG` to use another file.

Each action has one key:

| Key | Action | Default states | Default timeout |
|---|---|---|---|
| `n` | nudge | stuck, blocked | 30 s |
| `N` | nudge_full | stuck, blocked | 30 s |
| `R` | retry | stuck, blocked | 30 s |
| `X` | stop | run, stuck | 30 s |

Each action table takes these keys:

- `command`: required. A list of strings, run with no shell. Placeholders: `{card}`, `{code}`, `{board}`. Any other brace is refused.
- `cost`: text shown before the run.
- `confirm`: `"type the card code"`, or left out. `stop` always needs the card code typed.
- `timeout_s`: from 1 to 600. The direct child is killed at the timeout. Descendants can survive.
- `states`: the flow states where the action shows.

Before a run, loopview shows the exact argv and the cost. For ordinary confirmation, Enter runs the action and any other key cancels. Typed confirmation accepts characters and Backspace. Enter runs only when the code matches. Other keys cancel.

The command gets no input, and its output is not shown. Each run attempts to append one line to the actions log (path order below). Log-write failures are ignored. Fields: the time, the card, the action, the argv and the result. The log never holds command output.

Log path order: `LOOPVIEW_ACTIONS_LOG` (a full file path), else `$XDG_STATE_HOME/loopview/actions.log` when `XDG_STATE_HOME` is set and absolute, else `~/.local/state/loopview/actions.log`.

A config that does not parse turns all actions off, and the screen shows the reason. A missing file means no actions.

### What actions never do

- Run without the config file. A missing file means no actions.
- Use a shell. Each command is an argv list, run directly.
- Take a command or an argument from the data files.
- Run from `--plain`, `--json` or `--check`.
- Stop a card without the typed card code.
- Log command output.

## Alerts (opt-in)

loopview runs no alert command by default. To run one for a `--watch` event, add an `[alerts]` table to the same actions config file. Each key is a `--watch` event name. Each value is an argv list:

```toml
[alerts]
usage_threshold = ["/usr/local/bin/notify-ops", "--channel", "loop"]
```

- The event line goes to stdin, as one JSON line. Event data never goes into argv. Any brace in argv is refused.
- The command runs with no shell, as written.
- Timeout: 30 s per alert. The direct child is killed at the timeout. Its descendants can survive. A command that does not read stdin is killed at the timeout too.
- Output is discarded. Each run appends one line to the actions log: time, `alert`, event name, result, and run time in ms. No output text.
- One alert runs at a time. `--watch` prints the events first, then runs their alerts. The alerts of one read share one 30 s budget. An alert that starts after the budget is spent does not run: its log line says `skipped`. Later reads wait for the alerts to end or time out.
- Alerts for events already printed still run after the reader closes stdout (for example `| head -1`). Only events that were not printed get no alert.
- No `[alerts]` table means no alert runs. An unknown event name or a placeholder makes the config invalid: one `loopview:` line on stderr, and no alert. Events still print.

## Rules (thresholds)

The same config file can have a `[rules]` table. It sets the thresholds that `--watch` uses. With no `[rules]` table, the defaults below apply, as before. Which events alert is set by `[alerts]`, not here.

```toml
[rules]
waiting_minutes = 10
disk_low_gb = 10
usage_thresholds = [80, 95]
```

| Key | Default | Unit | Range | Used for |
|-----|---------|------|-------|----------|
| `waiting_minutes` | 10 | minutes | whole number, 1 to 1440 | `waiting_on_human` deadline. `LOOPVIEW_WAITING_MINUTES` wins when set. |
| `disk_low_gb` | 10 | GiB (2^30 bytes) | whole number, 1 to 100000 | `disk_low` threshold. `LOOPVIEW_DISK_LOW_GB` wins when set. |
| `usage_thresholds` | `[80, 95]` | percent of a window | list of whole numbers, 1 to 100, strictly ascending, not empty | `usage_threshold` percents. |

- A bad key keeps its default. The other keys still apply. `--watch` prints one `loopview:` line on stderr for each bad key.
- `loopview --check` prints one line per bad key, as `<file>: [rules] <key>: <reason>`, and exits 1. A good file gives no `[rules]` line. A demo (`--demo`) never reads the file.
- Unknown keys are rejected the same way.
- The internal accuracy and back-test numbers are not rules.

## Monk repos (snapshots)

`last_snapshot` finds a session's monk snapshot in its own repo. A session whose folder is not its worktree (Hermes subagents) needs the repo named: `loopview --hermes --json --monk ~/code/app`, or `[monk] repos = ["~/code/app"]` in `actions.toml`. See [AGENT-GUIDE](docs/AGENT-GUIDE.md#session-output). A path that is not a repo gives one stderr line. Only `~` and `~/` expand. `~user/x` does not expand.

## Check the files

`loopview --check` checks the three exporter files and an existing actions config. It prints findings, schema references and a summary:

```
error metrics API-1 (total-tokens): total_tokens 111 is not tokens_in 100 + tokens_out 10 = 110
```

With transcript sources, `--check` reports ingest counts, malformed-line counts and session health, including looping failures.
Without `--file`, source-only checks return before exporter and actions-config checks, even with `--flow` or `--queue`.
`--check` does not check statusline snapshots. Health checks read hook events, but skip statusline events.

The stage and format rules are warnings, except `stage-known`:

- `stages-shape`: `stages` is not a list of non-empty strings.
- `stages-too-many`: `stages` lists more than 16 names. loopview reads the first 16.
- `stages-unique`: a stage name repeats.
- `wire-known`: a card's `wire_stage` is not in `stages` (done, queued and advisor cards are exempt).
- `format-shape`: `format` is not a positive integer.
- `format-known`: `format` is above 2.

It exits 1 when there is an error and 0 when there are only warnings. It never writes your files and makes no network call. Run `loopview --demo --check` to see a file set that passes. That command writes the demo files to a temp folder and removes them at exit.

It cannot catch:

- A value that is wrong but agrees with the other values in the file. It cannot know the true count.
- A card or a run that the exporter leaves out of every file.
- Wrong model names or wrong prices. loopview has no price table.
- Stale data, unless the `generated` time is in the future.

Next, recount tokens from the Claude Code and Codex transcripts as a second source, and compare the two.

## Limits

It was built as the monitor for one system: my own agent loop.

- Exporter JSON follows that loop's format. Flow has an optional `format`. JSON output, watch events and MCP session responses use `schema_version: 1`. The schema is in [`docs/schema/`](docs/schema), and the demo files and `tests/fixtures/` are the reference.
- The CVs and Apps pages show resume and job-application data, because that is what the loop was building. On any other project they stay empty.
- Some pages leave empty space on a tall terminal.
- I have used it daily on macOS only. Linux and Windows are covered by the test suite in CI, not by daily use.
- On macOS and Linux, session health matches readable agent working folders. If none is readable, any agent process marks all recent sessions alive or stalled. Without a process list, health defaults to `no data`. Looping and hooks can still affect health on Windows.
- `--watch` reacts to file changes. An agent that exits writes no file. Without the [agent hooks](#agent-hooks-opt-in), process changes wait for a file event or scheduled age check.
- `--watch` caches the process list for 5 seconds between triggered reads. This is no polling deadline. A new session id forces a fresh read.
- A run of failing test commands while you write tests can show `looping`. It clears on the next success.
- Times use the `date` command for the local zone and offset. Without it (Windows without Git for Windows), times show in UTC.

What it does not do:

- **It does not find your agents by itself.** It reads Claude Code and Codex transcripts only with `--claude-code` or `--codex`. Transcript sources work without exporter files. Without a transcript source, loopview requires a metrics file. Flow and queue files are optional.
- **Actions are off by default.** User configuration can enable nudge, retry and stop commands with confirmation.
- **No chat.** You cannot talk to an agent or the orchestrator from it.
- **No process data beyond session health.** No CPU, memory, child processes or leftover MCP servers.
- **Context sources differ.** Session context percent comes from Claude statusline snapshots. Model fill can use transcript peaks and exporter context-window fields.
- **No price table.** Cost is the number your loop wrote into the file. loopview does not price tokens.
- **No history.** It shows the latest export, not a trend over days.
- **No alerts.** It tells you nothing while it is closed.
- **One machine.** It reads local files only.

## Related tools

I ran the first three on the machine where my loop runs, and read the source of the fourth. [Use cases](docs/USE-CASES.md) has the detail. The last three I read on their GitHub pages and did not run.

- [agent-top](https://github.com/kannandreams/agent-top) and [agtop](https://github.com/ldegio/agtop) watch agent sessions. They need no setup, read the transcripts Claude Code and Codex already write, price the tokens, and show process and context data. They are the better choice when you run those tools by hand and want to see what each session is doing and spending.
- [agent-deck](https://github.com/asheshgoplani/agent-deck) starts and manages agent sessions, lists the ones waiting for you, and can run a conductor session that supervises the rest.
- [AgentBoard](https://github.com/ayandexyz/agent-board) is a Kanban board that runs an agent per ticket in its own git worktree.
- [ccusage](https://github.com/ccusage/ccusage) reports token use and cost from the local data of coding agent CLIs. It is an npm package under MIT. It prices the tokens, which loopview does not.
- [Langfuse](https://github.com/langfuse/langfuse) is an open source platform for traces, evals and prompts, built on OpenTelemetry. You run its server, or use its cloud. It suits many apps, where loopview suits one loop on one machine.
- [OpenTelemetry](https://github.com/open-telemetry/opentelemetry-specification) is the Apache-2.0 specification for traces, metrics and logs. An OpenTelemetry stack needs a collector and a backend before any agent data shows up. loopview reads files on the same machine and needs none of that.

loopview covers a different question. It shows work items as they go through a review pipeline. The view covers first-pass rate, rework and its cost, rejection causes, stuck cards with a reason, and what waits on you.

## Future work

- A price table for the transcripts it reads.
- Chat with an agent or the orchestrator is out of scope for now.
- Show processes an agent left behind (orphans). See #139.
- The rejection cause per card. The metrics file gives causes in total only, so the card detail says `no data`.
- Hide a page when the data has no section for it, so the two project-specific pages leave the tab bar.
- One `--root <dir>` flag in place of three paths.
- An adapter for a second task board, to prove the format is not tied to mine.

## Branches and releases

`main` is the development line. Releases are tags, such as `v0.3.0`. A `release/vX.Y` branch holds patch fixes for that release.

Open pull requests against `main`. For a patch fix to a release, open the pull request against `release/vX.Y`, then copy the fix to `main`.

## Checks

The pre-commit hook runs `cargo fmt --check` and `gitleaks`. The pre-push hook runs `cargo clippy`, `cargo test` and `cargo deny check`. Install the hooks with one command, from a clone of khmoiz/software-factory: `python3 baseline/hooks/install.py --ref v0.10.0 --repo .`

## Develop

```sh
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
```

The tests. Most of them draw a page into ratatui's `TestBackend` at a fixed size and check the cells. They cover every page at 80 columns, the Flow lanes at several terminal sizes, `NO_COLOR`, missing files, and failed reloads. The fixtures use made-up data.

To time `--plain`, `--json`, one `--mcp` call and one `--watch` change on an invented tree, run `scripts/bench.sh [files] [avg_kb] [projects] [runs]` (bash and python3 only). `tests/budget.rs` fails when a run takes more than 3 times its budget.

To rebuild the recording, install [VHS](https://github.com/charmbracelet/vhs) and run `cargo build --release && vhs demo.tape`.

## How it was built

An agent loop wrote most of this code. It is the same loop that loopview watches. I set the design and reviewed each change.

Review runs from the `agent-review-gate` part of [software-factory](https://github.com/khmoiz/software-factory). loopview pins a release of it and reads its own rules from `.github/review-rules.toml`. Pull requests and their review comments are on this repo.

## Brand

<img src="docs/brand/icon-128.png" width="96" align="left" alt="loopview icon: lv in silver slab letters inside a loop whose corners are the four stage marks">

The logo at the top and this icon are the official loopview brand. The icon is the lv monogram inside the loop, with the four stage marks as its corners: plan ▼, run ▶, review ◆, rework ◀. [docs/brand](docs/brand/README.md) has every size, the favicon, the terminal banner and the colours.
<br clear="left">

## License

[MIT](LICENSE)

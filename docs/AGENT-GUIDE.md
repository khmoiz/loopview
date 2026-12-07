# Use loopview from an orchestrator agent

This guide is for an agent that runs other agents and reads loopview to decide what to do next.
loopview is read only. Your agent reads its output. It never writes loopview's files.

Every output example below comes from a real run of the built binary. The flow examples use `--demo`. The session examples use the synthetic transcripts in `tests/fixtures/claude_code`, because `--demo` does not combine with a session source.

## Choose a surface

| Need | Use | Output |
|---|---|---|
| One snapshot of the flow and the sessions | `loopview --json` | One JSON object. Schema below. |
| A text summary in a log | `loopview --demo --plain` | Text lines. Not a stable format. |
| A stream of session changes | `loopview --watch --json` | NDJSON, one line per change. |
| Tool calls over MCP | `loopview --mcp` | JSON-RPC over stdio, four tools. |
| Check the three data files | `loopview --check` | Findings and a summary. |

Pick `--json` for scripts. Pick `--mcp` when your agent host calls tools.

## Roles

Set the scope and tier in the host's MCP server command. The agent cannot change them.

| Role | Command | Why |
|---|---|---|
| worker | `loopview --mcp --claude-code --scope self --as <ID> --tier summary` | Sees only its own session. Summary rows carry no text. |
| orchestrator | `loopview --mcp --claude-code --scope children --as <ID> --tier detail` | Sees its workers and their children. Full rows for decisions. |
| reviewer | `loopview --mcp --claude-code --scope all --tier summary` (or later, a repo scope) | Sees every session. Summary keeps the reply small. |
| human | `loopview` (TUI) and `loopview --json` | No scope flag: sees all. |

The host sets `--scope`, `--as` and `--tier`. The host is the process that starts the agent or the MCP server. No tool argument can widen the scope or change the tier. The host must pass the caller's true session id as `--as`. loopview does not check it.

## Commands

```sh
loopview --json                                  # flow, queue and metrics as JSON
loopview --json --claude-code                    # add Claude Code sessions
loopview --json --codex                          # add Codex sessions
loopview --json --claude-code --session 7f3a     # add the requests of one session
loopview --watch --json --claude-code --codex    # stream session changes
loopview --mcp --claude-code                     # serve the MCP tools
loopview --check                                 # check the data files
```

`--demo` replaces the data files with an invented board. Add `--demo` to a `--json` command to try it without data. `--demo` does not combine with `--claude-code` or `--codex`.

### Flow output

`loopview --demo --json` prints the flow data, the queue, the metrics and the demo sessions:

```
$ loopview --demo --json | python3 -c 'import json,sys; d=json.load(sys.stdin); print(sorted(d))'
['alarms', 'board', 'cards', 'counts', 'data_age_s', 'lanes', 'rate_limits', 'schema_version', 'sessions']
```

The shape matches the demo files in [`demo/`](../demo). The schemas are [`docs/schema/flow.schema.json`](schema/flow.schema.json) and [`docs/schema/metrics.schema.json`](schema/metrics.schema.json). Read them from the repository. Do not copy them into your code.

### First pass per PR loop

`first_pass` is present only when the verdict file exists: `FACTORY_VERDICTS`, else `~/.local/state/software-factory/verdicts.jsonl`. `--tier summary` leaves it out, because role and repo names are free text. The schema is software-factory `verdict-record.schema.json`. A record's `first_pass` field (software-factory #98, #99) decides: `true` passes, `false` fails, `null` means no verdict. A record without the field uses the old rule: a PR passes when no record of it has a CHANGES role. A PR with no PASS or CHANGES verdict is left out of the rate and counted as `no verdict`. Malformed lines are skipped and counted.

- `first_pass.rows[].no_verdict`: PRs with no verdict. They are not in `count`.

- `first_pass.rows[]`: one row per repo. `count` and `passed` are all-time. `last_count` and `last_passed` cover the newest 20 PRs (`first_pass.window`). `all_rate` and `last_rate` are `null` with no items.
- `first_pass.rows[].escaped`: escaped defects. It counts the newest 20 PRs with a `fixes_pr` number in the record. That number comes from the PR body's `Fixes-PR: #N` line (software-factory #125). `null` (shown as `escaped unknown`) when no PR in that window has the field. When one PR has it, PRs without it count 0. `--plain` shows `escaped N of M`.
- `first_pass.rows[].escaped_known`: M, the number of PRs in that window with a `fixes_pr` field (any value). `escaped` counts out of these M PRs. 0 means `escaped unknown`.
- `first_pass.rows[].state`: `red` when `last_rate` is below `first_pass.floor`, `green` at or above it, and `no data` when the repo has no PR with a verdict (only no-verdict PRs). A passing row is `amber`, not `green`, when `escaped` is `null`: first pass alone is never green. `no data` is neither red nor green. The floor is 0.9 unless the metrics file sets `thresholds.first_pass.good`. `--plain`, `--json`, the Health page and MCP `health` all use that one floor.
- `first_pass.rows[].top_role`: the role with the most PRs that had a CHANGES verdict, `null` when none. `changes_by_role` gives the count per role.
- `first_pass.rows[].causes`: the first reject causes (`first_reject_cause` of each record, software-factory #111), all-time, as an array of `{"value", "count"}`. `last_causes` counts the same records for the newest 20 PRs. A record without the field counts as `value: null` (unknown). A record with `null` is not counted.
- `first_pass.rows[].models`: per role, the reviewer model (`model_served`) of each record, as `{role: [{"value", "count"}]}`. `value: null` means the record has no model for that role.
- Free-text values (causes, models) are cleaned when the file is read: control characters removed, 40 characters at most. `--plain`, `--json`, MCP `health` and the Health page get the same clean values.
- `first_pass.newest_record_age_hours` and `first_pass.stale`: stale past the metrics file's `stale_after_hours`, as for `data`.

`--plain` prints the same values as `first_pass <repo>: <state> last ...` lines.

### Data age and unconfirmed records

`data_age_s` is the age of the metrics file. The `data` object gives the age of the newest record and the unconfirmed count:

- `data.newest_record_age_hours`: whole hours since the newest card `closed_at` (ISO 8601 in the metrics file). With no `closed_at`, the file's `generated` time. `null` when neither is known.
- `data.stale`: `true` when that age is past `data.stale_after_hours`. The default is 24. The metrics file sets another value with its optional top-level `stale_after_hours` (whole number, 1 or more). A stale source has old numbers: do not act on them as current.
- `data.unconfirmed.count`: cards done without an ack (their `done_without_ack`, else done and not acked), plus cards with `closed_by_override` true. The first-pass rates leave them out.
- `data.unconfirmed.oldest`: the date (`YYYY-MM-DD`) of the oldest unconfirmed card, or `null` when no such card has a valid ISO `closed_at`.

The `--plain` and TUI output show the same values. A `closed_at` that is not a valid ISO date-time counts as no date.

### Worktree build folders

`loopview --dry-clean [DIR] --json` lists the `target/` folder of each git worktree in repo `DIR`. The default `DIR` is this folder. It is a dry run. It reads git, `ps` and `lsof`. It changes no file.

loopview lists a folder only when all three checks pass.

- The branch is merged into the default branch. The default branch is `origin/HEAD`, else `main`, else `master`. loopview accepts one of three rules, checked in this order, and the JSON field `merged_by` names the rule:
  - `ancestor`: the branch tip is an ancestor of the default branch.
  - `squash`: the branch change since the merge base has the same patch id as one default-branch commit since the base (a squash merge). A branch with one more commit after the squash is not merged.
  - `same_tree`: the upstream is gone, and the branch tip tree equals a tree on the default branch since the base (a rebase merge).
  The squash and tree checks read at most 500 default-branch commits. Past that, the worktree goes to `no_data` with the reason `merge check stopped at 500 commits`, not to `skipped`.
- The process check fails closed. When `lsof` cannot run or exits non-zero, no worktree is listed. Each worktree with a build folder goes to `no_data` with the reason `process check failed`. On Windows the reason is `process check not available on Windows`.
- `git status` shows no change outside `target/`.
- No live process has the worktree folder, or a folder inside it, as its cwd. loopview reads `ps`, then `lsof`. On Linux it reads `/proc`.

Windows has no process check here. The list is empty there.

#### Clean in two steps

1. Run `loopview --dry-clean [DIR] --json`. Read the list. Keep the `confirm` field (8 hex digits). The code is a hash of the list: path, branch, `merged_by` and size in KB for each folder.
2. Run `loopview --clean [DIR] --confirm <code> --json`. loopview makes the list again. When the code does not match, it removes nothing, exits 4, and prints the new list with its new `confirm`. Read it again before you use the new code.

When the code matches, loopview checks each folder again just before it removes it: listed worktree, same branch, merged, clean, no live process cwd. The process check fails closed. A folder that fails goes to `skipped` with its `reason`. A short gap remains between the last check and the removal. loopview removes only `<worktree>/target`. It refuses a symlink `target` and does not follow symlinks inside it. It never removes the worktree or `.git`. Before each removal, loopview writes a `removing` line to the actions log. When it cannot write that line, it skips the folder with the reason `cannot write the actions log`. After the removal it writes the result: bytes, or the error. If that result line cannot be written, loopview prints one stderr warning that names the folder, and the JSON gets `"log": "result not written"`.

One clean runs at a time. `--clean` holds an OS file lock (`clean.lock`, in the actions log folder) for the whole run. The file stays after the run. A second run exits 4 with `another clean is running`, removes nothing and writes no log line. A lock held by a run that exited does not block. A `clean.lock` that is a symlink makes the run exit 4 with its path, and loopview never opens it. Remove the symlink and run again.

Output: `{"schema_version":1,"dry_run":false,"repo":"...","freed":[{"path":"...","branch":"...","bytes_freed":2000,"merged_by":"ancestor"}],"bytes_freed_total":2000,"skipped":[{"path":"...","branch":"...","reason":"not clean"}]}`. `--plain` gives the same as escaped text.

Output (`--json`):

```json
{"schema_version": 1, "dry_run": true, "repo": ".", "default_branch": "main",
 "safe": [{"path": "/r-wt/a", "branch": "feat/a", "bytes": 2000, "merged_by": "squash"}],
 "bytes_total": 2000, "skipped": 3, "no_data": []}
```

`bytes` is the size of the folder in bytes. loopview does not follow symlinks. `null` means no data. A size is null when loopview cannot read the folder fully. A branch is null for a detached HEAD. `bytes_total` is null when any size is unknown. `skipped` counts the worktrees with a build folder that fail a check. `no_data` lists each worktree the check could not decide, with `path`, `branch` and `reason`. The output holds paths, branch names and sizes only. When `DIR` is not a git repo, loopview exits 1 with one `loopview:` line. `--plain` prints one line per folder and a total. This shape has no schema file yet.

### Session output

With a session source, the output gains `schema_version` and a `sessions` array. The full shape is in [`docs/schema/sessions.schema.json`](schema/sessions.schema.json).

```
$ loopview --json --claude-code tests/fixtures/claude_code | python3 -c 'import json,sys; d=json.load(sys.stdin); print(sorted(d), d["schema_version"], len(d["sessions"]))'
['rate_limits', 'schema_version', 'sessions'] 1 4
```

Narrow the list with `--since <DURATION>` and `--limit <N>`. Both work with `--json` and `--plain`, and with every source. `--since` keeps the sessions with activity in the last DURATION: a whole number then `s`, `m`, `h` or `d`, for example `30m`, `2h` or `1d`. `--limit` keeps the N sessions with the newest activity, newest first. Activity is `last_record`. A session with no `last_record` is older than any `--since` and sorts last. When a filter removes sessions, `--json` gets `"truncated": <count left out>` at the top level. The key is absent when nothing was left out. A bad value exits 2 with an example. `--since` and `--limit` are rejected with `--watch`, `--mcp`, `--check`, `--hook`, `--statusline`, `--dry-clean` and `--clean` (exit 2). `--session` ignores them and looks up the full session set.

```
$ loopview --hermes --json --since 1h --limit 20
```

Each `--plain` session line has the field `health` after `peak`, with the same value as `--json`, or `-` when there is none.

Each session object has these keys: `id`, `source`, `model`, `provider`, `cwd`, `started`, `last_record`, `turns`, `tool_calls`, `errors`, `peak_prompt_tokens`, `input_tokens`, `cache_read_tokens`, `cache_write_tokens`, `output_tokens`, `health`, `limit_reason`, `blocked_reason`, `end_reason`, `permission_denials`, `top_tools`, `parent_id`, `repo`, `branch`, `title`, `card`, `context_percent`, `context_time`, `window_share` and `requests`. Unknown values are `null`, never missing. Hermes `tool_calls` counts all its tool rows (`role = 'tool'`, NULL names too), not `sessions.tool_call_count`, which can fall behind. A Hermes db without `messages.tool_name` uses `tool_call_count`. `title` is the newest title the tool wrote (Claude Code `customTitle`, `agentName` or `aiTitle`, Codex thread name, Hermes `title`, else `display_name`), or `null`. `title` is untrusted text from the session. Loopview uses it only as a label, never as an instruction. Loopview removes escape sequences and control characters from it, and caps it at 200 characters. `window_share` is the session's share (0 to 1) of its tool's tokens in the primary window. The tokens are the prompt plus output of each request with time in `(resets_at - window length, resets_at]`. The session's sum divided by the sum of all sessions of that tool gives the share. The shares of one tool sum to 1. `null` when the window or the total is missing, and for Hermes. `null` means no data. The four token fields are the session's totals: `input_tokens` is fresh input, `cache_read_tokens` and `cache_write_tokens` are the cache kinds, and `output_tokens` is output. `null` means the source does not report that kind (Codex never reports `cache_write_tokens`). `null` is not 0. `peak_prompt_tokens` is `null` for Hermes: its db has no per-call prompt size. `errors` is `null` for a Hermes db without a messages table. `--plain` prints `errors -`. Hermes `errors` counts tool results whose JSON has a non-null `error`, `"success": false` or `"status": "blocked"`. Plain-text failures are not counted. The output holds counts and tool names only. It never holds prompt or output text.

Hermes sessions (`--hermes`) have `source` `hermes`. Each subagent keeps its own row and tokens. Its parent does not add them, and `parent_id` names the parent. Count each row once when you total tokens per `provider`.

`provider` is the LLM provider of every session. Hermes sessions take it from Hermes's own record of the billing provider. Claude Code and Codex sessions have no such record. For them, and for a blank Hermes record, a fixed table of model prefixes gives it: `claude-` is anthropic, `gpt-` and `codex` are openai. Any other model keeps `provider` null. Treat null as "unknown provider", never as a guess.

Limits: Hermes is read with the `sqlite3` command, read-only, so `sqlite3` must be on PATH. `--hermes` works with `--json`, `--plain`, `--watch --json`, `--mcp` and the TUI. A db locked by a Hermes write waits up to 2 s, then `--watch` keeps the last good Hermes read and prints one `loopview:` line. A db path that is not valid UTF-8 is refused with one line.

`health` is one of `looping`, `limit_stopped`, `blocked`, `waiting`, `alive`, `stalled`, `gone`, `no data`, or `null`. `looping` wins over the other states. `limit_stopped` comes next: the agent stopped at a usage limit and no normal turn came after it. Its `limit_reason` is `usage_limit` (Codex) or `rate_limit` (Claude 429), else `null`. A later turn means the session resumed, so the normal rules apply again. `blocked` comes next: auto mode denied a tool call (the Claude `PermissionDenied` hook). No turn came after it. Its `blocked_reason` is `permission_denied`, else `null`. `permission_denials` counts the PermissionDenied hook lines of the session, whatever its health. It is `0` when the session has hook lines and none is a denial. It is `null` when the session has no hook line. A live or stalled session only. The reason kind is the only text read: no error text or denial text is kept. A Codex `usage_limit` stop stays `limit_stopped` after 2 h, until the reset of a window whose last snapshot is at 100% (the hold). A Claude 429 keeps the 2 h rule.

`end_reason` is the Hermes end reason as a short code. Its values are `closed` (agent_close, cli_close, cron_complete), `reaped`, `reset` and `other`. `reaped` means the process died and Hermes cleaned it up (startup_orphan_reap or ws_orphan_reap). An orchestrator must notice it. `null` means the session has not ended, or the source gives no reason. The raw text is never shown.

Read an unknown value of `health`, `limit_reason` or a `--watch` event kind as unknown. Do not fail on it. New values can come in a minor release. `schema_version` stays 1, because the change is additive.

Each window in `rate_limits` (`primary` and `secondary`) has three fields that say which window it is:

- `provider`: the LLM provider, `anthropic` or `openai`.
- `tool`: the agent tool, `claude-code` or `codex`.
- `window_kind`: `5h` for a 300 minute window, `weekly` for a 10080 minute window, `null` for any other length.

Read `window_kind` from these fields, not from `primary` or `secondary`. The same three fields appear in the MCP `list_sessions` reply.

Each window also has `plan`, the plan the source reports: Codex `plan_type`. Claude gives no plan, so it is `null`. No source gives an account id yet. So two accounts of one provider with the same plan cannot be told apart. That is a follow-up to #219.

Each window also has `observed_at`: epoch seconds of the source record (the statusline snapshot time for Claude, the Codex transcript record time for Codex). `null` when the source has no time. Top-level `generated_at` is the view time (epoch seconds). The age of a window is `generated_at - observed_at`. A negative age (clock skew) counts as 0.

Each window also has `burn_percent_per_hour`: the window rate. It is (newest `used_percent` minus the oldest `used_percent` of the same window) divided by the hours between their `observed_at`. A window is the same window when its kind and `resets_at` match. The unit is percent points per hour: a window that moves from 10 to 15 percent in one hour gives 5.0. It is `null` with one snapshot only, across a reset, or with zero elapsed time. A burn rate needs snapshots at least 15 minutes apart (900 s): a shorter span gives `null`. A drop in `used_percent` starts a new run: only the snapshots after the last drop count, and `null` when fewer than two remain. `null` means no data. It is never 0.

Each window also has `forecast_end_percent` and `exhausts_at`. The forecast projects the window to its reset: `used_percent` plus `burn_percent_per_hour` times the hours to reset. `exhausts_at` is the epoch second the projection crosses 100, and only when that is before `resets_at`. Both are `null` unless the back-test gate passed. The gate covers the window's kind (source and `5h` or `weekly`). It passes with at least 10 back-tested windows, and at least 95% of them with error at most 5 percentage points. The back-test projects each closed window from its snapshot one hour before reset, and compares with its last observed `used_percent`. A `null` forecast is not zero risk: it means the gate did not pass or there is not enough history. Do not read it as no risk of exhaustion.

`stale: true` means: do not act on this percent as current. Either the window reset (`used_percent` is 0 and `resets_at` is in the past), or the value is older than 15 minutes (`used_percent` is kept). For the second case, the age is now minus `observed_at`.

### Session filter

`--session <ID_PREFIX>` sets `requests` on each matching session. It exits 1 when no session matches.

```
$ loopview --json --claude-code tests/fixtures/claude_code --session d0000001 | python3 -c 'import json,sys; d=json.load(sys.stdin); print(len(d["sessions"][0]["requests"]), "requests")'
2 requests
```

### Scope: which sessions an agent sees

`--scope` sets which sessions `--json` and `--mcp` show. `self` shows the caller's own session. `children` shows the caller and every session whose parent chain leads to the caller. `all` shows every session. `all` is the default. `self` and `children` need `--as <ID>`, the caller's exact session id. `--as` is not `--session`. `--session` picks request rows. An unknown `--as` id exits 2. Without a known caller, the scope has no session to show, so the tool shows nothing. The scope applies before `--since` and `--limit`. On `--mcp`, the server sets the scope at start. `list_sessions` and `get_session` return only in-scope sessions. An out-of-scope id gets the same reply as an unknown id. `--watch` does not take `--scope` yet.

The host sets `--scope` and `--as`. It does so in the MCP server command or in the orchestrator that starts the agent. No tool argument can widen them. loopview does not check `--as`. The host must pass the caller's true session id. The scope root's `parent_id` can name a session outside the scope. That field is the caller's own metadata.

The host sets `--tier` in the MCP server command or in the orchestrator that starts the agent, like `--scope` and `--as`. No tool argument can change it.
`--tier summary|detail` sets how much each session row carries on `--json` and `--mcp`. `detail` is the full row and the default. `summary` keeps `id`, `source`, `health`, `age` (seconds since the last record, or null), `input_tokens`, `output_tokens` and `errors`. It adds `end_reason` and `pinned` only when the session has them. Summary has no free text in any section: no `title`, `reason`, `cause` or `next_action`. Flow cards keep `code`, `id`, `state`, `wire_stage` and `minutes_in_stage`. `alarms` keeps counts and the health colour. `rate_limits` keeps numbers only. `board` is the board name. `--tier` needs `--json` or `--mcp`, and `--tier summary` cannot go with `--session`, because summary rows have no requests.

`last_snapshot` is the newest monk snapshot that names the session.
loopview reads it from the session repo's `refs/monk`, read only.
The monk binary is not run.
It is an object with `ref`, `branch`, `age_secs` and `event`.
`ref` is the full ref name, capped at 200 chars.
`branch` is the task, decoded from the ref.
`age_secs` is the seconds since the snapshot commit, never negative.
`event` is the `Monk-Event` trailer.
Both text fields are cleaned of escape and control characters, and capped.
The key appears only when a snapshot carries the session id.
`monk hook` or `monk snap --session <id>` writes that id.
Without a snapshot for the session, the key is absent.
A snapshot dated more than 5 minutes after now is skipped.
It is detail tier only: `--tier summary` never carries it.
To get snapshots per session, install `monk hook` (see the [monk hooks guide](https://github.com/khmoiz/monk/blob/main/docs/hooks.md)). Then name the repos that hold the snapshots, with `--monk <REPO>` or `[monk] repos`.
loopview reads `refs/monk` in the session's own repo and in each repo named by `--monk <REPO>` (repeatable) or by `[monk] repos = [...]` in `~/.config/loopview/actions.toml` (`~` expands. Set `LOOPVIEW_ACTIONS_CONFIG` to use another file.) One repo covers all its worktrees, so a worktree path counts once. The newest snapshot that names the session wins across all of them.
Use this when a session's folder is not its worktree, as with Hermes subagents. Snapshots carry a session id only when `monk hook` makes them, or when `monk snap --session <id>` runs (monk `docs/hooks.md`).
A `--monk` path that is not a git repo gives one `loopview:` line on stderr and is skipped. It is not a failure. A demo reads no named repo.
`--monk` applies to `--json`, `--plain`, the TUI and `--mcp`. The MCP server reads the repos once at start, and it reads their refs on each call.

## Watch events

`--watch` keeps the process open. It reads a baseline first, then prints one line on stdout for each change. It prints no event line at start. Once the baseline is armed, it prints one `loopview: ready: N sessions in the baseline` line on stderr, so a person sees that it works. stdout stays NDJSON only, and the ready line is not an event.

`loopview --watch --demo --json` prints the events of the demo board once, then exits 0. It reads no file, starts no file watch and runs no alert, so it is safe to share. It is a finite stream, not a live one: it does not wait for changes. Its lines have the same shape as a real watch.

Each line has `schema_version`, `time`, `event`, `session`, `source`, `from` and `to`. The event names are `session_started`, `health_changed`, `session_gone`, `looping`, `limit_stopped`, `rate_limit_reached`, `usage_threshold`, `disk_low`, `waiting_on_human` and `permission_denied`. `permission_denied` fires once per PermissionDenied hook line the session gains, whatever its health (its `reason` is `permission_denied`). A `blocked` health change is a `health_changed` line. `limit_stopped` fires once when health enters `limit_stopped`: `reason` (`usage_limit` or `rate_limit`), `provider` and `tool` are set. It fires again only after the session resumed and stopped again. `resets_at` is the hold-until time of a Codex `usage_limit` stop (null otherwise). Other events have `reason` null. The full shape is in [`docs/schema/events.schema.json`](schema/events.schema.json).

`usage_threshold` fires when a rate-limit window's used percent crosses a threshold upward. Default thresholds: 80 and 95. `[rules] usage_thresholds` sets them (see [Rules](../README.md#rules-thresholds)). It fires once per threshold per window. It fires again only after the window resets: its reset time moves by more than 60 seconds. A drop below the threshold in the same window does not re-arm it. A stale window never fires. Two thresholds crossed in one step give two lines, lower first.

`waiting_on_human` fires once when a session stays in health `waiting` (a permission prompt, from the hook sink) for longer than the deadline. The deadline is `LOOPVIEW_WAITING_MINUTES` when set, else `[rules] waiting_minutes` (default 10). A value that is not a whole number above 0 is refused with one line, and the default is used. The wait starts at the hook event time, `waiting_since`. The event fires once per waiting spell. A session that leaves `waiting` before the deadline gives no event. A new spell can fire again. `deadline_s` is the deadline in seconds. Provider and tool are set for Claude and Codex, else null. The watch timer also wakes at the deadline. A wait already past the deadline when the watch starts fires at the first read. A hook time later than now counts as the first read that sees it.

Fields of `usage_threshold`:

- `session`: the newest session of that source.
- `source`: `claude` or `codex`.
- `provider`: `anthropic` or `openai`.
- `tool`: `claude-code` or `codex`.
- `window_kind`: `5h` or `weekly`. Null for another window length.
- `threshold`: the percent that fired, from `[rules] usage_thresholds` (default 80 or 95).
- `percent`: the used percent. It may be over 100.
- `resets_at`: Unix seconds when the window resets. Null when the source sent no reset time. Use it to hold work until the reset.

`from` and `to` are null. The other events have the eight new fields as null. loopview gives no account id, so a line cannot name an account.

`disk_low` fires when free space on the disk falls below the threshold. The disk holds the first watched folder: the first `--claude-code` or `--codex` folder, or the folder of the `--hermes` db when no folder is given. loopview reads free space with `df -Pk`. It adds no dependency. Windows gives no reading, so `disk_low` never fires there.

- Threshold: `LOOPVIEW_DISK_LOW_GB`, a whole number of GB (2^30 bytes). Unset: `[rules] disk_low_gb` in `~/.config/loopview/actions.toml`, default 10 GB. Zero or not a number in the env var: 10 GB.
- Triggers: no timer. The disk is read at most once each 60 seconds, and only when a watch read happens. A hook line (`WorktreeCreate`, `WorktreeRemove`, `SessionStart` and the others) is written to the sink folder, which the watch watches, so it wakes a read and reaches this check. `--hook` itself does not read the disk.
- Once per downward crossing. After a fire, the event is armed again only when free space is at least 1 GB above the threshold. A dip inside that 1 GB band gives no second line.
- A disk already below the threshold at start gives no event. It gives one only after free space rises to the threshold plus 1 GB and then drops below the threshold again.
- Fields: `session` is null. `source` is the watched source, the same value other events use for it (`claude` or `codex`). `from` and `to` are null. `free_bytes` and `threshold_bytes` are set. No path is printed.
- A watch on `--hermes` only names the source `hermes`. The events schema does not list `hermes` yet, so a schema check fails for that line.

An `[alerts]` table in the actions config can run one command per event name. The command gets the event line on stdin: one JSON line, ending in a newline. Its argv is fixed and has no placeholders. Timeout: 30 s per alert. The alerts of one watch read share 30 s in total. Later alerts in that read are skipped and logged as `skipped`. Off unless you write the table. See [Alerts](../README.md#alerts-opt-in).

Agent hooks feed the events file that `--watch` reads. loopview never edits your agent config. See [Agent hooks](../README.md#agent-hooks-opt-in) for the hook names.

The line below comes from a real `--hook` run with an invented session id. It is the input line, not a `--watch` output line. `--watch` printed no event for it, because the fixture has no live process and health changes only for a live session.

```
{"cwd":"/work/demo","event":"Notification","notification_type":"permission_prompt","session":"d0000001-0000-4000-8000-000000000001","time":1796451802}
```

A loop that waits for `looping` events reads the stream as it arrives:

```sh
loopview --watch --json --claude-code --codex | while read -r line; do
  case "$line" in *'"event":"looping"'*) echo "$line" ;; esac
done
```

The ready line (`loopview: ready: N sessions in the baseline`) goes to stderr. Stdout holds only NDJSON event lines, so a parser on stdout does not skip a ready line. Redirect stderr to keep it in a log.

## MCP tools

Start the server with `loopview --mcp --claude-code` (or `--codex`, or `--demo`). The server answers `initialize`, `tools/list` and `tools/call`. All four tools are read only. With `--scope self`, `health` is hidden: `tools/list` omits it, and a call to it gets the same reply as an unknown tool. `self` lists `list_sessions`, `get_session` and `recent_errors`. `children` and `all` list all four.

| Tool | Arguments | Returns |
|---|---|---|
| `list_sessions` | `source` (optional), `limit` (1 to 200, default 20) | Sessions in the `--json` schema, with `total` and `returned`. Pinned sessions come first, then newest first. Each row has a `pinned` bool. The user pins a session with `p` in the Sessions list. The pins come from `pins.toml`. A pin never adds a session outside the scope. |
| `get_session` | `id` (prefix, required) | Up to 5 matching sessions with their requests. |
| `health` | none | Count per health state, and the ids of looping and stalled sessions. |
| `recent_errors` | `hours` (default 2), `limit` | Sessions with a tool error and a record in the window. |

An unknown argument name is a tool error that names it (`unknown argument: limt`). A `--hermes` db that cannot be read fails every tool with `isError: true` and one line `hermes source: <reason>`.

Real reply to `health` on `--demo`:

```
{"counts":{"alive":2,"gone":2,"looping":1,"none":1,"stalled":2,"waiting":1},"looping":["5e2d7a90-3c61-4f0b-8d47-a19e6b3c2f05"],"schema_version":1,"stalled":["4d91b6e7-2c05-4f8a-a3e9-71b0d4c6e852","e1b7c4a9-0f52-4e83-b6d1-9a2c75f08e3d"]}
```

Client setup:

```sh
claude mcp add loopview -- loopview --mcp --claude-code
```

For Codex, add this to `~/.codex/config.toml`:

```toml
[mcp_servers.loopview]
command = "loopview"
args = ["--mcp", "--codex"]
```

Each tool call rescans the source folders. Input lines over 1 MiB get an error reply.

## Exit codes

From `src/main.rs`:

| Code | Meaning | Example |
|---|---|---|
| `0` | Success. | `loopview --demo --check` |
| `1` | A run-time failure, a check error, or no match. | `--session` matches no session. `--check` finds an error. |
| `2` | A usage error. Bad flags, a bad `--board` name, or `--watch` or `--mcp` without a session source. | `loopview --watch --json --demo` |

`--check` exits 1 on an error and 0 when there are only warnings. `--hook` and `--statusline` always exit 0.

```
$ loopview --board 'a b' --plain; echo $?
loopview: --board takes letters, digits, '-' and '_' only: a b
2
```

## Usage check

`loopview --check --usage` prints the usage numbers. It reads the same files as the viewer, read only. Text only for now: no `--json` form yet. It exits 1 only on a parse error, never on a low number.

| Metric | Target | Independence |
|---|---|---|
| `window echo` | 100% | Same source, second reader. Each shown window (percent and reset) must equal the newest snapshot in its source. The source is the statusline events file (Claude Code) or the newest Codex rollout record. |
| `codex parse` | none (report) | Same source, not independent. `tokens_used` is the same running total loopview reads. This line shows loopview reads that total. It is not an accuracy figure. loopview adds each compaction response once on top of that total, and `tokens_used` leaves it out. So the line names the count: `N sessions add a compaction call that tokens_used leaves out`. |
| `codex token ratio` | none (report) | Same source, not independent. loopview total over `tokens_used`, summed. |
| `codex per-response sum` | none (report) | Per-response records over the session total, all sessions. Below 100%: a compaction removed older rows. Above 100%: rows the running total leaves out. Never fails. |
| `coverage` per provider and window kind (`claude-code 5h`, `codex 5h`, `codex weekly`, ...) | 95% minimum, 99% goal | Independent: the provider's own percent. Local tokens are the only side loopview counts. Below 95%: the line names the likely gap. Fewer than 3 closed windows: `not enough windows`, no number. Weighted model: at least 3 closed windows per active kind (12 for four kinds). The higher R² model gives the coverage. |
| `hermes` | none | Same source, not independent. Hermes reads its own state.db, which loopview also reads. |
| `claude-code` | none | No independent source. |

Coverage formula. A window is one `resets_at` value. Reset times within 60 s of each other are one window. A window is closed when its reset time is past. For each closed window with a percent change above zero:

- `change` = percent of the last snapshot minus percent of the first snapshot. Snapshots are the source's rate-limit records of one window kind (`5h` or `weekly`).
- `t` = local tokens of the tool's requests whose time is from the first to the last snapshot, both included. A request's tokens are its prompt plus its output. The prompt holds every input kind, so the sum covers all four kinds.
- `p` = `change`.

Plain sum, per provider and window kind, through the origin: `p_hat = c · t` with `c = sum(t·p) / sum(t²)`. `k = 1 / c` is tokens per percent. Both models predict the percent from local tokens, so both R² values use the percent scale: `R² = 1 − sum((p − p_hat)²) / sum(p²)`. Each model is a least-squares fit through the origin, so R² is never below 0. Values printed before #262 used the tokens scale and do not compare with these.

Weighted model (#262), per provider and window kind: one weight per token kind (fresh input, cache read, cache write, output). `p_hat = sum(w_i · t_i)`, by least squares through the origin on the closed windows. `t_i` is the window's tokens of kind i, from the same requests as `t`. Each request keeps its own per-kind counts. The session totals are not used for this.

- Used only with at least 3 closed windows for each active kind (12 for four kinds).
- The normal equations are solved by Gaussian elimination. A singular or near-singular matrix (a pivot below 1e-12 of the largest entry) uses the plain sum, and the line says `kinds move together, the fit is singular`.
- A negative weight uses the plain sum for coverage. The line still prints the weighted R² and says `a weight is negative`.
- A kind that is 0 in every window gets no weight. Codex has no cache write, so its cache write is dropped.
- Both R² values print. The model with the higher R² gives the coverage, unless a weight is negative. Its weights print as percent per million tokens. A line that does not use the weights names why: `weighted not used: <reason>`.

Coverage: `sum(min(p_hat, p)) / sum(p)`. Each window counts at most its own change, so one window cannot push the share above 100%.

Sources. Claude Code needs the statusline events file for history: one line per snapshot, with its `.1` copy. Without it, Claude Code gives `not enough windows`. Codex keeps a `token_count` snapshot on every record of a rollout. Hermes sessions are not in the fit: Hermes has no per-request rows, and the fit covers Claude Code and Codex only.

Codex compaction. Compaction removes history from a rollout file. A window that spans the removal counts fewer request tokens, so its coverage reads low. The fit cannot see the removed tokens, and the line does not name the cause.

Fit floor. The higher R² must reach 0.8. Below it the tokens do not track the percent. The share is then not a measurement, so the line prints `fit too weak to judge` with both R² values, no coverage number, no target verdict and no likely gap.

Limit. A gap that is the same share of every window (for example steady web-app use) is absorbed into the fit. It is invisible: coverage still shows 100%. The weights do not remove this limit. Coverage catches only gaps that vary between windows.

Each metric line prints its target and `on target`, `below target` or `no data`.

Token definitions, so both sides count the same thing: `tokens_used` is the last `total_tokens` of the Codex thread (input with cache, plus output with reasoning). loopview's session total is the last running total in the rollout's `token_count` records, plus each compaction response once. A compaction response is the response before a `compacted` record. No running total includes it, in the middle or at the end of a file. That total has `info.total_token_usage` with input and output both present. The per-response records are used only when a session has no running total. Responses after the newest token_count add on top of the running total, so a live session does not read low. Per-request rows can add up to less than the session total after compaction. The running total keeps the history that compaction removes from the file. It is not counted as a miss.

Reasoning tokens: reasoning is a subset of output. Hermes reads `output_tokens` as is (`agent/usage_pricing.py`, lines 642-643 and 689-696). It reads `reasoning_tokens` from `output_tokens_details` or `completion_tokens_details` (lines 703-708). Hermes's own CLI labels that count as a subset (`hermes_cli/cli_info_mixin.py`, lines 805-806, `label_reasoning_subset`). loopview does not add it: a synthetic row with output 100 and reasoning 40 gives output 100 (`tests/hermes.rs`).

```
$ loopview --check --usage; echo $?
window echo: 3/4 match (75.0%), target 100%: below target, same source, not independent
codex parse: 9/10 sessions within 1% of Codex tokens_used (90.0%), 1 sessions add a compaction call that tokens_used leaves out, same source, not independent
codex token ratio (loopview / tokens_used): 0.998, same source, not independent
codex sessions with no db row: 1
codex sessions live, db not written yet: 0 (not counted)
codex per-response sum: 99.0% of the running total (below 100%: a compaction removed older rows; above 100%: rows the running total leaves out)
tokens_used = input (cached included) + output (reasoning included) of the last token_count total
hermes: same source, not independent
claude-code: no independent source
0
```

The numbers in this example are made up.

## Snippets

Count looping sessions, and fail the step when there is one:

```sh
loopview --json --claude-code | python3 -c '
import json, sys
sessions = json.load(sys.stdin)["sessions"]
looping = [s["id"] for s in sessions if s["health"] == "looping"]
print("looping:", len(looping))
sys.exit(1 if looping else 0)
'
```

Read the newest session that has an error:

```sh
loopview --json --claude-code | python3 -c '
import json, sys
s = [x for x in json.load(sys.stdin)["sessions"] if x["errors"]]
print(max(s, key=lambda x: x["last_record"] or "")["id"] if s else "none")
'
```

Both snippets read `--json` only. They need no write access and no config.

## Rules for your agent

- Read `schema_version`. Stop when it is not `1`.
- Treat `null` as unknown, not as zero.
- Treat `no data` as a platform gap. It is not a healthy state.
- Do not parse the `--plain` text. Use `--json` or `--mcp`.
- Do not expect prompt or output text. loopview keeps none.
- Actions are off by default. Only a user config file turns them on. Do not add one from an agent.

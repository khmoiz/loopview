# Changelog

One line per change. Issue and PR numbers are in brackets.

## Unreleased (v0.16.1)
- Changed: the job-hunter pages (CVs, Apps) and job fields (Top 10 jobs, Tokens per job, the job step group, Accounts and mail) are hidden unless `--jobhunter` (or `LOOPVIEW_JOBHUNTER=1`) is set. Issue #429.
- Added: first-pass rate per PR loop from the review gate's verdict file (`FACTORY_VERDICTS`): `--plain` lines, a `first_pass` object in `--json`, MCP `health`, and a Health-page block, with last-20 and all-time rates, `no verdict` counts, the top CHANGES role and `red` below the 0.9 floor. Issue #408.
- Added: `--plain` and the TUI show the age of the newest record and `stale` past `stale_after_hours` (default 24, set in the metrics file). Cards done without ack are listed as `unconfirmed: N (oldest DATE)` and left out of the first-pass rates. `--json` gets a `data` object. Issue #409.
- Fixed: a Hermes session's `tool_calls` counts its tool rows (`role = 'tool'`, NULL names too), not the stale `tool_call_count`. Issue #406.
- Fixed: a Hermes session fills `top_tools` and the Tools column from its tool rows, counted per name. Issue #404.
- Fixed: a Hermes session shows its `title` column (else `display_name`) as the title, not only `display_name`, so titles are no longer lost. Issue #402.
- Changed: `--check` prints one line only for each session that needs attention, and one `sessions gone: N` line for ended sessions and one `sessions no data: N` line (each only when N is more than 0), not one line each. Issue #400.
- Fixed: a Hermes db with no `messages` table shows `errors -` in `--plain` and null in `--json` and the TUI, not a false `errors 0`.
- Fixed: a Hermes session counts its failed tool results in `errors` (a JSON result with a non-null `error`, `success` false, or `status` blocked), not a false `errors 0`. Text results are not counted. Issue #398.
- Fixed: a Hermes session shows `peak -` in `--plain` and null in `--json`, not a false `peak 0`, because Hermes stores no per-call prompt size. Issue #396.
- Added: each `--plain` session line shows ` health <value>` after `peak`, or `-` when there is none. Issue #393.
- Changed: `--plain` with no metrics file prints `Overall health: no data.` and no metric lines. It skips the queue section when no `--queue` flag names a file and the default queue file is missing. Issue #394.

## v0.16.0
- Fixed: every text cell the TUI shows, and every `--plain` field, drops C0, C1, escape sequences and bidi or stray format chars. The TUI cleans the frame once at the render boundary. `--plain` keeps real joiners and flag tags, as on main. `--json` and `--mcp` keep raw values. Issue #378.
- Added: `--scope self` hides the MCP `health` tool, and `tools/list` shows only the tools the scope can use. A hidden call gets the unknown-tool reply. AGENT-GUIDE has the role table. Issue #374 (part 3).
- Added: `--monk <REPO>` (repeatable) and `[monk] repos` in `actions.toml` name repos whose `refs/monk` holds snapshots. A session outside its worktree gets `last_snapshot` from them. Worktrees of one repo count once. A path that is not a repo gives one stderr line. Issue #384.
- Added: each session reads its newest monk snapshot from the repo's `refs/monk` (read only, no monk binary). The session detail shows `saved: <branch> <age> ago (<event>)`, or `saved: no data`. `--json` and `--mcp` detail rows carry `last_snapshot` when a snapshot names the session. Summary rows never do. Issue #381.
- Fixed: `last_snapshot` skips annotated tags under `refs/monk`, ignores the caller's `GIT_*` repo variables, and caps the JSON `ref` at 200 chars. Issue #381.
- Added: `--tier summary|detail` on `--json` and `--mcp`. Summary rows keep id, source, health, age and token totals, with no text. The four MCP tools say `openWorldHint: false`. Issue #374 (part 2).
- Added: MCP `list_sessions` lists pinned sessions first and adds `pinned` (bool) to each row. A pin never brings an out-of-scope session into view. Issue #235 (part B).
- Added: `p` pins or unpins the selected session on the Sessions page. Pinned sessions sort first and show ` *`. The pins live in `pins.toml` beside the actions log and hold ids only. Issue #235 (part A; MCP follows after #379).
- Added: `--scope self|children|all` with `--as <ID>` on `--json` and `--mcp`. The MCP tools see only the in-scope sessions. Issue #374.
- Changed: the tab bar lists only pages with data. CVs and Apps hide when their metrics areas are empty. Tab and number keys skip hidden pages, and the `?` help says `hidden: no data`. `--demo` shows only the coding-agent pages, because the demo has no CVs or Apps data. Issue #310.
- Added: `--since <DURATION>` and `--limit <N>` on `--json` and `--plain`. `--json` gets `truncated` when a filter removes sessions. Issue #373.
- Fixed: the title cleaner removes whole 8-bit C1 sequences, every Unicode format char, tag chars, variation selectors, and zalgo marks beyond 2 per base. Issue #360.
- Fixed: the title cleaner keeps real emoji sequences (variation selector after an emoji or keycap, ZWJ between emoji, England, Scotland and Wales flags) and ZWNJ or ZWJ between letters of Arabic or Indic scripts. Runs of these are still removed. Issue #364.
- Added: `[rules]` in the actions config sets `waiting_minutes`, `disk_low_gb` and `usage_thresholds`. `--check` reports each bad rule on its own line and exits 1. Issue #236.
- Fixed: the Cards Final action column ends two columns before the Detail pane when the two sit side by side. Issue #349.
- Fixed: the help overlay's source-flag line starts under the Sessions description column. Issue #349.
- Fixed: Hermes sessions get health from the state db (alive, stalled, gone, or `-` when older than 2 h), with cwd, branch, repo and turns filled from the db. Added: `end_reason` in the session JSON (closed, reaped, reset, other). Issue #372.
- Fixed: `--clean` takes an OS file lock on `clean.lock` next to the actions log. A second run exits 4 with `another clean is running` and removes nothing. A `clean.lock` symlink exits 4 and is never opened. A result line that cannot be written prints a warning and sets `"log": "result not written"` in the JSON. Issue #367.
- Added: `--watch` prints one `loopview: ready: N sessions in the baseline` line on stderr once armed. stdout stays NDJSON. Issue #311.
- Added: `--watch --demo --json` prints the demo board's events once and exits 0. It reads no user data. Issue #311.
- Added: `loopview --dry-clean [DIR]` lists the `target/` folders of git worktrees that are safe to clean (merged branch, clean tree, no live process in the folder). Read only, with `--json` and `--plain`. Issue #232.
- Fixed: `loopview --dry-clean --plain` escapes control characters in paths and names, like the other plain output. Issue #232.
- Fixed: `loopview --dry-clean` lists nothing when the process check fails (fail closed), and gives each worktree `no data` with the reason. Issue #232.
- Fixed: `loopview --dry-clean` counts a squash-merged worktree as merged (`merged_by` `squash`), and a rebase-merged one with a gone upstream (`same_tree`). Issue #232.
- Added: the Sessions list has a Title column (from 100 columns) and the session detail names the session by its newest title. The title comes from Claude Code `customTitle`, `agentName` or `aiTitle` (the newest line wins), the Codex thread name in `session_index.jsonl`, or Hermes `display_name`. `no data` when none. Issue #234.
- Fixed: session titles drop escape sequences and control or format characters, and cap at 200 characters. Issue #234.
- Added: `--json` and `--mcp` sessions have `title` (string or null). Schema version stays 1. Issue #234.
- Added: `loopview --clean [DIR] --confirm <code>` deletes the `target/` folders that `--dry-clean` lists. The dry run prints the code, a hash of the list. A changed list refuses with exit 4. Each folder is checked again just before delete, and each delete goes to the actions log. Issue #233.
- Added: `i` on Cards hides and shows the Selected card pane, so the list gets the body at 80x24. Footer and help name it. `p` stays free for pins. Issue #354.
- Fixed: the help overlay clears one column past its right border, so no list text shows beside it at 120x30. Issue #354.
- Changed: the AGENT-GUIDE says the `--watch` ready line goes to stderr and stdout holds only NDJSON. Issue #354.
- Fixed: `[rules]` follow-ups from #357: a test sends custom `usage_thresholds` through `watch::run`, a duplicate key prints one line at `--watch` start, and a `[rules]` read error prints one line. Issue #358.
- Fixed: the TUI measures Indic, Thai and Arabic titles by display width and cuts them only at grapheme-cluster boundaries. Issue #363.
- Added: a key with no action (for example `x`, `z` or `/`) shows a short footer hint, `x: no action here; ? lists keys`, until the next key press. Issue #309.
- Fixed: a Hermes session in the default `--since` window always has a health value, never null. Health uses the window time (newest of activity, end and start). An ended session is `gone` at any age. A session with no time is `no data`. A session with no end older than 2 hours shows `-`, as Claude sessions do. Issue #390.

## v0.15.1

- Fixed: Cards gives the title column the free width at 120 columns too: the list is wider, so titles are not cut to one word. Issue #340.
- Fixed: Cards list takes the width its columns need, and detail values wrap instead of being cut. Under about 130 columns, Cards shows its detail below the list. Issue #340.
- Fixed: the Fails audit `+N more (widen)` mark sits where the hidden fact was, not at the bottom. Issue #340.
- Fixed: a limit's label and percent stay one unit in the header, also when the label has a space. Issue #340.
- Changed: the Cards jump tests (#341) use a card with a linked session, so the session view runs. Issue #340.
- Fixed: the help overlay lists `q`, `?`, `g` and `d`, says `r` also reads the session sources, and cuts no row. Its rows line up. Issue #340.
- Fixed: top pages no longer show `Bksp back`. The footer lists `Esc/Bksp back` only while Esc goes back. Issue #340.
- Fixed: the Tokens chart labels use `k` and `M` like the rest of the page. Issue #340.
- Fixed: the header says `1 session` for one session, the Tokens title says `CVs`, and the session detail title says `Esc/Bksp back`. Issue #340.
- Fixed: Enter on a Cards row with no linked session shows `no session for this card`. Issue #340.
- Fixed: the TUI notes and the plain queue error name `loopview --demo`, not a `demo/` file. Issue #340.

## v0.15.0

- Changed: the Sessions page reads the session sources again on `r` and when a source file changes (no timer). It keeps the selected session. The header shows `checked HH:MM`, and it updates on every source check. Issue #295.
- Fixed: Fails audit lines use a short form (`Schema 3/38 (0.08)`) before they drop. A hidden line shows `+N more (widen)`. Issue #336.
- Fixed: the header drops its segments in one fixed order. It keeps each limit's percent with its label. `checked HH:MM` updates on every source check. Issue #339.
- Fixed: Cards gives the card title the width its First pass column does not need. The Sessions, Cards and Fails tables fill their last column to the edge. Issue #302.
- Fixed: numbers are no longer cut on Fails audit, Health, Resumes, Applications, Tokens, Queue, Sessions, Roles and Models. Number columns are right-aligned. A cut note line ends in `…`. A table with no room for its numbers shows one summary line. Closes #328.
- Fixed: Enter on Cards opens the card's session, or does nothing. It keeps the jump filter. Esc goes back one step. Issue #338.
- Fixed: Esc goes back from a detail view like Backspace, and closes help first. Esc quits only on a top page with nothing open. Sort on Sessions keeps the selected session. Issues #294, #306.
- Fixed: Esc goes back from a card or page that a jump opened (Fails, Enter on a finding). It no longer quits the app. Esc still quits after a Tab or a page key. Issue #294.
- Fixed: the footer lists only the keys that work on the current page. Sessions `f`, and `s` or `f` on Health, Fails, Tokens, CVs and the Sessions detail view, are gone. `? keys` and `q quit` stay on the footer at 60, 80 and 120 columns. Issues #296, #301, #305.
- Fixed: the footer shows `Esc/Bksp back` on a page that a jump opened at 80 columns. `f filter` drops first. Esc follows the jump history of Backspace. A nested jump's second Esc returns to the first page. Issue #324.
- Fixed: the first-run and `--check` messages name the schema by its GitHub URL, not a repo path. Closes #337.
- Fixed: a run with no flags and no metrics file names the next step: `try loopview --demo`, and `found <tool> data: try loopview --<flag>` for each agent folder that exists. Issue #299.
- Fixed: `--help` says `--filter` narrows the TUI rows only. `--plain` ignores it. The TUI Cards and Flow rows take it. Issue #304.
- Fixed: the TUI help overlay and `--help` for `--mcp` name every session source (`--claude-code`, `--codex`, `--hermes`, `--demo`). Issue #307.
- Fixed: MCP tools return `isError: true` with one line `hermes source: <reason>` when a `--hermes` db cannot be read. An empty answer no longer looks like all healthy. Issue #300.
- Fixed: MCP tools refuse an unknown argument name with `isError: true` that names it (`unknown argument: limt`). They do not ignore it. Issue #303.
- Fixed: a Codex session total adds the model call at a compaction once, in the middle and at the end of a file. Codex's running total never includes it. The `codex per-response sum` line says what a share below and above 100% means. Issue #258.
- Fixed: `--demo` moves its times to the run's clock. Its Health data age reads 0 h (no Fix line), and `--json` and `--plain` agree. `--mcp --demo` `recent_errors` lists its sessions. A demo session's context percent and context time are set together. Issues #297, #298, #308.
- Fixed: `--demo` never reads your `actions.toml` (no actions or alerts). Its privacy test covers every source with markers. Issue #313.
- Fixed: every human-facing time uses the local clock. That covers the TUI header (`metrics 2026-12-05 13:44`, then the zone `EST` when the header has room), the `checked` time, the reset, watch, engine, reload and Flow times, and `--plain` request times. `--plain` names the zone once. `--json`, `--mcp` and `--watch` keep UTC. Issue #317.
- Fixed: the age of a queue card reads the same on `--plain` and the Flow page (`4d 14h`, not `5d`), and the demo files agree. Health pass@1 shows one value on the chart and the table (`0.692`). The demo file had `0.72`, which its own cards do not give. Issue #317.

## v0.14.0

- Added: health `blocked` for a live or stalled session whose newest hook line is Claude Code's `PermissionDenied` (auto mode denied a tool call). It ends with the next transcript record. `looping` and `limit_stopped` still win. Sessions gain `blocked_reason` (`permission_denied` or null) and `permission_denials` (count of PermissionDenied hook lines; null with no hook line). The `--watch --json` event `permission_denied` fires once per such line, whatever the health. The TUI Health cell `blocked` takes the warning colour. Additive, schema_version stays 1. Issue #226, PR #285.
- Added: `--watch --json` event `waiting_on_human` fires once when a session has been in health `waiting` (a permission prompt from the hook sink) for longer than `LOOPVIEW_WAITING_MINUTES` (default 10; a bad value is refused with one line). Fields `waiting_since` (hook event time) and `deadline_s`. The existing watch timer wakes at the deadline. Additive, schema_version stays 1. Issue #227, PR #286.
- Added: `--watch --json` event `disk_low` when free space on the disk that holds the agent data falls below the threshold: `LOOPVIEW_DISK_LOW_GB` (GB, default 10). Read at most once a minute, on a watch read, with no timer; hook lines reach it through the sink folder. `session` is null and `source` names the watched source. Once per downward crossing, re-armed 1 GB above the threshold. Fields `free_bytes` and `threshold_bytes`. Windows gives no reading. Additive, schema_version stays 1. Issue #228, PR #282.
- Added: an `[alerts]` table in the actions config runs one user command per `--watch` event name. Argv only, no shell, no placeholders, the event line on stdin, output discarded, 30 s timeout, one log line per run. Off unless the table exists. Issue #229, PR #283.
- Added: a Codex `usage_limit` stop stays `limit_stopped` until the reset of a window whose last snapshot is at 100% (the hold), not only for 2 h. The `--watch --json` event `limit_stopped` gains `resets_at`: that reset time, else null. Claude 429 is unchanged. Additive, schema_version stays 1. Issue #274, PR #281.
- Added: each rate-limit window has `forecast_end_percent` (projected used share at reset) and `exhausts_at` (epoch seconds the projection crosses 100, only before reset). Both are null unless a back-test of the window kind passes: at least 10 closed windows, and at least 95% within 5 points of error. The TUI Sessions title shows the forecast after the rate, with the session of largest window share. `--check --usage` prints one back-test line per source and window kind. Additive, schema_version stays 1. Issue #231, PR #277.
- Added: health `limit_stopped` for a session whose newest limit stop has no normal turn after it. A Claude API error 429 and a Codex usage limit both count. `looping` still wins. Sessions gain `limit_reason`: `usage_limit`, `rate_limit`, or null. The `--watch --json` event `limit_stopped` fires once per stop. Additive, schema_version stays 1. Issue #225, PR #272.
- Added: each rate-limit window has `burn_percent_per_hour`, the window rate. It is null with one snapshot, across a reset, or with zero elapsed time. Each session has `window_share`, its share of its tool's tokens in the primary window. Both fields are in `--json` and MCP. The TUI shows the rate in the header and the share in the session detail. A missing value shows `no data`. Additive, schema_version stays 1. Issue #230, PR #271.
- Changed: the session detail title says `stopped: rate limit` or `stopped: usage limit`, and the Health cell of a limit stop takes the warning colour. A looping row stays red. The text is unchanged. Issue #275, PR #280.
- Fixed: `--demo --check --usage` no longer reads real agent data. It prints `usage check: no demo data` and exits 0. Issue #293, PR #312.
- Fixed: the events schema allows source hermes (sent since #250). Issue #228, PR #282.
- Fixed: `--watch --json` event `waiting_on_human` now fires for a wait already past the deadline when the watch starts (on the first read), and for a hook time later than now (counted as the first read that sees it, so it is not delayed). Issue #287, PR #290.
- Fixed: alerts of one `--watch` read share a 30 s budget; later ones are logged `skipped`. The alert stdin write is bounded by the timeout. Issue #284, PR #291.
- Fixed: a burn rate needs 15 minutes of snapshots (the run's first and newest snapshots at least 900 s apart). A shorter span gives `null`, so `burn_percent_per_hour` and the header rate change for short spans. The forecast end is capped at 100, and the back-test skips a window with no 15 minute run. Issue #231, PR #277.
- Fixed: `--watch --json` event `permission_denied` is keyed by each hook line's time, not a count: a sink rotation no longer hides a new denial, and a session that leaves and returns gives no repeat events. Issue #288, PR #289.
- Fixed: a usage_threshold alert fires once per window when resets_at drifts. Issue #278, PR #279.

## v0.13.0

- Added: `--check --usage` weights each token kind (fresh input, cache read, cache write, output) in the coverage fit, from 3 closed windows per active kind. Both models predict the percent, and both R² values use the percent scale. Values printed before this change use the tokens scale and do not compare. A singular fit or a negative weight uses the plain sum and says why. Per-request kinds are internal: `--json` and MCP are unchanged. Issue #262, PR #266.
- Added: `--watch --json` event `usage_threshold` when a rate-limit window's used percent crosses 80 or 95 upward. Once per threshold per window, again after the window resets. Fields `provider`, `tool`, `window_kind`, `threshold`, `percent` and `resets_at` (null on other events). A reset time within 60 s is one window. Additive, schema_version stays 1. Issue #220, PR #254.
- Added: `--check --usage` prints coverage per provider and window kind: tokens per percent (k), R^2 of the fit, the closed window count, and the share of the percent change that local tokens explain. The share shows only when R^2 is 0.8 or more; otherwise it prints `fit too weak to judge`. Fewer than 3 closed windows print `not enough windows`. Issue #249, PR #261.
- Fixed: a Codex session's token total is Codex's own running total (the last `token_count` total), not a sum of per-response records. It keeps history that compaction removes from the file, and adds responses after the newest total. Issue #252, PR #257.
- Added: `--check --usage` names live Codex sessions whose total Codex has not written yet, on their own line. Also `codex per-response sum`, a report with no target. Issue #252, PR #257.
- Added: `--check --usage` prints window echo (shown windows against the newest source snapshot) and Codex parse against `tokens_used` (same source, not an accuracy figure). Plain text, numbers only, read only. Exit 1 only on a parse error. Issue #223, PR #251.
- Added: each rate-limit window has `plan` (Codex `plan_type`, null for Claude) in `--json` and MCP `list_sessions`. Additive, schema_version stays 1. Part of issue #219, PR #253.
- Added: each session has `input_tokens`, `cache_read_tokens`, `cache_write_tokens` and `output_tokens` in `--json` and MCP. A source that does not report a kind gives null. Additive, schema_version stays 1. Issue #238, PR #248.
- Added: `--hermes [DB]` reads Hermes sessions read only through sqlite3. `source` gains `hermes` and sessions gain `provider`. Additive, schema_version stays 1. Issue #222, PR #240.
- Added: `--watch --json --hermes` and `--mcp --hermes` read Hermes sessions too; `list_sessions` takes `source` `hermes`. The watch reads on each write to the db and its `-wal` file, with no timer. Issue #243, PR #250.
- Added: a 2 s busy timeout on the Hermes read, and a non-UTF-8 db path is refused with one line. Issue #243, PR #250.
- Added: each rate-limit window has `provider`, `tool` and `window_kind` (`5h`, `weekly` or null) in `--json` and MCP `list_sessions`. Additive, schema_version stays 1. Issue #217, PR #239.
- Added: each rate-limit window has `observed_at`, and `stale` is also true past 15 minutes, with the age shown in the header. Additive, schema_version stays 1. Issue #218, PR #244.
- Added: the TUI shows each session's provider, and source age by the source name. Issue #246, PR #255.
- Added: the TUI shows `+N` for more tools, apart from the count. Issue #260, PR #263.
- Fixed: `demo` deletes leftover demo folders of dead runs. Issue #245, PR #247.
- Fixed: the TUI Sessions table shows whole tool names and a right margin. Issue #256, PR #259.

## v0.12.0

- Fixed: the sweep of page, key and flag bugs. Issue #197, PR #204.
- Fixed: Enter on a Fails row opens the card shown under a text filter. Issue #208, PR #210.
- Fixed: `--watch` with a missing source folder exits 1 with one line that names the folder and the fix. Issue #213, PR #214.
- Docs: `docs/AGENT-GUIDE.md`, the three uses first in the README, new screens and a tool comparison. Issue #156, PR #211.
- Frozen: schema_version 1 for `--json`, `--watch` events and MCP replies. A field change needs a version bump, a new lock file and a line here. Issue #157, PR #212.

## v0.11.1

- Faster: transcripts parse on up to 8 threads, with stable output order. Issue #200, PR #202.
- Process: secret scans run on release-branch pushes. Issue #205, PR #206.

## v0.11.0

- Faster: transcript lines parse into typed structs. #175, PR #188.
- Faster: `--watch` and `--mcp` read only new bytes per file. #174, PR #189.
- Faster: `--watch` reads at once after a file event, and checks processes at most every 5 s. #190, PRs #194 and #198.
- Faster: the subagent tree takes one pass. #176, PRs #182 and #195.
- Added: `scripts/bench.sh` and a CI budget test. #177, PR #184.
- Fixed: the subagent tree lists grandchildren. PR #182.
- Fixed: grandchild rows show their depth. #185, PR #191.
- Fixed: a wrapped status line command on Windows no longer holds the line past 2 s. #187, PR #192.

## v0.10.0

- Added: `--mcp`, a stdio MCP server with four tools. #154, PR #164.
- Added: `--hook`, an agent hook sink for session start, wait, failure and end. #152, PR #167.
- Added: `--statusline` for Claude Code, with context percent and limits. #153, PR #170.
- Added: statusline snapshots feed `--watch` and `--mcp`. #171, PR #172.
- Added: sessions link to board cards by card id in the folder or branch. #155, PR #166.
- Added: `LOOPVIEW_CARD` names the card in the hook sink. #168, PR #169.

## v0.9.0

- Added: `--json` with `schema_version` 1 and `docs/schema/sessions.schema.json`. #159.
- Added: `--json --session <prefix>` adds the requests of matching sessions. #159.
- Added: `--watch --json` prints one line per change. #163, #161.
- Added: `looping` health for a tool that fails 3 times in a row. #162.
- Added: subagents show under the session that started them. #160.
- Added: Codex rate limits in the header. #161.
- Added: repo and branch per session, read from `.git/HEAD`. #161.
- Added: `--demo` with invented sessions in every health state. #144.
- Docs: ADR 0001, Hermes sessions through the `sqlite3` CLI. #158.

# Adapter guide: make your loop write the three files

loopview reads three JSON files. Your loop writes them. loopview never writes to your loop.
The demo files in [`demo/`](../demo) are complete examples. Copy them and replace the values.
In the demo files, `__GENERATED__` stands for an ISO 8601 time such as `2026-12-01T18:30:00Z`.

## The three files

Every file needs a top-level `generated` text value (ISO 8601 time).

### 1. Metrics: `metrics.json` (`--file`)

JSON Schema: [schema/metrics.schema.json](schema/metrics.schema.json)

Feeds Health, Cards, Roles, Fails, Tokens and Models.

| Field | Required | Notes |
|---|---|---|
| `generated` | yes | ISO 8601 time. Must not be more than 5 minutes in the future. |
| `health` | yes | Object. Needs `overall` (text) and `metrics` (object of `{value, state}`). |
| `cards` | yes | List of card records (see `demo/metrics.json`). |
| `scope`, `system` | no | Shown when present. |
| `executors`, `reviewers`, `profiles`, `models`, `areas`, `context`, `durations`, `causes`, `notes` | no | Each feeds one part of a page. A missing section shows "no data". |

Optional fields for the context fill on the Tokens page:

- `cards[].peak_prompt_tokens` (integer): the largest prompt of one model call for the card, in tokens. A model call is one API request. The prompt is all input tokens of that request: uncached input plus cache read plus cache write. Output tokens do not count. The exporter writes it.
- `models.<model>.context_window` (integer): the context window of the model, in tokens. The loop owner sets it in the exporter config. Without it, the model shows no fill.

Example (from `demo/metrics.json`):

```json
{"generated": "__GENERATED__", "health": {"overall": "red",
  "metrics": {"pass_at_1": {"value": 0.72, "state": "green"}}},
 "cards": [{"card": "t_api01", "code": "API-1", "tries": 1, "done": true}]}
```

Optional `thresholds` (object of `{good, bad, higher_is_better}` per metric) sets the Health State and bar colour. Without it, the built-in limits apply.

Metrics rules (checked by `--check`):

- `threshold-shape`: warning. A `thresholds` entry has a non-number limit, `good` equal to `bad`, or a metric name that `health.metrics` does not list. `--check` ignores the entry.

### 2. Flow: `runs/loop/flow/<board>.json` (`--board` or `--flow`)

JSON Schema: [schema/flow.schema.json](schema/flow.schema.json)

Feeds the Flow page.

| Field | Required | Notes |
|---|---|---|
| `generated` | yes | As above. |
| `board` | yes | Board name. |
| `cards` | yes | List of flow cards. |
| `side` | yes | Object. Holds `health`, `owner`, `advisor`, `engine`, `watch`. May be `{}`. |
| `system` | no | Memory and model load figures. |
| `stages` | no | Ordered list of stage names (it reads at most 16). Each name is one column. |
| `format` | no | Positive integer. 1 or 2 is normal. |

Each flow card needs these fields to appear on a lane:
`card`, `code`, `group`, `title`, `state`, `wire_stage`, `in_stage_minutes`, `profile`, `served_model`.

Optional card fields: `status`, `parents` (list of card codes), `cause`, `next_action`, `refused`, `rework`, `runs`, `detour_from`, `round`.

- `state` is one of `queued`, `run`, `done`, `stuck`, `on_you`, `parked`.
- `wire_stage` names the column. Without `stages`, the five default columns are `queued`, `plan`, `executor`, `reviewer`, `done`. `worker` reads as `executor` ONLY when the file has no `stages` list. When the file has a `stages` list, matches are exact.

Example card (from `demo/flow.json`):

```json
{"card": "t_api12", "code": "API-12", "group": "API", "title": "[dev] rate limit the search endpoint",
 "state": "run", "wire_stage": "worker", "in_stage_minutes": 70,
 "profile": "worker-haiku", "served_model": "claude-haiku-5-5"}
```

Stages and format (checked by `--check`):

- `stage-known`: error. A card's `stage` is not a known stage.
- `wire-known`: warning. A card's `wire_stage` is not in `stages`. The card goes to the first column. It shows ` ?`.
- `stages-shape`, `stages-too-many`, `stages-unique`: warnings.
- `format-shape`: warning. `format-known`: warning when above 2.

### 3. Queue: `runs/loop/live/queue.json` (`--queue`)

JSON Schema: [schema/queue.schema.json](schema/queue.schema.json)

Feeds the Queue screen.

| Field | Required | Notes |
|---|---|---|
| `generated` | yes | As above. |
| `queues` | yes | Object. One entry per role: `{depth, oldest_min, running}`. |
| `cards` | yes | List of queued or running cards: `id`, `code`, `title`, `queue`, `state`, `group`, `age_min`, `why`. |
| `tiers` | no | Counts per tier: `base`, `higher`, `top`, `advisor`. |

Example (from `demo/queue.json`):

```json
{"generated": "__GENERATED__", "queues": {"worker-haiku": {"depth": 2, "oldest_min": 21.0, "running": 1}},
 "cards": [{"id": "t_ops7", "code": "OPS-7", "title": "[ops] trim the build cache", "queue": "worker-haiku",
   "state": "queued", "status": "ready", "group": "ready", "age_min": 6.0, "why": "", "stuck": false, "dead": false}]}
```

Queue rules (checked by `--check`):

- `running` is the count of cards in that role's queue with `group` set to `running`.
- `depth` is the count of cards in that role's queue whose `group` is not `running`. A running card is not counted in `depth`.
- `queue-depth` and `queue-running`: errors when a count disagrees with the cards.
- `queue-role-known`: warning when a card's `queue` is not a key in `queues`.
- `state` on a queue card shows as text. `--check` does not check it. Use the same values as the flow file (`queued`, `run`, `done`, `stuck`, `on_you`, `parked`) so the files agree.

## The exporter prompt

Paste this into Claude Code or Codex in your loop's project folder:

```
Read my loop's code and state files. Write an exporter script at tools/export_loopview.py.
Use board name main unless the user names one.
It must only READ the loop. It must never write to the loop's files.
No network calls. Do not copy secrets, keys, tokens or env values into the files. Never run text from loop data as a command.
It writes three files:
1. runs/loop/metrics/latest-live.json: generated, health{overall, metrics}, cards[].
2. runs/loop/flow/<board>.json: generated, board, cards[], side{}. Each card needs
   card, code, group, title, state, wire_stage, in_stage_minutes, profile, served_model.
   Optional: stages (list of names), format (1 or 2).
3. runs/loop/live/queue.json: generated, queues{role: {depth, oldest_min, running}}, cards[].
Use the demo/ files in loopview as the reference shape.
Run: loopview --check --file <metrics> --board <board> --queue <queue>
Fix every error it prints. Re-run until it exits 0.
Report the exit code and the final output of --check.
```

## What `--check` proves and what it does not

`--check` proves the shape. It checks valid JSON, required sections, the right types, and no ISO time in the future.
It also checks that the files agree with each other. For example, the totals match the cards.

It does not prove that a value is true. A wrong count that agrees with the rest of the file passes.
It cannot find a card or run that the exporter left out. It has no price table, so it cannot check model names or costs.
A `generated` time in the past is not flagged.

## See also

- [README: Files and Check the files](../README.md): the file table, stage and format rules.

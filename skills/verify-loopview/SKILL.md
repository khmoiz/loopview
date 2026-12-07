---
name: verify-loopview
description: Use when you must prove a loopview change works. Run, capture proof.
---

# verify-loopview

Run the real loopview binary on synthetic input and capture proof. Use this skill for the run-proof rule in the reviewer brief.

Rules: keep all input and output under a scratch dir. Point `HOME` and `FACTORY_VERDICTS` into it. Never read or write the real user state. Use synthetic fixtures only.

```
S=~/.hermes/cache/scratch/verify-loopview-<tag>
B=$PWD/target/release/loopview        # or the built clone's target/release/loopview
```

## 1. Launch

`cargo build --release`, then `python3 skills/verify-loopview/build_fixtures.py $S`. The script writes the fixtures in their oldest shape:

- `$S/home/.hermes/state.db`: Hermes db with no `messages.tool_name` column.
- `$S/home/.claude/projects/proj-old/`: Claude jsonl in the oldest shape (from `tests/fixtures/claude_code/proj-old`).
- `$S/metrics.json`: metrics with no `done_without_ack` and cards with `verdicts` but no `first_pass`.
- `$S/flow.json`: flow file (from `tests/fixtures/flow_fixture.json`).
- `$S/verdicts.jsonl`: empty `FACTORY_VERDICTS` file.

## 2. Health test

`HOME=$S/home $B --version` prints `loopview <version>`. If it fails, stop: the build or setup is wrong.

## 3. Drive

All rows at once: `python3 skills/verify-loopview/verify.py $S [--bin $B]`. It runs every row below, checks each proof string, and exits 1 when a row misses its proof. To run one row by hand, use its command with `env HOME=$S/home FACTORY_VERDICTS=$S/verdicts.jsonl` in front.

TUI pages: `tmux new-session -d -s lv -x 80 -y 24 "env HOME=$S/home FACTORY_VERDICTS=$S/verdicts.jsonl $B --file $S/metrics.json --flow $S/flow.json --hermes --claude-code"`, then `tmux send-keys -t lv <key>` and `tmux capture-pane -p -t lv`. Do it again at `-x 130 -y 40`.

## 4. Evidence

`verify.py` writes `$S/out/<row>.txt` for each row and `$S/out/<page>-<W>x<H>.png` for each TUI page. Look at the PNG with `vision_analyze`: no wrapped or cut lines, the proof text is on screen. A "Checked:" line names the command and the proof you saw.

## 5. Cleanup

`verify.py` kills each tmux session it starts. Kill any session you started by hand: `tmux kill-session -t lv`. Then `trash $S`. Never use recursive `rm`.

## Feature map

| Feature | User reaches it | Agent drives it (exact command) | Proof (observable state) | Oldest input shape | Fixture | Source path |
|---|---|---|---|---|---|---|
| Flow page | key `1` | TUI launch, `send-keys 1`, at 80x24 and 130x40 | `Flow` page renders, no wrapped lines | flow file of the oldest fixture | `$S/flow.json` | `src/ui.rs` |
| Health page: first-pass panel | key `2` | TUI launch, `send-keys 2` | `pass_at_1` row with value and state | cards with `verdicts` and no `first_pass` | `$S/metrics.json` | `src/ui.rs` |
| Health page: data age | key `2` | TUI launch, `send-keys 2` | `Data age: <h> h, stale` line | metrics with an old `generated` | `$S/metrics.json` | `src/data.rs` |
| Health page: unconfirmed | key `2` | TUI launch, `send-keys 2` | `unconfirmed: 1` and `oldest: no date` | metrics with no `done_without_ack` | `$S/metrics.json` | `src/data.rs` |
| Sessions page | key `S` | TUI launch, `send-keys S` | Hermes row `20261207` and Claude row `a0000319` | both sources below | `$S/home` | `src/app.rs` |
| `--plain` | flag | `$B --file $S/metrics.json --plain` | `Data age:` and `unconfirmed: 1` lines | metrics with no `done_without_ack` | `$S/metrics.json` | `src/plain.rs` |
| `--json` | flag | `$B --hermes --json` | `"id":"20261207_verify01"` | Hermes db with no `messages.tool_name` | `$S/home/.hermes/state.db` | `src/main.rs` |
| MCP | `--mcp` on stdio | `initialize` then `tools/call list_sessions` lines into `$B --hermes --mcp` | `"serverInfo":{"name":"loopview"` and the session id | Hermes db with no `messages.tool_name` | `$S/home/.hermes/state.db` | `src/mcp.rs` |
| Hermes state.db | `--hermes` | `$B --hermes --json` | session row, Top tools `no data` on the Sessions page | no `messages.tool_name` column | `$S/home/.hermes/state.db` | `src/hermes.rs` |
| Claude jsonl | `--claude-code` | `$B --claude-code --json` | `"cwd":"/work/demo"` | oldest jsonl shape | `$S/home/.claude/projects/proj-old` | `src/claude.rs` |
| Metrics file | `--file` | `$B --file $S/metrics.json --plain` | metric rows print, no parse error | no `done_without_ack` | `$S/metrics.json` | `src/data.rs` |
| Verdicts | Cards and Health pages | `$B --file $S/metrics.json --plain` | `unconfirmed: 1` counts a card by its verdicts | card `verdicts` with no `first_pass` | `$S/metrics.json` | `src/data.rs` |
| First reject causes | `--plain` and `--json` (not the Health page) | `env HOME=$S/home FACTORY_VERDICTS=$S/verdicts.jsonl $B --file $S/metrics.json --plain` | `first reject causes: ... unknown=1` on the repo line; counts equal `verdict_count.py $S/verdicts.jsonl` for non-null causes | verdict record with no `first_reject_cause` or `model_served` | `$S/verdicts.jsonl` | `src/firstpass.rs` |
| Reviewer models | `--plain` and `--json` | same command | `reviewer model <role>: <model>=n` line; `--json` `models` has `"value":null` for no model | record with `model_served` null value | `$S/verdicts.jsonl` | `src/plain.rs` |

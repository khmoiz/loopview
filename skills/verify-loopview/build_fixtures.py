#!/usr/bin/env python3
"""Build the synthetic verify fixtures in their oldest shape under a scratch dir.

Usage: build_fixtures.py <scratch dir>
Writes:
  <S>/home/.hermes/state.db          Hermes db without messages.tool_name
  <S>/home/.claude/projects/proj-old Claude jsonl in the oldest shape (copy of tests/fixtures/claude_code/proj-old)
  <S>/metrics.json                   metrics without done_without_ack, cards without first_pass (verdicts only)
  <S>/flow.json                      flow file (copy of tests/fixtures/flow_fixture.json)
  <S>/verdicts.jsonl                 empty FACTORY_VERDICTS file
"""

import json
import os
import shutil
import sqlite3
import sys
import time

REPO = os.path.abspath(os.path.join(os.path.dirname(__file__), "..", ".."))
FIX = os.path.join(REPO, "tests", "fixtures")


def strip(value, keys):
    """Drop the keys at every level."""
    if isinstance(value, dict):
        return {k: strip(v, keys) for k, v in value.items() if k not in keys}
    if isinstance(value, list):
        return [strip(v, keys) for v in value]
    return value


def hermes_db(path):
    with open(os.path.join(FIX, "hermes", "schema.sql")) as f:
        schema = f.read().replace("    tool_name TEXT,\n", "")
    if os.path.exists(path):
        os.remove(path)
    db = sqlite3.connect(path)
    db.executescript(schema)
    now = time.time()
    db.execute(
        "INSERT INTO sessions (id, source, started_at, model, message_count, tool_call_count, cwd) "
        "VALUES ('20261207_verify01', 'cli', ?, 'claude-opus-5-5', 3, 2, '/tmp/verify-proj')",
        (now - 600,),
    )
    db.execute(
        "INSERT INTO messages (session_id, role, content, timestamp) VALUES ('20261207_verify01', 'user', 'hi', ?)",
        (now - 590,),
    )
    db.commit()
    db.close()


def main(argv):
    s = os.path.abspath(argv[1])
    home = os.path.join(s, "home")
    os.makedirs(os.path.join(home, ".hermes"), exist_ok=True)
    hermes_db(os.path.join(home, ".hermes", "state.db"))
    claude = os.path.join(home, ".claude", "projects", "proj-old")
    if not os.path.exists(claude):
        shutil.copytree(os.path.join(FIX, "claude_code", "proj-old"), claude)
    with open(os.path.join(FIX, "metrics_good.json")) as f:
        metrics = strip(json.load(f), {"done_without_ack", "first_pass"})
    with open(os.path.join(s, "metrics.json"), "w") as f:
        json.dump(metrics, f, indent=1)
    shutil.copyfile(
        os.path.join(FIX, "flow_fixture.json"), os.path.join(s, "flow.json")
    )
    open(os.path.join(s, "verdicts.jsonl"), "w").close()
    print(f"fixtures in {s}")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))

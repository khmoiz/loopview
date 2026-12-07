#!/usr/bin/env python3
"""Run every feature row of the loopview verify skill once. Exit 1 when a row misses its proof.

Usage: verify.py <scratch dir> [--bin PATH]
Needs: build_fixtures.py run first on the same dir, tmux, a release build.
Writes per row <S>/out/<row>.txt, and <S>/out/<page>-<W>x<H>.png for the TUI pages (Pillow).
Stops every tmux session it starts.
"""

import argparse
import os
import shlex
import subprocess
import sys
import time

REPO = os.path.abspath(os.path.join(os.path.dirname(__file__), "..", ".."))
MCP_IN = (
    '{"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}\n'
    '{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"list_sessions","arguments":{}}}\n'
)

# (row, args, stdin, proofs): every proof string must be in the output.
CLI_ROWS = [
    ("health", ["--version"], None, ["loopview "]),
    (
        "plain",
        ["--file", "{S}/metrics.json", "--plain"],
        None,
        ["Data age:", "unconfirmed: 1"],
    ),
    ("json-hermes", ["--hermes", "--json"], None, ['"id":"20261207_verify01"']),
    (
        "json-claude",
        ["--claude-code", "--json"],
        None,
        ['"schema_version":1', '"cwd":"/work/demo"'],
    ),
    (
        "mcp",
        ["--hermes", "--mcp"],
        MCP_IN,
        ['"serverInfo":{"name":"loopview"', "20261207_verify01"],
    ),
]
# (page, keys, proofs) at each size.
TUI_PAGES = [
    ("flow", "1", ["Flow"]),
    ("health", "2", ["Data age:", "unconfirmed: 1", "pass_at_1"]),
    ("sessions", "S", ["Sessions", "20261207", "a0000319"]),
]
SIZES = [(80, 24), (130, 40)]
TUI_ARGS = [
    "--file",
    "{S}/metrics.json",
    "--flow",
    "{S}/flow.json",
    "--hermes",
    "--claude-code",
]


def png(text, path):
    """Render a pane capture to a PNG for vision checks. Skip when Pillow is missing."""
    try:
        from PIL import Image, ImageDraw, ImageFont
    except ImportError:
        return
    lines = text.splitlines() or [""]
    try:
        font = ImageFont.truetype("/System/Library/Fonts/Menlo.ttc", 14)
    except OSError:
        font = ImageFont.load_default()
    w = max(len(line) for line in lines) * 9 + 20
    img = Image.new("RGB", (max(w, 200), len(lines) * 18 + 20), "black")
    draw = ImageDraw.Draw(img)
    for i, line in enumerate(lines):
        draw.text((10, 10 + i * 18), line, fill="white", font=font)
    img.save(path)


def main(argv=None):
    p = argparse.ArgumentParser()
    p.add_argument("scratch")
    p.add_argument("--bin", default=os.path.join(REPO, "target", "release", "loopview"))
    a = p.parse_args(argv)
    s = os.path.abspath(a.scratch)
    out = os.path.join(s, "out")
    os.makedirs(out, exist_ok=True)
    env = dict(
        os.environ,
        HOME=os.path.join(s, "home"),
        FACTORY_VERDICTS=os.path.join(s, "verdicts.jsonl"),
    )
    failed = []

    def check(row, text, proofs):
        with open(os.path.join(out, row + ".txt"), "w") as f:
            f.write(text)
        miss = [x for x in proofs if x not in text]
        print(
            f"{'OK  ' if not miss else 'FAIL'} {row}"
            + (f": missing {miss}" if miss else "")
        )
        if miss:
            failed.append(row)

    for row, args, stdin, proofs in CLI_ROWS:
        cmd = [a.bin] + [x.format(S=s) for x in args]
        r = subprocess.run(
            cmd, input=stdin, capture_output=True, text=True, env=env, timeout=60
        )
        check(row, r.stdout + r.stderr, proofs)

    tui = " ".join(shlex.quote(x) for x in [a.bin] + [x.format(S=s) for x in TUI_ARGS])
    for w, h in SIZES:
        name = f"verify-lv-{os.getpid()}-{w}"
        launch = f"env HOME={shlex.quote(env['HOME'])} FACTORY_VERDICTS={shlex.quote(env['FACTORY_VERDICTS'])} {tui}"
        subprocess.run(
            [
                "tmux",
                "new-session",
                "-d",
                "-s",
                name,
                "-x",
                str(w),
                "-y",
                str(h),
                launch,
            ],
            check=True,
        )
        try:
            time.sleep(2)
            for page, key, proofs in TUI_PAGES:
                subprocess.run(["tmux", "send-keys", "-t", name, key], check=True)
                time.sleep(1)
                text = subprocess.run(
                    ["tmux", "capture-pane", "-p", "-t", name],
                    capture_output=True,
                    text=True,
                    check=True,
                ).stdout
                row = f"{page}-{w}x{h}"
                check(row, text, proofs)
                png(text, os.path.join(out, row + ".png"))
        finally:
            subprocess.run(["tmux", "kill-session", "-t", name], capture_output=True)
    print(f"{'FAIL' if failed else 'OK'}: {len(failed)} row(s) failed, output in {out}")
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main())

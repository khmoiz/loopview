#!/usr/bin/env bash
# Times loopview on an invented Claude Code transcript tree (no real data).
# Usage: scripts/bench.sh [FILES] [AVG_KB] [PROJECTS] [RUNS]   (default 500 50 20 3)
# Needs only bash and python3 (stdlib). Builds the release binary first.
set -euo pipefail
cd "$(dirname "$0")/.."
cargo build --release --quiet
BIN="$PWD/target/release/loopview"
[ -x "$BIN" ] || BIN="$BIN.exe"
TREE="$(mktemp -d "${TMPDIR:-/tmp}/loopview-bench.XXXXXX")"
trap 'python3 -c "import shutil,sys; shutil.rmtree(sys.argv[1], True)" "$TREE"' EXIT
python3 - "$BIN" "$TREE" "${1:-500}" "${2:-50}" "${3:-20}" "${4:-3}" <<'PY'
import json, os, random, subprocess, sys, threading, time

bin_, out, n, avg_kb, nproj, runs = sys.argv[1], sys.argv[2], *map(int, sys.argv[3:7])

# Invented tree: fixed seed, fake ids, paths under /tmp/demo, filler text.
random.seed(7)
filler = "lorem ipsum \"quoted\" text\\n with escapes " * 20
total = 0
for i in range(n):
    p = os.path.join(out, f"-tmp-demo-proj{i % nproj}")
    os.makedirs(p, exist_ok=True)
    sid = f"0000{i:04x}-demo-0000-0000-{i:012d}"
    target = int(avg_kb * 1024 * random.uniform(0.5, 1.5))
    size, k, lines = 0, 0, []
    while size < target:
        k += 1
        ts = f"2026-12-0{1 + k % 3}T1{k % 10}:00:{k % 60:02d}.000Z"
        base = {"sessionId": sid, "cwd": f"/tmp/demo/proj{i % nproj}", "timestamp": ts}
        if k % 2:
            r = {"type": "user", **base, "message": {"role": "user", "content": [
                {"type": "tool_result", "tool_use_id": f"t{k}", "content": filler}]}}
        else:
            r = {"type": "assistant", **base, "requestId": f"req{i}_{k}", "message": {
                "model": "demo-model", "id": f"m{i}_{k}",
                "content": [{"type": "text", "text": filler},
                            {"type": "tool_use", "id": f"t{k+1}", "name": "Read", "input": {"x": filler[:200]}}],
                "usage": {"input_tokens": 10, "cache_read_input_tokens": 100,
                          "cache_creation_input_tokens": 5, "output_tokens": 50}}}
        s = json.dumps(r) + "\n"
        lines.append(s)
        size += len(s)
    with open(os.path.join(p, sid + ".jsonl"), "w") as f:
        f.writelines(lines)
    total += size
print(f"tree: {n} files, {total / 1e6:.1f} MB, {nproj} projects (invented)")

mcp_in = json.dumps({"jsonrpc": "2.0", "id": 1, "method": "tools/call",
                     "params": {"name": "list_sessions", "arguments": {}}}) + "\n"
cases = {
    "--plain": ([bin_, "--plain", "--claude-code", out], None),
    "--json": ([bin_, "--json", "--claude-code", out], None),
    "--mcp list_sessions": ([bin_, "--mcp", "--claude-code", out], mcp_in),
}

def once(argv, stdin):
    t0 = time.perf_counter()
    subprocess.run(argv, input=stdin, text=True, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, check=True)
    return time.perf_counter() - t0

def watch_changes(path, runs):
    """Seconds from each append to the next --watch event line, in ONE long-running watch.
    A new watch per run measured macOS start-up: FSEvents can deliver late just after a stream starts."""
    p = subprocess.Popen([bin_, "--watch", "--json", "--claude-code", out], stdout=subprocess.PIPE, text=True)
    got = threading.Event()
    def reader():
        for _ in p.stdout:
            got.set()
    threading.Thread(target=reader, daemon=True).start()
    got.wait(30)  # first full event after start
    time.sleep(1.0)
    times = []
    for i in range(runs):
        got.clear()
        t0 = time.perf_counter()
        # A tool_use with no result changes the session state, so one event is due.
        with open(path, "a") as f:
            f.write(json.dumps({"type": "assistant", "sessionId": f"bench{i}", "timestamp": "2026-12-04T12:00:00.000Z",
                                "message": {"content": [{"type": "tool_use", "id": f"z{i}", "name": "Bash"}]}}) + "\n")
        times.append(time.perf_counter() - t0 if got.wait(30) else float("nan"))
        time.sleep(0.3)
    p.kill()
    p.wait()
    return times

def mcp_second():
    """Seconds for a second list_sessions call in one --mcp process, with no file change between the calls."""
    p = subprocess.Popen([bin_, "--mcp", "--claude-code", out], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True)
    p.stdin.write(mcp_in)
    p.stdin.flush()
    p.stdout.readline()
    t0 = time.perf_counter()
    p.stdin.write(mcp_in.replace('"id": 1', '"id": 2'))
    p.stdin.flush()
    p.stdout.readline()
    dt = time.perf_counter() - t0
    p.stdin.close()
    p.wait()
    return dt

first = next(os.path.join(r, f) for r, _, fs in sorted(os.walk(out)) for f in sorted(fs) if f.endswith(".jsonl"))
results = {}
for name, (argv, stdin) in cases.items():
    once(argv, stdin)  # warm the file cache, not counted
    results[name] = [once(argv, stdin) for _ in range(runs)]
results["--mcp second call, no change"] = [mcp_second() for _ in range(runs)]
results["--watch one change"] = watch_changes(first, runs)

print(f"\n| case | runs (s) | median (s) |\n|---|---|---|")
for name, ts in results.items():
    med = sorted(ts)[len(ts) // 2]
    print(f"| {name} | {', '.join(f'{t:.3f}' for t in ts)} | {med:.3f} |")
PY

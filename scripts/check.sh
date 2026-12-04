#!/usr/bin/env bash
# Checks the demo files against docs/schema, and proves a broken sample fails.
# Uses the jsonschema package via uvx (no project dependency).
set -euo pipefail
cd "$(dirname "$0")/.."
# PYTHONPATH is cleared: a host venv's site-packages can shadow the uvx-installed jsonschema.
JS=(env -u PYTHONPATH uvx --from jsonschema jsonschema)
tmp="${TMPDIR:-/tmp}/loopview-schema-check"
mkdir -p "$tmp"

# The demo files hold __GENERATED__ where a real time goes; put a fixed ISO time in.
for name in metrics flow queue; do
  src="demo/$name.json"
  [ "$name" = metrics ] && src="demo/metrics.json"
  sed 's/__GENERATED__/2026-12-01T18:30:00Z/g' "$src" > "$tmp/$name.json"
  "${JS[@]}" -i "$tmp/$name.json" "docs/schema/$name.schema.json"
  echo "ok: $src matches docs/schema/$name.schema.json"
done

# Negative: a queue with a string depth and a card with no required fields must fail.
printf '%s' '{"generated":"2026-12-01T18:30:00Z","queues":{"w":{"depth":"two","oldest_min":1,"running":0}},"cards":[{"id":"x"}]}' > "$tmp/broken.json"
if "${JS[@]}" -i "$tmp/broken.json" docs/schema/queue.schema.json 2>/dev/null; then
  echo "FAIL: broken sample passed the schema" >&2
  exit 1
fi
echo "ok: broken sample is rejected"
rm -f "$tmp/metrics.json" "$tmp/flow.json" "$tmp/queue.json" "$tmp/broken.json"

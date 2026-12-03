#!/usr/bin/env python3
"""PR status report: one sticky comment built only from data already on the PR.

Usage:
  python3 scripts/pr_report.py <pr> [--post] [--repo OWNER/NAME]

Prints the Markdown report. With --post, creates or edits the sticky comment
(marker line below). Python stdlib only; reads and writes through `gh api`,
called with an argv list (no shell).

Parsing rules (heuristics, documented so reviewers can check them):
- A reviewer verdict is a comment whose first non-empty line is
  `<Role>: PASS` or `<Role>: CHANGES`. Bot comments and any comment that
  contains the marker are not parsed.
- `B:` lines of a CHANGES verdict are blockers, numbered 1..n in order.
  Blocker i is cleared by a later worker line that starts with `B<i>` and
  contains `fixed in`, or that names the blocker's `file:line` and contains
  `fixed in`. A later PASS from the same role clears all of its blockers.
- Round = number of verdicts by one role; the cap is ROUND_CAP.
- Required roles and the level come from triage.py for the PR's files. A required
  role with no verdict is `missing`, and the status stays `Waiting on review`.
"""

import argparse
import json
import os
import re
import subprocess
import sys

MARKER = "<!-- pr-report -->"
ROUND_CAP = 3
TOP_FILES = 15
DEFAULT_REPO = "khmoiz/loopview"
GITHUB_BODY_LIMIT = 65000

PR_NUMBER_RE = re.compile(r"[0-9]{1,9}")
REPO_RE = re.compile(r"[A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+")
VERDICT_RE = re.compile(r"^\s*([A-Za-z][A-Za-z /&-]{0,40}?)\s*:\s*(PASS|CHANGES)\s*$")
TAG_LINE_RE = r"^\s*{tag}:\s*(.*\S)\s*$"
FIXED_RE = re.compile(r"fixed in\s+[0-9a-f]{7,40}", re.IGNORECASE)
BLOCKER_TAG_RE = re.compile(r"^\s*B(\d+)\b")
LOCATION_RE = re.compile(r"[\w./-]+\.\w+:\d+")
CONVENTIONAL_RE = re.compile(
    r"^(feat|fix|docs|style|refactor|perf|test|build|ci|chore|revert)"
    r"(\([^()\r\n]+\))?!?: \S"
)
CLOSES_RE = re.compile(r"(?i)\b(?:closes|fixes|resolves)\s+#(\d+)")
FAILED_CONCLUSIONS = {"failure", "cancelled", "timed_out", "action_required", "startup_failure"}


class GhError(RuntimeError):
    pass


# ---------- GitHub access (argv list, no shell) ----------

def gh_api(path, method=None, body=None):
    argv = ["gh", "api", "-H", "Accept: application/vnd.github+json"]
    if method:
        argv += ["--method", method]
    if body is not None:
        argv += ["--input", "-"]
    argv.append(path)
    proc = subprocess.run(
        argv,
        input=json.dumps(body) if body is not None else None,
        capture_output=True,
        text=True,
        check=False,
    )
    if proc.returncode != 0:
        raise GhError(f"gh api {path} failed: {proc.stderr.strip()}")
    return proc.stdout


def gh_list(path, key=None):
    """Read every page of a list endpoint (100 per page)."""
    items = []
    page = 1
    sep = "&" if "?" in path else "?"
    while True:
        data = json.loads(gh_api(f"{path}{sep}per_page=100&page={page}"))
        chunk = data.get(key, []) if key else data
        items.extend(chunk)
        if len(chunk) < 100:
            return items
        page += 1


def fetch(repo, pr):
    base = f"repos/{repo}"
    meta = json.loads(gh_api(f"{base}/pulls/{pr}"))
    return {
        "meta": meta,
        "comments": gh_list(f"{base}/issues/{pr}/comments"),
        "files": gh_list(f"{base}/pulls/{pr}/files"),
        "commits": gh_list(f"{base}/pulls/{pr}/commits"),
        "checks": gh_list(f"{base}/commits/{meta['head']['sha']}/check-runs", key="check_runs"),
    }


# ---------- parsing (pure, tested) ----------

def is_bot(comment):
    user = comment.get("user") or {}
    return user.get("type") == "Bot" or user.get("login", "").endswith("[bot]")


def tagged(lines, tag):
    rx = re.compile(TAG_LINE_RE.format(tag=re.escape(tag)))
    out = []
    for line in lines:
        m = rx.match(line)
        if m:
            out.append(m.group(1).strip())
    return out


def quote(text):
    """Neutralise user text: no mentions, no marker or HTML, no table breaks."""
    text = text.replace("`", "'").replace("@", "@\u200b")
    text = text.replace("<", "&lt;").replace(">", "&gt;").replace("|", "\\|")
    return text


def open_blockers(blockers, later_lines):
    """Return the blockers no later `fixed in` line clears."""
    still_open = []
    for n, text in enumerate(blockers, 1):
        loc = LOCATION_RE.search(text)
        cleared = False
        for line in later_lines:
            if not FIXED_RE.search(line):
                continue
            tag = BLOCKER_TAG_RE.match(line)
            if (tag and int(tag.group(1)) == n) or (loc and loc.group(0) in line):
                cleared = True
                break
        if not cleared:
            still_open.append(text)
    return still_open


def required_rows(plan, roles):
    """One row per required role: the model, and PASS / CHANGES / missing from its latest verdict."""
    rows = []
    for role in plan["reviewers"]:
        found = next((r for r in roles if role.casefold() in r["role"].casefold()), None)
        rows.append({"role": role, "model": plan["models"][role],
                     "status": found["verdict"] if found else "missing"})
    return rows


def summarise(meta, comments, files, commits, checks, plan=None):
    """Turn raw API data into a plain dict the renderer uses. `plan` is a triage result."""
    humans = [c for c in comments if not is_bot(c) and MARKER not in (c.get("body") or "")]

    verdicts = {}       # role -> list of verdict dicts, oldest first
    worker_lines = []   # (index, line) for every non-verdict comment
    orchestrator = []   # (line, link)
    followups = []      # (role, text, link)

    for idx, c in enumerate(humans):
        lines = (c.get("body") or "").splitlines()
        link = c.get("html_url", "")
        first = next((ln for ln in lines if ln.strip()), "")
        m = VERDICT_RE.match(first)
        if m:
            role, verdict = m.group(1).strip(), m.group(2)
            notes = tagged(lines, "F")
            verdicts.setdefault(role, []).append({
                "index": idx,
                "verdict": verdict,
                "blockers": tagged(lines, "B"),
                "link": link,
            })
            followups.extend((role, t, link) for t in notes)
        else:
            worker_lines.extend((idx, ln.strip()) for ln in lines)
        orchestrator.extend((ln.strip(), link) for ln in lines if ln.strip().startswith("Orchestrator:"))

    roles = []
    blockers_out = []
    for role in sorted(verdicts):
        history = verdicts[role]
        latest = history[-1]
        open_list = []
        if latest["verdict"] == "CHANGES":
            later = [ln for idx, ln in worker_lines if idx > latest["index"]]
            open_list = open_blockers(latest["blockers"], later)
        roles.append({
            "role": role,
            "verdict": latest["verdict"],
            "round": len(history),
            "link": latest["link"],
            "open": open_list,
            "changes_asked": latest["verdict"] == "CHANGES",
        })
        blockers_out.extend((role, text, latest["link"]) for text in open_list)

    by_name = {}
    for run in checks:
        name = run.get("name", "")
        if name not in by_name or run["id"] > by_name[name]["id"]:
            by_name[name] = run
    check_rows = []
    for name in sorted(by_name):
        run = by_name[name]
        if run.get("status") != "completed":
            state = "pending"
        else:
            state = run.get("conclusion") or "unknown"
        check_rows.append({"name": name, "state": state, "link": run.get("html_url", "")})

    bad_titles = [
        c["commit"]["message"].splitlines()[0]
        for c in commits
        if not CONVENTIONAL_RE.match(c["commit"]["message"].splitlines()[0])
    ]

    max_round = max((r["round"] for r in roles), default=0)
    failed = [c for c in check_rows if c["state"] in FAILED_CONCLUSIONS]
    pending = [c for c in check_rows if c["state"] == "pending"]
    required = required_rows(plan, roles) if plan else []
    missing = [r for r in required if r["status"] == "missing"]

    if max_round > ROUND_CAP:
        status = "Round cap reached"
    elif blockers_out or failed:
        status = "Changes asked"
    elif pending:
        status = "Waiting on CI"
    elif not roles or missing:
        status = "Waiting on review"
    elif any(r["changes_asked"] for r in roles):
        status = "Waiting on re-review"
    else:
        status = "Ready"

    closes = CLOSES_RE.search(meta.get("body") or "")
    return {
        "number": meta["number"],
        "base": meta["base"]["ref"],
        "head": meta["head"]["sha"][:7],
        "closes": closes.group(1) if closes else None,
        "level": plan["level"] if plan else None,
        "level_name": plan["name"] if plan else None,
        "required": required,
        "status": status,
        "max_round": max_round,
        "roles": roles,
        "blockers": blockers_out,
        "followups": followups,
        "orchestrator": orchestrator,
        "checks": check_rows,
        "bad_titles": bad_titles,
        "files": sorted(files, key=lambda f: (-(f["additions"] + f["deletions"]), f["filename"])),
    }


# ---------- rendering ----------

def render(s):
    out = [MARKER]
    extra = []
    if s["closes"]:
        extra.append(f"closes #{s['closes']}")
    extra.append(f"base `{s['base']}`")
    extra.append(f"head `{s['head']}`")
    if s["level"]:
        extra.insert(0, f"level {s['level']} {s['level_name']}")
    out.append(f"**Status: {s['status']}** (PR #{s['number']}, {', '.join(extra)})")
    if s["bad_titles"]:
        out.append("")
        out.append(f"Commit titles not Conventional: {len(s['bad_titles'])}")
        out.extend(f"- {quote(t)}" for t in s["bad_titles"])

    if s["required"]:
        out += ["", "**Required roles**", "", "| Role | Model | Status |", "|---|---|---|"]
        out += [f"| {quote(r['role'])} | {r['model']} | {r['status']} |" for r in s["required"]]

    out += ["", "**Reviewers**", "", "| Role | Latest | Round | Comment |", "|---|---|---|---|"]
    if s["roles"]:
        for r in s["roles"]:
            out.append(f"| {quote(r['role'])} | {r['verdict']} | {r['round']} | [link]({r['link']}) |")
    else:
        out.append("| none yet | - | - | - |")

    out += ["", "**Open blockers**", ""]
    if s["blockers"]:
        for role, text, link in s["blockers"]:
            out.append(f"- {quote(role)}: {quote(text)} ([link]({link}))")
    else:
        out.append("None.")

    out += ["", "<details>", f"<summary>Follow-ups: {len(s['followups'])}</summary>", ""]
    out += [f"- {quote(role)}: {quote(text)}" for role, text, _ in s["followups"]] or ["None."]
    out += ["", "</details>", "", "**CI**", ""]
    if s["checks"]:
        out += [f"- `{quote(c['name'])}`: {c['state']}" for c in s["checks"]]
    else:
        out.append("No checks reported.")

    files = s["files"]
    total_add = sum(f["additions"] for f in files)
    total_del = sum(f["deletions"] for f in files)
    out += ["", "<details>",
            f"<summary>Files: {len(files)} changed, +{total_add} -{total_del}</summary>", "",
            "| File | Lines |", "|---|---|"]
    for f in files[:TOP_FILES]:
        out.append(f"| `{quote(f['filename'])}` | +{f['additions']} -{f['deletions']} |")
    if len(files) > TOP_FILES:
        out.append(f"| ... {len(files) - TOP_FILES} more files | |")
    out += ["", "</details>", "", "<details>",
            f"<summary>Orchestrator decisions: {len(s['orchestrator'])}</summary>", ""]
    out += [f"- {quote(line)} ([link]({link}))" for line, link in s["orchestrator"]] or ["None."]
    out += ["", "</details>", ""]

    body = "\n".join(out)
    if len(body) > GITHUB_BODY_LIMIT:
        body = body[: GITHUB_BODY_LIMIT - 200] + "\n\n_Report cut: too long for one comment._\n"
    return body


def build_report(meta, comments, files, commits, checks, plan=None):
    return render(summarise(meta, comments, files, commits, checks, plan))


# ---------- posting ----------

def find_sticky(comments, login):
    for c in comments:
        body = c.get("body") or ""
        if body.startswith(MARKER) and (is_bot(c) or (login and c["user"]["login"] == login)):
            return c
    return None


def current_login():
    try:
        return json.loads(gh_api("user"))["login"]
    except (GhError, KeyError, ValueError):
        return None  # Actions token: only the Bot comment is recognised


def post(repo, pr, body, comments):
    sticky = find_sticky(comments, current_login())
    if sticky:
        gh_api(f"repos/{repo}/issues/comments/{sticky['id']}", method="PATCH", body={"body": body})
        return "edited"
    gh_api(f"repos/{repo}/issues/{pr}/comments", method="POST", body={"body": body})
    return "created"


def validate_pr(value):
    if not PR_NUMBER_RE.fullmatch(value or ""):
        raise argparse.ArgumentTypeError("PR number must be digits")
    return int(value)


def main(argv=None):
    ap = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    ap.add_argument("pr", type=validate_pr)
    ap.add_argument("--post", action="store_true", help="create or edit the sticky comment")
    ap.add_argument("--repo", default=os.environ.get("GITHUB_REPOSITORY", DEFAULT_REPO))
    args = ap.parse_args(argv)
    if not REPO_RE.fullmatch(args.repo):
        ap.error("--repo must be OWNER/NAME")
    try:
        data = fetch(args.repo, args.pr)
        import triage  # lazy: triage imports this module
        plan = triage.build_result(args.pr, data["meta"]["base"]["ref"],
                                   triage.changed_paths(data["files"]), triage.load_rules())
        body = build_report(data["meta"], data["comments"], data["files"],
                            data["commits"], data["checks"], plan)
        print(body)
        if args.post:
            action = post(args.repo, args.pr, body, data["comments"])
            print(f"sticky comment {action}", file=sys.stderr)
    except GhError as exc:
        print(str(exc), file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())

#!/usr/bin/env python3
"""Severity triage: map changed paths to a review level (S0 to S4).

Usage:
  python3 scripts/triage.py <pr> [--repo OWNER/NAME] [--json] [--label]
  python3 scripts/triage.py --base <ref> [--json]

Rules: .github/review-rules.toml. Each changed file takes the highest level whose
globs match it; unmatched files take `default`. The PR takes the highest file level.
A PR into a `release_base` glob (release/*) takes the top level. --label sets one sev:S0..sev:S4
label on the PR and removes the other sev labels. Python stdlib only; GitHub access
goes through pr_report.gh_api (argv list, no shell).
"""

import argparse
import json
import os
import re
import subprocess
import sys
import tomllib
import urllib.parse

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)

import pr_report  # noqa: E402  (reuses gh_api, gh_list, validate_pr)

RULES_PATH = os.path.join(os.path.dirname(HERE), ".github", "review-rules.toml")
LEVEL_RE = re.compile(r"S[0-4]")
LABEL_COLOR = "ededed"


def rank(level):
    return int(level[1:])


def validate_rules(data):
    levels = data["levels"]
    if data["default"] not in levels:
        raise ValueError("default level is not defined")
    for name, spec in levels.items():
        if not LEVEL_RE.fullmatch(name):
            raise ValueError(f"bad level name: {name}")
        for key in ("name", "paths", "reviewers", "qa", "models"):
            if key not in spec:
                raise ValueError(f"level {name} lacks {key}")
        if set(spec["models"]) != set(spec["reviewers"]):
            raise ValueError(f"level {name}: models must name exactly the reviewers")
    return data


def load_rules(path=RULES_PATH):
    with open(path, "rb") as fh:
        return validate_rules(tomllib.load(fh))


def glob_re(pattern):
    """Compile a path glob: `**/` = any dirs, `**` = anything, `*` = within one dir."""
    out = []
    i = 0
    while i < len(pattern):
        if pattern.startswith("**/", i):
            out.append("(?:.*/)?")
            i += 3
        elif pattern.startswith("**", i):
            out.append(".*")
            i += 2
        elif pattern[i] == "*":
            out.append("[^/]*")
            i += 1
        elif pattern[i] == "?":
            out.append("[^/]")
            i += 1
        else:
            out.append(re.escape(pattern[i]))
            i += 1
    return re.compile("".join(out))


def file_level(path, rules):
    levels = rules["levels"]
    for name in sorted(levels, key=rank, reverse=True):
        if any(glob_re(p).fullmatch(path) for p in levels[name]["paths"]):
            return name
    return rules["default"]


def is_release_base(base, pattern):
    ref = base[len("origin/"):] if base.startswith("origin/") else base
    return glob_re(pattern).fullmatch(ref) is not None


def triage(files, rules, base=None):
    levels = rules["levels"]
    by_level = {name: [] for name in levels}
    for path in files:
        by_level[file_level(path, rules)].append(path)
    if base is not None and is_release_base(base, rules["release_base"]):
        level = max(levels, key=rank)
    elif files:
        level = max((file_level(f, rules) for f in files), key=rank)
    else:
        level = rules["default"]
    spec = levels[level]
    return {
        "level": level,
        "name": spec["name"],
        "files": {k: sorted(v) for k, v in sorted(by_level.items()) if v},
        "reviewers": spec["reviewers"],
        "qa": spec["qa"],
        "models": spec["models"],
    }


def build_result(pr, base, files, rules):
    """Triage result plus the PR number and base ref (None for --base runs)."""
    return {"pr": pr, "base": base, **triage(files, rules, base)}


def render(result):
    lines = [f"{result['level']} {result['name']}", ""]
    lines.append("Matched files:")
    if result["files"]:
        for level, paths in result["files"].items():
            lines += [f"  {level}: {p}" for p in paths]
    else:
        lines.append("  none")
    lines += ["", "Roles and models:"]
    lines += [f"  {role}: {result['models'][role]}" for role in result["reviewers"]]
    lines.append("QA: " + ", ".join(result["qa"]))
    return "\n".join(lines)


def apply_label(repo, pr, level, rules):
    want = f"sev:{level}"
    names = {lb["name"] for lb in pr_report.gh_list(f"repos/{repo}/labels")}
    for lv in sorted(rules["levels"], key=rank):
        label = f"sev:{lv}"
        if label not in names:
            pr_report.gh_api(f"repos/{repo}/labels", method="POST", body={
                "name": label, "color": LABEL_COLOR,
                "description": rules["levels"][lv]["name"]})
    current = [lb["name"] for lb in pr_report.gh_list(f"repos/{repo}/issues/{pr}/labels")]
    for name in current:
        if name.startswith("sev:") and name != want:
            pr_report.gh_api(f"repos/{repo}/issues/{pr}/labels/{urllib.parse.quote(name, safe='')}",
                             method="DELETE")
    if want not in current:
        pr_report.gh_api(f"repos/{repo}/issues/{pr}/labels", method="POST", body={"labels": [want]})


def git_changed(base):
    proc = subprocess.run(["git", "diff", "--name-only", "--no-renames", f"{base}...HEAD"],
                          capture_output=True, text=True, check=False)
    if proc.returncode != 0:
        raise pr_report.GhError(f"git diff failed: {proc.stderr.strip()}")
    return [ln for ln in proc.stdout.splitlines() if ln]


def changed_paths(file_items):
    """Every path a PR touches: the new name, and the old name for renames."""
    out = []
    for item in file_items:
        out.append(item["filename"])
        if item.get("previous_filename"):
            out.append(item["previous_filename"])
    return out


def main(argv=None):
    ap = argparse.ArgumentParser(description=__doc__.split("\n")[1])
    ap.add_argument("pr", nargs="?", type=pr_report.validate_pr)
    ap.add_argument("--base", help="git ref to diff against (no PR)")
    ap.add_argument("--repo", default=os.environ.get("GITHUB_REPOSITORY", pr_report.DEFAULT_REPO))
    ap.add_argument("--json", action="store_true")
    ap.add_argument("--label", action="store_true", help="set the sev:S* label on the PR")
    args = ap.parse_args(argv)
    if bool(args.pr) == bool(args.base):
        ap.error("give exactly one of <pr> or --base")
    if args.base and (args.base.startswith("-") or args.label):
        ap.error("--base takes a ref only (no leading '-', no --label)")
    if not pr_report.REPO_RE.fullmatch(args.repo):
        ap.error("--repo must be OWNER/NAME")
    rules = load_rules()
    try:
        if args.pr:
            base = json.loads(pr_report.gh_api(f"repos/{args.repo}/pulls/{args.pr}"))["base"]["ref"]
            files = changed_paths(pr_report.gh_list(f"repos/{args.repo}/pulls/{args.pr}/files"))
        else:
            base = args.base
            files = git_changed(base)
        result = build_result(args.pr, base, files, rules)
        if args.label:
            apply_label(args.repo, args.pr, result["level"], rules)
    except pr_report.GhError as exc:
        print(str(exc), file=sys.stderr)
        return 1
    print(json.dumps(result, indent=2) if args.json else render(result))
    return 0


if __name__ == "__main__":
    sys.exit(main())

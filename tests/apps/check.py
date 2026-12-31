#!/usr/bin/env python3
"""Black-box application checks and an optional source-scope check. Python 3.10+."""
import argparse
import json
import subprocess
import sys
from pathlib import Path, PurePosixPath

DATA = Path(__file__).resolve().with_name("cases.json")
APPS = ("decision", "booking")


def unique(pairs):
    result = {}
    for key, value in pairs:
        if key in result:
            raise ValueError(f"duplicate key {key}")
        result[key] = value
    return result


def decode(data):
    return json.loads(data.decode("utf-8"), object_pairs_hook=unique)


def read_cases():
    data = decode(DATA.read_bytes())
    if data["schema"] != 1:
        raise ValueError("unsupported fixture schema")
    ids = set()
    for case in data["cases"]:
        name = case["id"]
        if name in ids or case["app"] not in APPS or case["phase"] not in ("base", "change"):
            raise ValueError(f"bad case {name}")
        if ("expect" in case) == bool(case.get("error")):
            raise ValueError(f"ambiguous outcome for {name}")
        ids.add(name)
    return data["cases"]


def check_case(command, case, timeout):
    request = (json.dumps(case["input"], ensure_ascii=False) + "\n").encode("utf-8")
    result = subprocess.run([*command, case["app"]], input=request, capture_output=True, timeout=timeout)
    if case.get("error"):
        if result.returncode <= 0 or result.stdout:
            return "expected a nonzero exit without a partial result"
        diagnostic = decode(result.stderr)
        if not isinstance(diagnostic, dict) or not all(
            isinstance(diagnostic.get(key), str) and diagnostic[key].strip()
            for key in ("code", "message")
        ):
            return "expected a structured error with code and message"
        return None
    if result.returncode != 0:
        return f"unexpected exit {result.returncode}"
    actual = decode(result.stdout)
    if actual != case["expect"]:
        return f"expected {case['expect']!r}, received {str(actual)[:350]}"
    return None


def run_cases(args):
    cmd = args.command
    if cmd and cmd[0] == "--":
        cmd = cmd[1:]
    if not cmd or args.timeout <= 0:
        raise ValueError("a command and a positive timeout are required")
    cases = [case for case in read_cases()
             if args.phase in ("all", case["phase"]) and args.app in ("all", case["app"])]
    if not cases:
        raise ValueError("empty test selection")
    failed = 0
    for case in cases:
        try:
            error = check_case(cmd, case, args.timeout)
        except (ValueError, subprocess.TimeoutExpired) as exc:
            error = str(exc)
        if error:
            failed += 1
        print(case["id"], "FAIL " + error if error else "PASS")
    print(f"{len(cases)-failed}/{len(cases)} passed")
    return int(bool(failed))


def git(*args):
    return subprocess.check_output(["git", *args])


def check_scope(args):
    # Resolve two commits to avoid silently including edits outside the chosen comparison.
    def resolve(ref):
        return git("rev-parse", "--verify", "--end-of-options", ref + "^{commit}").decode().strip()

    before, after = resolve(args.before), resolve(args.after)
    changed = git("diff", "--no-renames", "--no-ext-diff", "--name-only", "-z", before, after, "--")
    paths = [PurePosixPath(name.decode("utf-8")) for name in changed.split(b"\0") if name]
    roots = [PurePosixPath(root) for root in args.roots]
    if any(root.is_absolute() or ".." in root.parts or not root.parts for root in roots):
        raise ValueError("supply specific app directories relative to the repository root")
    bad = []
    found = set()
    for path in paths:
        allowed = False
        for root in roots:
            if not path.is_relative_to(root):
                continue
            rel = path.relative_to(root)
            if rel.suffix == ".mica":
                if "tests" not in rel.parts:
                    found.add(root)
                allowed = True
            if rel.parts[:2] == ("tests", "fixtures") and rel.suffix in (".json", ".jsonl"):
                allowed = True
        if not allowed:
            bad.append(path)
        print("OK" if allowed else "REVIEW", path)
    missing = sorted(set(roots) - found)
    for root in missing:
        print("NO APP SOURCE CHANGE", root)
    return int(bool(bad or missing))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    sub = parser.add_subparsers(dest="action", required=True)
    run = sub.add_parser("run", help="append the app name to the adapter command and pass one request via stdin")
    run.add_argument("--phase", choices=("base", "change", "all"), default="all")
    run.add_argument("--app", choices=(*APPS, "all"), default="all")
    run.add_argument("--timeout", type=float, default=15, help="seconds per case")
    run.add_argument("command", nargs=argparse.REMAINDER)
    scope = sub.add_parser("scope", help="compare only the paths changed between two Git commits")
    scope.add_argument("before")
    scope.add_argument("after")
    scope.add_argument("roots", nargs="+", help="project-relative app directories")
    args = parser.parse_args()
    return run_cases(args) if args.action == "run" else check_scope(args)


if __name__ == "__main__":
    try:
        sys.exit(main())
    except (ValueError, KeyError, TypeError, OSError, subprocess.CalledProcessError) as error:
        print(f"ERROR {error}", file=sys.stderr)
        sys.exit(2)

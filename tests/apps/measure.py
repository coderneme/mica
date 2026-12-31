"""Offline public regression replay. Times include process startup and response checks."""
import argparse
import hashlib
import json
from pathlib import Path
import subprocess
import sys
from time import perf_counter_ns

from check import decode, read_cases

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[1]
BINARY = ROOT / "target/release/mica"


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def freeze():
    paths = [ROOT / name for name in (
        "Cargo.toml", "Cargo.lock", ".cargo/config.toml", "engine/Cargo.toml",
        "tests/apps/adapter.py", "tests/apps/check.py", "tests/apps/measure.py",
        "tests/apps/cases.json", "tests/apps/reference.py", "tests/apps/reference_base.py",
    )]
    paths += sorted((ROOT / "src").rglob("*.rs"))
    return {"binary_sha256": digest(BINARY),
            "toolchain": {str(p.relative_to(ROOT)): digest(p) for p in paths}}


def invoke(command, case):
    started = perf_counter_ns()
    data = (json.dumps(case["input"], ensure_ascii=False) + "\n").encode()
    sample = {"id": case["id"], "passed": False}
    try:
        p = subprocess.run(command, input=data, capture_output=True, timeout=15)
        sample.update(exit=p.returncode, stdout_bytes=len(p.stdout), stderr_bytes=len(p.stderr))
        if case.get("error"):
            err = decode(p.stderr)
            sample["error"] = err["code"]
            sample["passed"] = (p.returncode > 0 and not p.stdout and
                                all(isinstance(err[k], str) and err[k].strip() for k in ("message", "code")))
        else:
            sample["output"] = decode(p.stdout)
            sample["passed"] = p.returncode == 0 and sample["output"] == case["expect"]
    except (ValueError, KeyError, TypeError, subprocess.TimeoutExpired) as exc:
        sample["failure"] = type(exc).__name__
    sample["elapsed_ns"] = perf_counter_ns() - started
    return sample


def report(stage, apps):
    base = stage == "base"
    ref = HERE / ("reference_base.py" if base else "reference.py")
    # No Python adapter on the measured Mica path.
    rows = []
    for i, case in enumerate(read_cases()):
        name = case["app"]
        if case["phase"] == "change" and (base or (stage == "decision" and name == "booking")):
            continue
        commands = [("mica", [BINARY, "app", "run", apps / name / "main.mica", "--allow", "stdin"]),
                    ("python", [sys.executable, ref, name])]
        for lang, cmd in commands[::(-1 if i % 2 else 1)]:
            rows.append(dict(language=lang, **invoke(cmd, case)))
    return {"stage": stage, "samples": rows, "binary_sha256": digest(BINARY),
            "sources": {str(p.relative_to(apps)): digest(p) for p in sorted(apps.rglob("*.mica"))},
            "agent": None}


if __name__ == "__main__":
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("stage", choices=["freeze", "base", "decision", "final"])
    cli.add_argument("--apps", type=Path, default=ROOT / "examples/apps")
    args = cli.parse_args()
    data = freeze() if args.stage == "freeze" else report(args.stage, args.apps)
    print(json.dumps(data, ensure_ascii=False, indent=2))
    sys.exit(int(any(not r["passed"] for r in data.get("samples", []))))

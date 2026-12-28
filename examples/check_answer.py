"""Check one Mica answer from stdin on the fixed inputs for a task."""
import argparse
import json
from pathlib import Path
import subprocess
import sys
import tempfile

from contrasts import alternative, extend, run_fixed
from peak_batch import BIN
from tasks import answer, task_inputs


# Append one row to the existing extension for every task in that family.
BOUNDARY = {
    "file": dict(extension="css", bytes=1024, path="print.css"),
    "test": dict(status="passed", signature="unit", duration_ms=8),
}


def samples(task, original):
    yield "original", original
    extended = extend(task, original)
    yield "extended", extended
    row = BOUNDARY.get(task.split("-", 1)[0])
    if row:
        yield "boundary", extended + json.dumps(row, separators=(",", ":")).encode() + b"\n"


def varied_samples(task, original):
    """Keep the existing cases. Add a row only when every reference ranking is identical."""
    fixed = list(samples(task, original))
    yield from fixed
    top = answer(task, original)["top"]
    if any(answer(task, data)["top"] != top for _, data in fixed[1:]):
        return

    # Choose from the same family in question order, independently of the submitted script.
    family = task.partition("-")[0]
    paths = dict.fromkeys(path for name, path in task_inputs() if name.partition("-")[0] == family)
    for path in paths:
        for row in path.read_bytes().splitlines():
            data = original.removesuffix(b"\n") + b"\n" + row + b"\n"
            if answer(task, data)["top"] != top:
                yield "varied", data
                return
    raise ValueError(f"no row changed the reference ranking for {task}")


# Append to the original input. Neither the answer nor the proposed script chooses these rows.
LARGE = [dict(path="demo." + ext, extension=ext, bytes=8193) for ext in ("wasm", "png", "ts")]
LIMIT_ROWS = {
    "file-size": LARGE[:1],
    "file-count": LARGE[:1],
    "file-paths": [dict(path=p, extension="js", bytes=1024) for p in ("tools.js", "docs.js")],
    "file-limit": LARGE,
    "tool-adjust": [dict(tool="lint", stage="adjust", units=-1, duration_ms=0)],
    "tool-check": [dict(tool="docs", stage="check", units=1, duration_ms=20)],
    "test-burst": [dict(status="failed", signature="bundle", duration_ms=80)],
}


def evaluation_samples(task, original):
    yield from varied_samples(task, original)
    if task in LIMIT_ROWS:
        extra = (json.dumps(r, separators=(",", ":")).encode() for r in LIMIT_ROWS[task])
        yield "limit", b"\n".join([original.removesuffix(b"\n"), *extra, b""])


class InvalidAnswer(ValueError):
    """Only this failure counts against the submitted script."""


def invoke(path, action, data=b"", *, options=()):
    result = subprocess.run([BIN, "--home", path.parent, action, path, *options],
                            input=data, capture_output=True)
    if result.returncode == 1:
        message = json.loads(result.stderr)["error"]
        if not isinstance(message, str):
            raise RuntimeError("expected a diagnostic from Mica")
        # The public fixtures are fixed. A bad field or record type is a script
        # error. Other run failures (for example, local I/O) must stop grading.
        if ((action == "check" and not message.startswith("cannot open ")) or
                message.startswith(("invalid record at row ", "invalid CI JSON at row "))):
            raise InvalidAnswer(message)
        raise RuntimeError(message)
    result.check_returncode()
    payload = json.loads(result.stdout)
    if not isinstance(payload, dict):
        raise RuntimeError(f"expected an object from mica {action}")
    return payload


def fixed_reports(path, variants):
    """Only for checked-in programs and their independent UTF-8 fixtures."""
    from hashlib import sha256

    jobs = [dict(id=name, jsonl=data.decode("utf-8"), input_sha256=sha256(data).hexdigest())
            for name, data in variants]
    raw = json.dumps(jobs, ensure_ascii=False, separators=(",", ":")).encode()
    report = invoke(path, "run", raw, options=("--inputs",))
    names = [name for name, _ in variants]
    if (len(set(names)) != len(names) or [r["id"] for r in report["items"]] != names
            or report["input_scans"] != len({data for _, data in variants})):
        raise RuntimeError("unexpected fixed input coverage or order")
    return {r["id"]: r["summary"] for r in report["items"]}


def check(folder, task, source, script, *, vary=False, verify=False, fixed=False):
    path = folder / "local.mica"
    path.write_text(script, encoding="utf-8")
    plan = invoke(path, "check")
    # Even a single selected row can look like a report after JSON decoding.
    if "select" in plan:
        raise InvalidAnswer("expected a report, got jsonl.select")
    if plan["wait"]:
        raise InvalidAnswer("run cannot wait for a reply. Use submit for scripts with await")
    original = source.read_bytes()
    inputs = evaluation_samples if verify else varied_samples if vary else samples
    variants = inputs(task, original)
    if fixed:
        variants = list(variants)
        reports = fixed_reports(path, variants)
    return differences(task, source, original, (
        (name, data, reports[name] if fixed else invoke(path, "run", data)) for name, data in variants))


def fixed_answers(folder, cases):
    """Compare complete sets of local examples. Any checker error stops the whole set."""
    work, jobs = [], []
    for task, source, code, variants in cases:
        variants = list(variants)
        work.append((task, source, variants))
        jobs.extend((f"{task}.{name}", code, data) for name, data in variants)
    results = run_fixed(folder, jobs)
    reports = {}
    for task, source, variants in work:
        rows = ((name, data, results[f"{task}.{name}"]) for name, data in variants)
        reports[task] = differences(task, source, dict(variants)["original"], rows)
    return reports


def differences(task, source, original, results):
    report = dict(task=task, input=source.name, first_top_difference=None, differences={})
    for name, data, actual in results:
        expected = answer(task, data)
        if not isinstance(actual["top"], list):
            raise RuntimeError("expected a ranked list from Mica")
        diff = {
            key: dict(expected=value, actual=actual[key])
            for key, value in expected.items() if actual[key] != value
        }
        report["differences"][name] = diff
        if "top" in diff and report["first_top_difference"] is None:
            report["first_top_difference"] = name
            # Store only what the caller must append to reproduce the first mismatch.
            added = data.splitlines()[len(original.splitlines()):]
            report["added_rows"] = [json.loads(line) for line in added]
    return report


def grade(folder, task, source, script):
    """Return only the outcome for attempts.score. Checker errors propagate."""
    if script is None or not script.strip():
        return "no_answer"
    try:
        report = check(folder, task, source, script, verify=True)
    except InvalidAnswer:
        return "invalid"
    return "wrong" if report["first_top_difference"] else "pass"


def fixed_cases(folder, cases, verify):
    """Run independent public fixtures in order, each with a private local.mica."""
    from concurrent.futures import ThreadPoolExecutor

    def one(case):
        with tempfile.TemporaryDirectory(dir=folder) as private:
            return verify(Path(private), case)

    with ThreadPoolExecutor(max_workers=2) as pool:
        return list(pool.map(one, cases))


def pairs(folder, inputs):
    work = [(task, path, alternative(task)[1], samples(task, path.read_bytes()))
            for task, path in inputs.items()]
    first = {name: [] for name in ("original", "extended", "boundary", "none")}
    examples = {}
    runs = 0
    for report in fixed_answers(folder, work).values():
        task = report["task"]
        runs += len(report["differences"])
        name = report["first_top_difference"]
        first[name or "none"].append(task)
        if name == "boundary":
            examples[task] = report["differences"][name]["top"]
    return dict(driver="examples/check_answer.py", tasks=len(inputs), runs=runs, model_calls=0,
                boundary_rows=BOUNDARY, first_top_difference=first, boundary_answers=examples)


def main():
    inputs = dict(task_inputs())
    parser = argparse.ArgumentParser(description=__doc__)
    mode = parser.add_mutually_exclusive_group(required=True)
    mode.add_argument("task", nargs="?", choices=inputs, metavar="TASK", help="ID in examples/tasks.json")
    mode.add_argument("--vary", choices=inputs, metavar="TASK", help="ensure two distinct reference rankings")
    mode.add_argument("--verify", choices=inputs, metavar="TASK", help="include the public ranking limit cases")
    mode.add_argument("--pairs", action="store_true", help="compare the 30 fixed alternatives")
    args = parser.parse_args()
    if not BIN.is_file():
        raise RuntimeError("build Mica first with cargo build --release --locked --bin mica")
    with tempfile.TemporaryDirectory() as tmp:
        folder = Path(tmp)
        if args.pairs:
            print(json.dumps(pairs(folder, inputs), indent=2))
            return 0
        # One byte beyond the script limit lets Mica reject an oversized answer.
        try:
            script = sys.stdin.buffer.read(4097).decode("utf-8")
        except UnicodeDecodeError:
            parser.error("expected a UTF-8 Mica script")
        try:
            task = args.verify or args.vary or args.task
            report = check(folder, task, inputs[task], script, vary=bool(args.vary), verify=bool(args.verify))
        except InvalidAnswer as exc:
            print(json.dumps({"error": str(exc)}, separators=(",", ":")), file=sys.stderr)
            return 2
        print(json.dumps(report))
        return int(report["first_top_difference"] is not None)


if __name__ == "__main__":
    try:
        sys.exit(main())
    except Exception as exc:
        # An uncaught Python exception would also exit 1, reserved for a wrong ranking.
        print(json.dumps({"error": f"checker failed: {type(exc).__name__}: {exc}"}), file=sys.stderr)
        sys.exit(3)

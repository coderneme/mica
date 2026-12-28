"""Compare two valid scripts on the same data. No model calls or timing claims."""
from hashlib import sha256
import json
from pathlib import Path
import subprocess as sp
import tempfile

from peak_batch import BIN, HERE
from report_session import decode_reply
from tasks import SOLUTIONS, answer, cases, program


# The same additions apply to every question in a family.
EXTRA = {
    "file": [dict(extension="css", bytes=8193, path="main.css")],
    "tool": [dict(tool="test", stage="check", units=1, duration_ms=50),
             dict(tool="pack", stage="archive", units=3, duration_ms=20)],
    "test": [dict(status="passed", signature="publish", duration_ms=9000)],
}
NAMES = {"file-empty": 'count_value(rows, .path, "main.js")',
         "tool-comma": 'count_value(rows, .tool, "format")'}
RESULT = {"top", "matched", "groups", "rows", "input_bytes"}


def one_more(call):
    # Only used on the numeric final arguments of these fixed examples.
    prefix, n = call.removesuffix(")").rsplit(", ", 1)
    return f"{prefix}, {int(n)+1})"


def alternative(task):
    where, op, _ = SOLUTIONS[task]
    if where.startswith("at_least("):
        return "raise_minimum", program(one_more(where), op)
    if where.startswith("equals("):
        return "omit_filter", program("", op.replace("(selected,", "(rows,"))
    if task in NAMES:
        return "other_name", program("", NAMES[task])
    return "one_more_group", program("", one_more(op))


def extend(task, data):
    extra = EXTRA[task.split("-", 1)[0]]
    lines = [json.dumps(row, separators=(",", ":")).encode() for row in extra]
    return b"\n".join([data.removesuffix(b"\n"), *lines, b""])


def run(folder, script, data):
    path = folder / "local.mica"
    path.write_text(script)
    return decode_reply(sp.check_output([BIN, "--home", folder, "run", path], input=data))


def run_fixed(folder, cases, *, pins=None):
    """Only independent, checked-in scripts and their public fixtures."""
    jobs = [dict(id=key, script=rule, jsonl=raw.decode("utf-8"), input_sha256=sha256(raw).hexdigest())
            for key, rule, raw in cases]
    if pins is not None:
        for job in jobs:
            job["program_sha256"] = pins[job["script"]]
    wire = json.dumps(jobs, ensure_ascii=False, separators=(",", ":")).encode()
    cmd = [BIN, "--home", folder, "run", "--scripts", "--input-sha256", sha256(wire).hexdigest()]
    result = decode_reply(sp.check_output(cmd, input=wire))
    if (result["scripts_compiled"] != len({j["script"] for j in jobs})
            or result["input_scans"] != len(jobs)
            or [r["id"] for r in result["items"]] != [j["id"] for j in jobs]):
        raise ValueError("unexpected script coverage or order")
    return {r["id"]: r["summary"] for r in result["items"]}


def difference(expected, other):
    return sorted(k for k in expected.keys() | other.keys()
                  if k not in expected or k not in other or expected[k] != other[k])


def counts(rows, *inputs):
    totals = dict(top=0, result=0, summary=0)
    for row in rows:
        fields = {k for name in inputs for k in row[name]}
        totals["top"] += "top" in fields
        totals["result"] += not RESULT.isdisjoint(fields)
        totals["summary"] += bool(fields)
    return totals


def compare(folder):
    # Original reference outputs are checked against the live CLI by test_script_tasks.
    # Reuse those outputs here. Each task needs just three more local scans.
    saved = json.loads((HERE.parent / "evidence/tasks.json").read_text())["results"]
    work, jobs = [], []
    for (task, source, code, expected), original in zip(cases(), saved, strict=True):
        data = source.read_bytes()
        if (task, source.name, sha256(data).hexdigest(), code, expected) != (
                original["id"], original["input"], original["input_sha256"],
                original["script"], original["expected"]):
            raise ValueError(f"{task}: stale reference record")
        kind, other = alternative(task)
        extended = extend(task, data)
        work.append((task, kind, original, expected, extended))
        for label, rule, raw in [("ref", code, extended), ("one", other, data), ("two", other, extended)]:
            jobs.append((f"{task}.{label}", rule, raw))
    reports = run_fixed(folder, jobs)
    rows = []
    for task, kind, original, expected, extended in work:
        reference = reports[task+".ref"]
        for result, want in [(original["summary"], expected), (reference, answer(task, extended))]:
            if {k: result[k] for k in RESULT} != want:
                raise ValueError(f"{task}: reference differs from Python")
        rows.append(dict(id=task, change=kind,
                         original=difference(original["summary"], reports[task+".one"]),
                         extended=difference(reference, reports[task+".two"])))
    return dict(driver="examples/contrasts.py", tasks=len(rows), model_calls=0,
                extra_rows=EXTRA, result_fields=sorted(RESULT),
                original=counts(rows, "original"), extended=counts(rows, "extended"),
                either=counts(rows, "original", "extended"),
                differences=rows)


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as tmp:
        print(json.dumps(compare(Path(tmp)), indent=2))

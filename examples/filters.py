"""Exercise both filter orders and each filter alone on three small inputs."""
import json
from pathlib import Path
import subprocess as sp
import tempfile

from contrasts import EXTRA, extend, run_fixed
from peak_batch import BIN, HERE
from tasks import rank


def compare(folder, source, text, word, number, lower, key, *, batch=True):
    data = (HERE / source).read_bytes()
    # Include a slow passing attempt so the time condition alone gives a wrong answer.
    if source == "ci.jsonl":
        data = extend("test", data)
    rows = list(map(json.loads, data.splitlines()))
    expected = rank((r for r in rows if r[text] == word and r[number] >= lower), key, 5)
    exact = ("named", "equals", f".{text}, {json.dumps(word)}")
    minimum = ("large", "at_least", f".{number}, {lower}")

    def script(*filters):
        lines = ["rows = jsonl.read(run)"]
        stream = "rows"
        for name, op, args in filters:
            lines.append(f"{name} = jsonl.{op}({stream}, {args})")
            stream = name
        lines.extend([f"out = jsonl.count_by({stream}, .{key}, 5)", "return report(run, out)"])
        return "\n".join(lines) + "\n"

    code = script(exact, minimum)
    # Four independent scans of one fixture. Keep a separate-process
    # comparison for the serial walkthrough.
    cases = [("text", script(exact), data), ("number", script(minimum), data),
             ("both", code, data), ("reverse", script(minimum, exact), data)]
    if batch:
        reports = run_fixed(folder, cases)
    else:
        cmd = [BIN, "--home", folder, "run", "-e"]
        reports = {name: json.loads(sp.check_output([*cmd, rule], input=raw))
                   for name, rule, raw in cases}
    text_only, number_only = reports["text"], reports["number"]
    both, reverse = reports["both"], reports["reverse"]
    if both != reverse or any(both[k] != v for k, v in expected.items()):
        raise ValueError(f"filter order or Python mismatch on {source}")
    if any(x["top"] == both["top"] for x in (text_only, number_only)):
        raise ValueError(f"one filter already gives the same answer on {source}")
    return dict(input=source, script=code, equals_only=text_only["matched"],
                at_least_only=number_only["matched"], both=both)


def report(folder, *, batch=True):
    return dict(added_test_rows=EXTRA["test"], cases=[
        compare(folder, "files.jsonl", "extension", "js", "bytes", 4096, "path", batch=batch),
        compare(folder, "usage.jsonl", "stage", "check", "duration_ms", 50, "tool", batch=batch),
        compare(folder, "ci.jsonl", "status", "failed", "duration_ms", 100, "signature", batch=batch),
    ])


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as tmp:
        print(json.dumps(report(Path(tmp)), indent=2))

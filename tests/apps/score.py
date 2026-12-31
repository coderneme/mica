"""Aggregate manually verified receipts. No model calls or candidate execution."""
import argparse
import json
from pathlib import Path
from check import decode

COUNTS = ("input_tokens", "output_tokens", "tool_tokens", "doc_tokens", "cached_tokens",
          "elapsed_ms", "interventions", "denied_actions", "regressions", "cost_microusd")
KINDS = ("create", "change", "repair")
STATUSES = ("pass", "fail", "invalid", "timeout", "no_answer")


def number(value):
    if value is not None and (type(value) is not int or value < 0):
        raise ValueError("expected nonnegative integer or null")
    return value


def total(rows, key):
    xs = [number(r.get(key)) for r in rows]
    return sum(xs) if xs and None not in xs else None


def summarize(tasks):
    rows = [a for t in tasks for a in t["attempts"]]
    retry = [t["attempts"][1] for t in tasks if len(t["attempts"]) == 2]
    first = sum(t["attempts"][0]["status"] == "pass" for t in tasks)
    passed = sum(t["attempts"][-1]["status"] == "pass" for t in tasks)
    n = len(tasks)
    values = {k: total(rows, k) for k in COUNTS}
    cost = values["cost_microusd"]
    inp, out = values["input_tokens"], values["output_tokens"]
    return {
        "tasks": n, "attempts": len(rows), "retries": len(retry),
        "first_passed": first, "final_passed": passed,
        "first_rate": first / n if n else None,
        "repair_rate": (passed - first) / (n - first) if n > first else None,
        "final_rate": passed / n if n else None,
        "total_tokens": inp + out if None not in (inp, out) else None,
        "cost_per_success_usd": cost / 1_000_000 / passed if passed and cost is not None else None,
        "read_context_tokens": total(tasks, "read_context_tokens"),
        "retry_input_tokens": total(retry, "input_tokens") if retry else None,
        "retry_output_tokens": total(retry, "output_tokens") if retry else None,
        "totals": values,
    }


def score(manifest):
    tasks = manifest["tasks"]
    if not tasks:
        return {"measured": False, "summary": summarize([])}
    protocol = manifest["protocol"]
    for key in ("model_version", "initial_materials", "tools", "budget", "feedback", "suite"):
        if not protocol.get(key):
            raise ValueError("missing protocol field " + key)
    if protocol.get("independent") is not True:
        raise ValueError("public practice tasks cannot measure model performance")
    seen = set()
    for t in tasks:
        identity = (t["language"], t["id"])
        if identity in seen or not all(isinstance(s, str) and s for s in identity):
            raise ValueError("duplicate or missing task ID")
        seen.add(identity)
        if t["kind"] not in KINDS:
            raise ValueError("unknown task kind")
        attempts = t["attempts"]
        if not 1 <= len(attempts) <= 2 or (len(attempts) == 2 and attempts[0]["status"] == "pass"):
            raise ValueError("preserve the first attempt and at most one repair after failure")
        for a in attempts:
            if a["status"] not in STATUSES:
                raise ValueError("invalid status")
            for k in COUNTS:
                number(a.get(k))
            if a.get("input_tokens") is not None:
                for k in ("tool_tokens", "doc_tokens", "cached_tokens"):
                    if (a.get(k) or 0) > a["input_tokens"]:
                        raise ValueError(k + " exceeds input tokens")
            if a["status"] == "pass" and (a.get("denied_actions") or a.get("regressions")):
                raise ValueError("a passing attempt must satisfy all checks")
    groups = {}
    for language in sorted({t["language"] for t in tasks}):
        subset = [t for t in tasks if t["language"] == language]
        groups[language] = {"all": summarize(subset)}
        for kind in KINDS:
            groups[language][kind] = summarize([t for t in subset if t["kind"] == kind])
    return {"measured": True, "protocol": protocol, "languages": groups}


if __name__ == "__main__":
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("receipts", nargs="?", type=Path, help="reviewed private JSON manifest")
    source = cli.parse_args().receipts
    result = score(decode(source.read_bytes()) if source else {"tasks": []})
    print(json.dumps(result, ensure_ascii=False, indent=2))

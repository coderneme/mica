"""Reuse a pure calculation for one pass. Keep each reply tied to its own receipt."""
from contextlib import closing
from functools import lru_cache
import hashlib
from itertools import islice
import json
from pathlib import Path
import platform
import subprocess as sp
import tempfile
import time

from equality import REVIEW, prepare
from independent import BIN, HERE, call, check, encode, run_batch, session
from replay import MCP
from selection import waiting
from streaks import reports


def describe(summary):
    top = summary["top"]
    text = "Check " + ", ".join(g["key"] for g in top)
    if len(top) < summary["groups"]:
        text += f' (showing {len(top)} of {summary["groups"]} groups'
        if "count_by" in summary:
            visible = sum(g["count"] for g in top)
            text += f' and {visible} of {summary["matched"]} matches'
        text += ")"
    return text


def direct(row):
    return f'{describe(row["summary"])} in {row["input"]}'


def reviews(rows, analyze):
    """Use a pure bytes-to-text function for one pass over a single batch."""
    once = lru_cache(maxsize=100)(analyze)
    for row in rows:
        text = once(encode(row["summary"]))
        yield row, f'{text} in {row["input"]}'


def _integer(value):
    if type(value) is int and abs(value) < 2**53:
        return value
    if isinstance(value, str) and 16 <= len(value) <= 20:
        number = int(value)
        if str(number) == value and -2**63 <= number < 2**63 and abs(number) >= 2**53:
            return number
    raise ValueError("expected a quote_wide integer")


def _compare_mean(total, count, bound):
    if not isinstance(bound, dict):
        return total - _integer(bound) * count
    d = _integer(bound["denominator"])
    if len(bound) != 2 or not 1 <= d <= 2**32 - 1:
        raise ValueError("invalid mean ratio")
    return total * d - _integer(bound["numerator"]) * count


def _check_positions(summary, positions):
    bounded = summary.get("reply") == "bounded_positions"
    if ((not bounded and summary.get("reply") != "positions") or summary.get("output_integers") != "quote_wide"
            or not isinstance(summary["top"], list) or not summary["top"] or not isinstance(positions, list)):
        raise ValueError("expected a positions report and a list of positions")
    if bounded != ("require_selected" in summary) or (not bounded and "selected_limits" in summary):
        raise ValueError("expected the original selected ranges and limits")
    previous = 0
    for pos in positions:
        if type(pos) is not int or not previous < pos <= len(summary["top"]):
            raise ValueError("positions must increase within the delivered list, starting at 1")
        previous = pos
    if not bounded:
        return
    limits = summary.get("selected_limits", summary["require_selected"])
    if not isinstance(limits, dict) or not limits:
        raise ValueError("missing selected limits")
    if limits.get("mean") != summary["require_selected"].get("mean"):
        raise ValueError("expected the original selected mean range")
    mean = "mean" in limits
    amount = count = 0
    for pos in positions:
        entry = summary["top"][pos - 1]
        if mean or "sum" in limits:
            amount += _integer(entry["sum"])
        if mean or "count" in limits:
            n = _integer(entry["count"])
            if not 0 <= n <= 2**32 - 1 or (mean and not n):
                raise ValueError("invalid count")
            count += n
    for field, bounds in limits.items():
        if field == "mean":
            if not count:
                raise ValueError("selected(.mean) needs a nonempty selection")
            ok = (_compare_mean(amount, count, bounds["min"]) >= 0
                  and _compare_mean(amount, count, bounds["max"]) <= 0)
        else:
            if field not in ("count", "sum"):
                raise ValueError("unknown selected measure")
            total = amount if field == "sum" else count
            ok = _integer(bounds["min"]) <= total <= _integer(bounds["max"])
        if not ok:
            raise ValueError(f"selected(.{field}) outside required range")


def _job_reply(row, answer):
    def exact(value):
        if isinstance(value, dict):
            return {k: exact(v) for k, v in value.items()}
        if isinstance(value, list):
            return [exact(v) for v in value]
        if isinstance(value, float):
            raise ValueError("read job integers exactly before review")
        return str(value) if type(value) is int and abs(value) >= 2**53 else value

    if not isinstance(answer, str) or not answer.strip() or len(answer.encode()) > 4096:
        raise ValueError("expected a 1-4096 byte answer")
    fields = [row["id"], row["request"], row["input"], row["expires_at_ms"], row["summary"], answer]
    raw = json.dumps(exact(fields), sort_keys=True, ensure_ascii=False, separators=(",", ":"))
    return dict(id=row["id"], request=row["request"], answer=answer,
                review_sha256="job:" + hashlib.sha256(raw.encode()).hexdigest())


def review_job_reply(row, answer):
    """Use the same row that waiting matched to an approved receipt."""
    if row["state"] != "waiting":
        raise ValueError("expected a waiting job")
    if "reply" in row["summary"]:
        _check_positions(row["summary"], answer)
        answer = json.dumps(answer, separators=(",", ":"))
    return _job_reply(row, answer)


def _key_columns(summary):
    layouts = [summary[k] for k in ("sum_by", "count_by", "max_by", "group_by") if k in summary]
    if len(layouts) != 1:
        raise ValueError("expected one grouping")
    layout, = layouts
    fields = layout if isinstance(layout, list) else [layout]
    if isinstance(layout, list) and len(fields) < 2:
        raise ValueError("expected multiple grouping fields")
    columns = {}
    typed = isinstance(fields[0], dict)
    for entry in fields:
        if typed:
            if not isinstance(entry, dict) or entry.keys() != {"field", "kind"}:
                raise ValueError("expected typed grouping fields")
            name, kind = entry["field"], entry["kind"]
        else:
            name, kind = entry, "text"
        if (not isinstance(name, str) or not name.isascii() or not name.isidentifier() or len(name) > 40
                or name in columns or kind not in ("text", "int")):
            raise ValueError("invalid or duplicate grouping field")
        columns[name] = kind
    if typed and "int" not in columns.values():
        raise ValueError("unexpected types on text grouping")
    return columns


def _key_value(value, kind, delivered):
    if kind == "int":
        if delivered:
            return _integer(value)
        if type(value) is not int or not -2**63 <= value < 2**63:
            raise ValueError("expected a signed integer key")
    elif (not isinstance(value, str) or not value.strip() or len(value.encode()) > 128
          or any(ord(ch) < 32 or 127 <= ord(ch) <= 159 for ch in value)):
        raise ValueError("invalid text key")
    return value


def review_by_keys(approved, job, keys):
    """Resolve complete, named keys from the approved waiting list in report order."""
    if (job["id"] != approved["id"] or job["request"] != approved["request"]
            or job["state"] != "waiting" or job.get("answer") is not None):
        raise ValueError("expected the approved waiting job")
    summary = job["summary"]
    top = summary.get("top")
    if (summary.get("reply") not in ("positions", "bounded_positions")
            or summary.get("output_integers") != "quote_wide"
            or not isinstance(top, list) or not 1 <= len(top) <= 2048
            or not isinstance(keys, list) or len(keys) > len(top)):
        raise ValueError("expected a positions report and a list of named keys")
    columns = _key_columns(summary)
    index = {}
    for pos, item in enumerate(top, 1):
        raw = item.get("key") if isinstance(item, dict) else None
        parts = [raw] if len(columns) == 1 else raw
        if not isinstance(parts, list) or len(parts) != len(columns):
            raise ValueError("wrong delivered key width")
        key = tuple(_key_value(v, kind, True) for v, kind in zip(parts, columns.values(), strict=True))
        if key in index:
            raise ValueError("duplicate delivered key")
        index[key] = pos

    positions = []
    for i, fields in enumerate(keys, 1):
        if not isinstance(fields, dict) or fields.keys() != columns.keys():
            raise ValueError(f"selected key {i} needs exactly the grouping fields")
        key = tuple(_key_value(fields[name], kind, False) for name, kind in columns.items())
        pos = index.pop(key, None)
        if pos is None:
            raise ValueError(f"selected key {i} missing or repeated")
        positions.append(pos)
    return review_job_reply(job, sorted(positions))


def selected_items(reply, job):
    """Check the original resolve arguments before indexing the completed job."""
    if job["state"] != "done" or job["answer"] != reply["answer"]:
        raise ValueError("expected the reviewed completed job")
    return _reviewed_items(reply, job)


def confirmed_items(reply, waiting, receipt):
    """Check a confirmation against the saved reply and original waiting job."""
    if (not isinstance(receipt, dict) or receipt.get("id") != reply["id"]
            or receipt.get("state") != "done" or type(receipt.get("committed")) is not bool
            or receipt.get("review_sha256") != reply["review_sha256"]):
        raise ValueError("expected a matching review confirmation")
    if waiting["state"] != "waiting" or waiting.get("answer") is not None:
        raise ValueError("expected the original waiting job")
    return _reviewed_items(reply, waiting)


def _reviewed_items(reply, job):
    if _job_reply(job, reply["answer"]) != reply:
        raise ValueError("review SHA-256 mismatch")
    positions = json.loads(reply["answer"])
    _check_positions(job["summary"], positions)
    return [job["summary"]["top"][i - 1] for i in positions]


def replies(rows, mode):
    """Count the bytes consumed by a deterministic local function on cache misses."""
    if mode == "direct":
        return [direct(r) for r in rows], []
    sizes = []

    def compute(payload):
        sizes.append(len(payload))
        data = json.loads(payload)
        return direct(data) if mode == "full" else describe(data)

    if mode == "each":
        texts = [f'{compute(encode(r["summary"]))} in {r["input"]}' for r in rows]
    elif mode == "full":
        once = lru_cache(maxsize=100)(compute)
        texts = [once(encode(dict(input=r["input"], summary=r["summary"]))) for r in rows]
    elif mode == "shared":
        texts = [text for _, text in reviews(rows, compute)]
    else:
        raise ValueError(mode)
    return texts, sizes


def compare(rows):
    expected = [direct(r) for r in rows]
    # Counterexample in memory only. A filename belongs to the individual job.
    first = {}
    wrong = sum(first.setdefault(encode(r["summary"]), text) != text
                for r, text in zip(rows, expected, strict=True))
    stats = {}
    modes = ["direct", "each", "full", "shared"]
    for offset in range(len(modes)):
        for mode in modes[offset:] + modes[:offset]:
            start = time.perf_counter_ns()
            answers, sizes = replies(rows, mode)
            elapsed = time.perf_counter_ns() - start
            check(answers == expected, "incorrect file or analysis")
            entry = stats.setdefault(mode, dict(payload_calls=len(sizes), payload_bytes=sum(sizes), client_us=[]))
            check((len(sizes), sum(sizes)) == (entry["payload_calls"], entry["payload_bytes"]), "counts changed")
            entry["client_us"].append(round(elapsed / 1000, 3))
            if mode == "shared":
                shared = answers
    return shared, dict(jobs=len(rows), wrong_if_sharing_final_text=wrong, methods=stats)


def exercise(home, limits):
    blobs = [b"".join(encode(r) + b"\n" for r in rows) for rows in reports()]
    jobs, manifest, _, summaries, _ = prepare(home, blobs)
    script = home / "review.mica"
    script.write_text(REVIEW)
    args = [BIN, "--home", home]
    # This particular report can also be produced locally, without a job store.
    raw = sp.check_output([*args, "run", HERE / "skipped.mica", "--manifest", manifest])
    local = json.loads(raw)
    items = [dict(**j, summary=s) for j, s in zip(jobs, summaries, strict=True)]
    check(local == dict(input_scans=100, items=items), "manifest results")
    check(not (home / "jobs.sqlite").exists(), "unexpected database")
    texts_by_id = {r["id"]: direct(r) for r in local["items"] if r["summary"]["matched"]}

    batch, _ = run_batch([*args, "batch", manifest, "--script", script, "--workers", "4"])
    check((batch["created"], batch["errors"], batch["scan_workers"], batch["input_scans"])
          == (100, 0, 4, 100), "batch")
    tickets = batch["items"]
    expected = []
    for j, t, s in zip(jobs, tickets, summaries, strict=True):
        state = "waiting" if s["matched"] else "done"
        check(t == dict(id=j["id"], state=state, request=t["request"], created=True), "receipt")
        expected.append(dict(**j, state=state, request=t["request"], summary=s,
                             expires_at_ms=None, answer=None))
    todo = [r for r in expected if r["state"] == "waiting"]
    check(len(todo) == sum(limits) == 75, "review count")
    phases, replay = [], []
    for limit in limits:
        with closing(MCP(args)) as client:
            rows = list(islice(waiting(client.tool, tickets), limit))
            check(rows == todo[:limit], "pending rows")
            texts, stats = compare(rows)
            for r, text in zip(rows, texts, strict=True):
                fields = review_job_reply(r, text)
                result = client.tool("resolve", **fields)
                check(result == dict(id=r["id"], state="done", committed=True), "individual commit")
                replay.append(call("resolve", **fields))
            phases.append(stats)
            todo = todo[limit:]
    _, results, _ = session(args, list(reversed(replay)))
    check(results == [dict(id=req["arguments"]["id"], state="done", committed=False)
                      for req in reversed(replay)], "duplicate replay")
    _, final, _ = session(args, [call("show", id=j["id"]) for j in jobs])
    for r, row in zip(expected, final, strict=True):
        text = texts_by_id.get(r["id"])
        check(row == dict(r, state="done", answer=text), "final job")
    distinct = {r["answer"] for r in final if r["answer"] is not None}
    check(len(distinct) == len(replay) == 75, "wrong reply count")
    return dict(phases=phases, verified=len(final), distinct_replies=len(distinct),
                local_matches=len(texts_by_id), manifest_bytes=len(raw),
                duplicate_commits=sum(r["committed"] for r in results),
                final_sha256=hashlib.sha256(encode(final)).hexdigest())


def benchmark():
    results = {}
    for label, limits in [("once", [75]), ("restart", [37, 38])]:
        with tempfile.TemporaryDirectory() as folder:
            results[label] = exercise(Path(folder), limits)
    check(results["once"]["final_sha256"] == results["restart"]["final_sha256"], "different answers")
    return dict(driver="examples/reuse.py", version=sp.check_output([BIN, "--version"], text=True).strip(),
                binary_sha256=hashlib.sha256(BIN.read_bytes()).hexdigest(),
                platform=[platform.system(), platform.machine()], python=platform.python_version(),
                scope="Synthetic skipped tests. Fresh MCP process and empty client cache per pass. "
                      "Count compact JSON bytes passed into compute on misses. The direct path "
                      "uses resident data. Four rotating in-memory timings "
                      "include serialization and formatting, excluding MCP and verification. "
                      "Only shared results are submitted, once per job. No model calls.",
                **results)


if __name__ == "__main__":
    print(json.dumps(benchmark(), indent=2))

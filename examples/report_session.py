"""Use one local Mica process for decisions that depend on earlier reports."""
from contextlib import ExitStack, contextmanager
from hashlib import sha256
import json
import re
import subprocess as sp
import tempfile


def unique_fields(pairs):
    obj = dict(pairs)
    if len(obj) != len(pairs):
        raise ValueError("duplicate reply field")
    return obj


def reject_number(token):
    raise ValueError("expected a JSON integer in the Mica reply")


# A session can return many short reports. Reuse the decoder, keeping
# duplicate checks at every depth and exact integers throughout.
_REPLY = json.JSONDecoder(object_pairs_hook=unique_fields, parse_float=reject_number,
                          parse_constant=reject_number)


def decode_reply(wire):
    """Decode a UTF-8 reply without rounding a forwarded number."""
    return _REPLY.decode(wire if isinstance(wire, str) else wire.decode("utf-8"))


_DIGEST = re.compile("[a-fA-F0-9]{64}")


def _approved_digest(value):
    if not isinstance(value, str) or not _DIGEST.fullmatch(value):
        raise ValueError("expected an approved SHA-256 digest")
    return value.lower()


def _approval(pair):
    # A saved pair can be a JSON array. Missing pins on both sides
    # must never count as a successful receipt check.
    if not isinstance(pair, (tuple, list)) or len(pair) != 2:
        raise ValueError("expected approved program and input digests")
    return _approved_digest(pair[0]), _approved_digest(pair[1])


def read_batch(wire, array_sha256, program_sha256=None):
    """Verify before unpacking. Use the fixed program pin only for --inputs."""
    reply = decode_reply(wire)
    if not isinstance(reply, dict) or set(reply) != {"batch_text", "batch_sha256"}:
        raise ValueError("expected a batch receipt")
    text = reply["batch_text"]
    if not isinstance(text, str) or len(text) < 2 or not text.endswith("\n") or text.count("\n") != 1:
        raise ValueError("expected one complete batch")
    raw = text.encode("utf-8")
    program = None if program_sha256 is None else _approved_digest(program_sha256)
    fields = ["mica/batch/v1", _approved_digest(array_sha256), program, sha256(raw).hexdigest()]
    expected = sha256(json.dumps(fields, separators=(",", ":")).encode()).hexdigest()
    if expected != reply["batch_sha256"]:
        raise ValueError("batch receipt mismatch")
    return raw


def read_report(line, request_id, expected=None, *, select=False, summary_text=False, rankings=False):
    """Match the entire reply to the host's copy of the approved request."""
    if expected is not None:
        expected = _approval(expected)
    return _read_report(line, request_id, expected, select, summary_text, rankings)


def _read_report(line, request_id, expected, select, summary_text, rankings):
    if not line.endswith(b"\n"):
        raise ValueError("incomplete Mica reply")
    reply = decode_reply(line)
    if not isinstance(reply, dict) or reply.get("id") != request_id:
        raise ValueError("unexpected Mica reply ID")
    if set(reply) == {"id", "error"}:
        raise ValueError(reply["error"])
    if expected is not None:
        actual = (reply.pop("program_sha256", None), reply.pop("input_sha256", None))
        if actual != expected:
            raise ValueError("unexpected Mica receipt")
    if rankings:
        if select or summary_text or set(reply) != {"id", "groups", "top"}:
            raise ValueError("expected a ranking with its group count")
        n, top = reply["groups"], reply["top"]
        if type(n) is not int or not 0 <= n <= 2048:
            raise ValueError("invalid group count")
        if isinstance(top, list):
            lengths = [len(top)]
        elif isinstance(top, dict) and all(isinstance(v, list) for v in top.values()):
            if set(top) == {"count", "sum"}:
                lengths = [len(v) for v in top.values()]
            elif set(top) == {"increases", "decreases"}:
                lengths = [sum(map(len, top.values()))]
            else:
                raise ValueError("unknown ranking lists")
        else:
            raise ValueError("missing ranking list")
        if any(size > n or bool(size) != bool(n) for size in lengths):
            raise ValueError("inconsistent ranking length")
        return dict(groups=n, top=top)
    if select or summary_text:
        # Return the original UTF-8 bytes. Never reconstruct them by
        # serializing the receiver's interpretation of the numbers.
        key, kind = ("jsonl", "selection") if select else ("summary_text", "report")
        if not isinstance(reply.get(key), str):
            raise ValueError(f"expected {kind} text")
        raw = reply.pop(key).encode("utf-8")
        if expected is not None and reply.pop("output_sha256", None) != sha256(raw).hexdigest():
            raise ValueError(f"unexpected {kind} digest")
        if set(reply) != {"id"} or (raw and not raw.endswith(b"\n")):
            raise ValueError(f"expected one complete {kind}")
        if not select and (raw.count(b"\n") != 1 or not isinstance(decode_reply(raw), dict)):
            raise ValueError("expected one complete report")
        return raw
    if set(reply) != {"id", "summary"} or not isinstance(reply["summary"], dict):
        raise ValueError("expected one report")
    return reply["summary"]


class RequestNotSent(ValueError):
    """The host rejected the frame before writing to Mica."""


_REQUEST = json.JSONEncoder(ensure_ascii=False, separators=(",", ":"))
_SESSION_ID = re.compile(r"[A-Za-z0-9][A-Za-z0-9_.-]{0,79}")


def _reserve_request(sent, request_id, size):
    # A framing error would end the session without an individual reply.
    if len(sent) >= 100:
        raise RequestNotSent("at most 100 session requests")
    if not isinstance(request_id, str) or not _SESSION_ID.fullmatch(request_id) or request_id in sent:
        raise RequestNotSent("invalid or duplicate session id")
    if size > 256 * 1024:
        raise RequestNotSent("session line over 256 KiB")
    sent.add(request_id)


@contextmanager
def report_session(command, *, approvals=None, allow_select=False, summary_text=False, rankings=False,
                   popen=sp.Popen):
    """Keep approved (program, input) digests by ID. A script uses its approved pin."""
    options = ["--session"]
    if rankings:
        if allow_select or summary_text:
            raise ValueError("rankings require reports without summary_text")
        options.append("--rankings")
    if allow_select:
        options.append("--allow-select")
    if summary_text:
        options.append("--summary-text")
    if approvals is not None:
        options.append("--receipts")
    args = [*command, *options]
    with ExitStack() as stack:
        def start():
            return stack.enter_context(popen(args, stdin=sp.PIPE, stdout=sp.PIPE))

        # Check approval before startup. Encode the frame while Mica starts.
        proc = start() if approvals is None else None
        sent = set()

        def report(request_id, raw, *, select=False, **rule):
            nonlocal proc
            if not active:
                raise RequestNotSent("closed Mica session")
            if select and not allow_select:
                raise ValueError("selection requires allow_select")
            digest = sha256(raw).hexdigest()
            expected = None
            if approvals is not None:
                try:
                    expected = _approval(approvals[request_id])
                    program, source = expected
                    supplied = rule.get("program_sha256", program)
                    if supplied != program:
                        supplied = _approved_digest(supplied)
                except (KeyError, TypeError, ValueError) as error:
                    raise RequestNotSent("missing or invalid Mica approval") from error
                if digest != source or supplied != program:
                    raise RequestNotSent("unapproved Mica input or rule")
                if "script" in rule:
                    rule.setdefault("program_sha256", program)
            if proc is None:
                proc = start()
            item = dict(id=request_id, jsonl=raw.decode("utf-8"), input_sha256=digest, **rule)
            wire = _REQUEST.encode(item).encode() + b"\n"
            _reserve_request(sent, request_id, len(wire))
            proc.stdin.write(wire)
            proc.stdin.flush()
            # Compare with the exact pair checked before dispatch.
            return _read_report(proc.stdout.readline(), request_id, expected, select, summary_text, rankings)

        active = True
        try:
            yield report
        finally:
            active = False
        if proc is None:
            raise ValueError("empty Mica session")
        proc.stdin.close()
        if proc.stdout.read() or proc.wait() != 0:
            raise ValueError("unexpected output or unsuccessful Mica session")


def decisions():
    from decision import action, stages
    from peak_batch import BIN

    source = 'jsonl.at_least(.bytes,$minimum)\njsonl.count_value(.extension,"js")'
    fields = ".bytes:int,.extension:text"
    limits = (8192, 2048)
    rules = [dict(script=source, fields=fields, args=[f"minimum={n}"]) for n in limits]
    checks = [dict(id=f"limit-{n}", **rule) for n, rule in zip(limits, rules, strict=True)]
    with tempfile.TemporaryDirectory() as home:
        cmd = [BIN, "--home", home, "--quote-wide-ints"]
        approved = sp.check_output([*cmd, "check", "--scripts", "--pin"],
                                   input=json.dumps(checks).encode())
        pins = decode_reply(approved)["items"]
        for n, pin in zip(limits, pins, strict=True):
            want = dict(at_least=dict(field="bytes", value=n), count_by="extension",
                        only_key="js", limit=1, wait=False)
            if pin["id"] != f"limit-{n}" or pin["plan"] != want or pin["output_integers"] != "quote_wide":
                raise ValueError("unexpected build rule")

        (first, _, _), (grown, _, _), _ = stages()
        approvals = {
            "initial": (pins[0]["program_sha256"], sha256(first).hexdigest()),
            "grown": (pins[0]["program_sha256"], sha256(grown).hexdigest()),
            "lower": (pins[1]["program_sha256"], sha256(grown).hexdigest()),
        }
        with report_session([*cmd, "run", "--scripts"], approvals=approvals) as report:
            results = [action(report("initial", first, **rules[0])["matched"])]
            if results[-1] == "clear":
                results.append(action(report("grown", grown, **rules[0])["matched"]))
            if results[-1] == "review":
                results.append(action(report("lower", grown, **rules[1])["matched"]))
        return results


if __name__ == "__main__":
    print(json.dumps(decisions()))

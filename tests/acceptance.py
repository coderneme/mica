"""Offline end-to-end checks against the real CLI, socket and stdio MCP transport."""
import concurrent.futures
from contextlib import ExitStack, contextmanager
from functools import partial
import json
import os
from pathlib import Path
import shutil
import socket
import subprocess
import sys
import tempfile
import threading
import time
import unittest

ROOT = Path(__file__).resolve().parents[1]
EXE = Path(os.environ.get("MICA_BIN", ROOT / "target/release/mica")).resolve()
EXAMPLE = ROOT / "examples/ci.jsonl"


sys.path.insert(0, str(ROOT / "examples"))
sys.path.insert(0, str(ROOT / "scripts"))
from replay import MCP as ReplayMCP, frame


def direct_spawn(command, options):
    # macOS can use posix_spawn when there are no extra descriptors to
    # close. Check this worker immediately before each local CLI launch.
    # Never cache the answer or use it while other threads can open files.
    if (sys.platform != "darwin" or not Acceptance.daily_reuse
            or not command or command[0] != EXE
            or options.keys() - {"input", "capture_output", "check", "timeout", "stdin", "stdout"}
            or any(options[k] != subprocess.PIPE for k in ("stdin", "stdout") if k in options)
            or threading.current_thread() is not threading.main_thread()
            or threading.active_count() != 1):
        return False
    try:
        stdio = set()
        with os.scandir("/dev/fd") as entries:
            # Exhausting the iterator closes its own descriptor. Check
            # each entry while the directory is still open.
            for entry in entries:
                fd = int(entry.name)
                if fd <= 2:
                    stdio.add(fd)
                elif os.get_inheritable(fd):
                    return False
        return stdio == {0, 1, 2}
    except (OSError, ValueError):
        return False


class CaseCommands:
    """Keep the launch policy local to the explicit acceptance lists."""

    @staticmethod
    def launch(start, command, options):
        if direct_spawn(command, options):
            options["close_fds"] = False
        return start(command, **options)

    def run(self, command, **options):
        return self.launch(subprocess.run, command, options)

    def check_output(self, command, **options):
        return self.launch(subprocess.check_output, command, options)

    def popen(self, command, **options):
        return self.launch(subprocess.Popen, command, options)


sp = CaseCommands()
MCP = partial(ReplayMCP, popen=sp.popen)


def group_keys_sha256(*keys):
    """Hash the host's independent list of named, typed groups."""
    from hashlib import sha256
    lines = [(json.dumps(key, sort_keys=True, ensure_ascii=False, separators=(",", ":"))+"\n").encode()
             for key in keys]
    return sha256(b"".join(sorted(lines))).hexdigest()


def through_binary64(data):
    # Model a forwarding host that round-trips every JSON number through binary64.
    values = (json.loads(r, parse_int=lambda n: int(float(n))) for r in data.splitlines())
    return b"".join((json.dumps(r, separators=(",", ":"))+"\n").encode() for r in values)


@contextmanager
def node_checks():
    """Call only the fixed checks in handoff.mjs, one fresh payload at a time."""
    cmd = ["node", ROOT / "tests/handoff.mjs"]
    with subprocess.Popen(cmd, stdin=subprocess.PIPE, stdout=subprocess.PIPE) as proc:
        seq = 0

        def check(name, data):
            nonlocal seq
            seq += 1
            frame = json.dumps([seq, name, data.decode("utf-8")]).encode()
            proc.stdin.write(frame + b"\n")
            proc.stdin.flush()
            line = proc.stdout.readline()
            if not line.endswith(b"\n"):
                raise ValueError(f"incomplete Node.js response to {name}")
            reply_id, method, raw = json.loads(line)
            if reply_id != seq or method != name or not isinstance(raw, str):
                raise ValueError(f"unexpected Node.js response to {name}")
            return raw.encode("utf-8")

        yield check
        proc.stdin.close()
        if proc.stdout.read() or proc.wait() != 0:
            raise ValueError("unexpected output or unsuccessful Node.js checks")


class Acceptance(unittest.TestCase):
    # Reuse is opt-in for the reviewed daily lists. A snapshot holds only
    # the bytes of the first empty store after init exits.
    daily_reuse = False
    empty_db = None
    shared_node = None

    def javascript(self, name, data):
        if type(self).shared_node is not None:
            return type(self).shared_node(name, data)
        with node_checks() as check:
            return check(name, data)

    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory(dir="/tmp")
        self.addCleanup(self.tmp.cleanup)
        self.home = Path(self.tmp.name)
        self.args = [EXE, "--home", self.home]
        self._send_inline = None
        self.inputs = self.home / "inputs"
        if self.empty_db is None:
            init = self.cli("init")
            if self.daily_reuse:
                self.assertEqual(init, dict(home=str(self.home), inputs=str(self.inputs)))
                self.assertEqual(set(self.home.iterdir()), {self.inputs, self.home / "jobs.sqlite"})
                self.assertEqual(list(self.inputs.iterdir()), [])
                Acceptance.empty_db = (self.home / "jobs.sqlite").read_bytes()
        else:
            self.inputs.mkdir(mode=0o700)
            (self.home / "jobs.sqlite").write_bytes(self.empty_db)
        self.fixture = self.inputs / "ci.jsonl"
        shutil.copyfile(EXAMPLE, self.fixture)

    def inline(self, script, data, *options, select=False):
        """Run a successful local comparison and return its exact output bytes."""
        # Only successful, plain calls in one test share a session. CLI
        # options and the serial reference always get a fresh process.
        if options or not self.daily_reuse:
            return sp.check_output([*self.args, "run", "-e", script, *options], input=data)
        if self._send_inline is None:
            from report_session import report_session

            stack = ExitStack()
            self.addCleanup(stack.close)
            self._send_inline = stack.enter_context(report_session(
                [*self.args, "run", "--scripts"], allow_select=True, summary_text=True, popen=sp.popen))
            self._inline_seq = 0
        self._inline_seq += 1
        return self._send_inline(f"case-{self._inline_seq}", data, script=script, select=select)

    def cli(self, *args, code=0):
        p = sp.run([*self.args, *args], capture_output=True, timeout=15)
        self.assertEqual(p.returncode, code, p.stderr.decode())
        return json.loads(p.stdout or p.stderr)

    def test_paths_size_and_types(self):
        (self.inputs / "link.jsonl").symlink_to(self.fixture)
        (self.inputs / "invalid.jsonl").write_text("bad JSON\n")
        (self.inputs / "big.jsonl").write_bytes(b"x" * 16385)
        (self.inputs / "empty.jsonl").write_bytes(b"")
        for name in ("../ci.jsonl", "/tmp/a.jsonl", "link.jsonl", "big.jsonl",
                     "empty.jsonl", "invalid.jsonl", "not.txt"):
            self.assertIn("error", self.cli("submit", "demo", name, code=1))
        self.assertEqual(self.cli("status")["waiting"], 0)

    def test_sync_and_no_failures(self):
        result = self.cli("submit", "s", "ci.jsonl", "--script", ROOT / "examples/summary.mica")
        self.assertEqual(result["state"], "done")
        self.assertEqual(result["summary"]["top"][0]["signature"], "db-unavailable")
        self.fixture.write_text('{"status":"passed","signature":"unit","duration_ms":1}\n')
        self.assertEqual(self.cli("submit", "passed", "ci.jsonl")["state"], "done")

    def test_retained_bytes(self):
        session = MCP(self.args)
        self.addCleanup(session.close)

        def check(waiting, summaries, answers=0):
            status = session.tool("status")
            self.assertEqual(status, self.cli("status"))
            self.assertEqual(status["waiting_summary_bytes"], sum(waiting))
            self.assertEqual(status["max_waiting_summary_bytes"], max(waiting, default=0))
            self.assertEqual(status["retained_summary_bytes"], sum(summaries))
            self.assertEqual(status["retained_answer_bytes"], answers)

        def size(item):
            return len(json.dumps(item["summary"], ensure_ascii=False, separators=(",", ":")).encode())

        check([], [])
        first = self.cli("submit", "first", "ci.jsonl")
        self.fixture.write_text('{"status":"failed","signature":"库存","duration_ms":12}\n')
        second = session.tool("submit", id="second", input="ci.jsonl")
        local = self.cli("submit", "local", "ci.jsonl", "--script", ROOT / "examples/summary.mica")
        sizes = list(map(size, [first, second, local]))
        check(sizes[:2], sizes)
        self.cli("cancel", "first", first["request"])
        check([sizes[1]], sizes)
        answer = '检查 "库存"\n完成'
        for expected in (True, False):
            result = session.tool("resolve", id="second", request=second["request"], answer=answer)
            self.assertEqual(result["committed"], expected)
            check([], sizes, len(answer.encode()))

    def test_duration_filter(self):
        fixture = ROOT / "examples/latency.jsonl"
        shutil.copyfile(fixture, self.inputs / fixture.name)
        script = ROOT / "examples/latency.mica"
        source = script.read_text()
        job = self.cli("submit", "slow", fixture.name, "--script", script)
        self.assertTrue(job.pop("created"))
        self.assertEqual(job["state"], "waiting")
        summary = job["summary"]
        self.assertEqual(summary["min_duration_ms"], 80)
        self.assertEqual(summary["top"], [
            {"signature": "cart", "count": 2, "duration_ms": 170},
            {"signature": "auth", "count": 1, "duration_ms": 90},
        ])
        session = MCP(self.args)
        self.addCleanup(session.close)
        retry = session.tool("submit", id="slow", input=fixture.name, script=source)
        self.assertFalse(retry.pop("created"))
        self.assertEqual(retry, job)
        # A different threshold changes the program even with the same matching rows.
        with self.assertRaisesRegex(ValueError, "different input or program"):
            session.tool("submit", id="slow", input=fixture.name, script=source.replace("80", "79"))
        quiet = session.tool("submit", id="quiet", input=fixture.name, script=source.replace("80", "91"))
        self.assertEqual((quiet["state"], quiet["summary"]["matched"]), ("done", 0))
        self.assertEqual(quiet["summary"]["min_duration_ms"], 91)
        (self.inputs / fixture.name).unlink()
        self.assertEqual(session.tool("pending", details=True)["items"], [job])
        self.assertTrue(session.tool("resolve", id="slow", request=job["request"], answer="cart")["committed"])
        self.assertFalse(self.cli("resolve", "slow", job["request"], "cart")["committed"])
        self.assertEqual(self.cli("show", "slow")["summary"], summary)

    def test_failure_rate(self):
        script = ROOT / "examples/rate.mica"
        wait = script.read_text().replace("return report(run, rates)",
            "reply = await llm.analyze(rates)\nreturn report(run, rates, reply)")
        session = MCP(self.args)
        self.addCleanup(session.close)
        for passed, leader in [("auth", "cart"), ("cart", "auth")]:
            name = passed + "-passed.jsonl"
            shutil.copyfile(ROOT / "examples" / name, self.inputs / name)
            local = self.cli("submit", passed, name, "--script", script)
            self.assertEqual(local["state"], "done")
            summary = local["summary"]
            self.assertEqual(summary["order"], "failure_rate")
            self.assertEqual((summary["rows"], summary["matched"], summary["groups"]), (8, 4, 2))
            self.assertEqual(summary["top"], [
                {"signature": leader, "count": 2, "attempts": 2, "duration_ms": 80},
                {"signature": passed, "count": 2, "attempts": 4, "duration_ms": 80},
            ])
            job = session.tool("submit", id=passed + "-wait", input=name, script=wait)
            self.assertEqual(job["state"], "waiting")
            self.assertEqual(job["summary"], summary)
            self.assertFalse(session.tool("submit", id=job["id"], input=name, script=wait)["created"])
            (self.inputs / name).unlink()
            self.assertEqual(self.cli("show", job["id"])["summary"], summary)
        self.fixture.write_text('{"status":"passed","signature":"ok","duration_ms":1}\n')
        clean = session.tool("submit", id="clean", input=self.fixture.name, script=wait)
        self.assertEqual((clean["state"], clean["summary"]["top"]), ("done", []))
        self.assertEqual([j["id"] for j in session.tool("pending", details=True)["items"]],
                         ["auth-wait", "cart-wait"])

    def test_run_stdout(self):
        home = self.home / "short"
        example = ROOT / "examples/files.jsonl"
        script = ROOT / "examples/files.mica"
        shutil.copyfile(example, self.inputs / example.name)
        expected = self.cli("submit", "files", example.name, "--script", script)["summary"]
        data = example.read_bytes()
        command = [EXE, "run", script, "--home", home]
        for payload in (data, data.rstrip(b"\n")):
            result = sp.run(command, input=payload, capture_output=True, check=True)
            self.assertEqual(result.stderr, b"")
            self.assertEqual(len(result.stdout.splitlines()), 1)
            self.assertEqual(json.loads(result.stdout), dict(expected, input_bytes=len(payload)))
            self.assertEqual({p.name: p.stat().st_size for p in home.iterdir()},
                             {".scan-0.lock": 0})

        # Reuse an active home without changing a pending job or adding an input.
        waiting = self.cli("submit", "review", self.fixture.name)
        db = self.home / "jobs.sqlite"
        before = db.read_bytes()
        source = ROOT / "examples/summary.mica"
        value = sp.check_output([*self.args, "run", source], input=self.fixture.read_bytes())
        self.assertEqual(db.read_bytes(), before)
        self.assertEqual(self.cli("show", "review")["request"], waiting["request"])
        self.assertEqual(self.cli("status")["waiting"], 1)
        stored = self.cli("submit", "rank", self.fixture.name, "--script", source)
        self.assertEqual(json.loads(value), stored["summary"])

    def test_parts_rank_globally(self):
        def example(name):
            return [json.loads(r) for r in (ROOT / "examples" / name).read_bytes().splitlines()]

        def encode(rows):
            return b"\n".join(json.dumps(row, separators=(",", ":")).encode() for row in rows)

        log = example("usage.jsonl")
        files = example("files.jsonl")
        jobs = [dict(id=name, input=name + ".jsonl") for name in ("a", "b")]
        manifest = self.home / "jobs.json"
        manifest.write_text(json.dumps(jobs))
        parts = self.home / "parts.json"
        parts.write_text(json.dumps([dict(input=j["input"]) for j in jobs]))
        for key, value, first, seconds, winners in [
            ("tool", "units", log[:2],
             [[log[2], log[5], dict(log[4], units=n)] for n in (-1, -2)],
             [("build", 2, 9), ("lint", 1, 9)]),
            ("extension", "bytes", [files[0], dict(files[1], bytes=5120)],
             [[files[4], dict(files[3], bytes=n)] for n in (4097, 4095)],
             [("js", 2, 8193), ("map", 1, 8192)]),
        ]:
            query = (f"jsonl.group_by(.{key}, .{value}, [.sum, .count], 1,\n"
                     f"    count_if(.{value} >= 1))")
            run = [*self.args, "run", "-e", query]
            (self.inputs / "a.jsonl").write_bytes(encode(first))
            separate = []
            for second, (name, count, total) in zip(seconds, winners, strict=True):
                # Neither part needs a final newline. No separator is charged.
                (self.inputs / "b.jsonl").write_bytes(encode(second))
                separate.append(sp.check_output([*run, "--manifest", manifest]))
                together = self.cli("run", "--parts", parts, "-e", query)
                expected = json.loads(sp.check_output(run, input=encode(first + second)))
                expected["input_bytes"] -= 1
                self.assertEqual(together, expected)
                self.assertEqual(together["top"], [dict(key=name, count=count, sum=total)])
                self.assertEqual(self.cli("run", "--parts", parts, "--top-only", "-e", query),
                                 together["top"])
            # The host cannot reconstruct the right winner from the per-file answers.
            self.assertEqual(separate[0], separate[1])

    def test_approved_parts_list(self):
        from hashlib import sha256

        def write(name, rows):
            body = b"".join((json.dumps(r, separators=(",", ":")) + "\n").encode() for r in rows)
            (self.inputs / name).write_bytes(body)
            return dict(input=name, input_sha256=sha256(body).hexdigest())

        path = self.home / "parts.json"
        for key, field, identity, base, current, other in [
            ("tool", "units", ".event: int",
             [dict(tool="lint", event=1, units=9), dict(tool="test", event=2, units=9)],
             dict(tool="lint", event=3, units=-2), dict(tool="test", event=3, units=-2)),
            ("extension", "bytes", ".path: text",
             [dict(extension="js", path="app.js", bytes=4096),
              dict(extension="css", path="app.css", bytes=4096)],
             dict(extension="js", path="vendor.js", bytes=2048),
             dict(extension="css", path="pack.css", bytes=2048)),
        ]:
            a = write("base.jsonl", base)
            b = write("live.jsonl", [current])
            old = write("past.jsonl", [other])
            approved = sha256(json.dumps([a, b], separators=(",", ":")).encode()).hexdigest()
            query = f"jsonl.require_unique({identity})\njsonl.sum_by(.{key}, .{field}, 1)"
            run = ["run", "--parts", path, "-e", query]
            pin = ["--input-sha256", approved.upper()]
            # The order of fields within each object is immaterial.
            path.write_text(json.dumps([dict(input_sha256=p["input_sha256"].upper(), input=p["input"])
                                        for p in (a, b)], indent=2))
            good = self.cli(*run, *pin)
            self.assertEqual(good, self.cli(*run))
            path.write_text(json.dumps([a, old]))
            wrong = self.cli(*run)
            self.assertNotEqual(good["top"][0].pop("key"), wrong["top"][0].pop("key"))
            self.assertEqual(good, wrong)  # Every other field agrees, including input_bytes.
            for changed in [[a], [a, old], [b, a], [a, b, old],
                            [a, dict(b, input="absent.jsonl")], [a, dict(b, input_sha256=old["input_sha256"])]]:
                path.write_text(json.dumps(changed))
                out = sp.run([*self.args, *run, *pin, "--top-only"], capture_output=True)
                self.assertEqual((out.returncode, out.stdout), (1, b""))
                self.assertIn("input list SHA-256 mismatch", json.loads(out.stderr)["error"])
            path.write_text(json.dumps([a, dict(input=b["input"])]))
            self.assertIn("input part 2: input_sha256 is required", self.cli(*run, *pin, code=1)["error"])
            # A valid list cannot substitute for checking bytes from the actual reader.
            path.write_text(json.dumps([a, b]))
            write("live.jsonl", [other])
            self.assertIn("input part 2: input SHA-256 mismatch", self.cli(*run, *pin, code=1)["error"])

    def test_parts_verified_before_delivery(self):
        from hashlib import sha256

        workspace = self.home / "local"
        inputs = workspace / "inputs"
        inputs.mkdir(parents=True)
        first, last = b'{"id":1}', b'{"id":"9007199254740993"}\r\n'
        parts = []
        for i, data in enumerate((first, last)):
            name = f"{i}.jsonl"
            (inputs / name).write_bytes(data)
            parts.append(dict(input=name, input_sha256=sha256(data).hexdigest()))
        path = self.home / "parts.json"
        path.write_text(json.dumps(parts))
        script = 'jsonl.read("quote_wide")\njsonl.require_unique(.id: int)\njsonl.select(.id: int)'
        run = [EXE, "--home", workspace, "run", "--parts", path, "--quote-wide-ints", "-e", script]
        self.assertEqual(sp.check_output(run), first + b"\n" + last.replace(b"\r", b""))
        pin = ["--input-sha256", sha256(json.dumps(parts, separators=(",", ":")).encode()).hexdigest()]
        self.assertEqual(sp.check_output([*run, *pin]), sp.check_output(run))
        path.write_text(json.dumps(parts[:1]))
        partial = sp.run([*run, *pin], capture_output=True)
        self.assertEqual((partial.returncode, partial.stdout), (1, b""))
        self.assertIn("input list SHA-256 mismatch", json.loads(partial.stderr)["error"])
        path.write_text('[{"input":"0.jsonl","input":"1.jsonl"}]')
        error = sp.run(run, capture_output=True)
        self.assertEqual((error.returncode, error.stdout), (1, b""))
        self.assertIn("duplicate field", json.loads(error.stderr)["error"])
        for bad, message in [
            ([], "expected 1..100"),
            ([parts[0], parts[0]], "duplicate input"),
            ([parts[0], dict(input="absent.jsonl")], "input part 2"),
            ([parts[0], dict(input="1.jsonl", input_sha256=sha256(first).hexdigest())],
             "input part 2: input SHA-256 mismatch"),
        ]:
            path.write_text(json.dumps(bad))
            result = sp.run(run, capture_output=True)
            self.assertEqual((result.returncode, result.stdout), (1, b""))
            self.assertIn(message, json.loads(result.stderr)["error"])
        path.write_text(json.dumps([dict(input=p["input"]) for p in parts]))
        (inputs / "1.jsonl").write_bytes(first)
        result = sp.run(run, capture_output=True)
        self.assertEqual((result.returncode, result.stdout), (1, b""))
        self.assertIn("duplicate identity at rows 1 and 2", json.loads(result.stderr)["error"])
        self.assertFalse((workspace / "jobs.sqlite").exists())

    def store_version(self):
        import sqlite3

        db = sqlite3.connect((self.home / "jobs.sqlite").as_uri() + "?mode=ro", uri=True)
        try:
            return db.execute("PRAGMA user_version").fetchone()[0]
        finally:
            db.close()

    def test_parts_one_wait_and_replay(self):
        from hashlib import sha256
        from reuse import review_job_reply

        original = self.cli("submit", "legacy", "ci.jsonl")
        self.assertEqual(self.store_version(), 3)
        raw = (ROOT / "examples/usage.jsonl").read_bytes().splitlines(keepends=True)
        names = [dict(input="a.jsonl"), dict(input="b.jsonl")]
        approved = []
        for part, rows in zip(names, [raw[:2], raw[2:]]):
            data = b"".join(rows)
            (self.inputs / part["input"]).write_bytes(data)
            approved.append(dict(part, input_sha256=sha256(data).hexdigest()))
        manifest = self.home / "parts.json"
        manifest.write_text(json.dumps(names))
        pin = sha256(json.dumps(approved, separators=(",", ":")).encode()).hexdigest()
        script = ROOT / "examples/repeat-review.mica"
        args = ["records=2", "floor=8"]
        submit = ["submit", "both", "--parts", manifest, "--script", script,
                  "--arg", args[0], "--arg", args[1]]
        client = MCP(self.args)
        try:
            call = dict(id="both", script=script.read_text(), args=args)
            for bad in [[], ["a.jsonl"], [names[0], names[0]], [dict(names[0], input_sha256=None)],
                        [dict(names[0], extra=True)], [names[0], dict(approved[1], input_sha256="0" * 64)]]:
                with self.assertRaises(ValueError):
                    client.tool("submit", input=bad, **call)
            with self.assertRaisesRegex(ValueError, "input list SHA-256 mismatch"):
                client.tool("submit", input=approved, input_sha256="0" * 64, **call)
            with self.assertRaisesRegex(ValueError, "input list SHA-256 mismatch"):
                client.tool("submit", input=approved[:1], input_sha256=pin, **call)
            with self.assertRaisesRegex(ValueError, "input_sha256 is required"):
                client.tool("submit", input=names, input_sha256=pin, **call)
            self.assertEqual(self.store_version(), 3)
            self.assertEqual(client.tool("status")["waiting"], 1)
            checked = client.tool("check", script=call["script"], args=args)
            self.assertTrue(checked["wait"])
            issued = client.tool("submit", input=approved, input_sha256=pin, **call)
            self.assertEqual((issued["input"], issued["state"], issued["created"]), (names, "waiting", True))
            self.assertEqual(issued["summary"]["top"], [dict(key="build", count=3, sum=8)])
            self.assertEqual(self.store_version(), 4)
            with self.assertRaisesRegex(ValueError, "different input or program"):
                client.tool("submit", input=approved[::-1], **call)
        finally:
            client.close()

        self.assertEqual(self.cli(*submit), dict(issued, created=False))
        manifest.write_text(json.dumps(approved, indent=2))
        self.assertEqual(self.cli(*submit, "--input-sha256", pin), dict(issued, created=False))
        self.assertIn("input list SHA-256 mismatch",
                      self.cli(*submit, "--input-sha256", "0" * 64, code=1)["error"])
        manifest.write_text(json.dumps(names))
        self.assertEqual(self.cli("submit", "legacy", "ci.jsonl"), dict(original, created=False))
        self.assertEqual(self.cli("pending", "--details")["items"][0], self.cli("show", "both"))
        for part in [*names, dict(input="ci.jsonl")]:
            err = self.cli("prune-input", part["input"], code=1)
            self.assertIn("waiting jobs", err["error"])
        second = self.inputs / "b.jsonl"
        before = second.read_bytes()
        second.write_bytes(before.rstrip(b"\n"))
        self.assertIn("different input or program", self.cli(*submit, code=1)["error"])
        second.write_bytes(before)
        resolve = ["resolve", "both", issued["request"], "Reviewed"]
        verified = review_job_reply(issued, "Reviewed")["review_sha256"]
        for wrong in [names[::-1], approved]:
            digest = review_job_reply(dict(issued, input=wrong), "Reviewed")["review_sha256"]
            self.assertIn("mismatch", self.cli(*resolve, "--review-sha256", digest, code=1)["error"])
        self.assertTrue(self.cli(*resolve, "--review-sha256", verified)["committed"])
        self.assertFalse(self.cli(*resolve)["committed"])
        for part in approved:
            preview = self.cli("prune-input", part["input"])
            self.assertEqual((preview["sha256"], preview["removed"]), (part["input_sha256"], False))
        self.assertEqual(self.cli("show", "legacy")["request"], original["request"])
        self.assertEqual(self.cli("run", "--parts", manifest, "-e", "jsonl.sum_by(.tool, .units, 1)")["rows"], 8)

    def test_same_plan_before_pin(self):
        from hashlib import sha256

        original = (ROOT / "examples/size.mica").read_text()
        short = (ROOT / "examples/size-short.mica").read_text()
        candidate = short.replace("1024", "$minimum:int")
        fields = ".extension:text,.path:text,.bytes:int"
        cli = ["check", "-e", candidate, "--fields", fields, "--pin", "--arg", "minimum=1024"]
        checked = self.cli(*cli, "--same-plan", original)
        self.assertEqual(checked, self.cli(*cli))
        self.assertNotEqual(checked["program_sha256"], self.cli("check", "-e", original, "--pin")["program_sha256"])
        for bad, hint in [(original.replace(".extension", ".path"), "sum_by"),
                          (original.replace("1024", "1025"), "at_least"),
                          (original.replace("3)", "4)"), "limit"),
                          (candidate, "invalid same_plan"),
                          (original.replace(".bytes", ".unknown"), "invalid same_plan")]:
            self.assertIn(hint, self.cli(*cli, "--same-plan", bad, code=1)["error"])
        missing = self.cli(*cli, "--same-plan", original, "--from-select",
                           ROOT / "examples/size.mica", code=1)
        self.assertIn("both same_plan and from_same_plan", missing["error"])
        raw = (ROOT / "examples/files.jsonl").read_bytes()
        job = dict(id="approved", input="files.jsonl", input_sha256=sha256(raw).hexdigest())
        opts = dict(script=candidate, fields=fields, pin=True, args=["minimum=1024"], requests=[job])
        host = MCP(self.args)
        self.addCleanup(host.close)
        # A binary64 client can mistake two different minimums for the same rule.
        wide = [short.replace("1024", str(n)) for n in (2**53, 2**53 + 1)]
        wire = [json.dumps(host.tool("check", script=s)).encode() for s in wide]
        self.assertNotEqual(*wire)
        self.assertEqual(*(through_binary64(plan) for plan in wire))
        with self.assertRaisesRegex(ValueError, "plan differs.*at_least"):
            host.tool("check", script=wide[0], same_plan=wide[1], pin=True)
        pin = host.tool("check", **opts, same_plan=original)
        self.assertEqual(pin["program_sha256"], checked["program_sha256"])
        policy = original.replace("1024", "$floor")
        sealed = "floor@" + sha256(b"1024").hexdigest() + "=1024"
        self.assertEqual(host.tool("check", **opts, same_plan=policy, same_args=[sealed]), pin)
        self.assertEqual(self.cli(*cli, "--same-plan", policy, "--same-arg", sealed), checked)
        for value, hint in [("floor=1025", "plan differs"), (sealed[:-1]+"5", "SHA-256 mismatch"),
                            ("minimum=1024", "missing argument")]:
            self.assertIn(hint, self.cli(*cli, "--same-plan", policy, "--same-arg", value, code=1)["error"])
            with self.assertRaisesRegex(ValueError, hint):
                host.tool("check", **opts, same_plan=policy, same_args=[value])
        for bad in [dict(same_args=[]), dict(from_same_args=[]), dict(same_plan=policy, same_args=None),
                    dict(same_plan=policy, same_args=[None]), dict(same_plan=policy, same_args=[sealed,sealed])]:
            with self.assertRaises(ValueError):
                host.tool("check", **opts, **bad)
        self.assertEqual(host.tool("check", **opts, same_plan=original), pin)
        # A failed comparison must clear even a previously usable pin.
        with self.assertRaisesRegex(ValueError, "plan differs.*limit"):
            host.tool("check", **opts, same_plan=original.replace("3)", "4)"))
        submit = dict(job, request=pin["requests"][0]["request"], program_sha256=pin["program_sha256"])
        with self.assertRaisesRegex(ValueError, "no matching pinned report"):
            host.tool("submit", **submit)
        for bad in [dict(same_plan=None), dict(same_plan=original, from_select=dict(script=short)),
                    dict(from_same_plan=original), dict(from_same_plan=original, same_plan=original)]:
            with self.assertRaises(ValueError):
                host.tool("check", **opts, **bad)
        with self.assertRaisesRegex(ValueError, "wait"):
            host.tool("check", script=short+"await llm.analyze()", same_plan=short)
        self.assertEqual(host.tool("check", **opts, same_plan=original), pin)
        (self.inputs / job["input"]).write_bytes(raw)
        self.assertEqual(host.tool("submit", **submit)["state"], "done")
        host.close()
        saved = self.cli("show", job["id"], "--request", submit["request"])
        self.assertEqual(saved["summary"]["top"][0], dict(key="map", sum=8192))

    def test_script_list_handoff(self):
        from hashlib import sha256
        from report_session import read_report

        home = self.home / "local-only"
        host = MCP(self.args)
        self.addCleanup(host.close)
        q = 2**53
        script = 'jsonl.equals(.build,$n:int)\njsonl.sum_by(.tool,.units,1)\njsonl.report("quote_wide")'
        fields = ".build:int,.tool:text,.units:int"
        jobs = [dict(id="today",script=script,args=[f"n={q+1}"],fields=fields),
                dict(id="prior",script=script,args=[f"n={q}"],fields=fields),
                dict(id="calls",script="jsonl.count_by(.tool,all)")]

        def invoke(mode, items, *opts, code=0):
            proc = sp.run([EXE,"--home",home,mode,"--scripts",*opts],
                          input=json.dumps(items).encode(),capture_output=True)
            self.assertEqual(proc.returncode,code,proc.stderr)
            if code:
                self.assertEqual(proc.stdout,b"")
                return proc.stderr
            return proc.stdout

        checked = json.loads(through_binary64(invoke("check",jobs,"--pin")))
        self.assertEqual(checked["scripts_compiled"],2)
        self.assertFalse(home.exists())
        raw = (f'{{"tool":"test","build":{q},"units":{q}}}\n'
               f'{{"tool":"build","build":{q+1},"units":{q+1}}}\n')
        entries, expected = [], []
        for job, approved in zip(jobs,checked["items"],strict=True):
            key = job["id"]
            desc = {k:v for k,v in job.items() if k!="id"}
            pin = host.tool("check",**desc,pin=True)
            self.assertEqual(approved,dict(id=key,**pin))
            opts = ["-e",job["script"]]
            for pair in job.get("args", []):
                opts.extend(["--arg",pair])
            schema = ["--fields",job["fields"]] if "fields" in job else []
            self.assertEqual(pin,self.cli("check",*opts,*schema,"--pin"))
            digest = pin["program_sha256"]
            entries.append(dict(job,program_sha256=digest,jsonl=raw,input_sha256=sha256(raw.encode()).hexdigest()))
            report = sp.check_output([*self.args,"run",*opts,"--program-sha256",digest],input=raw.encode())
            expected.append(dict(id=key,summary=json.loads(report)))
        opts = ["--input-sha256",sha256(json.dumps(entries).encode()).hexdigest()]
        result = json.loads(through_binary64(invoke("run",entries,*opts)))
        self.assertEqual(result,dict(scripts_compiled=2,input_scans=3,items=expected))
        self.assertEqual([r["summary"]["top"][0]["sum"] for r in result["items"][:2]],
                         [str(q+1),str(q)])
        self.assertIn(b"input SHA-256 mismatch",invoke("run",entries[::-1],*opts,code=1))
        # Reuse today's exact program after a different binding, with a
        # separate input. The old input digest must stop the entire batch.
        extra = json.dumps(dict(build=q+1,tool="retry",units=q+3))
        repeat = dict(entries[0],id="retry",jsonl=extra)
        self.assertIn(b"script retry: input SHA-256 mismatch",invoke("run",[*entries,repeat],code=1))
        repeat["input_sha256"] = sha256(extra.encode()).hexdigest()
        result = json.loads(through_binary64(invoke("run",[*entries,repeat])))
        self.assertEqual((result["scripts_compiled"],result["input_scans"]),(2,4))
        self.assertEqual(result["items"][:-1],expected)
        self.assertEqual(result["items"][-1]["id"],"retry")
        self.assertEqual(result["items"][-1]["summary"]["top"],[dict(key="retry",sum=str(q+3))])
        bad = dict(entries[1],args=jobs[0]["args"])
        self.assertIn(b"script prior: program SHA-256 mismatch",invoke("run",[entries[0],bad],code=1))
        # Even a final data error must withhold the earlier valid results.
        self.assertIn(b"script last:",invoke("run",entries+[dict(id="last",script=script,
                      args=jobs[0]["args"],jsonl='{"build":1}\n{"build":"x"}')],code=1))
        for mode, flags in [("run",["--inputs"]),("run",["--top-only"]),("check",["--fields",fields]),
                            ("check",["-e",script]),("run",["--arg","n=1"])]:
            invoke(mode,jobs,*flags,code=2)

        # Each line is independent. A changed argument must fail even after
        # a successful call with the same source and field declaration.
        lines = [entries[0], dict(bad,id="changed"), entries[1], entries[2]]
        wire = b"".join(json.dumps(row).encode()+b"\n" for row in lines)
        output = sp.run([EXE,"--home",home,"run","--session","--scripts"],
                        input=wire,capture_output=True)
        self.assertEqual((output.returncode,output.stderr),(2,b""))
        rows = [json.loads(line) for line in through_binary64(output.stdout).splitlines()]
        self.assertEqual(rows.pop(1),dict(id="changed",error="program SHA-256 mismatch"))
        self.assertEqual(rows,expected)

        # Two successful runs can reuse an ID with different, valid bindings.
        # A receipt from the prior build must not decide today's winner.
        cmd = [EXE,"--home",home,"run","--session","--scripts","--receipts"]
        def receipt(row):
            data = sp.check_output(cmd,input=json.dumps(row).encode()+b"\n")
            return through_binary64(data)

        current, prior = entries[:2]
        approved = (current["program_sha256"], current["input_sha256"])
        good = receipt(dict(current,program_sha256=approved[0].upper()))
        self.assertEqual(read_report(good,"today",approved),expected[0]["summary"])
        with self.assertRaisesRegex(ValueError, "duplicate"):
            read_report(b'{"id":"prior",' + good[1:], "today", approved)
        stale = receipt(dict(prior,id="today"))
        self.assertEqual(json.loads(stale)["summary"],expected[1]["summary"])
        # A lookup with missing values must not approve yesterday's
        # unpinned summary, even when both requests use the same ID.
        prior_report = dict(id="today", summary=expected[1]["summary"])
        for partial, record in [(prior_report, (None, None)),
                                (dict(prior_report, program_sha256=approved[0]), (approved[0], None))]:
            with self.assertRaisesRegex(ValueError, "approved"):
                read_report(json.dumps(partial).encode()+b"\n", "today", record)
        restored = json.loads(json.dumps(approved))
        self.assertEqual(read_report(good, "today", restored), expected[0]["summary"])
        for wrong in [stale, json.dumps(expected[0]).encode()+b"\n"]:
            with self.assertRaisesRegex(ValueError,"receipt"):
                read_report(wrong,"today",approved)
        missing = dict(prior,id="missing")
        del missing["program_sha256"]
        wire = b"".join(json.dumps(row).encode()+b"\n" for row in [missing,bad,current])
        proc = sp.run(cmd,input=wire,capture_output=True)
        self.assertEqual((proc.returncode,proc.stderr),(2,b""))
        self.assertEqual(list(map(json.loads,proc.stdout.splitlines())),[
            dict(id="missing",error="--receipts needs program_sha256"),
            dict(id="prior",error="program SHA-256 mismatch"),json.loads(good)])
        invoke("run",entries,"--receipts",code=2)
        self.assertFalse((home/"jobs.sqlite").exists())

    def test_forward_report_bytes(self):
        from hashlib import sha256
        from report_session import RequestNotSent, _reserve_request, read_report, report_session

        sent = {f"item-{i}" for i in range(99)}
        limit = 256 * 1024
        for bad in ("", "-bad", "a" * 81, "a\n", "名", None):
            with self.assertRaisesRegex(RequestNotSent, "invalid"):
                _reserve_request(sent, bad, 1)
        with self.assertRaisesRegex(RequestNotSent, "over 256 KiB"):
            _reserve_request(sent, "last", limit + 1)
        self.assertEqual(len(sent), 99)
        _reserve_request(sent, "a" * 80, limit)
        with self.assertRaisesRegex(RequestNotSent, "100 session requests"):
            _reserve_request(sent, "extra", 1)
        self.assertEqual(len(sent), 100)

        # The input integers fit in binary64. Only the sum crosses the boundary.
        limit = 2**53
        raw = b'{"tool":"build","units":9007199254740991}\n{"tool":"build","units":2}\n'
        src = 'jsonl.sum_by(.tool,.units,1)'
        digest = self.cli("check", "-e", src, "--pin")["program_sha256"]
        approved = (digest, sha256(raw).hexdigest())
        entry = dict(id="bill", script=src, program_sha256=digest, jsonl=raw.decode(),
                     input_sha256=approved[1])
        wire = json.dumps(entry).encode() + b"\n"
        cmd = [*self.args, "run", "--session", "--scripts", "--receipts"]
        ordinary = through_binary64(sp.check_output(cmd, input=wire))
        rounded = read_report(ordinary, "bill", approved)
        self.assertEqual(rounded["top"][0]["sum"], limit)

        expected = sp.check_output([*self.args, "run", "-e", src, "--program-sha256", digest], input=raw)
        text = through_binary64(sp.check_output([*cmd, "--summary-text"], input=wire))
        delivered = read_report(text, "bill", approved, summary_text=True)
        duplicate = '{"groups":2,"groups":1}\n'
        with self.assertRaisesRegex(ValueError, "duplicate"):
            read_report(json.dumps(dict(id="bill", summary_text=duplicate)).encode()+b"\n",
                        "bill", summary_text=True)
        self.assertEqual(delivered, expected)
        self.assertEqual(json.loads(delivered)["top"][0]["sum"], limit + 1)
        self.assertEqual(json.loads(text)["output_sha256"], sha256(expected).hexdigest())
        with self.assertRaisesRegex(ValueError, "report digest"):
            altered = dict(json.loads(text), summary_text=through_binary64(expected).decode())
            read_report(json.dumps(altered).encode()+b"\n", "bill", approved, summary_text=True)
        with self.assertRaisesRegex(ValueError, "report text"):
            read_report(ordinary, "bill", approved, summary_text=True)
        with self.assertRaisesRegex(ValueError, "expected one report"):
            read_report(text, "bill", approved)

        # A single session may forward both types. Requesting report text
        # alone must never grant permission to release individual rows.
        select = 'jsonl.select(.tool:text,.units:int)'
        sender = self.cli("check", "-e", select, "--pin")["program_sha256"]
        send = dict(entry, id="rows", script=select, program_sha256=sender)
        mixed = json.dumps(send).encode() + b"\n" + wire
        result = sp.run([*cmd, "--summary-text"], input=mixed, capture_output=True)
        self.assertEqual(result.returncode, 2)
        rejected, good = result.stdout.splitlines(keepends=True)
        self.assertEqual(set(json.loads(rejected)), {"id", "error"})
        self.assertEqual(read_report(good, "bill", approved, summary_text=True), expected)
        # A saved approval can supply both pins without duplicating
        # the program digest at each call site.
        approvals = json.loads(json.dumps({"rows": (sender, approved[1]),
                                           "bill": (digest.upper(), approved[1].upper()),
                                           "incomplete": (None, approved[1])}))
        def unexpected_start(*args, **kwargs):
            self.fail("a rejected first request must not start Mica")

        command = [*self.args, "run", "--scripts"]
        with self.assertRaises(RequestNotSent), report_session(
                command, approvals=approvals, popen=unexpected_start) as refused:
            refused("incomplete", raw, script=src)
        with self.assertRaisesRegex(RequestNotSent, "closed"):
            refused("bill", raw, script=src)
        with report_session(command, approvals=approvals, summary_text=True, allow_select=True) as run:
            for key in ("missing", "incomplete"):
                with self.assertRaises(RequestNotSent):
                    run(key, raw, script=src)
            with self.assertRaises(RequestNotSent):
                run("bill", raw, script=src, program_sha256=sender)
            with self.assertRaises(RequestNotSent):
                run("bill", raw.rstrip(), script=src)
            selected = run("rows", raw, script=select, program_sha256=sender.upper(), select=True)
            self.assertEqual(selected, raw)
            # A duplicate must never reach Mica. The next approved request
            # can still use the same session.
            with self.assertRaisesRegex(RequestNotSent, "duplicate session id"):
                run("rows", raw, script=select, program_sha256=sender, select=True)
            self.assertEqual(run("bill", selected, script=src), expected)
        # The host can supply the approved pin, never a replacement for
        # the runtime check of the script and its arguments.
        with self.assertRaisesRegex(ValueError, "program SHA-256 mismatch"):
            with report_session(command, approvals=approvals) as run:
                run("bill", raw, script=src + "\n")
        proc = sp.run([*self.args, "run", "--summary-text", "-e", src], input=raw, capture_output=True)
        self.assertEqual((proc.returncode, proc.stdout), (2, b""))
        self.assertIn(b"--session", proc.stderr)

    def test_inline_inputs(self):
        from hashlib import sha256
        from report_session import read_report

        q = 2**53
        source = 'jsonl.sum_by(.tool,.units,1)\njsonl.report("quote_wide")'
        root = self.home / "memory"
        client = MCP(self.args)
        self.addCleanup(client.close)
        pin = client.tool("check", script=source, pin=True)
        self.assertEqual(pin, self.cli("check", "-e", source, "--pin"))

        def rows(test, build):
            return f'{{"tool":"test","units":{test}}}\n{{"tool":"z-build","units":{build}}}\n'.encode()

        def job(name, raw):
            return dict(id=name, jsonl=raw.decode(), input_sha256=sha256(raw).hexdigest())

        def run(data, *options, script=source, code=0):
            result = sp.run([EXE, "--home", root, "run", "--inputs", "-e", script, *options],
                            input=data, capture_output=True)
            self.assertEqual(result.returncode, code, result.stderr)
            if code:
                self.assertEqual(result.stdout, b"")
                return result.stderr
            return result.stdout

        previous, today = rows(q, q+1), rows(2-q, -q)
        jobs = [job("last", previous), job("current", today), job("again", previous)]
        wire = json.dumps(jobs).encode()
        flags = ["--program-sha256", pin["program_sha256"], "--input-sha256", sha256(wire).hexdigest()]
        reply = json.loads(through_binary64(run(wire, *flags)))
        self.assertEqual(reply["input_scans"], 2)
        self.assertEqual([r["id"] for r in reply["items"]], ["last", "current", "again"])
        self.assertEqual([r["summary"]["top"][0] for r in reply["items"]],
                         [dict(key="z-build", sum=str(q+1)), dict(key="test", sum=2-q),
                          dict(key="z-build", sum=str(q+1))])

        # Rounding before wrapping changes the first winner. Check the original bytes.
        rounded = through_binary64(previous)
        wrong = sp.check_output([*self.args, "run", "-e", source], input=rounded)
        self.assertEqual(json.loads(wrong)["top"][0]["key"], "test")
        altered = [jobs[0] | dict(jsonl=rounded.decode()), *jobs[1:]]
        self.assertIn(b"input last", run(json.dumps(altered).encode(), code=1))
        self.assertIn(b"mismatch", run(json.dumps(jobs[::-1]).encode(), *flags, code=1))
        self.assertIn(b"mismatch", run(wire, *flags, script=source.replace(",1)", ",2)"), code=1))
        bad = [*jobs, job("late", today + b'{"tool":"test"}')]
        self.assertIn(b"input late", run(json.dumps(bad).encode(), code=1))
        run(wire, script="jsonl.select(.tool:text)", code=1)
        wait = source.replace('jsonl.report("quote_wide")', 'await llm.analyze()')
        self.assertIn(b"cannot wait", run(wire, script=wait, code=1))
        for options in [["--top-only"], ["--parts", "unused"], ["--manifest", "unused"], ["--partials", "unused"]]:
            run(wire, *options, code=2)

        # The host needs the first decision before choosing the next input.
        # No EOF or pooled result can stand in for one complete response.
        cmd = [EXE,"--home",root,"run","--session","-e",source,*flags[:2]]
        with subprocess.Popen(cmd,stdin=subprocess.PIPE,stdout=subprocess.PIPE,stderr=subprocess.PIPE) as child:
            def call(item):
                child.stdin.write(json.dumps(item).encode()+b"\n")
                child.stdin.flush()
                line = child.stdout.readline()
                self.assertTrue(line.endswith(b"\n"))
                return json.loads(through_binary64(line))

            self.assertEqual(call(jobs[0]),reply["items"][0])
            self.assertEqual(call(dict(altered[0],id="rounded")),
                             dict(id="rounded",error="input SHA-256 mismatch"))
            self.assertEqual(call(jobs[1]),reply["items"][1])
            self.assertEqual(call(jobs[2]),reply["items"][2])
            child.stdin.close()
            self.assertEqual(child.stdout.read(),b"")
            self.assertEqual(child.stderr.read(),b"")
            self.assertEqual(child.wait(),2)

        def stopped(args, data, status):
            result = sp.run(args,input=data,capture_output=True)
            self.assertEqual(result.returncode,status,result.stderr)
            self.assertTrue(result.stderr)
            return result.stdout

        first = json.dumps(jobs[0]).encode()+b"\n"
        approved = (flags[1],jobs[0]["input_sha256"])
        recorded = [*cmd,"--receipts"]
        self.assertEqual(stopped([*cmd[:-2],"--receipts"],first,1),b"")
        self.assertEqual(stopped([*cmd[:-1],"0"*64,"--receipts"],first,1),b"")
        correct = through_binary64(sp.check_output(recorded,input=first))
        self.assertEqual(read_report(correct,"last",approved),reply["items"][0]["summary"])
        stale = json.dumps(dict(jobs[1],id="last")).encode()+b"\n"
        wrong = through_binary64(sp.check_output(recorded,input=stale))
        self.assertEqual(json.loads(wrong)["summary"],reply["items"][1]["summary"])
        with self.assertRaisesRegex(ValueError,"receipt"):
            read_report(wrong,"last",approved)
        missed = [dict(id="missing",jsonl="{}"),dict(altered[0],id="rounded")]
        data = b"".join(json.dumps(x).encode()+b"\n" for x in missed)+first
        proc = sp.run(recorded,input=data,capture_output=True)
        self.assertEqual((proc.returncode,proc.stderr),(2,b""))
        self.assertEqual(list(map(json.loads,proc.stdout.splitlines())),[
            dict(id="missing",error="--receipts needs input_sha256"),
            dict(id="rounded",error="input SHA-256 mismatch"),json.loads(correct)])
        self.assertEqual(json.loads(stopped(cmd,first*2,1)),reply["items"][0])
        self.assertEqual(stopped(cmd,first[:-1],1),b"")
        self.assertEqual(stopped(cmd,json.dumps(dict(jobs[0],script=source)).encode()+b"\n",1),b"")
        self.assertEqual(stopped([*cmd[:-1],"0"*64],first,1),b"")
        for option in [["--inputs"],["--top-only"],flags[2:],["--manifest","unused"],
                       ["--parts","unused"],["--partials","unused"]]:
            self.assertEqual(stopped([*cmd,*option],first,2),b"")
        self.assertFalse((root / "jobs.sqlite").exists())
        self.assertFalse((root / "inputs").exists())

    def test_manifest_ownership(self):
        root = self.home / "short"
        inputs = root / "inputs"
        inputs.mkdir(parents=True)
        script = ROOT / "examples/files.mica"
        data = (ROOT / "examples/files.jsonl").read_bytes()
        (inputs / "a.jsonl").write_bytes(data)
        (inputs / "b.jsonl").write_bytes(data.replace(b'"js"', b'"rust"'))
        jobs = [dict(id="z", input="b.jsonl"), dict(id="a", input="a.jsonl"),
                dict(id="m", input="b.jsonl")]
        path = root / "jobs.json"
        path.write_text(json.dumps(jobs))
        expected = []
        for job in jobs:
            raw = sp.check_output([*self.args, "run", script], input=(inputs / job["input"]).read_bytes())
            expected.append(dict(**job, summary=json.loads(raw)))
        result = sp.check_output([EXE, "--home", root, "run", script, "--manifest", path])
        inline = sp.check_output([EXE, "--home", root, "run", "-e", script.read_text(), "--manifest", path])
        self.assertEqual(inline, result)
        self.assertEqual(json.loads(result), dict(input_scans=2, items=expected))
        self.assertFalse((root / "jobs.sqlite").exists())
        self.assertEqual([r["summary"]["top"][0]["key"] for r in expected], ["rust", "js", "rust"])

        # Interleave references to the same two summaries in caller order.
        # Verify the complete wire format, then break only the last pin.
        from hashlib import sha256
        pins = {name: sha256((inputs / name).read_bytes()).hexdigest()
                for name in ("a.jsonl", "b.jsonl")}
        many, items = [], []
        for i in range(98):
            index = (i + 1) % 2
            job = dict(jobs[index], id=f"build-{i}")
            many.append(dict(job, input_sha256=pins[job["input"]]))
            items.append(dict(job, summary=expected[index]["summary"]))
        path.write_text(json.dumps(many))
        cmd = [EXE, "--home", root, "run", script, "--manifest", path]
        wire = json.dumps(dict(input_scans=2, items=items), separators=(",", ":"))
        self.assertEqual(sp.check_output(cmd), (wire + "\n").encode())
        many[-1]["input_sha256"] = "0" * 64
        path.write_text(json.dumps(many))
        failed = sp.run(cmd, capture_output=True)
        self.assertEqual((failed.returncode, failed.stdout), (1, b""))
        self.assertIn("job build-97: input SHA-256 mismatch", json.loads(failed.stderr)["error"])

        # Both positions can be valid filenames. The wrong order would
        # silently attach the Rust result to the JavaScript input.
        for ambiguous in (["a.jsonl", "b.jsonl"], ["b.jsonl", "a.jsonl"]):
            path.write_text(json.dumps([jobs[0], ambiguous]))
            for opts in (["run", script, "--manifest", path], ["batch", path, "--script", script]):
                failed = sp.run([EXE, "--home", root, *opts], capture_output=True)
                self.assertEqual((failed.returncode, failed.stdout), (1, b""))
                self.assertIn("manifest job 2 must be an object", json.loads(failed.stderr)["error"])
                self.assertFalse((root / "jobs.sqlite").exists())
        path.write_text(r'[{"id":"a","input":"a.jsonl"},{"id":"b","input":"b.jsonl","\u0069nput":"a.jsonl"}]')
        failed = sp.run(cmd, capture_output=True)
        self.assertEqual((failed.returncode, failed.stdout), (1, b""))
        self.assertIn("manifest job 2: duplicate field", json.loads(failed.stderr)["error"])
        path.write_text(json.dumps(jobs))

        # A label in a transient report is local to this invocation.
        pending = self.cli("submit", "z", self.fixture.name)
        for name in ("a.jsonl", "b.jsonl"):
            shutil.copyfile(inputs / name, self.inputs / name)
        db = self.home / "jobs.sqlite"
        before = db.read_bytes()
        self.assertEqual(self.cli("run", script, "--manifest", path), json.loads(result))
        self.assertEqual(db.read_bytes(), before)
        self.assertEqual(self.cli("pending")["items"], [dict(id="z", request=pending["request"])])

    def test_manifest_all_or_nothing(self):
        path = self.home / "list.json"
        script = ROOT / "examples/summary.mica"
        good = dict(id="one", input=self.fixture.name)
        bad = dict(id="two", input="z.jsonl")
        (self.inputs / bad["input"]).write_text('{"status":"passed"}\n')
        for source, jobs, text in (
            (script, [good, bad], "job two"),
            (script, [good, good], "duplicate"),
            (script, [], "expected 1..100 jobs"),
            (ROOT / "examples/triage.mica", [good], "submit"),
        ):
            path.write_text(json.dumps(jobs))
            result = sp.run([*self.args, "run", source, "--manifest", path], capture_output=True)
            self.assertEqual((result.returncode, result.stdout), (1, b""))
            self.assertIn(text, json.loads(result.stderr)["error"])
        self.assertEqual(self.cli("status")["done"], 0)

    def test_run_requires_local_result(self):
        home = self.home / "short"
        cmd = [EXE, "--home", home, "run"]
        # The plan alone must reject await, even if no rows would match.
        for name, data in (("triage", b""), ("streaks", self.fixture.read_bytes())):
            result = sp.run([*cmd, ROOT / f"examples/{name}.mica"], input=data, capture_output=True)
            self.assertEqual((result.returncode, result.stdout), (1, b""))
            self.assertIn("submit", json.loads(result.stderr)["error"])
            self.assertFalse(home.exists())
        data = (ROOT / "examples/files.jsonl").read_bytes()
        result = sp.run([*cmd, ROOT / "examples/files.mica"], input=data + b'{"bytes":1}\n',
                        capture_output=True)
        self.assertEqual((result.returncode, result.stdout), (1, b""))
        self.assertIn("row 7", json.loads(result.stderr)["error"])
        self.assertFalse((home / "jobs.sqlite").exists())

    def test_inline_script(self):
        home = self.home / "unused"
        args = [EXE, "--home", home]
        path = ROOT / "examples/size.mica"
        text = path.read_text() + "# 字节"
        exact = text + " " * (4096 - len(text.encode()))
        expected = sp.check_output([*args, "check", path])
        self.assertEqual(sp.check_output([*args, "check", "--code", exact]), expected)
        for cmd in ("check", "run"):
            for options in ([], [path, "-e", text], ["-e", text, "--code", text]):
                p = sp.run([*args, cmd, *options], input=b"", capture_output=True)
                self.assertEqual((p.returncode, p.stdout), (2, b""))
            p = sp.run([*args, cmd, "-e", exact + " "], input=b"", capture_output=True)
            self.assertEqual((p.returncode, p.stdout), (1, b""))
            self.assertIn("4096 bytes", json.loads(p.stderr)["error"])
        waiting = (ROOT / "examples/triage.mica").read_text()
        self.assertTrue(json.loads(sp.check_output([*args, "check", "-e", waiting]))["wait"])
        p = sp.run([*args, "run", "-e", waiting], input=b"", capture_output=True)
        self.assertEqual((p.returncode, p.stdout), (1, b""))
        self.assertIn("submit", json.loads(p.stderr)["error"])
        self.assertFalse(home.exists())

    def test_batch_receipts(self):
        from hashlib import sha256
        from report_session import read_batch

        def pack(value):
            return json.dumps(value, ensure_ascii=False, separators=(",", ":")).encode() + b"\n"

        def digest(raw):
            return sha256(raw).hexdigest()

        def run(raw, *flags, code=0):
            p = sp.run([*self.args, "run", *flags], input=raw, capture_output=True)
            self.assertEqual(p.returncode, code, p.stderr)
            if code:
                self.assertEqual(p.stdout, b"")
                return p.stderr
            self.assertEqual(p.stderr, b"")
            return p.stdout

        # Either reuse a batch ID after changing the program or keep the
        # same programs while changing the approved inputs.
        rule = "jsonl.sum_by(.tool,.units,1)"
        other = rule.replace("units", "duration_ms")
        pins = [self.cli("check", "--pin", "-e", s)["program_sha256"] for s in (rule, other)]
        data = [{"tool": "build", "units": 2**52, "duration_ms": 1},
                {"tool": "build", "units": 2**52+1, "duration_ms": 1},
                {"tool": "检查", "units": 9, "duration_ms": 3}]
        raw = b"".join(map(pack, data)).decode()
        jobs = [dict(id=k, jsonl=raw) for k in ("net", "time")]
        inputs = pack(jobs)
        args = ["--inputs", "--input-sha256", digest(inputs).upper()]
        fixed = [*args, "-e", rule, "--program-sha256", pins[0].upper()]
        before = run(inputs, *args, "-e", other, "--program-sha256", pins[1], "--receipts")
        current = run(inputs, *fixed, "--receipts")
        self.assertEqual(json.loads(read_batch(before, digest(inputs), pins[1]))["input_scans"], 1)
        # Refresh the outer approval for each array. A stale pin on a
        # later copy must withhold the whole receipt before the first scan.
        def repeated(items, code=0):
            wire = pack(items)
            return run(wire, "--inputs", "-e", rule, "--program-sha256", pins[0],
                       "--input-sha256", digest(wire), "--receipts", code=code)

        pinned = [dict(j, input_sha256=digest(raw.encode())) for j in jobs]
        approval = digest(pack(pinned))
        self.assertEqual(read_batch(repeated(pinned), approval, pins[0]), run(inputs, *fixed))
        stale_pin = dict(pinned[1], input_sha256=digest(raw.rstrip().encode()))
        late = [dict(id="bad-row", jsonl="invalid"), pinned[0], stale_pin]
        self.assertIn(b"input time: input SHA-256 mismatch", repeated(late, code=1))
        run(inputs, *args, "-e", rule, "--receipts", code=1)
        run(inputs, "--inputs", "-e", rule, "--receipts", code=2)
        run(inputs, "-e", rule, "--input-sha256", digest(inputs), "--receipts", code=1)
        run(inputs, *args, "-e", rule, "--program-sha256", pins[1], "--receipts", code=1)
        run(inputs.rstrip(), *fixed, "--receipts", code=1)

        def scripts(items, *options, code=0):
            wire = pack(items)
            return run(wire, "--scripts", "--input-sha256", digest(wire), *options, code=code)

        entries = [dict(j, script=s, program_sha256=p)
                   for j, s, p in zip(jobs, (rule, other), pins, strict=True)]
        changed = [dict(entries[0], jsonl=pack(data[-1]).decode()), entries[1]]
        stale = scripts(changed, "--receipts")
        full = scripts(entries, "--receipts")
        unpinned = dict(entries[-1])
        del unpinned["program_sha256"]
        self.assertIn(b"script time", scripts([entries[0], unpinned], "--receipts", code=1))
        broken = dict(entries[-1], jsonl=raw+'{"tool":"late"}\n')
        self.assertIn(b"script time", scripts([entries[0], broken], "--receipts", code=1))
        scripts(entries, "--receipts", "--quote-wide-ints", code=1)
        with self.assertRaisesRegex(ValueError, "mismatch"):
            read_batch(full, digest(pack(entries[::-1])))

        for wire, pin, reply, previous, ordinary in [
            (inputs, pins[0], current, before, run(inputs, *fixed)),
            (pack(entries), None, full, stale, scripts(entries)),
        ]:
            approved = digest(wire)
            self.assertEqual(read_batch(through_binary64(reply), approved, pin), ordinary)
            self.assertEqual(json.loads(ordinary)["items"][0]["summary"]["top"][0],
                             dict(key="build", sum=2**53+1))
            prior = json.loads(json.loads(previous)["batch_text"])
            self.assertEqual([r["id"] for r in prior["items"]], ["net", "time"])
            self.assertEqual(prior["items"][0]["summary"]["top"][0]["key"], "检查")
            for bad in (previous, ordinary, reply.replace(b"9007199254740993", b"9007199254740992")):
                with self.assertRaises(ValueError):
                    read_batch(bad, approved, pin)
            with self.assertRaisesRegex(ValueError, "duplicate"):
                read_batch(b'{"batch_text":"duplicate",' + reply[1:], approved, pin)
            if shutil.which("node"):
                payload = pack([json.loads(reply), approved, pin, json.loads(previous)])
                self.assertEqual(self.javascript("batch_receipt", payload), ordinary)

    def test_wide_integer_handoff(self):
        from independent import call, session

        flag = "--quote-wide-ints"
        host = [*self.args, flag]
        size = ROOT / "examples/size.mica"
        source = size.read_text()
        quota = 2**53
        raw = b"".join(json.dumps(dict(extension="map", bytes=n)).encode() + b"\n"
                       for n in [quota // 2, quota // 2 + 1])
        ordinary = sp.check_output([*self.args, "run", size], input=raw)
        self.assertEqual(json.loads(ordinary)["top"][0]["sum"], quota + 1)
        self.assertEqual(json.loads(ordinary, parse_int=float)["top"][0]["sum"], quota)
        wire = sp.check_output([*host, "run", size], input=raw)
        self.assertEqual(wire, ordinary.replace(b'9007199254740993', b'"9007199254740993"'))
        report = json.loads(wire)
        self.assertGreater(int(json.loads(wire, parse_int=float)["top"][0]["sum"]), quota)
        self.assertEqual(json.loads(sp.check_output([*host, "run", "--top-only", size], input=raw)),
                         report["top"])
        plan = self.cli("check", flag, "-e", source.replace("1024", str(quota + 1)))
        self.assertEqual(plan["at_least"]["value"], str(quota + 1))

        ids = [1790000000000000000, 1790000000000000001]
        rows = b"".join(json.dumps(dict(event_id=n)).encode() + b"\n" for n in ids)
        select = ["run", "-e", "jsonl.select(.event_id: int)"]

        def events(args):
            result = sp.check_output([*args, *select], input=rows)
            return {int(json.loads(line, parse_int=float)["event_id"]) for line in result.splitlines()}

        self.assertEqual(len(events(self.args)), 1)
        self.assertEqual(events(host), set(ids))

        name = "quota.jsonl"
        (self.inputs / name).write_bytes(raw)
        manifest = self.home / "jobs.json"
        manifest.write_text(json.dumps([dict(id="quota", input=name)]))
        batch = self.cli(flag, "run", "--manifest", manifest, size)
        self.assertEqual(batch["items"][0]["summary"], report)
        waiting = source.replace("return report(run, sizes)",
                                 "reply = await llm.analyze(sizes)\nreturn report(run, sizes, reply)")
        submit = call("submit", id="quota", input=name, script=waiting)
        _, (job,), _ = session(self.args, [submit])
        self.assertEqual((job["state"], job["summary"]), ("waiting", json.loads(ordinary)))
        _, (replay, saved, page), _ = session(host, [
            submit, call("show", id="quota"), call("pending", details=True)])
        self.assertFalse(replay["created"])
        self.assertEqual(replay["request"], job["request"])
        for item in [replay, saved, self.cli(flag, "show", "quota")]:
            self.assertEqual(item["summary"], report)
        self.assertEqual(page, self.cli("pending", flag, "--details"))
        self.assertEqual(page["items"], [saved])
        self.assertEqual(self.cli("show", "quota")["summary"], json.loads(ordinary))

    def test_forwarded_integers(self):
        from independent import call, session

        edge = 2**53+1
        rows = [dict(tool="build", units=n, event_id=i)
                for n, i in [(edge, edge), (1-edge, edge-1), (0, 2)]]
        source = b"".join((json.dumps(r, separators=(",", ":"))+"\n").encode() for r in rows)
        select = "jsonl.select(.tool: text, .units: int, .event_id: int)"
        reader = 'jsonl.read("quote_wide")\n'
        flag = "--quote-wide-ints"
        fields = ".tool: text, .units: int, .event_id: int"
        args = [f"after={edge}"]

        def run(script, data, *opts):
            return sp.check_output([*self.args, "run", "-e", script, *opts], input=data)

        quoted = run(select, source, flag)
        self.assertEqual(through_binary64(quoted), quoted)
        self.assertEqual(run(reader+select, through_binary64(quoted)), source)
        self.assertEqual(run(reader+select, through_binary64(quoted), flag), quoted)
        raw = through_binary64(source)
        body = ("jsonl.group_by(.tool, .units, .sum, 1, count_if(.event_id >= $after))\n"
                "jsonl.at_least(.count, 1)\njsonl.at_least(.sum, 1)")
        self.assertEqual(json.loads(run(body, raw, "--arg", args[0]))["groups"], 0)
        expected = [dict(key="build", count=1, sum=1)]
        self.assertEqual(json.loads(run(body, source, "--arg", args[0]))["top"], expected)
        self.assertEqual(json.loads(run(reader+body, quoted, "--arg", args[0], "--top-only")), expected)

        # The last qualifying tool can vanish at two independent boundaries.
        charges = [(f"T{i:02}", edge+1+2*i) for i in range(20)] + [("build", edge), ("cache", edge-1)]
        bill = b"".join((json.dumps(dict(tool=k, units=n))+"\n").encode() for k, n in charges)
        columns = "jsonl.select(.tool: text, .units: int)"
        complete = f"jsonl.sum_by(.tool, .units, all)\njsonl.at_least(.sum, {edge})"
        damaged = json.loads(run(complete, through_binary64(run(columns, bill)), flag))
        exact = through_binary64(run(columns, bill, flag))
        prefix = json.loads(run(reader+complete.replace("all)", "20)"), exact, flag))
        actual = json.loads(run(reader+complete, exact, flag))
        self.assertEqual((damaged["groups"], len(damaged["top"])), (20, 20))
        self.assertEqual((prefix["groups"], len(prefix["top"])), (21, 20))
        self.assertEqual(damaged["top"], prefix["top"])
        self.assertEqual(actual["groups"], 21)
        self.assertEqual(actual["top"], [dict(key=k, sum=str(n)) for k, n in
                                         sorted(charges, key=lambda item: -item[1]) if n >= edge])

        # An output flag does not loosen the input type. Mixed encodings have no valid prefix.
        for query, data, row in [(select, quoted, 1), (reader+select, quoted+raw, 4)]:
            p = sp.run([*self.args, "run", flag, "-e", query], input=data, capture_output=True)
            self.assertEqual((p.returncode, p.stdout), (1, b""))
            self.assertIn(f"row {row}", json.loads(p.stderr)["error"])

        full = '''rows = jsonl.read(run, "quote_wide")
totals = jsonl.group_by(rows, .tool, .units, .sum, 1, count_if(.event_id >= $after))
seen = jsonl.at_least(totals, .count, 1)
review = jsonl.at_least(seen, .sum, 1)
reply = await llm.analyze(review)
return report(run, review, reply)'''
        plain = self.cli("check", flag, "-e", reader+body, "--fields", fields, "--arg", args[0])
        self.assertEqual(plain["input_integers"], "quote_wide")
        self.assertEqual(plain["count_if"], dict(at_least=dict(field="event_id", value=str(edge))))
        self.assertEqual(self.cli("check", "-e", reader+select)["input_integers"], "quote_wide")
        for key, data in [("kept", quoted), ("lost", raw), ("small", quoted.splitlines()[-1]+b"\n")]:
            (self.inputs / (key+".jsonl")).write_bytes(data)
        jobs = [dict(id=k, input=k+".jsonl") for k in ("kept", "lost", "small")]
        batch = call("batch", jobs=jobs, script=full, args=args)
        host = [*self.args, flag]
        _, (plan, saved), _ = session(host, [
            call("check", script=full, args=args, fields=fields), batch])
        self.assertEqual(plan, dict(plain, wait=True))
        self.assertEqual((saved["created"], saved["errors"]), (2, 1))
        self.assertEqual(saved["items"][0]["state"], "waiting")
        self.assertIn("requires quotes", saved["items"][1]["error"])
        self.assertEqual(saved["items"][2]["state"], "done")
        retry = call("batch", jobs=jobs[::2], script=full, args=args)
        other = call("batch", jobs=[jobs[2]], script=full.replace(', "quote_wide"', ''), args=args)
        _, (page, replay, changed), _ = session(host, [
            call("pending", details=True), retry, other])
        self.assertEqual((replay["created"], replay["errors"]), (0, 0))
        self.assertIn("different input or program", changed["items"][0]["error"])
        self.assertEqual([job["id"] for job in page["items"]], ["kept"])
        job = page["items"][0]
        self.assertEqual(job["summary"]["input_integers"], "quote_wide")
        self.assertEqual(job["summary"]["count_if"], plain["count_if"])
        self.assertEqual(job["summary"]["top"], expected)
        default = self.cli("show", "kept")
        self.assertEqual(default["request"], job["request"])
        self.assertEqual(default["summary"]["count_if"]["at_least"]["value"], edge)

    def test_forwarded_release_window(self):
        flag = "--quote-wide-ints"
        reader = 'jsonl.read("quote_wide")\n'

        def run(script, data, *opts):
            return sp.check_output([*self.args, "run", "-e", script, *opts], input=data)

        # A pass just before the release window can round UP to its start.
        # The host must preserve both the approved bound and the input rows.
        start = 1_700_000_000_000_000_000
        sender = "jsonl.select(.signature: text, .status: text, .time_ns: int)"
        gate = ('jsonl.require_row(.signature == "publish", .status == "passed", .time_ns >= $since)\n'
                'jsonl.at_least(.time_ns, $since)\njsonl.equals(.status, "failed")\n'
                'jsonl.count_value(.signature, "publish")')
        since = ["--arg", f"since={start}"]

        def plans(*opts):
            return [through_binary64(sp.check_output([*self.args, "check", *opts, "-e", reader+gate,
                                             "--arg", f"since={n}"])) for n in (start-1, start)]

        early, current = plans()
        self.assertEqual(early, current)
        early, current = plans(flag)
        self.assertNotEqual(early, current)
        for plan, n in [(early, start-1), (current, start)]:
            approved = json.loads(plan)
            self.assertEqual(approved["require_rows"][0]["at_least"]["value"], str(n))
            self.assertEqual(approved["at_least"]["value"], str(n))

        def passes(t):
            return b"".join((json.dumps(dict(signature=name, status="passed", time_ns=when))+"\n").encode()
                            for name, when in [("publish", t), ("test", start)])

        stale = passes(start-1)
        rounded = through_binary64(run(sender, stale))
        self.assertEqual(run(gate, rounded, *since, "--top-only"), b"[]\n")
        for rule, data in [(gate, stale), (reader+gate, through_binary64(run(sender, stale, flag)))]:
            p = sp.run([*self.args, "run", "-e", rule, *since, "--top-only"], input=data, capture_output=True)
            self.assertEqual((p.returncode, p.stdout), (1, b""))
            self.assertIn("require_row 1", json.loads(p.stderr)["error"])
        fresh = through_binary64(run(sender, passes(start), flag))
        self.assertEqual(run(reader+gate, fresh, *since, "--top-only"), b"[]\n")
        failure = dict(signature="publish", status="failed", time_ns=start+1)
        retried = passes(start) + json.dumps(failure).encode()
        wire = through_binary64(run(sender, retried, flag))
        self.assertEqual(json.loads(run(reader+gate, wire, *since, "--top-only")),
                         [dict(key="publish", count=1)])

    def test_wide_integer_pages(self):
        from independent import call, session

        host = [*self.args, "--quote-wide-ints"]
        name = "wide.jsonl"
        rows = [dict(extension=f"{i:02}" + "x" * 49, bytes=2**53 + 1 + i) for i in range(20)]
        (self.inputs / name).write_text("".join(json.dumps(row) + "\n" for row in rows))
        source = (ROOT / "examples/size.mica").read_text().replace(".bytes, 3)", ".bytes, 20)")
        waiting = source.replace("return report(run, sizes)",
                                 "reply = await llm.analyze(sizes)\nreturn report(run, sizes, reply)")
        jobs = [dict(id=f"event-{i:02}", input=name) for i in range(12)]
        _, (batch,), _ = session(host, [call("batch", jobs=jobs, script=waiting, workers=1)])
        self.assertEqual((batch["created"], batch["errors"]), (12, 0))
        original = self.cli("pending", "--details")
        self.assertIsNone(original["next_after"])
        self.assertEqual(original["items"][0]["summary"]["top"][0]["sum"], rows[-1]["bytes"])

        # Forty extra quote bytes per summary move the last job to the next page.
        _, (first,), _ = session(host, [call("pending", details=True)])
        self.assertEqual(first["next_after"], jobs[10]["id"])
        _, (last,), _ = session(host, [call("pending", details=True, after=first["next_after"])])
        self.assertIsNone(last["next_after"])
        for item in original["items"]:
            for entry in item["summary"]["top"]:
                entry["sum"] = str(entry["sum"])
        self.assertEqual(first["items"] + last["items"], original["items"])

    def test_program_approval(self):
        from hashlib import sha256

        files = (ROOT / "examples/files.jsonl").read_bytes()
        source = (ROOT / "examples/size.mica").read_text()
        name = "files.jsonl"
        (self.inputs/name).write_bytes(files)
        path = self.home/"size.mica"
        path.write_text(source)
        pinned = self.cli("check", path, "--pin", "--fields", ".extension: text, .bytes: int")
        self.assertEqual(pinned["plan"], self.cli("check", path))
        self.assertEqual(pinned["output_integers"], "numbers")
        self.assertEqual(pinned["plan"]["sum_by"], "extension")
        digest = pinned["program_sha256"]
        approval = ["--program-sha256", digest.upper()]
        expected = ["--input-sha256", sha256(files).hexdigest()]
        run = [*self.args, "run", path, *expected]
        baseline = sp.check_output(run, input=files)
        self.assertEqual(sp.check_output([*run, *approval], input=files), baseline)
        jobs = self.home/"jobs.json"
        jobs.write_text(json.dumps([dict(id="group", input=name)]))
        parts = self.home/"parts.json"
        parts.write_text(json.dumps([dict(input=name)]))
        for opts in (["--manifest", jobs], ["--parts", parts]):
            self.assertEqual(self.cli("run", path, *opts, *approval), self.cli("run", path, *opts))

        # Same valid file, same four matches, different decision after editing the script.
        path.write_text(source.replace(".extension", ".path"))
        changed = sp.check_output(run, input=files)
        def review(report):
            body = json.loads(report)
            self.assertEqual(body["matched"], 4)
            return [r["key"] for r in body["top"] if r["sum"] >= 5120]
        self.assertEqual((review(baseline), review(changed)), (["map", "js"], ["app.js.map"]))
        for command in (["run", path, "--top-only", *expected],
                        ["run", path, "--parts", self.home/"unopened"],
                        ["submit", "drift", name, "--script", path],
                        ["batch", jobs, "--script", path]):
            p = sp.run([*self.args, *command, *approval], input=files, capture_output=True)
            self.assertEqual((p.returncode, p.stdout), (1, b""))
            self.assertIn("program SHA-256 mismatch", json.loads(p.stderr)["error"])
        self.assertEqual(self.cli("status")["done"], 0)
        unused = self.home/"no-store"
        rejected = sp.run([EXE, "--home", unused, "submit", "refused", name, "--script", path, *approval],
                          capture_output=True)
        self.assertEqual(rejected.returncode, 1)
        self.assertIn("program SHA-256 mismatch", json.loads(rejected.stderr)["error"])
        self.assertFalse(unused.exists())
        path.write_text(source)
        self.assertIn("64 hexadecimal", self.cli("run", path, "--program-sha256", "ff", code=1)["error"])
        item = self.cli("submit", "drift", name, "--script", path, *expected, *approval)
        self.assertEqual(item["summary"], json.loads(baseline))
        self.assertEqual(self.cli("batch", jobs, "--script", path, *approval)["created"], 1)

    def test_pinned_report(self):
        from hashlib import sha256

        source = (ROOT/"examples/net-review.mica").read_text().replace('"test"', '$who').replace(
            ".sum, 1)", ".sum, $min)")
        name = "usage.jsonl"
        data = (ROOT/"examples"/name).read_bytes()
        (self.inputs/name).write_bytes(data)
        args = ["who=build", "min=8"]
        m = MCP(self.args)
        self.addCleanup(m.close)
        requested = dict(script=source, args=args, pin=True)
        rule = m.tool("check", **requested)
        key = rule["program_sha256"]
        self.assertEqual(rule["plan"]["min_total"], 8)
        self.assertEqual(rule, self.cli("check", "--pin", "-e", source,
                                        "--arg", args[1], "--arg", args[0]))
        with self.assertRaisesRegex(ValueError, "without script or args"):
            m.tool("submit", id="bad", input=name, program_sha256=key, args=["min=9", args[0]])
        with self.assertRaisesRegex(ValueError, "without script or args"):
            m.tool("batch", jobs=[dict(id="bad", input=name)], script=source, program_sha256=key)
        with self.assertRaisesRegex(ValueError, "no matching pinned report"):
            m.tool("submit", id="bad", input=name, program_sha256="0"*64)
        with self.assertRaisesRegex(ValueError, "input SHA-256 mismatch"):
            m.tool("submit", id="bad", input=name, program_sha256=key, input_sha256="0"*64)
        self.assertIn("job not found", self.cli("show", "bad", code=1)["error"])
        job = dict(id="review", input=name, input_sha256=sha256(data).hexdigest())
        first = m.tool("submit", **job, program_sha256=key)
        self.assertEqual((first["state"], first["summary"]["matched"]), ("waiting", 3))
        batch = m.tool("batch", program_sha256=key, jobs=[job, dict(job, id="other")])
        self.assertEqual((batch["created"], batch["input_scans"]), (1, 1))
        self.assertEqual(batch["items"][0]["request"], first["request"])
        # The legacy path can submit a different binding without changing the pinned one.
        different = m.tool("submit", id="direct", input=name, script=source, args=[args[0], "min=9"])
        self.assertEqual((different["state"], different["summary"]["matched"]), ("done", 3))
        self.assertEqual(m.tool("submit", **job, program_sha256=key), dict(first, created=False))
        for invalid in [dict(pin="true"), dict(args=["min=9"]), dict(fields=".unknown: text")]:
            m.tool("check", **requested)
            with self.assertRaises(ValueError):
                m.tool("check", **(requested | invalid))
            with self.assertRaisesRegex(ValueError, "no matching pinned report"):
                m.tool("submit", **job, program_sha256=key)
        # A relay can write the same field twice, including via a JSON
        # escape. Do not predict a request using only the last filename.
        m.tool("check", **requested)
        params = dict(name="mica_check", arguments=dict(**requested, requests=[job]))
        check = frame("tools/call", params, "ambiguous")
        for repeated in (b'"input"', br'"\u0069nput"'):
            invalid = check.replace(b'"input":', b'"input":"other.jsonl",' + repeated + b':')
            m.p.stdin.write(invalid)
            m.p.stdin.flush()
            reply = json.loads(m.p.stdout.readline())
            self.assertIsNone(reply["id"])
            self.assertEqual(reply["error"]["code"], -32600)
            with self.assertRaisesRegex(ValueError, "no matching pinned report"):
                m.tool("submit", **job, program_sha256=key)
            self.assertEqual(m.tool("check", **requested), rule)
        m.close()
        restarted = MCP(self.args)
        self.addCleanup(restarted.close)
        with self.assertRaisesRegex(ValueError, "no matching pinned report"):
            restarted.tool("submit", **job, program_sha256=key)
        self.assertEqual(restarted.tool("check", script=source, args=args[::-1], pin=True), rule)
        self.assertEqual(restarted.tool("submit", **job, program_sha256=key), dict(first, created=False))
        path = self.home/"usage.mica"
        path.write_text(source)
        self.assertEqual(self.cli("submit", "review", name, "--script", path,
                                  "--arg", args[1], "--arg", args[0], "--program-sha256", key),
                         dict(first, created=False))

        self.check_pinned_windows(restarted, data)

    def check_pinned_windows(self, client, data):
        from report_session import report_session

        # Only the original window includes the refund. Both handoffs
        # preserve every row the proposed consumer needs.
        start = 1_700_000_000_000_000_000
        rows = [json.loads(line) for line in data.splitlines()]
        raw = b"".join(json.dumps(dict(r, time_ns=start if r["units"] == -2 else start+1)).encode()+b"\n"
                       for r in rows)
        sender = "jsonl.at_least(.time_ns,$start)\njsonl.select(.tool:text,.units:int,.time_ns:int)"
        receiver = 'jsonl.read("quote_wide")\njsonl.at_least(.time_ns,$start)\njsonl.sum_by(.tool,.units,1)'
        plans = []
        command = [*self.args, "run", "--scripts"]
        with report_session([*command, "--quote-wide-ints"], allow_select=True) as send, \
             report_session(command) as receive:
            for offset, winner in enumerate([dict(key="lint", sum=9), dict(key="build", sum=10)]):
                value = str(start+offset)
                args = ["start="+value]
                proposal = dict(script=receiver, args=args, from_select=dict(
                    script=sender, args=args, quote_wide_ints=True, preserve_matches=True))
                checked = client.tool("check", **proposal)
                pair = client.tool("check", **proposal, pin=True)
                for stage, key in [("from_select", "from_select"), ("consumer", "plan")]:
                    plan = pair[stage]["plan"]
                    self.assertEqual(plan, checked[key])
                    self.assertEqual(plan["at_least"]["value"], value)
                self.assertIs(pair["preserves_matches"], True)
                plans.append(pair)
                sent = send(value, raw, script=sender, args=args, select=True,
                            program_sha256=pair["from_select"]["program_sha256"])
                result = receive(value, through_binary64(sent), script=receiver, args=args,
                                 program_sha256=pair["consumer"]["program_sha256"])
                self.assertEqual(result["top"], [winner])
        if shutil.which("node"):
            self.javascript("pinned_handoff", json.dumps(plans).encode())

    def test_pinned_handoff(self):
        client = MCP(self.args)
        self.addCleanup(client.close)
        sender = "jsonl.select(.tool: text, .time_ns: int)"
        path = self.home/"send.mica"
        path.write_text(sender)
        lower = 1_700_000_000_000_000_001
        value = f"since={lower}"
        receiver = 'jsonl.read("quote_wide")\njsonl.require_row(.time_ns >= $since)\njsonl.count_by(.tool, 1)'
        options = ["--arg", value]
        previous = client.tool("check", script=receiver, args=[value], pin=True)
        pair = client.tool("check", pin=True, script=receiver, args=[value],
                           from_select=dict(script=sender, quote_wide_ints=True))
        self.assertEqual(pair, self.cli("check", "--pin", "--from-select", path, "--from-quote-wide-ints",
                                       "-e", receiver, *options))
        # Either stage can require an exact joint check. Quoting the
        # displayed plan must not repin the consumer's actual output.
        bound = previous["plan"]["require_rows"][0]["at_least"]
        self.assertEqual(bound["value"], lower)
        bound["value"] = str(lower)
        self.assertEqual(pair["consumer"], previous)
        flag = "--quote-wide-ints"
        self.assertEqual(pair["from_select"], self.cli("check", "--pin", path, flag))
        source = pair["from_select"]["program_sha256"]
        target = pair["consumer"]["program_sha256"]
        for key in (source, target):
            with self.assertRaisesRegex(ValueError, "no matching pinned report"):
                client.tool("submit", id="pair", input="ci.jsonl", program_sha256=key)

        def run(data, key, *command, success=False):
            p = sp.run([*self.args, "run", "--program-sha256", key, *command],
                       input=data, capture_output=True)
            if success:
                self.assertEqual(p.returncode, 0, p.stderr)
                return p.stdout
            self.assertEqual((p.returncode, p.stdout), (1, b""))
            self.assertIn("program SHA-256 mismatch", json.loads(p.stderr)["error"])

        raw = json.dumps(dict(tool="publish", time_ns=lower)).encode()
        run(raw, source, path)  # The sender must keep wide integers quoted.
        sent = through_binary64(run(raw, source, path, flag, success=True))
        self.assertEqual(json.loads(sent)["time_ns"], str(lower))
        # Even with an intact selection, converting the approved argument
        # through a double lets a stale row satisfy the requirement.
        prior = json.dumps(dict(tool="publish", time_ns=lower-1)).encode()
        stale = through_binary64(run(prior, source, path, flag, success=True))
        rounded = f"since={int(float(lower))}"
        unverified = sp.check_output([*self.args, "run", "-e", receiver, "--arg", rounded], input=stale)
        self.assertEqual(json.loads(unverified)["matched"], 1)
        run(stale, target, "-e", receiver, "--arg", rounded)
        result = run(sent, target, "-e", receiver, *options, success=True)
        self.assertEqual(json.loads(result)["top"], [dict(key="publish", count=1)])

    def test_integer_equality(self):
        from report_session import report_session

        def run(source, data, *opts):
            return sp.check_output([*self.args, "run", "-e", source, *opts], input=data)

        def bill(charge, refund):
            return b"".join((json.dumps(dict(cycle=c, tool=t, units=v))+"\n").encode() for c, t, v in
                            [(202611, "build", charge), (202612, "build", refund), (202611, "lint", 9)])

        first, second = bill(12, -8), bill(-8, 12)
        previous = "jsonl.at_least(.cycle, 202611)\njsonl.sum_by(.tool, .units, 1)"
        self.assertEqual(self.inline(previous, first), self.inline(previous, second))
        query = previous.replace("at_least", "equals")
        named = """rows = jsonl.read(run)
cycle = jsonl.equals(rows, .cycle, $period: int)
ranking = jsonl.sum_by(cycle, .tool, .units, 1)
return report(run, ranking)"""
        for data, leader, units in [(first, "build", 12), (second, "lint", 9)]:
            raw = self.inline(query, data)
            self.assertEqual(run(named, data, "--arg", "period=202611"), raw)
            answer = json.loads(raw)
            self.assertEqual(answer["top"], [dict(key=leader, sum=units)])
            self.assertEqual(answer["equals_int"], dict(field="cycle", value=202611))
            self.assertNotIn("equals", answer)

        selector = "jsonl.equals(.n, $n: int)\njsonl.select(.n: int)"
        text = 'jsonl.equals(.n, $n)\njsonl.select(.n: text)'

        values = [-(2**63), -1, 0, 1, 2**53-1, 2**53, 2**53+1, 2**63-1]

        def selections(n):
            args = [f"n={n}"]
            row = f'{{"n":{n}}}\n'.encode()
            label = f'{{"n":"{n}"}}\n'.encode()
            return [(selector, row, args, row), (text, label, args, label),
                    (selector.replace("$n: int", str(n)), row, [], row),
                    (selector, row, args, label if abs(n) >= 2**53 else row)]

        # Check actual selection bytes. Both host modes get their own
        # session. Each variant still binds its own arguments.
        for flags, kinds in [([], range(3)), (["--quote-wide-ints"], [3])]:
            with report_session([*self.args, *flags, "run", "--scripts"], allow_select=True) as send:
                for i, n in enumerate(values):
                    for k in kinds:
                        script, data, args, expected = selections(n)[k]
                        got = send(f"value-{i}-{k}", data, script=script, args=args, select=True)
                        self.assertEqual(got, expected, (n, k))

        def check_value(n):
            for k, (script, data, args, expected) in enumerate(selections(n)):
                opts = ["--quote-wide-ints"] if k == 3 else []
                if args:
                    opts += ["--arg", args[0]]
                self.assertEqual(run(script, data, *opts), expected, (n, k))

        # Rejected rows must still contain each referenced field with the correct type.
        valid = b'{"tool":"x","n":3}\n'

        def check_invalid(malformed):
            for rule in [selector, selector.replace("jsonl.select(.n: int)", "jsonl.count_by(.tool,1)")]:
                data = valid + malformed
                invalid = sp.run([*self.args, "run", "-e", rule, "--arg", "n=3"],
                                 input=data, capture_output=True)
                self.assertEqual((invalid.returncode, invalid.stdout), (1, b""))
                self.assertIn("row 2", json.loads(invalid.stderr)["error"])

        def check_expression(expr):
            self.cli("check", "-e", selector.replace("$n: int", expr), "--fields", ".n: int", code=1)

        # Keep a standalone wide value for each form and every rejection.
        # The serial control repeats all values through the standalone CLI.
        # Run in one of the daily workers, without a nested thread pool.
        samples = values if os.environ.get("MICA_TEST_SERIAL") == "1" else [2**53+1]
        for value in samples:
            check_value(value)
        for malformed in [b'{"tool":"x"}', b'{"tool":"x","n":"5"}', b'{"tool":"x","n":3.5}',
                          b'{"tool":"x","n":false}', b'{"tool":"x","n":4,"n":5}']:
            check_invalid(malformed)
        for expr in ["1.0", "1e3", "true", "null", "9223372036854775808",
                     "-9223372036854775809", "$n: float", "$n: int: text", "$n: text", "$n"]:
            check_expression(expr)
        for prefix in ["jsonl.at_least(.n, 2)", "jsonl.equals(.n, 4)",
                       'jsonl.equals(.n, "3")', "jsonl.require_unique(.n: text)"]:
            self.cli("check", "-e", prefix+"\n"+selector, "--arg", "n=3", code=1)
        mismatch = self.cli("check", "-e", "jsonl.equals(\n.n,\n$n: int)\njsonl.select(.n: int)",
                            "--fields", ".n: text", "--arg", "n=42", code=1)
        self.assertIn("line 2, argument 1: .n is text, used as int", mismatch["error"])

    def test_exact_build_after_forwarding(self):
        from hashlib import sha256
        from report_session import read_report, report_session

        target = 2**53
        source = "jsonl.select(.signature: text, .status: text, .build_id: int)"
        body = """rows = jsonl.read(run, "quote_wide")
seen = jsonl.require_row(rows, .build_id == $id: int, .signature == "publish")
build = jsonl.equals(seen, .build_id, $id: int)
failed = jsonl.equals(build, .status, "failed")
hits = jsonl.count_value(failed, .signature, "publish")
reply = await llm.analyze(hits)
return report(run, hits, reply)"""
        rule = body.replace('reply = await llm.analyze(hits)\n', '').replace('hits, reply)', 'hits)')
        flag = "--quote-wide-ints"
        args = [f"id={target}"]

        def through_host(number, status="passed", quote=True):
            raw = json.dumps(dict(build_id=number, status=status, signature="publish")).encode()
            selected = sp.check_output([*self.args, "run", "-e", source, *([flag] if quote else [])], input=raw)
            return through_binary64(selected)

        def query(script, data):
            return sp.check_output([*self.args, "run", "-e", script, "--arg", args[0]], input=data)

        current = through_host(target)
        later = through_host(target+1)
        lower = rule.replace(" == $id: int", " >= $id").replace("equals(seen, .build_id, $id: int)",
                                                                   "at_least(seen, .build_id, $id)")
        self.assertEqual(query(lower, current), query(lower, later))
        # No comparison can recover precision lost before the receiver.
        rounded = through_host(target+1, quote=False)
        self.assertEqual(json.loads(rounded)["build_id"], target)
        self.assertEqual(json.loads(query(rule.replace(', "quote_wide"', ''), rounded))["top"], [])

        # A forwarding host can parse just the outer message. A row count
        # alone would not detect the two build numbers collapsing to one.
        raw = (f'{{"signature":"publish","status":"passed","build_id":{target}}}\n'
               f'{{"signature":"publish","status":"failed","build_id":{target+1}}}\n').encode()
        writer = source[:-1]+', "counted")'
        reader = ('jsonl.read("counted")\njsonl.equals(.build_id,$id:int)\n'
                  'jsonl.equals(.status,"failed")\njsonl.count_value(.signature,"publish")\n'
                  'jsonl.report("quote_wide")')
        values = [f"id={target+1}"]
        path = self.home/"select.mica"
        path.write_text(writer)
        checked = self.cli("check","--from-select",path,"--preserve-matches","--pin",
                           "-e",reader,"--arg",values[0])
        send_pin = checked["from_select"]["program_sha256"]
        read_pin = checked["consumer"]["program_sha256"]
        expected = raw + b'["rows",2]\n'
        approvals = {"send":(send_pin,sha256(raw).hexdigest()), "check":(read_pin,sha256(expected).hexdigest())}
        with report_session([*self.args,"run","--scripts"],allow_select=True,approvals=approvals) as call:
            selected = call("send",raw,script=writer,program_sha256=send_pin,select=True)
            self.assertEqual(selected,expected)
            decision = call("check",selected,script=reader,args=values,program_sha256=read_pin)
            self.assertEqual(decision["matched"],1)
        item = dict(id="send",jsonl=raw.decode(),input_sha256=approvals["send"][1])
        cmd = [*self.args,"run","--session","--allow-select","--receipts","-e",writer,"--program-sha256",send_pin]
        frame = sp.check_output(cmd,input=json.dumps(item).encode()+b"\n")
        self.assertEqual(read_report(through_binary64(frame),"send",approvals["send"],select=True),expected)
        altered = through_binary64(expected)
        wrong = sp.check_output([*self.args,"run","-e",reader,"--arg",values[0]],input=altered)
        self.assertEqual(json.loads(wrong)["matched"],0)
        changed = dict(json.loads(frame),jsonl=altered.decode())
        with self.assertRaisesRegex(ValueError,"selection digest"):
            read_report(json.dumps(changed).encode()+b"\n","send",approvals["send"],select=True)
        with self.assertRaisesRegex(ValueError,"expected one report"):
            read_report(frame,"send",approvals["send"])

        client = MCP([*self.args, flag])
        self.addCleanup(client.close)
        plan = client.tool("check", script=body, args=args, pin=True)
        self.assertEqual(plan, self.cli("check", flag, "-e", body, "--arg", args[0], "--pin"))
        expected = dict(field="build_id", value=str(target))
        self.assertEqual(plan["plan"]["equals_int"], expected)
        self.assertEqual(plan["plan"]["require_rows"][0]["equals_int"], expected)
        key = plan["program_sha256"]
        jobs = []
        for name, contents in [("ok", current), ("wrong", later), ("bad", through_host(target, "failed"))]:
            filename = name + ".jsonl"
            (self.inputs/filename).write_bytes(contents)
            jobs.append(dict(id=name, input=filename, input_sha256=sha256(contents).hexdigest()))
        batch = client.tool("batch", jobs=jobs, program_sha256=key, workers=2)
        self.assertEqual((batch["created"], batch["errors"]), (2, 1))
        ok, wrong, bad = batch["items"]
        self.assertEqual((ok["state"], bad["state"]), ("done", "waiting"))
        self.assertIn("require_row 1", wrong["error"])
        self.assertIn("job not found", self.cli("show", "wrong", code=1)["error"])
        # Each file alone gives a different decision. A combined scan must
        # select the target before counting failures from other builds.
        parts = [{k: job[k] for k in ("input", "input_sha256")} for job in jobs[:2]]
        (self.inputs/"wrong.jsonl").write_bytes(through_host(target+1, "failed"))
        parts[1]["input_sha256"] = sha256((self.inputs/"wrong.jsonl").read_bytes()).hexdigest()
        result = client.tool("submit", id="two", input=parts, program_sha256=key)
        self.assertEqual(result["state"], "done")
        self.assertEqual(result["summary"]["equals_int"], expected)
        self.assertEqual(result["summary"]["rows"], 2)
        saved = self.cli(flag, "show", "bad")
        self.assertEqual(saved, client.tool("pending", details=True)["items"][0])
        self.assertEqual(saved["summary"]["equals_int"], expected)
        self.assertEqual(self.cli("show", "bad")["summary"]["equals_int"]["value"], target)
        self.assertTrue(client.tool("resolve", id="bad", request=bad["request"], answer="Review")["committed"])

    def test_mean_handoff(self):
        from hashlib import sha256

        def encode(rows):
            return b"".join(json.dumps(dict(tool=k, units=n)).encode()+b"\n" for k, n in rows)

        # Each part has a tie. The combined means differ by 1 / (1000 * 1001),
        # even though each integer is safe and binary64 division gives a tie.
        q = 2**34
        a, z = 1001*q+1, 1000*q+1
        self.assertEqual(a/1001, z/1000)
        self.assertEqual(z*1001 - a*1000, 1)
        parts = []
        for i, raw in enumerate([encode([("a", q+1), ("z", q+1)]),
                                 encode([("a", q)]*1000 + [("z", q)]*999)]):
            name = f"part-{i}.jsonl"
            (self.inputs/name).write_bytes(raw)
            parts.append(dict(input=name, input_sha256=sha256(raw).hexdigest()))
        manifest = self.home/"parts.json"
        manifest.write_text(json.dumps(parts))
        source = (ROOT/"examples/repeat-review.mica").read_text().replace(
            ".sum, 1)", ".mean, with_ties(1))").replace(".sum, $floor", ".mean, $floor")
        args = ["records=2", f"floor={q}"]
        opts = [f"--arg={arg}" for arg in args]
        host = [*self.args, "--quote-wide-ints"]
        m = MCP(host)
        self.addCleanup(m.close)
        pin = m.tool("check", script=source, fields=".tool: text, .units: int", args=args, pin=True)
        self.assertEqual(pin, self.cli("check", "--pin", "-e", source, *opts, "--quote-wide-ints"))
        self.assertEqual(pin["plan"], dict(group_by="tool", value="units", rank_by="mean",
                                            min_count=2, min_mean=q, limit=dict(with_ties=1), wait=True))
        issued = m.tool("submit", id="slow", input=parts, program_sha256=pin["program_sha256"])
        self.assertEqual(issued["state"], "waiting")
        self.assertEqual(issued["summary"]["top"], [dict(key="z", count=1000, sum=z)])
        local = ("jsonl.group_by(.tool, .units, .mean, with_ties(1))\n"
                 "jsonl.at_least(.count, $records)\njsonl.at_least(.mean, $floor)")
        self.assertEqual(self.cli("run", "--parts", manifest, "-e", local, *opts), issued["summary"])

        # Even after lossless handoff, converting the sum to Number before
        # division would incorrectly trigger a review one unit below the cutoff.
        floor = 4_000_000_000_000_000
        self.assertEqual(float(3*floor-1)/3, floor)
        for offset, state in [(-1, "done"), (0, "waiting")]:
            name = f"threshold{offset}.jsonl"
            (self.inputs/name).write_bytes(encode([("x", floor+offset), ("x", floor), ("x", floor)]))
            job = m.tool("submit", id=state, input=name, script=source,
                         args=["records=2", f"floor={floor}"])
            self.assertEqual(job["state"], state)
            want = [] if offset else [dict(key="x", count=3, sum=str(3*floor))]
            self.assertEqual(job["summary"]["top"], want)
        m.close()
        self.assertEqual(self.cli("show", "slow")["summary"], issued["summary"])
        retry = MCP(host)
        self.addCleanup(retry.close)
        self.assertEqual(retry.tool("submit", id="slow", input=parts, script=source, args=args),
                         dict(issued, created=False))
        for committed in [True, False]:
            reply = retry.tool("resolve", id="slow", request=issued["request"], answer="Reviewed z")
            self.assertEqual(reply["committed"], committed)

    def test_mean_before_truncation(self):
        def run(raw, rank, *opts):
            return sp.check_output([*self.args, "run", "-e",
                                    f"jsonl.group_by(.tool, .duration_ns, {rank})", *opts], input=raw)

        leaders = [(f"f{i:02}", 60) for i in range(20)]*2
        others = [(f"l{i:03}", 1) for i in range(250)]
        data = []
        for x, y in [(90, 89), (89, 90)]:
            rows = leaders + others + [("x", x), ("y", y)]
            data.append(b"".join(json.dumps(dict(tool=k, duration_ns=n)).encode()+b"\n" for k, n in rows))
        self.assertEqual(run(data[0], "separate, 20"), run(data[1], "separate, 20"))
        for raw, winner in zip(data, ["x", "y"]):
            result = json.loads(run(raw, ".mean, 1"))
            self.assertEqual(result["groups"], 272)
            self.assertEqual(result["top"], [dict(key=winner, count=1, sum=90)])
        full = sp.run([*self.args, "run", "-e", "jsonl.group_by(.tool, .duration_ns, .sum, all)"],
                      input=data[0], capture_output=True)
        self.assertEqual((full.returncode, full.stdout), (1, b""))
        self.assertIn(b"summary over 8 KiB", full.stderr)

    def test_preserve_review_inputs(self):
        client = MCP(self.args)
        self.addCleanup(client.close)
        sender = self.home/"sender.mica"
        # The producer may drop ties only when a strict step is guaranteed.
        src = """jsonl.above(.duration,.budget)
jsonl.select(.team:text,.duration:int,.warning:int,.budget:int)"""
        sender.write_text(src)
        downstream = """jsonl.above(.duration,.warning)
jsonl.at_least(.warning,.budget)
jsonl.count_by(.team,all)
await llm.analyze()"""
        cli = ["check", "--from-select", sender, "--pin", "-e"]
        checked = self.cli(*cli, downstream)
        upstream = dict(script=src, preserve_matches=True)
        guarded = self.cli(*cli, downstream, "--preserve-matches")
        self.assertEqual(guarded, dict(checked, preserves_matches=True))
        self.assertEqual(client.tool("check", script=downstream, from_select=upstream, pin=True),
                         guarded)
        ties = downstream.replace("above", "at_least")
        err = self.cli(*cli, ties, "--preserve-matches", code=1)["error"]
        self.assertIn("may discard downstream matches", err)
        with self.assertRaises(ValueError) as failure:
            client.tool("check", script=ties, from_select=upstream, pin=True)
        self.assertIn(err, str(failure.exception))

        # A one-unit change can admit a tie, even when a double cannot
        # distinguish the two thresholds.
        due = 2**53 + 1

        def check_floor(src, downstream):
            sender.write_text(src)
            upstream = dict(script=src, preserve_matches=True)
            for n in (due, due-1, due+1):
                arg = f"minimum={n}"
                cmd = [*cli, downstream, "--arg", arg]
                req = dict(script=downstream, args=[arg], from_select=upstream, pin=True)
                if n < due:
                    err = self.cli(*cmd, "--preserve-matches", code=1)["error"]
                    self.assertIn("may discard downstream matches", err)
                    with self.assertRaises(ValueError) as failure:
                        client.tool("check", **req)
                    self.assertIn(err, str(failure.exception))
                else:
                    guarded = self.cli(*cmd, "--preserve-matches")
                    self.assertEqual(guarded, dict(self.cli(*cmd), preserves_matches=True))
                    self.assertEqual(client.tool("check", **req), guarded)

        check_floor(src, f"""jsonl.above(.duration,.warning)
jsonl.at_least(.warning,$minimum)
jsonl.equals(.budget,{due})
jsonl.count_by(.team,all)
await llm.analyze()""")
        check_floor(f"""jsonl.at_least(.paid,{due})
jsonl.select(.vendor:text,.paid:int,.due:int,.floor:int)""",
                    """jsonl.equals(.paid,.due)
jsonl.at_least(.due,.floor)
jsonl.at_least(.floor,$minimum)
jsonl.sum_by(.vendor,.paid,all)
jsonl.report("quote_wide")""")

        # Neither private column is available to the consumer.
        check_floor(f"""jsonl.require_range(.cap,0,.ceiling)
jsonl.require_range(.ceiling,0,{due})
jsonl.above(.paid,.cap)
jsonl.select(.vendor:text,.paid:int)""",
                    """jsonl.above(.paid,$minimum)
jsonl.sum_by(.vendor,.paid,all)
jsonl.report("quote_wide")""")

        cases = [
            ("usage", "units", "tool", 1,
             "g = jsonl.group_by(rows, .tool, .units, .sum, 1, count_if(.units >= 1))\n"
             "two = jsonl.at_least(g, .count, 2)\nreview = jsonl.at_least(two, .sum, 9)",
             [], [dict(key="build", count=2, sum=10)]),
            ("files-grown", "bytes", "extension", 4096,
             "g = jsonl.sum_by(rows, .extension, .bytes, 1)\nreview = jsonl.at_least(g, .sum, 9000)",
             [dict(key="js", sum=10240)], []),
        ]
        for name, field, key, low, group, original, filtered in cases:
            src = (f"jsonl.at_least(.{field}, {low})\n"
                   f"jsonl.select(.{key}: text, .{field}: int)")
            sender.write_text(src)
            rule = ("rows = jsonl.read(run)\n" + group +
                    "\nreply = await llm.analyze(review)\nreturn report(run, review, reply)")
            cmd = ["check", "--from-select", sender, "--pin", "-e", rule]
            check = dict(script=rule, from_select=dict(script=src), pin=True)
            pair = self.cli(*cmd)
            self.assertNotIn("preserves_matches", pair)
            self.assertEqual(client.tool("check", **check), pair)
            err = self.cli(*cmd, "--preserve-matches", code=1)["error"]
            self.assertIn(f".{field} may discard downstream matches", err)
            with self.assertRaises(ValueError) as failure:
                client.tool("check", **dict(check, from_select=dict(script=src, preserve_matches=True)))
            self.assertIn(err, str(failure.exception))

            # Both unguarded stages run as approved, but the early filter
            # changes which jobs wait for review in opposite directions.
            raw = (ROOT/"examples"/(name+".jsonl")).read_bytes()
            sent = sp.check_output([*self.args, "run", sender, "--program-sha256",
                                    pair["from_select"]["program_sha256"]], input=raw)
            path = self.home/"review.mica"
            path.write_text(rule)
            for suffix, data, expected in [("original", raw, original), ("sent", sent, filtered)]:
                job = name + "-" + suffix
                (self.inputs/(job+".jsonl")).write_bytes(data)
                result = self.cli("submit", job, job+".jsonl", "--script", path,
                                  "--program-sha256", pair["consumer"]["program_sha256"])
                self.assertEqual(result["summary"]["top"], expected)
                self.assertEqual(result["state"], "waiting" if expected else "done")

    def test_preserve_bound_handoff(self):
        from hashlib import sha256

        client = MCP([*self.args, "--quote-wide-ints"])
        self.addCleanup(client.close)
        low = 2**53 + 1
        sender = "jsonl.at_least(.build, $id)\njsonl.select(.build: int, .tool: text)"
        receiver = ('jsonl.read("quote_wide")\njsonl.require_row(.build == $required: int)\n'
                    'jsonl.equals(.build, $id: int)\njsonl.count_by(.tool, 1)')
        path = self.home/"send.mica"
        path.write_text(sender)
        upstream = dict(script=sender, args=[f"id={low}"], quote_wide_ints=True, preserve_matches=True)
        cmd = ["check", "--quote-wide-ints", "--from-select", path, "--from-quote-wide-ints",
               "--from-arg", f"id={low}", "--preserve-matches", "-e", receiver]
        for i, j, message in [(low-1, low, "downstream matches"),
                              (low, low-1, "downstream jsonl.require_row #1")]:
            args = [f"id={i}", f"required={j}"]
            err = self.cli(*cmd, "--arg", args[0], "--arg", args[1], code=1)["error"]
            self.assertIn(message, err)
            with self.assertRaises(ValueError) as fail:
                client.tool("check", script=receiver, from_select=upstream, args=args, pin=True)
            self.assertIn(err, str(fail.exception))
        args = [f"id={low+1}", f"required={low}"]
        check = dict(script=receiver, from_select=upstream, args=args)
        approved = sender.replace("$id", str(low))
        target = receiver.replace("$required: int", str(low)).replace("$id: int", str(low+1))
        guard = dict(from_same_plan=approved, same_plan=target)
        for pin in [False, True]:
            pair = client.tool("check", **check, pin=pin)
            self.assertIs(pair["preserves_matches"], True)
            cli = [*cmd, "--arg", args[0], "--arg", args[1], *(["--pin"] if pin else [])]
            self.assertEqual(pair, self.cli(*cli))
            self.assertEqual(pair, self.cli(*cli, "--from-same-plan", approved, "--same-plan", target))
            self.assertEqual(pair, client.tool("check", **check, pin=pin, **guard))
            legacy = client.tool("check", **dict(check, from_select=dict(upstream, preserve_matches=False)),
                                 pin=pin)
            self.assertEqual(pair, dict(legacy, preserves_matches=True))
        # Both bounds keep every needed row. Rounding the approved floor
        # to binary64 would allow an extra build to leave the producer.
        bound = dict(from_same_plan=sender, same_plan=receiver, same_args=list(reversed(args)))
        # The two stages have different approved values for the same name.
        def proof(n):
            return "id@digest=" + sha256(str(n).encode()).hexdigest()
        verified = dict(bound, same_args=[args[1], proof(low+1)], from_same_args=[proof(low)])
        self.assertEqual(client.tool("check", **check, **verified, pin=True), pair)
        self.assertEqual(self.cli(*cli, "--from-same-plan", sender, "--from-same-arg", proof(low),
                                  "--same-plan", receiver, "--same-arg", args[1],
                                  "--same-arg", proof(low+1)), pair)
        with self.assertRaisesRegex(ValueError, "SHA-256 mismatch"):
            client.tool("check", **check, **dict(verified, from_same_args=[proof(low+1)]), pin=True)
        for floor in [low, low-1]:
            trusted = f"id={floor}"
            flags = [*cli, "--from-same-plan", sender, "--from-same-arg", trusted,
                     "--same-plan", receiver, "--same-arg", args[1], "--same-arg", args[0]]
            if floor == low:
                self.assertEqual(self.cli(*flags), pair)
                self.assertEqual(client.tool("check", **check, **bound, from_same_args=[trusted], pin=True), pair)
            else:
                self.assertIn("upstream selection: plan differs", self.cli(*flags, code=1)["error"])
                with self.assertRaisesRegex(ValueError, "upstream selection: plan differs"):
                    client.tool("check", **check, **bound, from_same_args=[trusted], pin=True)
        earlier = approved.replace(str(low), str(low-1))
        other = target.replace(".tool, 1", ".tool, 2")
        for up, down, hint in [(earlier, target, "upstream selection: plan differs.*at_least"),
                               (approved, other, "consumer: plan differs.*limit"),
                               (sender, target, "upstream selection: invalid same_plan"),
                               (approved, receiver, "consumer: invalid same_plan")]:
            error = self.cli(*cli, "--from-same-plan", up, "--same-plan", down, code=1)
            self.assertRegex(error["error"], hint)
            with self.assertRaisesRegex(ValueError, hint):
                client.tool("check", **check, from_same_plan=up, same_plan=down, pin=True)
        for partial in [dict(from_same_plan=approved), dict(guard, from_same_plan=None),
                        dict(guard, same_plan=None), dict(guard, from_same_plan="")]:
            with self.assertRaises(ValueError):
                client.tool("check", **check, **partial)
        for invalid in [1, "false", None]:
            with self.assertRaises(ValueError):
                client.tool("check", **dict(check, from_select=dict(upstream, preserve_matches=invalid)))
        no_sender = sp.run([*self.args, "check", "--preserve-matches", "-e", receiver],
                           capture_output=True)
        self.assertEqual((no_sender.returncode, no_sender.stdout), (2, b""))
        self.assertIn(b"--from-select", no_sender.stderr)
        self.assertEqual(client.tool("status")["waiting"], 0)

    def test_counted_handoff(self):
        from hashlib import sha256

        client = MCP(self.args)
        self.addCleanup(client.close)
        path = self.home/"sender.mica"
        for name, key, who, value, minimum, groups in [
            ("usage", "tool", "build", "units", 9, 0),
            ("files-grown", "extension", "js", "bytes", 9000, 1),
        ]:
            src = (f'jsonl.equals(.{key}, "{who}")\n'
                   f'jsonl.select(.{key}: text, .{value}: int, "counted")')
            path.write_text(src)
            plain = f'jsonl.sum_value(.{key}, .{value}, "{who}")\njsonl.at_least(.sum, {minimum})'
            receiver = 'jsonl.read("counted")\n' + plain
            upstream = dict(script=src, preserve_matches=True)
            pair = client.tool("check", script=receiver, from_select=upstream, pin=True)
            self.assertEqual(pair, self.cli("check", "--from-select", path, "--preserve-matches",
                                             "--pin", "-e", receiver))
            self.assertIs(pair["from_select"]["plan"]["output_counted"], True)
            self.assertIs(pair["consumer"]["plan"]["input_counted"], True)
            with self.assertRaisesRegex(ValueError, "add .*counted.* to jsonl.read"):
                client.tool("check", script=plain, from_select=upstream)
            with self.assertRaisesRegex(ValueError, "add .*counted.* to jsonl.select"):
                client.tool("check", script=receiver,
                            from_select=dict(script=src.replace(', "counted"', '')))
            raw = (ROOT/"examples"/(name+".jsonl")).read_bytes()
            data = sp.check_output([*self.args, "run", path, "--program-sha256",
                                    pair["from_select"]["program_sha256"]], input=raw)
            lines = data.splitlines(keepends=True)
            self.assertEqual(json.loads(lines[-1]), ["rows", len(lines)-1])
            cmd = [*self.args, "run", "-e", receiver, "--program-sha256",
                   pair["consumer"]["program_sha256"]]
            full = json.loads(sp.check_output(cmd, input=data))
            self.assertEqual((full["groups"], full["rows"], full["input_bytes"]),
                             (groups, len(lines)-1, len(data)))
            # The same prefix is perfectly valid plain JSONL, but losing
            # the last row changes the review decision in both examples.
            prefix = b"".join(lines[:-2])
            other = json.loads(sp.check_output([*self.args, "run", "-e", plain], input=prefix))
            self.assertEqual(other["groups"], 1-groups)
            for bad, error in [(prefix, "missing final"), (prefix+lines[-1], "row count mismatch")]:
                failed = sp.run(cmd, input=bad, capture_output=True)
                self.assertEqual((failed.returncode, failed.stdout), (1, b""))
                self.assertIn(error, json.loads(failed.stderr)["error"])
            replaced = prefix + lines[0] + lines[-1]
            self.assertNotEqual(json.loads(sp.check_output(cmd, input=replaced))["top"], full["top"])
            failed = sp.run([*cmd, "--input-sha256", sha256(data).hexdigest()],
                            input=replaced, capture_output=True)
            self.assertEqual((failed.returncode, failed.stdout), (1, b""))
            self.assertIn("input SHA-256 mismatch", json.loads(failed.stderr)["error"])

    def test_counted_parts_and_wait(self):
        from hashlib import sha256

        source = (ROOT/"examples/repeat-review.mica").read_text().replace(
            "jsonl.read(run)", 'jsonl.read(run, "counted")')
        args = ["records=2", "floor=8"]
        host = MCP(self.args)
        self.addCleanup(host.close)
        checked = host.tool("check", script=source, args=args, pin=True)
        key = checked["program_sha256"]
        parts = []
        for i, data in enumerate([b'["rows",0]\n', b'{"tool":"build","units":6}\n["rows",1]\n',
                                  b'{"tool":"build","units":2}\n["rows",1]\n']):
            name = f"part{i}.jsonl"
            (self.inputs/name).write_bytes(data)
            parts.append(dict(input=name, input_sha256=sha256(data).hexdigest()))
        empty = host.tool("submit", id="empty", input="part0.jsonl", program_sha256=key)
        self.assertEqual(empty["state"], "done")
        self.assertEqual([empty["summary"][k] for k in ("rows", "matched", "groups", "top")],
                         [0, 0, 0, []])
        required = source.replace("totals = jsonl.group_by(rows,",
                                  'seen = jsonl.require_row(rows, .tool == "build")\n'
                                  'totals = jsonl.group_by(seen,')
        with self.assertRaisesRegex(ValueError, "require_row 1"):
            host.tool("submit", id="absent", input="part0.jsonl", script=required, args=args)
        for bad in [b"", b'{"tool":"build","units":2}\n', b'["rows",1]\n']:
            (self.inputs/"bad.jsonl").write_bytes(bad)
            with self.assertRaisesRegex(ValueError, "input part 3"):
                host.tool("submit", id="review", input=[*parts[:2], dict(input="bad.jsonl")],
                          program_sha256=key)
            self.assertIn("job not found", self.cli("show", "review", code=1)["error"])
        digest = sha256(json.dumps(parts, separators=(",", ":")).encode()).hexdigest()
        job = dict(id="review", input=parts, input_sha256=digest)
        result = host.tool("submit", **job, program_sha256=key)
        self.assertEqual(result["state"], "waiting")
        self.assertEqual(result["summary"]["top"], [dict(key="build", count=2, sum=8)])
        self.assertIs(result["summary"]["input_counted"], True)
        host.close()
        again = MCP(self.args)
        self.addCleanup(again.close)
        self.assertEqual(again.tool("submit", **job, script=source, args=args), dict(result, created=False))
        self.assertEqual(again.tool("pending", details=True)["items"], [self.cli("show", "review")])
        for expected in [True, False]:
            reply = again.tool("resolve", id="review", request=result["request"], answer="Reviewed")
            self.assertEqual(reply["committed"], expected)

    def test_required_ranges(self):
        # A valid selected prefix gives the host no warning about the CSS row.
        raw = b'{"extension":"js","bytes":1}\n{"extension":"css","bytes":-1}\n'
        select = 'jsonl.equals(.extension, "js")\njsonl.select(.extension: text, "counted")'
        out = sp.check_output([*self.args, "run", "-e", select], input=raw)
        self.assertEqual(out, b'{"extension":"js"}\n["rows",1]\n')
        checked = "jsonl.require_range(.bytes, 0, 4294967295)\n" + select
        for tail in [b'"bytes":-1', b'"bytes":4294967296', b'"bytes":1,"bytes":1',
                     b'"bytes":1.5', b'"bytes":"0"', b'"other":1']:
            result = sp.run([*self.args, "run", "-e", checked], capture_output=True,
                            input=raw.replace(b'"bytes":-1', tail))
            self.assertEqual((result.returncode, result.stdout), (1, b""))
            self.assertIn("row 2", json.loads(result.stderr)["error"])
        empty = b'["rows",0]\n'
        self.assertEqual(sp.check_output([*self.args, "run", "-e",
                                          'jsonl.read("counted")\n'+checked], input=empty), empty)
        # Each contribution fits the destination, their sum does not.
        for field, values, high in [("duration_ms", [2**31, 2**31], 2**32-1),
                                    ("bytes", [2**53-1, 2], 2**53-1)]:
            data = b"".join((json.dumps({"k":"a", field:n})+"\n").encode() for n in values)
            base = f'jsonl.require_range(.{field}, 0, {high})\njsonl.sum_by(.k, .{field}, 1)'
            args = [*self.args, "run", "--top-only", "-e"]
            ordinary = sp.check_output([*args, base], input=data)
            self.assertEqual(json.loads(ordinary)[0]["sum"], sum(values))
            guarded = base + f"\njsonl.require_range(.sum, 0, {high})"
            result = sp.run([*args, guarded], capture_output=True, input=data)
            self.assertEqual((result.returncode, result.stdout), (1, b""))
            self.assertIn(".sum outside required range", json.loads(result.stderr)["error"])

    def test_required_ranges_before_wait(self):
        source = """rows = jsonl.read(run)
checked = jsonl.require_range(rows, .duration_ms, 0, $max)
failed = jsonl.equals(checked, .status, "failed")
totals = jsonl.sum_by(failed, .signature, .duration_ms, 1)
bounded = jsonl.require_range(totals, .sum, 0, $total)
review = jsonl.at_least(bounded, .sum, 1)
reply = await llm.analyze(review)
return report(run, review, reply)"""
        client = MCP(self.args)
        self.addCleanup(client.close)
        high = 2**32-1
        args = [f"max={high}", f"total={high}"]
        plan = client.tool("check", script=source, args=args, pin=True)
        self.assertEqual(plan, self.cli("check", "--pin", "-e", source,
                                        "--arg", args[0], "--arg", args[1]))
        bounds = dict(min=0, max=high)
        self.assertEqual(plan["plan"]["require_ranges"], [dict(bounds, field="duration_ms")])
        self.assertEqual(plan["plan"]["require_sum"], bounds)
        key = plan["program_sha256"]

        def part(name, duration, status="failed"):
            event = dict(signature="test", status=status, duration_ms=duration)
            (self.inputs/name).write_text(json.dumps(event)+"\n")
            return dict(input=name)

        first = part("a.jsonl", high)
        for last, message in [(part("b.jsonl", high+1, "passed"), ".duration_ms outside"),
                              (part("c.jsonl", 1), "group .sum outside")]:
            with self.assertRaisesRegex(ValueError, message):
                client.tool("submit", id="review", input=[first, last], program_sha256=key)
            self.assertIn("job not found", self.cli("show", "review", code=1)["error"])
        parts = [first, part("d.jsonl", 0)]
        job = client.tool("submit", id="review", input=parts, program_sha256=key)
        self.assertEqual(job["state"], "waiting")
        self.assertEqual(job["summary"]["top"], [dict(key="test", sum=high)])
        for name in ("require_ranges", "require_sum"):
            self.assertEqual(job["summary"][name], plan["plan"][name])
        client.close()
        again = MCP(self.args)
        self.addCleanup(again.close)
        replay = again.tool("submit", id="review", input=parts, script=source, args=args)
        self.assertEqual(replay, dict(job, created=False))
        altered = again.tool("check", script=source, args=[args[0], "total=0"], pin=True)
        self.assertNotEqual(altered["program_sha256"], key)
        for expected in [True, False]:
            result = again.tool("resolve", id="review", request=job["request"], answer="reviewed")
            self.assertEqual(result["committed"], expected)

        # A deadline equal to the legal maximum makes a strict overrun
        # impossible. It must not clear a review by returning an empty list.
        usage = ROOT/"examples/usage.jsonl"
        shutil.copyfile(usage, self.inputs/usage.name)
        slow = """jsonl.require_range(.duration_ms,0,$max)
jsonl.group_by(.tool,indicator(.duration_ms > $ms),.mean,1)
jsonl.above(.mean,0)
await llm.analyze()"""
        valid = dict(script=slow, args=["max=130", "ms=129"])
        invalid = dict(script=slow, args=["max=130", "ms=130"])
        pin = again.tool("check", **valid, pin=True)
        task = dict(id="overrun", input=usage.name)
        with self.assertRaisesRegex(ValueError,"require_range and indicator"):
            again.tool("check", **invalid, pin=True)
        with self.assertRaisesRegex(ValueError,"no matching pinned report"):
            again.tool("submit", **task, program_sha256=pin["program_sha256"])
        with self.assertRaisesRegex(ValueError,"require_range and indicator"):
            again.tool("submit", **task, **invalid)
        self.assertIn("job not found", self.cli("show", task["id"], code=1)["error"])
        review = again.tool("submit", **task, **valid)
        self.assertEqual(review["state"], "waiting")
        self.assertEqual(review["summary"]["top"], [dict(key="build", count=3, sum=1)])

    def test_complete_interval_before_wait(self):
        q = 2**53
        data = [dict(json.loads(line), offset=q+i)
                for i,line in enumerate((ROOT/"examples/usage.jsonl").read_bytes().splitlines())]
        def write(name, indexes):
            (self.inputs/name).write_text("".join(json.dumps(data[i])+"\n" for i in indexes))
            return dict(input=name)
        first = write("first.jsonl", [2,0,1])
        tail = write("tail.jsonl", [5,6,7])
        parts = self.home/"parts.json"
        source = """r = jsonl.read(run)
c = jsonl.require_range(r,.offset,$lo,$hi,"complete")
g = jsonl.sum_by(c,.tool,.units,all)
over = jsonl.at_least(g,.sum,9)
reply = await llm.analyze(over)
return report(run,over,reply,"quote_wide")"""
        guard = f'jsonl.require_range(.offset,{q},{q+7},"complete")\n'
        rule = 'jsonl.sum_by(.tool,.units,all)\njsonl.at_least(.sum,9)'
        m = MCP(self.args)
        self.addCleanup(m.close)
        args = [f"lo={q}",f"hi={q+7}"]
        regular = m.tool("check",script=source.replace(',"complete"',''),args=args,pin=True)
        pin = m.tool("check", script=source, args=args, pin=True)
        self.assertEqual(pin,self.cli("check","--pin","-e",source,"--arg",args[0],"--arg",args[1]))
        self.assertNotEqual(pin["program_sha256"],regular["program_sha256"])
        self.assertNotIn("complete",regular["plan"]["require_ranges"][0])
        for indexes, error in [([2,3],"duplicate .offset"), ([3],"incomplete .offset"), ([4,3],None)]:
            files = [first,write("middle.jsonl",indexes),tail]
            parts.write_text(json.dumps(files))
            cmd = ["run","--top-only","--parts",parts,"-e"]
            if error:
                # Lose the refund. The repeated +4 even preserves the row count.
                unguarded = self.cli(*cmd,rule)
                self.assertEqual(unguarded[0],dict(key="build",sum=14 if len(indexes)==2 else 10))
                for last in [rule, "jsonl.select(.tool:text)"]:
                    p = sp.run([*self.args,"run","--parts",parts,"-e",guard+last], capture_output=True)
                    self.assertEqual((p.returncode,p.stdout),(1,b""))
                    self.assertIn(error,json.loads(p.stderr)["error"])
                with self.assertRaisesRegex(ValueError,error):
                    m.tool("submit", id="usage", input=files, program_sha256=pin["program_sha256"])
                self.assertIn("job not found",self.cli("show","usage",code=1)["error"])
            else:
                job = m.tool("submit",id="usage",input=files,program_sha256=pin["program_sha256"])
                self.assertEqual(job["state"],"waiting")
                self.assertEqual(job["summary"]["top"],[dict(key="lint",sum=9)])
                self.assertEqual(job["summary"]["top"],self.cli(*cmd,guard+rule))
                self.assertEqual(job["summary"]["require_ranges"],pin["plan"]["require_ranges"])

    def test_per_group_budget_handoff(self):
        from hashlib import sha256
        q = 2**53
        # None of the higher totals needs review. The two inventories differ
        # by one byte behind the same top 20, and neither full list fits.
        larger = [dict(extension=f"other-{i:03}", bytes=q+i+2, budget=q+i+2)
                  for i in range(210)]
        def inventory(extra):
            rows = larger + [dict(extension="map", bytes=q//2+i, budget=q) for i in (0, extra)]
            return b"".join((json.dumps(row)+"\n").encode() for row in rows)
        raw = [inventory(0), inventory(1)]
        prefix = [*self.args, "run", "-e", "jsonl.sum_by(.extension,.bytes,20)"]
        self.assertEqual(sp.check_output(prefix, input=raw[0]), sp.check_output(prefix, input=raw[1]))
        for data in raw:
            over = sp.run([*prefix[:-1], prefix[-1].replace("20)", "all)")],
                          input=data, capture_output=True)
            self.assertEqual((over.returncode, over.stdout), (1, b""))
            self.assertIn(b"8 KiB", over.stderr)

        source = 'jsonl.select(.extension:text,.bytes:int,.budget:int,"quote_wide","counted")'
        rule = """r = jsonl.read(run, "quote_wide", "counted")
g = jsonl.sum_by(r, .extension, .bytes, 1)
over = jsonl.above(g, .sum, per_group(.budget))
reply = await llm.analyze(over)
return report(run, over, reply, "quote_wide")"""
        m = MCP(self.args)
        self.addCleanup(m.close)
        upstream = dict(script=source, preserve_matches=True)
        pair = m.tool("check", from_select=upstream, script=rule, pin=True)
        pin = pair["consumer"]
        self.assertEqual(pin, self.cli("check", "-e", rule, "--pin"))
        self.assertEqual(pin["plan"]["per_group"], [dict(measure="sum", bound=dict(above="budget"))])
        wrong = source.replace(".budget:int", ".budget:text")
        with self.assertRaisesRegex(ValueError, "budget is text, used as int"):
            m.tool("check", from_select=dict(script=wrong), script=rule)
        jobs = []
        for name, data in zip(["equal","over"], raw, strict=True):
            selected = sp.check_output([*self.args, "run", "-e", source, "--program-sha256",
                                        pair["from_select"]["program_sha256"]], input=data)
            # Ordinary JSON relays preserve both the input amounts and the budgets.
            delivered = through_binary64(selected)
            self.assertEqual(delivered, selected)
            (self.inputs/(name+".jsonl")).write_bytes(delivered)
            jobs.append(dict(id=name, input=name+".jsonl", input_sha256=sha256(delivered).hexdigest()))
        approved = m.tool("check", script=rule, pin=True, requests=jobs)
        self.assertEqual(approved, dict(pin, requests=approved["requests"]))
        for job, receipt, state in zip(jobs, approved["requests"], ["done","waiting"], strict=True):
            result = m.tool("submit", **job, request=receipt["request"], program_sha256=pin["program_sha256"])
            self.assertEqual(result["state"], state)
            self.assertEqual(result["summary"]["matched"], len(larger)+2)
            self.assertEqual(result["summary"]["groups"], int(state == "waiting"))
        m.close()
        reader = MCP(self.args)
        self.addCleanup(reader.close)
        job, receipt = jobs[1], approved["requests"][1]
        saved, = reader.tool("pending", details=True)["items"]
        self.assertEqual(saved, reader.tool("show", **receipt))
        self.assertEqual(saved, self.cli("show", "over"))
        self.assertEqual(saved["summary"]["top"], [dict(key="map", sum=str(q+1), thresholds=dict(sum=str(q)))])
        self.assertEqual(saved["summary"]["per_group"], pin["plan"]["per_group"])
        self.assertEqual(reader.tool("submit", **job, script=rule), dict(saved, created=False))
        for value in [str(q+1), q]:
            lines = (self.inputs/job["input"]).read_bytes().splitlines()
            lines[-2] = json.dumps(dict(json.loads(lines[-2]), budget=value)).encode()
            (self.inputs/"conflict.jsonl").write_bytes(b"\n".join(lines)+b"\n")
            with self.assertRaisesRegex(ValueError, "changed within a group" if value != q else "requires quotes"):
                reader.tool("submit", id="conflict", input="conflict.jsonl", script=rule)
        self.assertEqual(reader.tool("status")["waiting"], 1)
        for committed in [True, False]:
            result = reader.tool("resolve", **receipt, answer="check map")
            self.assertIs(result["committed"], committed)

    def test_excess_cutoff_handoff(self):
        from hashlib import sha256
        from fractions import Fraction

        script = """r = jsonl.read(run)
pairs = jsonl.require_pairs(r, .case_id: int)
now = jsonl.equals(pairs, .week, 2)
g = jsonl.group_by(now, .stage, indicator(.ms >= 50), growth_rate(.mean), 1)
higher = jsonl.above(g, .mean, same_metric(.week == 1))
changed = jsonl.above(higher, .excess, ratio($points, $scale))
review = jsonl.at_least(changed, .growth_rate, ratio(10, $scale))
reply = await llm.analyze(review)
return report(run, review, reply)"""
        jobs = []
        for name, slow in [("equal", 11), ("above", 12)]:
            data = b"".join((json.dumps(dict(week=week, stage="test", case_id=i, ms=90 if i < n else 40))
                             + "\n").encode() for week, n in [(1, 10), (2, slow)] for i in range(20))
            path = self.inputs / (name + ".jsonl")
            path.write_bytes(data)
            jobs.append(dict(id=name, input=path.name, input_sha256=sha256(data).hexdigest()))
        self.assertEqual(Fraction(11, 20) - Fraction(10, 20), Fraction(5, 100))
        self.assertGreater(11/20 - 10/20, 5/100)
        m = MCP(self.args)
        self.addCleanup(m.close)
        args = ["points=5", "scale=100"]
        with self.assertRaisesRegex(ValueError, "between 0 and 1"):
            m.tool("check", script=script, args=["points=101", args[1]])
        inclusive = script.replace("above(higher, .excess", "at_least(higher, .excess")
        stale = m.tool("check", script=inclusive, args=args, pin=True, requests=jobs)
        pin = m.tool("check", script=script, args=args, pin=True, requests=jobs)
        key = pin["program_sha256"]
        self.assertNotEqual(key, stale["program_sha256"])
        self.assertEqual(key, self.cli("check", "--pin", "-e", script, "--arg", args[0],
                                       "--arg", args[1])["program_sha256"])
        bound = dict(above=dict(numerator=5, denominator=100))
        self.assertEqual(pin["plan"]["min_excess"], bound)
        self.assertEqual(pin["plan"]["min_growth_rate"], dict(numerator=10, denominator=100))
        with self.assertRaisesRegex(ValueError, "request does not match"):
            m.tool("submit", **jobs[0], request=stale["requests"][0]["request"], program_sha256=key)
        self.assertIn("job not found", self.cli("show", "equal", code=1)["error"])
        for job, receipt, state in zip(jobs, pin["requests"], ["done", "waiting"], strict=True):
            result = m.tool("submit", **job, request=receipt["request"], program_sha256=key)
            self.assertEqual(result["state"], state)
            self.assertEqual(result["summary"]["min_excess"], bound)
            self.assertEqual(result["summary"]["groups"], int(state == "waiting"))
        m.close()
        reader = MCP(self.args)
        self.addCleanup(reader.close)
        saved, = reader.tool("pending", details=True)["items"]
        self.assertEqual(saved, self.cli("show", "above"))
        self.assertEqual(saved["summary"]["min_excess"], bound)
        self.assertEqual(saved["summary"]["top"],
                         [dict(key="test", count=20, sum=12, thresholds=dict(mean=dict(numerator=10, denominator=20)))])
        for expected in (True, False):
            reply = reader.tool("resolve", **pin["requests"][1], answer="review slow cases")
            self.assertEqual(reply["committed"], expected)

    def test_overall_change_handoff(self):
        from hashlib import sha256

        # Every individual group sum fits i64. The pooled totals do not.
        # Rounding those totals in a binary64 host hides the entire change.
        base = 2**62 - 3

        def part(name, period, keys):
            raw = b"".join((json.dumps(dict(period=period, pool=k, ms=base + (k == "b")))+"\n").encode()
                           for k in keys)
            path = self.inputs / (name+".jsonl")
            path.write_bytes(raw)
            return dict(input=path.name, input_sha256=sha256(raw).hexdigest())

        old = part("old","old","aab")
        first, last = part("first","new","ab"), part("last","new","b")
        flat = part("flat","new","aab")
        host = MCP(self.args)
        self.addCleanup(host.close)
        script = """jsonl.equals(.period,"new")
jsonl.group_by(.pool,.ms,changes(.mean,same_metric(.period == "old"),"overall"),1)
await llm.analyze()"""
        jobs = [dict(id="flat",input=[old,flat]),dict(id="mix",input=[old,first,last])]

        def check(code):
            return host.tool("check", script=code, pin=True, requests=jobs)

        legacy = check(script.replace(',"overall"', ''))
        pin = check(script)
        self.assertEqual(pin["plan"]["rank_by"], {"changes_with_overall":"mean"})
        self.assertNotEqual(pin["program_sha256"], legacy["program_sha256"])
        with self.assertRaisesRegex(ValueError, "request does not match"):
            host.tool("submit", **jobs[1], request=legacy["requests"][1]["request"],
                      program_sha256=pin["program_sha256"])
        for job, receipt, state in zip(jobs, pin["requests"], ["done","waiting"], strict=True):
            saved = host.tool("submit", **job, request=receipt["request"], program_sha256=pin["program_sha256"])
            self.assertEqual(saved["state"],state)
            self.assertEqual(saved["summary"]["groups"],0)
            self.assertEqual(saved["summary"]["top"],dict(increases=[],decreases=[]))
        self.assertEqual(float(3*base+1),float(3*base+2))
        expected = dict(groups=2, current=dict(numerator=str(3*base+2),denominator=3),
                        reference=dict(numerator=str(3*base+1),denominator=3), delta=dict(numerator=3,denominator=9))
        self.assertEqual(saved["summary"]["overall"], expected)
        self.assertEqual(json.loads(through_binary64(json.dumps(expected).encode())),expected)

        # The same decision must survive a merge of checked partials and a saved baseline.
        writer = 'jsonl.group_by(.pool,.ms,.mean,all)\njsonl.report("quote_wide")'
        baseline = host.tool("submit",id="baseline",script=writer,**old)
        arg = f'base@report=baseline:{baseline["request"]}'
        reader = """jsonl.read("quote_wide","counted")
jsonl.group_by(.key,totals(.sum,.count),changes(.mean,same_metric($base),"overall"),1)
await llm.analyze()"""
        tasks = [dict(id="first",**first),dict(id="last",**last)]
        pair = host.tool("check",script=reader,args=[arg],pin=True,
                         from_partials=dict(script=writer,requests=tasks,merge=dict(id="merged")))
        up, down = pair["from_partials"], pair["consumer"]
        for task, receipt in zip(tasks, up["requests"], strict=True):
            host.tool("submit",**task,request=receipt["request"],program_sha256=up["program_sha256"])
        merged, = down["requests"]
        result = host.tool("submit",**merged,input=dict(partials="checked"),program_sha256=down["program_sha256"])
        self.assertEqual(result["state"],"waiting")
        self.assertEqual(result["summary"]["overall"],expected)
        host.close()
        again = MCP(self.args)
        self.addCleanup(again.close)
        pending = {r["id"]:r for r in again.tool("pending",details=True)["items"]}
        self.assertEqual(set(pending),{"mix","merged"})
        for receipt in [pin["requests"][1],merged]:
            key = receipt["id"]
            self.assertEqual(pending[key],self.cli("show",key))
            self.assertEqual(pending[key]["summary"]["overall"],expected)
            self.assertTrue(again.tool("resolve",**receipt,answer="check traffic mix")["committed"])

    def test_union_change_handoff(self):
        from hashlib import sha256

        # A refunded account disappears. A different account nets to zero.
        # Neither observation can be inferred from a nonzero change list.
        first = 2**53
        def records(old, new):
            return b"".join((json.dumps(dict(p=p, account=k, units=n))+"\n").encode()
                            for p, entries in [(1, old), (2, new)] for k, n in entries)

        same = [(first, 4), (first, -4)]
        moved = [(first+1, 0)]
        old = [(first, -(2**63)), (first+1, 0)]
        data = records(old, moved)
        code = """jsonl.equals(.p,2)
jsonl.group_by(.account:int,.units,changes(.sum,same_metric(.p == 1),"union"),1)"""
        full = json.loads(sp.check_output([*self.args,"run","-e",code],input=data))
        self.assertEqual(full["overall"]["by_presence"]["prior_only"],dict(groups=1,delta=str(2**63)))
        self.assertEqual(full["top"]["increases"][0]["key"],str(first))
        self.assertEqual(full,json.loads(through_binary64(json.dumps(full).encode())))
        jobs = []
        for name, raw in [("unchanged",records(same,same)),("moved",records(same,moved)),("refund",data)]:
            path = self.inputs / (name+".jsonl")
            path.write_bytes(raw)
            jobs.append(dict(id=name, input=path.name, input_sha256=sha256(raw).hexdigest()))
        host = MCP(self.args)
        self.addCleanup(host.close)
        script = code+"\nawait llm.analyze()"
        strict = host.tool("check",script=script.replace('"union"','"overall"'),pin=True,requests=jobs)
        pin = host.tool("check",script=script,pin=True,requests=jobs)
        self.assertEqual(pin["plan"]["rank_by"],dict(changes_over_union="sum"))
        self.assertNotEqual(pin["program_sha256"],strict["program_sha256"])
        with self.assertRaisesRegex(ValueError, "request does not match"):
            host.tool("submit",**jobs[1],request=strict["requests"][1]["request"],program_sha256=pin["program_sha256"])
        for job, receipt, state in zip(jobs,pin["requests"],["done","waiting","waiting"],strict=True):
            saved = host.tool("submit",**job,request=receipt["request"],program_sha256=pin["program_sha256"])
            self.assertEqual(saved["state"],state)
            if job["id"] != "refund":
                self.assertEqual(saved["summary"]["top"],dict(increases=[],decreases=[]))
        host.close()
        reader = MCP(self.args)
        self.addCleanup(reader.close)
        pending = {r["id"]:r for r in reader.tool("pending",details=True)["items"]}
        self.assertEqual(set(pending),{"moved","refund"})
        self.assertEqual(pending["moved"]["summary"]["overall"]["by_presence"],
                         dict(both=dict(groups=0,delta=0),current_only=dict(groups=1,delta=0),
                              prior_only=dict(groups=1,delta=0)))
        self.assertEqual(pending["refund"]["summary"],full)
        for receipt in pin["requests"][1:]:
            self.assertEqual(pending[receipt["id"]],self.cli("show",receipt["id"]))
            self.assertTrue(reader.tool("resolve",**receipt,answer="review accounts")["committed"])

    def test_changes_handoff(self):
        from hashlib import sha256

        q = 2**52
        def body(rows):
            return b"".join((json.dumps(dict(seq=i, period=p, tool=k, units=v))+"\n").encode()
                            for i, (k, x, y) in enumerate(rows, 1) for p, v in [("old", x), ("new", y)])

        records = [("build", -q, q+1), ("test", -q, q), ("review", 9, 4), ("same", 10, 10)]
        data = body(records)
        rule = """jsonl.require_pairs(.seq:int)
jsonl.equals(.period,"new")
jsonl.group_by(.tool,.units,changes(.sum, same_metric(.period == $base)),2)"""
        args = ["base=old"]
        direct = [*self.args, "run", "-e", rule, "--arg", args[0]]
        report = json.loads(through_binary64(sp.check_output(direct, input=data)))
        top = report["top"]
        self.assertEqual(top, json.loads(sp.check_output([*direct, "--top-only"], input=data)))
        self.assertEqual((report["groups"], report["matched"], report["prior_matched"]), (3, 4, 4))
        self.assertEqual(report["change_counts"], dict(increases=2, decreases=1))
        self.assertEqual(report["limit"], 2)
        # Both operands survive a binary64 hop. Subtracting in the host still loses one.
        up = top["increases"]
        self.assertEqual([r["key"] for r in up], ["build", "test"])
        self.assertEqual([float(r["sum"])-float(r["thresholds"]["sum"]) for r in up], [2*q, 2*q])
        self.assertEqual([r["delta"] for r in up], [str(2*q+1), str(2*q)])
        self.assertEqual(top["decreases"], [dict(key="review", count=1, sum=4, thresholds=dict(sum=9), delta=-5)])
        for invalid in [data.rsplit(b"\n", 2)[0], data.replace(b'"same"', b'"edited"', 1)]:
            rejected = sp.run(direct, input=invalid, capture_output=True)
            self.assertEqual((rejected.returncode, rejected.stdout), (1, b""))

        m = MCP(self.args)
        self.addCleanup(m.close)
        script = rule+"\nawait llm.analyze()"
        jobs = []
        for name, raw in [("static", body([("same", 2, 2)])), ("compare", data)]:
            path = self.inputs / (name+".jsonl")
            path.write_bytes(raw)
            jobs.append(dict(id=name, input=path.name, input_sha256=sha256(raw).hexdigest()))
        old = m.tool("check", script=script.replace("changes(.sum", "changes(.mean"), args=args, pin=True,
                     requests=jobs)
        # Pairing by the amount itself rules out any reported change.
        for fixed, bindings in [
            (script.replace(".seq:int", ".seq:int,.units:int"), args),
            (script.replace(".seq:int", ".seq:int,.rate:int")
                   .replace("jsonl.equals", "jsonl.equals(.units,.rate)\njsonl.equals"), args),
            ("jsonl.require_range(.units,2,$cap)\n"+script, [*args, "cap=2"]),
        ]:
            error = self.cli("check", "--pin", "-e", fixed,
                             *(v for arg in bindings for v in ["--arg", arg]), code=1)
            self.assertIn(".sum cannot differ", error["error"])
            with self.assertRaisesRegex(ValueError, r"\.sum cannot differ"):
                m.tool("check", script=fixed, args=bindings, pin=True, requests=jobs)
        pin = m.tool("check", script=script, args=args, pin=True, requests=jobs)
        self.assertEqual(pin["plan"]["rank_by"], {"changes": "sum"})
        self.assertEqual(pin["plan"]["per_group"], [dict(bound=dict(different="period"),
                                                        measure="sum", prior=dict(text="old"))])
        key = pin["program_sha256"]
        self.assertNotEqual(key, old["program_sha256"])
        with self.assertRaisesRegex(ValueError, "request does not match"):
            m.tool("submit", **jobs[1], request=old["requests"][1]["request"], program_sha256=key)
        for job, receipt, state in zip(jobs, pin["requests"], ["done", "waiting"], strict=True):
            saved = m.tool("submit", **job, request=receipt["request"], program_sha256=key)
            self.assertEqual(saved["state"], state)
            self.assertEqual(saved["summary"]["top"], top if state == "waiting" else dict(increases=[], decreases=[]))
        m.close()
        reader = MCP(self.args)
        self.addCleanup(reader.close)
        pending, = reader.tool("pending", details=True)["items"]
        self.assertEqual(pending, self.cli("show", "compare"))
        self.assertEqual(pending["summary"]["top"], top)
        self.assertEqual(pending["summary"]["change_counts"], report["change_counts"])
        for first in (True, False):
            reply = reader.tool("resolve", **pin["requests"][1], answer="review build")
            self.assertEqual(reply["committed"], first)

    def test_paired_identity_handoff(self):
        from hashlib import sha256

        host = MCP(self.args)
        self.addCleanup(host.close)
        source = 'jsonl.select(.cycle:text,.stage:text,.case_id:int,.ms:int,"quote_wide","counted")'
        rule = """r = jsonl.read(run, "quote_wide", "counted")
paired = jsonl.require_pairs(r, .case_id:int)
c = jsonl.equals(paired, .cycle, "dec")
g = jsonl.group_by(c, .stage, .ms, excess(.mean), 1)
review = jsonl.above(g, .mean, same_metric(.cycle == "nov"))
reply = await llm.analyze(review)
return report(run, review, reply)"""
        upstream = dict(script=source, preserve_matches=True)
        pair = host.tool("check", script=rule, pin=True, from_select=upstream)
        pin = host.tool("check", script=rule, pin=True)
        self.assertEqual(pin, pair["consumer"])
        key = pin["program_sha256"]
        self.assertEqual(pin["plan"]["require_pairs"], [dict(field="case_id", kind="int")])
        plain = rule.replace("paired = jsonl.require_pairs(r, .case_id:int)\n", "").replace("equals(paired,", "equals(r,")
        self.assertNotEqual(key, self.cli("check", "--pin", "-e", plain)["program_sha256"])

        def make(name, cycle, ids, times):
            data = b"".join((json.dumps(dict(cycle=cycle, stage=stage, case_id=i, ms=ms)) + "\n").encode()
                            for stage, i, ms in zip(["compile", "verify"], ids, times, strict=True))
            raw = sp.check_output([*self.args, "run", "-e", source, "--program-sha256",
                                   pair["from_select"]["program_sha256"]], input=data)
            wire = through_binary64(raw)
            (self.inputs / name).write_bytes(wire)
            return dict(input=name, input_sha256=sha256(wire).hexdigest())

        ids = [2**53, 2**53+1]
        self.assertEqual(float(ids[0]), float(ids[1]))
        old = make("nov.jsonl", "nov", ids, [10, 40])
        now = make("dec.jsonl", "dec", ids, [40, 44])
        swapped = make("moved.jsonl", "dec", ids[::-1], [40, 44])
        changed = make("new.jsonl", "dec", [ids[0], ids[1]+1], [40, 44])
        repeated = make("repeat.jsonl", "nov", ids, [15, 41])
        for part, why in [(swapped, "identity changed groups at rows 2 and 3"),
                          (changed, "no current match for row 2"),
                          (repeated, "duplicate identity in one period at rows 1 and 3")]:
            with self.assertRaisesRegex(ValueError, why):
                host.tool("submit", id="review", input=[old, part], program_sha256=key)
            self.assertIn("job not found", self.cli("show", "review", code=1)["error"])
        self.assertEqual(host.tool("status")["waiting"], 0)
        job = dict(id="review", input=[now, old])
        receipt, = host.tool("check", script=rule, pin=True, requests=[job])["requests"]
        result = host.tool("submit", **job, request=receipt["request"], program_sha256=key)
        self.assertEqual(result["state"], "waiting")
        host.close()
        saved = self.cli("show", "review", "--request", receipt["request"])
        self.assertEqual(saved["summary"], result["summary"])
        self.assertEqual(saved["summary"]["require_pairs"], pin["plan"]["require_pairs"])
        self.assertEqual(saved["summary"]["top"][0]["key"], "compile")
        self.assertNotIn(str(ids[0]), json.dumps(saved["summary"]))
        self.assertNotIn(str(ids[1]), json.dumps(saved["summary"]))

    def test_input_pairs_before_filter_handoff(self):
        from hashlib import sha256

        base = 2**53
        host = MCP(self.args)
        self.addCleanup(host.close)
        sender = 'jsonl.select(.build:int,.path:text,.extension:text,.bytes:int,"quote_wide","counted")'
        code = """r = jsonl.read(run, "quote_wide", "counted")
p = jsonl.require_pairs(r, .path:text, "before_filter")
t = jsonl.at_least(p, .bytes, 8192)
j = jsonl.equals(t, .extension, "js")
c = jsonl.equals(j, .build, $now:int)
g = jsonl.group_by(c, .extension, .bytes, changes(.sum,same_metric(.build == $old:int),"union"),1)
answer = await llm.analyze(g)
return report(run, g, answer)"""
        args = [f"old={base}", f"now={base+1}"]
        upstream = dict(script=sender, preserve_matches=True)
        checked = host.tool("check",script=code,args=args,from_select=upstream,pin=True)
        early = dict(script='jsonl.at_least(.bytes,8192)'+"\n"+sender, preserve_matches=True)
        with self.assertRaisesRegex(ValueError, "may discard jsonl.require_pairs"):
            host.tool("check",script=code,args=args,from_select=early,pin=True)

        def part(name, file, period, drop_last=False):
            lines = (ROOT/"examples"/file).read_bytes().splitlines()
            if drop_last:
                lines.pop()  # theme.css is outside both the size and extension filters.
            src = b"".join((json.dumps(dict(json.loads(line),build=period))+"\n").encode() for line in lines)
            raw = sp.check_output([*self.args,"run","-e",sender,"--program-sha256",
                                   checked["from_select"]["program_sha256"]],input=src)
            wire = through_binary64(raw)
            path = self.inputs / (name+".jsonl")
            path.write_bytes(wire)
            return dict(input=path.name,input_sha256=sha256(wire).hexdigest())

        old = part("old","files.jsonl",base)
        small = part("small","files.jsonl",base+1)
        grown = part("grown","files-grown.jsonl",base+1)
        missing = part("missing","files-grown.jsonl",base+1,True)
        jobs = [dict(id="empty",input=[old,small]),dict(id="entered",input=[grown,old])]
        # The session retains only the last pinned report.
        legacy = host.tool("check",script=code.replace(', "before_filter"',''),args=args,pin=True)
        pin = host.tool("check",script=code,args=args,requests=jobs,pin=True)
        digest = pin["program_sha256"]
        self.assertTrue(pin["plan"]["pair_before_filter"])
        self.assertEqual(digest,checked["consumer"]["program_sha256"])
        self.assertNotIn("pair_before_filter",legacy["plan"])
        self.assertNotEqual(legacy["program_sha256"],digest)
        with self.assertRaisesRegex(ValueError, "no current match"):
            host.tool("submit",id="missing",input=[old,missing],program_sha256=digest)
        self.assertIn("job not found",self.cli("show","missing",code=1)["error"])
        for job, receipt, state in zip(jobs,pin["requests"],["done","waiting"],strict=True):
            saved = host.tool("submit",**job,request=receipt["request"],program_sha256=digest)
            self.assertEqual(saved["state"],state)
            self.assertEqual(saved["summary"]["input_pairs"],6)
            self.assertEqual(saved["summary"]["prior_matched"],0)
            self.assertEqual(saved["summary"]["overall"]["delta"],8192 if state=="waiting" else 0)
        host.close()
        saved = self.cli("show","entered","--request",pin["requests"][1]["request"])
        self.assertTrue(saved["summary"]["pair_before_filter"])
        self.assertEqual(saved["summary"]["input_pairs"],6)
        self.assertEqual(saved["summary"]["top"]["increases"][0]["presence"],"current_only")
        self.assertEqual(saved["summary"]["equals_int"],dict(field="build",value=str(base+1)))

        # Both builds can silently substitute or omit the same file. Approve
        # the names independently, before knowing either set of measurements.
        names = ["app.js", "app.css", "mark.svg", "vendor.js", "app.js.map", "theme.css"]
        lines = ((json.dumps(dict(build=n, path=k), separators=(",", ":"))+"\n").encode()
                 for n in (base, base+1) for k in names)
        inventory = sha256(b"".join(sorted(lines))).hexdigest()
        guarded = code.replace("p = jsonl.require_pairs(r,",
            "u = jsonl.require_unique(r,.path:text,.build:int,inventory($keys))\np = jsonl.require_pairs(u,")
        argv = [*args, "keys="+inventory]
        host = MCP(self.args)
        self.addCleanup(host.close)
        rule = host.tool("check",script=guarded,args=argv,pin=True)
        flags = [s for arg in argv for s in ("--arg",arg)]
        self.assertEqual(rule,self.cli("check","-e",guarded,*flags,"--pin"))
        self.assertEqual(rule["plan"]["inventory_sha256"],inventory)
        self.assertNotEqual(digest,rule["program_sha256"])
        job = dict(id="approved",input=[grown,old])
        pin = host.tool("check",script=guarded,args=argv,requests=[job],pin=True)
        changed = []
        for item in job["input"]:
            data = (self.inputs/item["input"]).read_bytes().replace(b"theme.css",b"other.css")
            path = self.inputs/("changed-"+item["input"])
            path.write_bytes(data)
            changed.append(dict(input=path.name,input_sha256=sha256(data).hexdigest()))
        for bad in [changed, [missing,part("short","files.jsonl",base,True)]]:
            with self.assertRaisesRegex(ValueError, "inventory SHA-256 mismatch"):
                host.tool("submit",id=job["id"],input=bad,program_sha256=rule["program_sha256"])
            self.assertIn("job not found",self.cli("show",job["id"],code=1)["error"])
        request = pin["requests"][0]["request"]
        done = host.tool("submit",**job,request=request,program_sha256=rule["program_sha256"])
        self.assertEqual(done["state"],"waiting")
        host.close()
        summary = self.cli("show",job["id"],"--request",request)["summary"]
        self.assertEqual(summary.pop("inventory_sha256"),inventory)
        self.assertEqual(summary.pop("require_unique"),rule["plan"]["require_unique"])
        self.assertEqual(summary,saved["summary"])

    def test_prior_count_handoff(self):
        from hashlib import sha256

        current = [dict(json.loads(s), period="b") for s in
                   (ROOT / "examples/usage.jsonl").read_bytes().splitlines()]
        first = [("build", 10), ("test", 20), ("test", 20), ("lint", 40), ("format, lint", 20)]
        second = [("build", 10), ("test", 40), ("lint", 20), ("lint", 20), ("format, lint", 20)]

        def encode(rows):
            return b"".join((json.dumps(r, separators=(",", ":")) + "\n").encode() for r in rows)

        def prior(items):
            return encode([dict(tool=k, duration_ms=ms, period="a") for k, ms in items])

        def save(name, raw):
            (self.inputs / name).write_bytes(raw)
            return dict(input=name, input_sha256=sha256(raw).hexdigest())

        today = encode(current)
        history = [prior(first), prior(second)]
        rank = 'jsonl.group_by(.tool,.duration_ms,excess(.sum),all)'
        old = ('jsonl.equals(.period,"b")\n' + rank +
               '\njsonl.at_least(.count,2)\njsonl.above(.sum,same_metric(.period == "a"))')
        # Even the full list cannot distinguish the two histories. Every sum
        # and both total row counts are unchanged, including input_bytes.
        reports = [sp.check_output([*self.args, "run", "-e", old], input=h + today) for h in history]
        self.assertEqual(reports[0], reports[1])
        self.assertEqual([item["key"] for item in json.loads(reports[0])["top"]], ["build", "test"])

        # Every row fits in a JS safe integer. Coercing both totals to Number
        # reverses the order of the two groups left after the sample check.
        base = 2**53
        earlier = [("a", base - 15), ("a", 16), ("b", base - 14), ("b", 16), ("c", 100)]
        later = [("a", base - 13), ("a", 16), ("b", base - 11), ("b", 16), ("c", 104), ("c", 16)]
        rows = prior(earlier) + encode([dict(tool=k, duration_ms=n, period="b") for k, n in later])
        checked = old + "\njsonl.at_least(.prior_count,2)"
        result = json.loads(sp.check_output([*self.args, "run", "-e", checked], input=rows))
        self.assertEqual(result["top"], [
            dict(key="b", count=2, prior_count=2, sum=str(base + 5), thresholds=dict(sum=str(base + 2))),
            dict(key="a", count=2, prior_count=2, sum=str(base + 3), thresholds=dict(sum=str(base + 1)))])

        script = """r = jsonl.read(run)
b = jsonl.equals(r, .period, "b")
g = jsonl.group_by(b, .tool, .duration_ms, excess(.sum), 1)
enough = jsonl.at_least(g, .prior_count, $samples)
both = jsonl.at_least(enough, .count, $samples)
over = jsonl.above(both, .sum, same_metric(.period == "a"))
reply = await llm.analyze(over)
return report(run, over, reply)"""
        now = save("now.jsonl", today)
        jobs = [dict(id="enough", input=[save("old.jsonl", history[0]), now]),
                dict(id="few", input=[now, save("short.jsonl", history[1])])]
        approved = "samples@" + sha256(b"2").hexdigest() + "=2"
        m = MCP(self.args)
        self.addCleanup(m.close)
        # A receipt is unique within a period. Equating it to the group
        # key makes a two-receipt prior sample impossible for every order.
        impossible = """jsonl.require_unique(.period:text,.receipt:int)
jsonl.equals(.receipt,.order)
jsonl.equals(.period,"b")
jsonl.group_by(.order:int,.units,.sum,1)
jsonl.above(.sum,same_metric(.period == "a"))
jsonl.at_least(.prior_count,$samples)
await llm.analyze()"""
        error = self.cli("check", "--pin", "-e", impossible, "--arg", approved, code=1)
        self.assertIn(".prior_count cannot exceed 1 per group", error["error"])
        with self.assertRaisesRegex(ValueError, r"\.prior_count cannot exceed 1 per group"):
            m.tool("check", script=impossible, args=[approved], pin=True, requests=jobs)
        # A single numbering scheme across both periods cannot supply
        # two samples each from a pool of three IDs.
        shared = """jsonl.require_unique(.order:int,.receipt:int)
jsonl.require_range(.receipt,1,3)
jsonl.equals(.period,"b")
jsonl.group_by(.order:int,.units,.sum,1)
jsonl.above(.sum,same_metric(.period == "a"))
jsonl.at_least(.prior_count,$samples)
jsonl.at_least(.count,$samples)
await llm.analyze()"""
        error = self.cli("check", "--pin", "-e", shared, "--arg", approved, code=1)
        self.assertIn("together cannot exceed 3", error["error"])
        with self.assertRaisesRegex(ValueError, "together cannot exceed 3"):
            m.tool("check", script=shared, args=[approved], pin=True, requests=jobs)
        # Two prior receipts and an increase of two need six IDs.
        # The same script with an increase of one can deliver a result.
        change = """jsonl.require_unique(.order:int,.receipt:int)
jsonl.require_range(.receipt,1,5)
jsonl.equals(.period,"b")
jsonl.group_by(.order:int,.units,excess(.count),1)
jsonl.above(.count,same_metric(.period == "a"))
jsonl.at_least(.prior_count,2)
jsonl.at_least(.excess,$samples)"""
        waiting = change + "\nawait llm.analyze()"
        error = self.cli("check", "--pin", "-e", waiting, "--arg", approved, code=1)
        self.assertIn("together cannot exceed 5", error["error"])
        with self.assertRaisesRegex(ValueError, "together cannot exceed 5"):
            m.tool("check", script=waiting, args=[approved], pin=True, requests=jobs)
        bills = encode([dict(period="a" if i <= 2 else "b", order=7, receipt=i, units=10)
                        for i in range(1, 6)])
        item = sp.check_output([*self.args, "run", "--top-only", "-e", change,
                                "--arg", "samples=1"], input=bills)
        self.assertEqual(json.loads(item), [dict(key=7, count=3, prior_count=2,
                                                thresholds=dict(count=2), sum=30)])
        # Distinct receipts for one order can support a real increase.
        valid = impossible.replace("jsonl.equals(.receipt,.order)\n", "").split("\nawait")[0]
        ledger = encode([dict(period=p, order=7, receipt=i, units=n)
                         for p, i, n in [("a", 1, 4), ("a", 2, 6), ("b", 1, 20)]])
        report = json.loads(sp.check_output([*self.args, "run", "-e", valid, "--arg", approved],
                                            input=ledger))
        self.assertEqual(report["top"][0]["prior_count"], 2)
        self.assertEqual(report["top"][0]["sum"], 20)
        pin = m.tool("check", script=script, args=[approved], pin=True, requests=jobs)
        self.assertEqual(pin["plan"]["min_prior_count"], 2)
        self.assertEqual(self.cli("check", "-e", script, "--pin", "--arg", "samples=2")["program_sha256"],
                         pin["program_sha256"])
        changed = script.replace("at_least(g, .prior_count", "above(g, .prior_count")
        other = m.tool("check", script=changed, args=[approved], pin=True, requests=jobs)
        self.assertEqual(other["plan"]["min_prior_count"], dict(above=2))
        with self.assertRaisesRegex(ValueError, "request does not match"):
            m.tool("submit", **jobs[0], request=pin["requests"][0]["request"],
                   program_sha256=other["program_sha256"])
        self.assertIn("job not found", self.cli("show", "enough", code=1)["error"])
        self.assertEqual(m.tool("check", script=script, args=[approved], pin=True, requests=jobs), pin)
        top = [dict(key="test", count=3, sum=102, prior_count=2, thresholds=dict(sum=40))]
        saved = []
        for job, receipt, expected in zip(jobs, pin["requests"], [top, []]):
            submit = dict(**job, request=receipt["request"], program_sha256=pin["program_sha256"])
            result = m.tool("submit", **submit)
            self.assertTrue(result.pop("created"))
            self.assertEqual(result["state"], "waiting" if expected else "done")
            self.assertEqual(result["summary"]["prior_matched"], 5)
            self.assertEqual(result["summary"]["top"], expected)
            self.assertEqual(result["summary"]["groups"], len(expected))
            self.assertFalse(m.tool("submit", **submit)["created"])
            saved.append(result)
        m.close()
        again = MCP(self.args)
        self.addCleanup(again.close)
        for receipt, result in zip(pin["requests"], saved):
            self.assertEqual(again.tool("show", **receipt), result)
        self.assertEqual(again.tool("status")["waiting"], 1)
        for once in (True, False):
            committed = again.tool("resolve", **pin["requests"][0], answer="review test")
            self.assertEqual(committed["committed"], once)

    def test_prior_rows_handoff(self):
        from hashlib import sha256

        old = 2**53
        now = old + 1
        source = 'jsonl.select(.build:int,.extension:text,.bytes:int,"quote_wide","counted")'
        rule = """r = jsonl.read(run, "quote_wide", "counted")
c = jsonl.equals(r, .build, $now: int)
g = jsonl.group_by(c, .extension, .bytes, growth_rate(.sum), 1)
above = jsonl.above(g, .sum, same_metric(.build == $old: int))
review = jsonl.above(above, .growth_rate, ratio(1, 2))
reply = await llm.analyze(review)
return report(run, review, reply)"""
        args = [f"old={old}", f"now={now}"]
        host = MCP(self.args)
        self.addCleanup(host.close)
        upstream = dict(script=source, preserve_matches=True)
        cut = f"jsonl.equals(.build,{now})\n" + source
        with self.assertRaisesRegex(ValueError, "same_metric comparison rows"):
            host.tool("check", script=rule, args=args, from_select=dict(upstream, script=cut))
        with self.assertRaisesRegex(ValueError, "distinct current and prior"):
            host.tool("check", script=rule, args=[args[0], f"now={int(float(now))}"])
        pair = host.tool("check", script=rule, args=args, from_select=upstream, pin=True)
        path = self.home / "forward.mica"
        path.write_text(source)
        self.assertEqual(pair, self.cli("check", "--from-select", path, "--preserve-matches",
                                        "--pin", "-e", rule, "--arg", args[0], "--arg", args[1]))

        def part(name, build, fixture):
            lines = (ROOT / "examples" / (fixture + ".jsonl")).read_bytes().splitlines()
            data = b"".join((json.dumps(dict(json.loads(line), build=build)) + "\n").encode()
                            for line in lines)
            raw = sp.check_output([*self.args, "run", "-e", source, "--program-sha256",
                                   pair["from_select"]["program_sha256"]], input=data)
            wire = through_binary64(raw)
            (self.inputs / name).write_bytes(wire)
            return dict(input=name, input_sha256=sha256(wire).hexdigest())

        first = part("prior.jsonl", old, "files")
        jobs = [dict(id="stable", input=[first, part("same.jsonl", now, "files")]),
                dict(id="grown", input=[part("larger.jsonl", now, "files-grown"), first])]
        pin = host.tool("check", script=rule, args=args, pin=True, requests=jobs)
        key = pin["program_sha256"]
        self.assertEqual(pin["plan"]["equals_int"]["value"], str(now))
        self.assertEqual(pin["plan"]["per_group"][0]["prior"], {"int": str(old)})
        with self.assertRaisesRegex(ValueError, "both current and prior"):
            host.tool("submit", id="missing", input=first["input"], program_sha256=key)
        self.assertIn("job not found", self.cli("show", "missing", code=1)["error"])
        for job, receipt, state in zip(jobs, pin["requests"], ["done", "waiting"], strict=True):
            result = host.tool("submit", **job, request=receipt["request"], program_sha256=key)
            self.assertEqual(result["state"], state)
            summary = result["summary"]
            self.assertEqual((summary["matched"], summary["prior_matched"]), (6, 6))
            self.assertEqual(summary["groups"], int(state == "waiting"))
        host.close()
        again = MCP(self.args)
        self.addCleanup(again.close)
        receipt = pin["requests"][1]
        saved, = again.tool("pending", details=True)["items"]
        self.assertEqual(saved, again.tool("show", **receipt))
        self.assertEqual(saved, self.cli("show", "grown", "--request", receipt["request"]))
        self.assertEqual(saved["summary"]["top"],
                         [dict(key="js", sum=10240, count=2, thresholds=dict(sum=6144))])
        self.assertEqual(saved["summary"]["per_group"], pin["plan"]["per_group"])
        for expected in (True, False):
            reply = again.tool("resolve", **receipt, answer="checked both builds")
            self.assertEqual(reply["committed"], expected)

    def test_bind_approved_reference_job(self):
        from hashlib import sha256
        old = [dict(tool=f"meter-north/checkout/team-{i:03}",budget=8000+i) for i in range(90)]
        # Rounding only the two budgets through a JS Number changes which
        # account is over budget. Comparing just the excess (+1) misses it.
        q = 2**53
        old[10]["budget"],old[11]["budget"] = q+7,q+9
        current = [dict(tool=r["tool"],units=r["budget"]+int(i==10)) for i,r in enumerate(old)]
        self.assertEqual([i for i,r in enumerate(current)
                          if r["units"]>int(float(old[i]["budget"]))],[11])
        raw = b"".join(json.dumps(r).encode()+b"\n" for r in old)
        rows = b"".join(json.dumps(r).encode()+b"\n" for r in current)
        (self.inputs/"old.jsonl").write_bytes(raw)
        (self.inputs/"current.jsonl").write_bytes(rows)
        writer = ('jsonl.require_unique(.tool:text)\njsonl.sum_by(.tool,.budget,all)'
                  '\njsonl.report("quote_wide")')
        reader = ('jsonl.group_by(.tool,.units,excess(.sum),1)\n'
                  'jsonl.above(.sum,per_group($budget))')
        script = self.home/"check.mica"
        script.write_text(reader)
        ref = sp.check_output([*self.args,"run","-e",writer],input=raw).rstrip(b"\n")
        self.assertGreater(len(ref),4096)
        self.assertLess(len(ref),8192)
        self.assertIn("4096",self.cli("check",script,"--arg","budget="+ref.decode(),code=1)["error"])
        jobs = [dict(id=i,input="old.jsonl",input_sha256=sha256(raw).hexdigest())
                for i in ("history","other")]
        m = MCP(self.args)
        self.addCleanup(m.close)
        producer = m.tool("check",script=writer,pin=True,requests=jobs)
        a,b = producer["requests"]
        done = m.tool("batch",jobs=[dict(j,request=r["request"]) for j,r in zip(jobs,[a,b])],
                      program_sha256=producer["program_sha256"],workers=2)
        self.assertEqual(done["created"],2)
        m.close()
        # The approved bytes have been retired. Neither binding nor replay
        # may consult a replacement file with the old name.
        (self.inputs/"old.jsonl").write_text("next batch\n")
        def argument(ticket):
            return f'budget@report={ticket["id"]}:{ticket["request"]}'
        arg = argument(a)
        job = dict(id="result",input="current.jsonl",input_sha256=sha256(rows).hexdigest())
        manifest = self.home/"manifest.json"
        manifest.write_text(json.dumps([job]))
        command = ["check","--pin",script,"--requests",manifest,"--arg"]
        missing = self.home/"no-store"
        bad = sp.run([EXE,"--home",missing,*command,arg],capture_output=True)
        self.assertEqual((bad.returncode,bad.stdout),(1,b""))
        self.assertFalse(missing.exists())
        db = self.home/"jobs.sqlite"
        before = sha256(db.read_bytes()).digest()
        first = self.cli(*command,arg)
        other = self.cli(*command,argument(b))
        self.assertNotEqual(first["program_sha256"],other["program_sha256"])
        self.assertNotEqual(first["requests"],other["requests"])
        # The two saved reports are byte-identical, but the host approved
        # only the first receipt. Reject a substitution before opening a DB.
        proof = ["--same-plan", reader, "--same-arg", arg]
        self.assertEqual(self.cli(*command, arg, *proof), first)
        miss = sp.run([EXE,"--home",missing,*command,argument(b),*proof],capture_output=True)
        self.assertEqual((miss.returncode,miss.stdout),(1,b""))
        self.assertIn("saved report receipt", json.loads(miss.stderr)["error"])
        self.assertFalse(missing.exists())
        reference = first["plan"]["per_group"][0]["reference"]
        self.assertEqual(reference,dict(sha256=sha256(ref).hexdigest(),groups=len(old),receipt=a))
        for invalid in [argument(dict(a,request=b["request"])),argument(dict(a,id="missing")),
                        argument(dict(a,request="A"*64)),"budget@report=history","budget@report=:"]:
            self.assertIn("error",self.cli(*command,invalid,code=1))
        self.assertEqual(sha256(db.read_bytes()).digest(),before)
        expected = [dict(key=old[10]["tool"],count=1,sum=str(q+8),thresholds=dict(sum=str(q+7)))]
        flags = ["--program-sha256",first["program_sha256"],"--arg",arg]
        self.assertEqual(json.loads(sp.check_output([*self.args,"run",script,*flags],input=rows))["top"],
                         expected)
        again = MCP(self.args)
        self.addCleanup(again.close)
        self.assertEqual(again.tool("check",script=reader,args=[arg],requests=[job],pin=True),first)
        self.assertEqual(sha256(db.read_bytes()).digest(),before)
        receipt, = first["requests"]
        target = dict(job,request=receipt["request"],program_sha256=first["program_sha256"])
        approved = dict(script=reader, same_plan=reader, same_args=[arg], requests=[job], pin=True)
        self.assertEqual(again.tool("check", **approved, args=[arg]), first)
        with self.assertRaisesRegex(ValueError,"saved report receipt"):
            again.tool("check", **approved, args=[argument(b)])
        with self.assertRaisesRegex(ValueError,"no matching pinned report"):
            again.tool("submit",**target)
        with self.assertRaisesRegex(ValueError,"reference job"):
            again.tool("check",script=reader,args=[argument(dict(a,request=b["request"]))],pin=True)
        with self.assertRaisesRegex(ValueError,"no matching pinned report"):
            again.tool("submit",**target)
        again.tool("check",script=reader,args=[arg],pin=True)
        result = again.tool("submit",**target)
        self.assertTrue(result["created"])
        self.assertEqual(result["summary"]["top"],expected)
        self.assertEqual(result["summary"]["per_group"],first["plan"]["per_group"])
        self.assertNotIn(old[-1]["tool"],json.dumps(result))
        again.close()
        retry = self.cli("submit","result","current.jsonl","--script",script,*flags,
                         "--request",receipt["request"])
        self.assertEqual(retry,dict(result,created=False))
        self.assertEqual(self.cli("batch",manifest,"--script",script,*flags)["created"],0)

    def test_saved_reference_requires_complete_unanswered_report(self):
        source = """r = jsonl.read(run)
g = jsonl.group_by(r,.tool,.units,.sum,all)
a = await llm.analyze(g)
return report(run,g,a,"quote_wide")"""
        reader = "jsonl.group_by(.tool,.units,.sum,1)\njsonl.above(.sum,same_metric($ref))"
        (self.inputs/"raw.jsonl").write_bytes((ROOT/"examples/usage.jsonl").read_bytes())
        m = MCP(self.args)
        self.addCleanup(m.close)
        def check(job):
            arg = f'ref@report={job["id"]}:{job["request"]}'
            return m.tool("check",script=reader,args=[arg],pin=True)
        waiting = m.tool("submit",id="review",input="raw.jsonl",script=source)
        with self.assertRaisesRegex(ValueError,"reference job"):
            check(waiting)
        m.tool("resolve",id=waiting["id"],request=waiting["request"],answer="done")
        with self.assertRaisesRegex(ValueError,"reference job"):
            check(waiting)
        for i,src in enumerate(['jsonl.group_by(.tool,.units,.sum,1)\njsonl.report("quote_wide")',
                                'jsonl.group_by(.tool,.units,.sum,all)',
                                'jsonl.group_by(.tool,.duration_ms,.sum,all)\njsonl.report("quote_wide")']):
            job = m.tool("submit",id=f"bad{i}",input="raw.jsonl",script=src)
            with self.assertRaisesRegex(ValueError,"invalid value"):
                check(job)

        # Rank rising charge counts by net usage. Dropping refunds would put test first.
        now = (self.inputs/"raw.jsonl").read_bytes().replace(b'"units":0', b'"units":7')
        past = now.replace(b'"units":4', b'"units":0').replace(b'"units":7', b'"units":0')
        (self.inputs/"now.jsonl").write_bytes(now)
        (self.inputs/"past.jsonl").write_bytes(past)
        group = "jsonl.group_by(.tool,.units,.sum,all,count_if(.units > 0))"
        job = m.tool("submit", id="charges", input="past.jsonl",
                     script=group + '\njsonl.report("quote_wide")')
        arg = f'ref@report=charges:{job["request"]}'
        rule = (group.replace("all", "1").replace("> 0", "> $minimum")
                + "\njsonl.above(.count,same_metric($ref))\njsonl.at_least(.prior_count,0)")
        with self.assertRaisesRegex(ValueError, "invalid value"):
            m.tool("check", script=rule, args=[arg, "minimum=1"], pin=True)
        checked = m.tool("check", script=rule, args=[arg, "minimum=0"], pin=True)
        result = m.tool("submit", id="rising", input="now.jsonl",
                        program_sha256=checked["program_sha256"])
        self.assertEqual(result["summary"]["top"],
                         [dict(key="build", count=2, sum=8, thresholds=dict(count=1), prior_count=1)])
        self.assertEqual(self.cli("show", "rising", "--request", result["request"])["summary"],
                         result["summary"])

    def test_damaged_reference_handoff(self):
        from hashlib import sha256

        def baseline(source, data):
            return json.loads(self.inline(source + '\njsonl.report("quote_wide")', data))

        usage = (ROOT / "examples/usage.jsonl").read_bytes()
        group = "jsonl.group_by(.tool,.units,.sum,all)"
        prior = baseline(group, usage)
        positive = baseline("jsonl.above(.units,0)\n" + group, usage)
        # A host dropping falsy values erases the exclusion of refunds.
        self.assertEqual((positive["rows"], positive["matched"], positive["above"]["value"]), (8, 5, 0))
        if not positive["above"]["value"]:
            del positive["above"]
        increased = usage.replace(b'"units":6', b'"units":7')
        same = b'{"tool":"x","units":2}\n{"tool":"y","units":1}\n{"tool":"y","units":0}\n'
        means = baseline(group, same)
        arrays = dict(means, top=[[r["key"], r["sum"], r["count"]] for r in means["top"]])
        self.assertEqual(sum(r[1] for r in arrays["top"]), means["matched"])
        script = """r = jsonl.read(run)
g = jsonl.group_by(r, .tool, .units, excess(.sum), 1)
review = jsonl.above(g, .sum, same_metric($prior))
reply = await llm.analyze(review)
return report(run, review, reply)"""
        m = MCP(self.args)
        self.addCleanup(m.close)
        saved = []

        def arg(report):
            return "prior=" + json.dumps(report, separators=(",", ":"))

        # Rounding an account number can attach a valid sum to another
        # customer's key. Reject it even when today's selection differs.
        account = 2**53 + 1
        totals = "jsonl.sum_by(.account:int,.amount,all)"
        history = baseline(f"jsonl.above(.account,{account-1})\n" + totals,
                           f'{{"account":{account},"amount":600}}\n'.encode())
        entry, = history["top"]
        self.assertEqual(entry["key"], str(account))
        rounded = dict(history, top=[dict(entry, key=str(int(float(entry["key"]))))])
        compare = totals + "\njsonl.above(.sum,per_group($prior))"
        approved = m.tool("check", script=compare, args=[arg(history)], pin=True)
        why = "reference key contradicts"
        self.assertIn(why, self.cli("check", "-e", compare, "--pin", "--arg", arg(rounded), code=1)["error"])
        with self.assertRaisesRegex(ValueError, why):
            m.tool("check", script=compare, args=[arg(rounded)], pin=True)
        self.assertEqual(m.tool("check", script=compare, args=[arg(history)], pin=True), approved)

        # No predicate restricts the account this time. The approved
        # input inventory alone rules out the rounded key.
        digest = sha256(f'{{"account":{account}}}\n'.encode()).hexdigest()
        inventory = baseline(f'jsonl.require_unique(.account:int,inventory("{digest}"))\n' + totals,
                             f'{{"account":{account},"amount":600}}\n'.encode())
        damaged = dict(inventory, top=rounded["top"])
        why = "reference inventory SHA-256 mismatch"
        approved = m.tool("check", script=compare, args=[arg(inventory)], pin=True)
        with self.assertRaisesRegex(ValueError, why):
            m.tool("check", script=compare, args=[arg(damaged)], pin=True)
        failed = sp.run([*self.args, "run", "-e", compare, "--arg", arg(damaged)],
                        input=f'{{"account":{account-1},"amount":900}}\n'.encode(), capture_output=True)
        self.assertEqual((failed.returncode, failed.stdout), (1, b""))
        self.assertIn(why, json.loads(failed.stderr)["error"])
        self.assertEqual(self.cli("check", "--pin", "-e", compare, "--arg", arg(inventory)), approved)

        # Each price fits in binary64. Only the subtotal loses a unit.
        prices = "jsonl.group_by([.service,.price:int],.price,.sum,all)"
        rows = b'{"service":"ship","price":3002399751580331}\n' * 3
        prior_prices = baseline(prices, rows)
        item, = prior_prices["top"]
        self.assertEqual(item["sum"], "9007199254740993")
        rounded_prices = dict(prior_prices, top=[dict(item, sum=str(int(float(item["sum"]))))])
        rise = prices + "\njsonl.above(.sum,same_metric($prior))"
        checked = m.tool("check", script=rise, args=[arg(prior_prices)], pin=True)
        with self.assertRaisesRegex(ValueError, "reference sum"):
            m.tool("check", script=rise, args=[arg(rounded_prices)], pin=True)
        self.assertEqual(self.cli("check", "--pin", "-e", rise, "--arg", arg(prior_prices)), checked)
        failed = sp.run([*self.args, "run", "-e", rise, "--arg", arg(rounded_prices)],
                        input=rows, capture_output=True)
        self.assertEqual((failed.returncode, failed.stdout), (1, b""))
        self.assertIn("reference sum", json.loads(failed.stderr)["error"])


        # Two payments at the minimum. Forwarding just the sum through
        # binary64 turns a decline of one into an apparent increase of one.
        floor = 2**53 + 1
        previous = (f'{{"tool":"x","units":{floor}}}\n' * 2).encode()
        current = f'{{"tool":"x","units":{2*floor-1}}}\n'.encode()
        filtered = f"jsonl.at_least(.units,{floor})\n" + group
        original = baseline(filtered, previous)
        total = original["top"][0]["sum"]
        rounded = str(int(float(total)))
        self.assertEqual((total, rounded), (str(2*floor), str(2*floor-2)))
        damaged = dict(original, top=[dict(original["top"][0], sum=rounded)])
        source = filtered + "\njsonl.above(.sum,same_metric($prior))"
        why = "reference sum is inconsistent"
        pin = m.tool("check", script=source, args=[arg(original)], pin=True)
        self.assertIn(why, self.cli("check", "-e", source, "--arg", arg(damaged), code=1)["error"])
        with self.assertRaisesRegex(ValueError, why):
            m.tool("check", script=source, args=[arg(damaged)], pin=True)
        (self.inputs / "decline.jsonl").write_bytes(current)
        job = dict(id="decline", input="decline.jsonl")
        with self.assertRaisesRegex(ValueError, why):
            m.tool("submit", **job, script=source, args=[arg(damaged)])
        self.assertIn("job not found", self.cli("show", "decline", code=1)["error"])
        self.assertEqual(m.tool("check", script=source, args=[arg(original)], pin=True), pin)
        self.assertEqual(m.tool("submit", **job, program_sha256=pin["program_sha256"])["summary"]["top"], [])

        # A required payment of 100 must be visible even if the report
        # excludes free calls. Swapping the keys preserves the grand total.
        paid = 'jsonl.require_row(.tool == "build",.units == 100)\n'
        payments = b'{"tool":"build","units":100}\n{"tool":"test","units":300}'
        rule = group + "\njsonl.above(.sum,per_group($prior))\nawait llm.analyze()"
        for old in [baseline(paid + group, payments),
                    baseline(paid + "jsonl.above(.units,0)\n" + group,
                             payments + b'\n{"tool":"other","units":0}'),
                    baseline(paid + "jsonl.require_range(.units,0,.bill)\n"
                             "jsonl.above(.bill,0)\n" + group,
                             b'{"tool":"build","units":100,"bill":100}\n'
                             b'{"tool":"test","units":300,"bill":300}\n'
                             b'{"tool":"other","units":0,"bill":0}'),
                    baseline('jsonl.require_row(.tool == "build",.bill == 100)\n'
                             "jsonl.require_range(.units,0,.bill)\n"
                             "jsonl.above(.bill,0)\n" + group,
                             b'{"tool":"build","units":100,"bill":100}\n'
                             b'{"tool":"test","units":300,"bill":300}\n'
                             b'{"tool":"other","units":0,"bill":0}')]:
            first, second = old["top"]
            swapped = dict(old, top=[dict(first, key=second["key"]), dict(second, key=first["key"])])
            pin = m.tool("check", script=rule, args=[arg(old)], pin=True)
            why = "reference require_row 1"
            self.assertIn(why, self.cli("check", "-e", rule, "--arg", arg(swapped), code=1)["error"])
            with self.assertRaisesRegex(ValueError, why):
                m.tool("check", script=rule, args=[arg(swapped)], pin=True)
        self.assertEqual((old["matched"], old["rows"]), (2, 3))
        (self.inputs / "cost.jsonl").write_bytes(
            b'{"tool":"test","units":80}\n{"tool":"build","units":200}')
        submit = dict(id="cost", input="cost.jsonl", program_sha256=pin["program_sha256"])
        with self.assertRaisesRegex(ValueError, "no matching pinned report"):
            m.tool("submit", **submit)
        self.assertEqual(m.tool("check", script=rule, args=[arg(old)], pin=True), pin)
        job = m.tool("submit", **submit)
        self.assertEqual(job["state"], "waiting")
        self.assertEqual([r["key"] for r in job["summary"]["top"]], ["build"])
        self.assertTrue(m.tool("resolve", id="cost", request=job["request"], answer="review build")["committed"])

        # The totals and ranking still agree, but a build in two stages
        # cannot have a count of one. Otherwise 75 no longer exceeds 50.
        stage_means = "jsonl.group_by(.tool,.units,.mean,all)"
        history = baseline('jsonl.require_row(.tool == "build",.stage == "test")\n'
                           'jsonl.require_row(.tool == "build",.stage == "release")\n' + stage_means,
                           b'{"tool":"build","stage":"test","units":50}\n'
                           b'{"tool":"build","stage":"release","units":50}\n'
                           b'{"tool":"lint","stage":"other","units":300}')
        lint, build = history["top"]
        self.assertEqual((lint["key"], build["key"]), ("lint", "build"))
        wrong = dict(history, top=[dict(lint, count=2), dict(build, count=1)])
        rule = stage_means + "\njsonl.above(.mean,same_metric($prior))\nawait llm.analyze()"
        pin = self.cli("check", "-e", rule, "--pin", "--arg", arg(history))
        why = "reference require_row 2 needs 2 rows for distinct .stage"
        self.assertIn(why, self.cli("check", "-e", rule, "--arg", arg(wrong), code=1)["error"])
        with self.assertRaisesRegex(ValueError, why):
            m.tool("check", script=rule, args=[arg(wrong)], pin=True)
        self.assertEqual(m.tool("check", script=rule, args=[arg(history)], pin=True), pin)
        (self.inputs / "stages.jsonl").write_bytes(
            b'{"tool":"build","units":75}\n{"tool":"lint","units":10}')
        job = m.tool("submit", id="stages", input="stages.jsonl", program_sha256=pin["program_sha256"])
        self.assertEqual(job["state"], "waiting")
        self.assertEqual([r["key"] for r in job["summary"]["top"]], ["build"])
        self.assertTrue(m.tool("resolve", id="stages", request=job["request"], answer="review build")["committed"])

        # Both groups still have two rows. Swapping the totals would
        # raise the build baseline from 70 to 80 and hide today's 75.
        amounts = baseline('jsonl.require_range(.units,0,100)\n'
                           'jsonl.require_row(.tool == "build",.units == 60)\n'
                           'jsonl.require_row(.tool == "build",.units == 80)\n' + stage_means,
                           b'{"tool":"build","units":60}\n{"tool":"build","units":80}\n'
                           b'{"tool":"lint","units":70}\n{"tool":"lint","units":90}')
        higher, lower = amounts["top"]
        self.assertEqual((higher["sum"], lower["sum"]), (160, 140))
        swapped = dict(amounts, top=[dict(higher, key="build"), dict(lower, key="lint")])
        why = "reference require_row 2 cannot fit all required .units values in group sum 160"
        self.assertIn(why, self.cli("check", "-e", rule, "--arg", arg(swapped), code=1)["error"])
        with self.assertRaisesRegex(ValueError, why):
            m.tool("check", script=rule, args=[arg(swapped)], pin=True)
        pin = self.cli("check", "-e", rule, "--pin", "--arg", arg(amounts))
        self.assertEqual(m.tool("check", script=rule, pin=True, args=[arg(amounts)]), pin)
        job = m.tool("submit", id="amounts", input="stages.jsonl", program_sha256=pin["program_sha256"])
        self.assertEqual(job["state"], "waiting")
        self.assertEqual([r["key"] for r in job["summary"]["top"]], ["build"])
        self.assertTrue(m.tool("resolve", id="amounts", request=job["request"], answer="review build")["committed"])

        # No per-group counts. Switching two subtotals still preserves
        # the grand total and order, but 6 and 8 cannot add up to 10.
        totals = "jsonl.sum_by(.tool,.units,all)"
        old = baseline('jsonl.require_range(.units,0,10)\n'
                       'jsonl.require_row(.tool == "build",.units == 6)\n'
                       'jsonl.require_row(.tool == "build",.units == 8)\n' + totals,
                       b'{"tool":"build","units":6}\n{"tool":"build","units":8}\n'
                       b'{"tool":"lint","units":5}\n{"tool":"lint","units":5}')
        build, lint = old["top"]
        wrong = dict(old, top=[dict(build, key="lint"), dict(lint, key="build")])
        source = totals + "\njsonl.above(.sum,same_metric($prior))"
        pin = m.tool("check", script=source, args=[arg(old)], pin=True)
        why = "reference require_row 2 cannot fit all required .units values in group sum 10"
        self.assertIn(why, self.cli("check", "-e", source, "--arg", arg(wrong), code=1)["error"])
        with self.assertRaisesRegex(ValueError, why):
            m.tool("check", script=source, args=[arg(wrong)], pin=True)
        self.assertEqual(self.cli("check", "-e", source, "--pin", "--arg", arg(old)), pin)

        # Two distinct successful stages leave room for one failure.
        # The indicator has a population. For count_if, web needs at least
        # three of the six rows to reach 180 at no more than 60 per row.
        stages = ('jsonl.require_row(.service == "api",.stage == "test",.status == "ok")\n'
                  'jsonl.require_row(.service == "api",.stage == "release",.status == "ok")\n')
        attempts = (b'{"service":"api","cpu_ms":40,"stage":"other","status":"failed"}\n'
                    b'{"service":"api","cpu_ms":40,"stage":"test","status":"ok"}\n'
                    b'{"service":"api","cpu_ms":40,"stage":"release","status":"ok"}\n'
                    b'{"service":"web","cpu_ms":60,"stage":"other","status":"failed"}\n'
                    b'{"service":"web","cpu_ms":60,"stage":"test","status":"failed"}\n'
                    b'{"service":"web","cpu_ms":60,"stage":"release","status":"ok"}')
        (self.inputs / "failures.jsonl").write_bytes(
            b'{"service":"api","cpu_ms":40,"status":"failed"}\n{"service":"api","cpu_ms":40,"status":"ok"}\n'
            b'{"service":"api","cpu_ms":40,"status":"failed"}\n{"service":"web","cpu_ms":40,"status":"ok"}')
        failures = 'jsonl.group_by(.service,indicator(.status == "failed"),.mean,all)'
        counted = 'jsonl.group_by(.service,.cpu_ms,.sum,all,count_if(.status == "failed"))'
        for name, metric, limits, query in [
            ("failures", "mean", "", failures),
            ("cpu", "count", "jsonl.require_range(.cpu_ms,30,60)\n", counted),
        ]:
            history = baseline(limits + stages + query, attempts)
            web, api = history["top"]
            field = "sum" if metric == "mean" else "count"
            self.assertEqual((web["key"], web[field], api["key"], api[field]), ("web", 2, "api", 1))
            if metric == "mean":
                wrong = dict(history, top=[dict(web, key="api"), dict(api, key="web")])
            else:
                wrong = dict(history, top=[dict(web, count=1), dict(api, count=2)])
            rule = query + f"\njsonl.above(.{metric},same_metric($prior))\nawait llm.analyze()"
            why = "reference require_row 2 needs 2 misses for distinct .stage"
            self.assertIn(why, self.cli("check", "-e", rule, "--pin", "--arg", arg(wrong), code=1)["error"])
            with self.assertRaisesRegex(ValueError, why):
                m.tool("check", script=rule, args=[arg(wrong)], pin=True)
            pin = self.cli("check", "-e", rule, "--pin", "--arg", arg(history))
            self.assertEqual(m.tool("check", script=rule, args=[arg(history)], pin=True), pin)
            job = m.tool("submit", id=name, input="failures.jsonl", program_sha256=pin["program_sha256"])
            self.assertEqual(job["state"], "waiting")
            self.assertEqual([r["key"] for r in job["summary"]["top"]], ["api"])
            self.assertTrue(m.tool("resolve", id=name, request=job["request"], answer="review api")["committed"])

        # The prior ceiling rules out any late calls, even though duration
        # is neither the key nor a subtotal. A false hit would hide today's
        # only late call and let the job complete without review.
        share = "jsonl.group_by(.service,indicator(.ms > 50),.mean,all)"
        history = baseline("jsonl.require_range(.ms,0,50)\n" + share,
                           b'{"service":"db","ms":40}')
        item, = history["top"]
        self.assertEqual(item, dict(key="db", sum=0, count=1))
        wrong = dict(history, top=[dict(item, sum=1)])
        rule = share + "\njsonl.above(.mean,per_group($prior))\nawait llm.analyze()"
        raw = arg(history)
        trusted = "prior@digest=" + sha256(raw.removeprefix("prior=").encode()).hexdigest()
        pin = m.tool("check", script=rule, pin=True, args=[raw],
                     same_plan=rule, same_args=[trusted])
        self.assertEqual(pin, self.cli("check", "-e", rule, "--pin", "--arg", raw))
        why = "reference indicator contradicts"
        self.assertIn(why, self.cli("check", "-e", rule, "--arg", arg(wrong), code=1)["error"])
        with self.assertRaisesRegex(ValueError, why):
            m.tool("check", script=rule, pin=True, args=[arg(wrong)])
        (self.inputs / "late.jsonl").write_bytes(b'{"service":"db","ms":51}')
        submit = dict(id="late", input="late.jsonl", program_sha256=pin["program_sha256"])
        with self.assertRaisesRegex(ValueError, "no matching pinned report"):
            m.tool("submit", **submit)
        self.assertIn("job not found", self.cli("show", "late", code=1)["error"])
        self.assertEqual(m.tool("check", script=rule, pin=True, args=[raw]), pin)
        job = m.tool("submit", **submit)
        self.assertEqual(job["state"], "waiting")
        self.assertEqual(job["summary"]["top"][0]["key"], "db")
        self.assertTrue(m.tool("resolve", id="late", request=job["request"], answer="review db")["committed"])

        # The cap varies per invoice. Each overage costs at least
        # 51, so two overages cannot fit in app's subtotal of 80.
        over = "jsonl.group_by(.team,.amount,.sum,all,count_if(.amount > .cap))"
        old = baseline("jsonl.require_range(.amount,0,100)\njsonl.require_range(.cap,50,60)\n" + over,
                       b'{"team":"ops","amount":70,"cap":55}\n{"team":"ops","amount":70,"cap":60}\n'
                       b'{"team":"app","amount":40,"cap":50}\n{"team":"app","amount":40,"cap":55}')
        ops, app = old["top"]
        self.assertEqual((ops["count"], app["count"], app["sum"]), (2, 0, 80))
        swapped = dict(old, top=[dict(ops, count=0), dict(app, count=2)])
        rule = over + "\njsonl.above(.count,same_metric($prior))\nawait llm.analyze()"
        why = "reference count_if is inconsistent with the group sum"
        self.assertIn(why, self.cli("check", "-e", rule, "--pin", "--arg", arg(swapped), code=1)["error"])
        with self.assertRaisesRegex(ValueError, why):
            m.tool("check", script=rule, args=[arg(swapped)], pin=True)
        (self.inputs / "over.jsonl").write_bytes(
            b'{"team":"app","amount":60,"cap":50}\n{"team":"ops","amount":45,"cap":52}')
        pin = self.cli("check", "-e", rule, "--pin", "--arg", arg(old))
        self.assertEqual(m.tool("check", script=rule, args=[arg(old)], pin=True), pin)
        job = m.tool("submit", id="over", input="over.jsonl", program_sha256=pin["program_sha256"])
        self.assertEqual(job["state"], "waiting")
        self.assertEqual([r["key"] for r in job["summary"]["top"]], ["app"])
        self.assertTrue(m.tool("resolve", id="over", request=job["request"], answer="review app")["committed"])

        # Four adjustments in {-1,0,1} cannot add to one without a zero.
        units = "jsonl.group_by(.team,.adjust,.sum,all,count_if(.adjust == 0))"
        adjustments = baseline("jsonl.require_range(.adjust,-1,1)\n" + units,
                         b'{"team":"a","adjust":-1}\n{"team":"a","adjust":1}\n'
                         b'{"team":"b","adjust":1}\n{"team":"b","adjust":0}')
        rule = units + "\njsonl.above(.count,same_metric($prior))"
        bad = dict(adjustments, top=[dict(adjustments["top"][0], count=0), adjustments["top"][1]])
        why = "reference count_if group sums and counts cannot fit 4 matched rows"
        self.assertIn(why, self.cli("check", "-e", rule, "--pin", "--arg", arg(bad), code=1)["error"])
        with self.assertRaisesRegex(ValueError, why):
            m.tool("check", script=rule, args=[arg(bad)], pin=True)
        self.assertEqual(self.cli("check", "-e", rule, "--pin", "--arg", arg(adjustments)),
                         m.tool("check", script=rule, args=[arg(adjustments)], pin=True))

        # Sorting by amount but attaching the counts in team order
        # preserves every subtotal and even the total number of hits.
        rates = "jsonl.group_by([.team,.rate:int],.amount,.sum,all,count_if(.amount == .rate))"
        rate_report = baseline("jsonl.require_range(.amount,1,4)\n" + rates,
                         b'{"team":"a","rate":2,"amount":2}\n' * 2 +
                         b'{"team":"b","rate":3,"amount":2}\n' * 3)
        b, a = rate_report["top"]
        wrong_rates = dict(rate_report, top=[dict(b, count=a["count"]), dict(a, count=b["count"])])
        rule = rates + "\njsonl.above(.count,per_group($prior))\nawait llm.analyze()"
        why = "reference count_if group sums and counts cannot fit 5 matched rows"
        self.assertIn(why, self.cli("check", "-e", rule, "--pin", "--arg", arg(wrong_rates), code=1)["error"])
        with self.assertRaisesRegex(ValueError, why):
            m.tool("check", script=rule, args=[arg(wrong_rates)], pin=True)
        self.assertEqual(self.cli("check", "-e", rule, "--pin", "--arg", arg(rate_report)),
                         m.tool("check", script=rule, args=[arg(rate_report)], pin=True))

        # A host attached counts in key order to groups still ranked by sum.
        # The roster, hit total and all sums survive, but lint has net 9 with no charges.
        charges = "jsonl.group_by(.tool,.units,.sum,all,count_if(.units > 0))"
        last = usage.replace(b'"units":6', b'"units":0').replace(b'"units":4', b'"units":0')
        good = baseline(charges, last)
        counts = [r["count"] for r in sorted(good["top"], key=lambda r: r["key"])]
        bad = dict(good, top=[dict(r, count=n) for r, n in zip(good["top"], counts, strict=True)])
        source = charges.replace(",all,", ",1,") + "\njsonl.above(.count,same_metric($prior))"
        why = "reference count_if is inconsistent with the group sum"
        self.assertIn(why, self.cli("check", "-e", source, "--arg", arg(bad), code=1)["error"])
        with self.assertRaisesRegex(ValueError, why):
            m.tool("check", script=source, args=[arg(bad)], pin=True)
        (self.inputs / "charges.jsonl").write_bytes(usage)
        pin = m.tool("check", script=source, args=[arg(good)], pin=True)
        reply = m.tool("submit", id="charges", input="charges.jsonl",
                       program_sha256=pin["program_sha256"])
        self.assertEqual(reply["summary"]["top"],
                         [dict(key="build", count=2, sum=8, thresholds=dict(count=0))])

        # On identical inputs the same host mistake now gives plausible totals.
        # Approve the exact report before the host splits the columns.
        raw = sp.check_output([*self.args, "run", "-e", charges + '\njsonl.report("quote_wide")'],
                              input=usage)
        proof = "prior@digest=" + sha256(raw).hexdigest()
        intact = "prior=" + raw.decode()
        top = json.loads(raw)["top"]
        ordered = sorted(top, key=lambda r: r["key"])
        mixed = arg(dict(json.loads(raw), top=[dict(r, count=c["count"])
                                              for r, c in zip(top, ordered, strict=True)])) + "\n"
        self.assertEqual(json.loads(sp.check_output([*self.args, "run", "-e", source,
                         "--arg", mixed], input=usage))["top"][0]["key"], "build")
        options = dict(script=source, same_plan=source, same_args=[proof])
        full = self.cli("check", "--pin", "-e", source, "--arg", intact)
        self.assertEqual(m.tool("check", **options, args=[intact], pin=True), full)
        entries = [dict(options, args=[intact], id="charges")]
        bundle = [*self.args, "check", "--scripts", "--pin"]
        pins = json.loads(sp.check_output(bundle, input=json.dumps(entries).encode()))
        self.assertEqual(pins["items"], [dict(full, id="charges")])
        entries.append(dict(options, args=[mixed], id="misjoined"))
        rejected = sp.run(bundle, input=json.dumps(entries).encode(), capture_output=True)
        self.assertEqual((rejected.returncode, rejected.stdout), (1, b""))
        self.assertIn("script misjoined", json.loads(rejected.stderr)["error"])
        with self.assertRaisesRegex(ValueError, "SHA-256 mismatch"):
            m.tool("check", **options, args=[mixed], pin=True)
        with self.assertRaisesRegex(ValueError, "no matching pinned report"):
            m.tool("submit", id="misjoined", input="charges.jsonl", program_sha256=full["program_sha256"])
        self.assertEqual(m.tool("check", **options, args=[intact], pin=True), full)
        correct = m.tool("submit", id="same", input="charges.jsonl", program_sha256=full["program_sha256"])
        self.assertEqual(correct["summary"]["top"], [])

        for field, good, bad, data, why in [
            ("sum", prior, positive, increased, "without row filters"),
            ("mean", means, arrays, same, "named report fields"),
        ]:
            source = script.replace(".sum", "." + field)
            job = dict(id=field, input=field + ".jsonl", input_sha256=sha256(data).hexdigest())
            (self.inputs / job["input"]).write_bytes(data)
            pin = m.tool("check", script=source, args=[arg(good)], requests=[job], pin=True)
            receipt, = pin["requests"]
            self.assertIn(why, self.cli("check", "-e", source, "--arg", arg(bad), code=1)["error"])
            with self.assertRaisesRegex(ValueError, why):
                m.tool("check", script=source, args=[arg(bad)], requests=[job], pin=True)
            with self.assertRaisesRegex(ValueError, why):
                m.tool("submit", **job, script=source, args=[arg(bad)])
            if field == "mean":
                # If a host also puts the wrong values under valid names,
                # only independent approval distinguishes the two reports.
                changed = dict(means, top=[dict(key=k, count=n, sum=s) for k, n, s in arrays["top"]])
                other = m.tool("check", script=source, args=[arg(changed)], requests=[job], pin=True)
                self.assertNotEqual(other["plan"]["per_group"], pin["plan"]["per_group"])
                with self.assertRaisesRegex(ValueError, "request does not match"):
                    m.tool("submit", **job, request=receipt["request"], program_sha256=other["program_sha256"])
            self.assertIn("job not found", self.cli("show", field, code=1)["error"])
            self.assertEqual(m.tool("check", script=source, args=[arg(good)], requests=[job], pin=True), pin)
            submitted = dict(**job, request=receipt["request"], program_sha256=pin["program_sha256"])
            result = m.tool("submit", **submitted)
            self.assertTrue(result.pop("created"))
            self.assertFalse(m.tool("submit", **submitted)["created"])
            self.assertEqual(result["state"], "waiting" if field == "sum" else "done")
            top = [dict(key="build", count=3, sum=9, thresholds=dict(sum=8))] if field == "sum" else []
            self.assertEqual(result["summary"]["top"], top)
            saved.append((receipt, result))
        self.assertEqual(m.tool("status")["waiting"], 1)
        m.close()
        again = MCP(self.args)
        self.addCleanup(again.close)
        for receipt, result in saved:
            self.assertEqual(again.tool("show", **receipt), result)
        for first in (True, False):
            self.assertEqual(again.tool("resolve", **saved[0][0], answer="review build")["committed"], first)
        self.assertEqual(again.tool("status")["waiting"], 0)

    def test_peak_handoff(self):
        from hashlib import sha256
        from reuse import review_by_keys, confirmed_items

        usage = (ROOT / "examples/usage.jsonl").read_bytes()
        rows = list(map(json.loads, usage.splitlines()))
        for row in rows:
            if row["tool"] == "test" and row["units"]:
                row["units"] = 11 if row["units"] > 0 else -11
        adjusted = b"".join((json.dumps(row)+"\n").encode() for row in rows)

        def run(code, data):
            return json.loads(through_binary64(self.inline(code, data)))

        net = "jsonl.group_by(.tool,.units,.sum,all)"
        self.assertEqual(run(net, usage)["top"], run(net, adjusted)["top"])
        peak = "jsonl.max_by(.tool,.units,1)"
        self.assertEqual(run(peak, usage)["top"], [dict(key="lint", max=9)])
        self.assertEqual(run(peak, adjusted)["top"], [dict(key="test", max=11)])

        # A single observation per key makes the old sums numerically
        # identical to the old peaks. They remain different contracts.
        a, b = 2**53, 2**53 + 1

        def events(n):
            return b"".join((json.dumps(dict(account=k, units=v))+"\n").encode()
                            for k, v in [(a, a), (b, n)])

        keys = group_keys_sha256(dict(account=a), dict(account=b))
        base = ('jsonl.max_by(.account:int,.units,all)\njsonl.require_range(.groups,2,2)\n'
                f'jsonl.require_group_keys("{keys}")\n'
                'jsonl.report("quote_wide")')
        previous = run(base, events(a))
        rule = """r = jsonl.read(run)
g = jsonl.max_by(r,.account:int,.units,1)
larger = jsonl.above(g,.max,same_metric($prior))
answer = await llm.analyze(larger,"positions")
return report(run,larger,answer)"""
        raw = events(b)
        self.fixture.write_bytes(raw)
        job = dict(id="peak", input=self.fixture.name, input_sha256=sha256(raw).hexdigest())
        host = MCP(self.args)
        self.addCleanup(host.close)

        def check(report):
            text = json.dumps(report, separators=(",", ":"))
            args = ["prior@" + sha256(text.encode()).hexdigest() + "=" + text]
            return host.tool("check", script=rule, args=args, requests=[job], pin=True)

        # The old period declared a hard ceiling. Rounding its peak up
        # to the new observation would otherwise hide a real increase.
        ceiling = 2**53 + 3
        limited = run(f"jsonl.require_range(.units,0,{ceiling})\n" + base, events(ceiling))
        peak, other = limited["top"]
        rounded = str(int(float(peak["max"])))
        self.assertEqual(rounded, str(ceiling + 1))
        damaged = dict(limited, top=[dict(peak, max=rounded), other])
        approved = check(limited)
        with self.assertRaisesRegex(ValueError, "reference max"):
            check(damaged)
        bad = "prior=" + json.dumps(damaged)
        self.assertIn("reference max", self.cli("check", "-e", rule, "--arg", bad, code=1)["error"])
        self.assertEqual(check(limited), approved)

        one, two = previous["top"]
        for stale in [run(base.replace("max_by", "sum_by"), events(a)),
                      dict(previous, value="refund"), dict(previous, max_by="account"),
                      dict(previous, require_sum=dict(min=0, max=10)),
                      dict(previous, require_groups=dict(min=0, max=1)),
                      dict(previous, require_groups=[2, 2]),
                      dict(previous, group_keys_sha256="0"*64),
                      dict(previous, change_keys_sha256=dict(increases="0"*64)),
                      dict(previous, top=[dict(one, key=str(b+1)), two]),
                      dict(previous, top=[dict(one, max=a), two]),
                      dict(previous, top=[dict(one, sum=str(a)), two]),
                      dict(previous, top=[one]), dict(previous, limit=2)]:
            with self.assertRaises(ValueError):
                check(stale)
        pin = check(previous)
        ticket, = pin["requests"]
        host.tool("submit", **job, request=ticket["request"], program_sha256=pin["program_sha256"],
                  receipt_only=True)
        host.close()
        saved = self.cli("show", job["id"], "--request", ticket["request"])
        self.assertEqual(saved["summary"]["top"], [
            dict(key=str(b), max=str(b), thresholds=dict(max=str(a)))])
        reply = review_by_keys(ticket, saved, [dict(account=b)])
        receipt = self.cli("resolve", job["id"], ticket["request"], reply["answer"],
                           "--review-sha256", reply["review_sha256"], "--confirm-review")
        self.assertEqual(confirmed_items(reply, saved, receipt), saved["summary"]["top"])
        if shutil.which("node"):
            self.javascript("peak_handoff", json.dumps([ticket, saved, reply, receipt]).encode())

    def test_same_metric_handoff(self):
        from hashlib import sha256

        def files(name, project):
            lines = (ROOT / "examples" / (name + ".jsonl")).read_bytes().splitlines()
            return b"".join((json.dumps(dict(json.loads(line), project=str(project))) + "\n").encode()
                            for line in lines)

        a, b = 2**53, 2**53 + 1
        previous = files("files", b) + files("files-grown", a)
        current = files("files-grown", b) + files("files-grown", a)
        (self.inputs / "now.jsonl").write_bytes(current)
        make = """jsonl.read("quote_wide")
jsonl.equals(.project, $id: int)
jsonl.sum_by(.extension, .bytes, all)
jsonl.report("quote_wide")"""
        reports = [sp.check_output([*self.args, "run", "-e", make, "--arg", f"id={i}"],
                                   input=previous) for i in (b, a)]
        # The two complete reports have identical keys and different owners.
        # A JS host can select the other one even with exact JSON strings.
        if shutil.which("node"):
            selected = self.javascript("same_metric_handoff", b"[" + b",".join(reports) + b"]")
            bad, good = selected.decode().splitlines()
        else:
            self.assertEqual(float(a), float(b))
            good, bad = [r.decode().strip() for r in reports]
        self.assertEqual([json.loads(good), json.loads(bad)], list(map(json.loads, reports)))
        script = """r = jsonl.read(run, "quote_wide")
p = jsonl.equals(r, .project, $id: int)
g = jsonl.group_by(p, .extension, .bytes, growth_rate(.sum), 1)
more = jsonl.above(g, .sum, same_metric($prior))
review = jsonl.above(more, .growth_rate, ratio(1, 2))
reply = await llm.analyze(review)
return report(run, review, reply)"""
        job = dict(id="review", input="now.jsonl", input_sha256=sha256(current).hexdigest())
        m = MCP(self.args)
        self.addCleanup(m.close)

        def check(report, rule=script):
            return m.tool("check", script=rule, args=["prior=" + report, f"id={b}"],
                          requests=[job], pin=True)

        pin = check(good)
        receipt, = pin["requests"]
        key = pin["program_sha256"]
        ref = dict(same_metric=True, groups=4, sha256=sha256(good.encode()).hexdigest())
        self.assertEqual(pin["plan"]["per_group"][0]["reference"], ref)
        self.assertEqual(self.cli("check", "-e", script, "--pin", "--arg", "prior=" + good,
                                  "--arg", f"id={b}")["program_sha256"], key)
        loose = check(good, script.replace("same_metric", "per_group"))
        self.assertNotEqual(loose["requests"], pin["requests"])
        # Both operands can agree on the wrong project. The separately
        # approved request must still reject that otherwise valid plan.
        other = m.tool("check", script=script, args=["prior=" + bad, f"id={a}"],
                       requests=[job], pin=True)
        self.assertNotEqual(other["requests"], pin["requests"])
        with self.assertRaisesRegex(ValueError, "request does not match"):
            m.tool("submit", **job, request=receipt["request"], program_sha256=other["program_sha256"])
        with self.assertRaisesRegex(ValueError, "same_metric requires matching equals_int"):
            check(bad)
        with self.assertRaisesRegex(ValueError, "same_metric requires matching equals_int"):
            m.tool("submit", **job, script=script, args=["prior=" + bad, f"id={b}"])
        self.assertIn("job not found", self.cli("show", "review", code=1)["error"])
        self.assertEqual(check(good), pin)
        result = m.tool("submit", **job, request=receipt["request"], program_sha256=key)
        self.assertEqual(result["state"], "waiting")
        self.assertEqual(result["summary"]["top"],
                         [dict(key="js", count=2, sum=10240, thresholds=dict(sum=6144))])
        m.close()

        again = MCP(self.args)
        self.addCleanup(again.close)
        stored = again.tool("show", **receipt)
        self.assertEqual(stored, self.cli("show", "review", "--request", receipt["request"]))
        self.assertEqual(stored["summary"]["per_group"][0]["reference"], ref)
        self.assertEqual(stored["summary"], result["summary"])
        self.assertTrue(again.tool("resolve", **receipt, answer="checked")["committed"])

    def test_growth_rate_handoff(self):
        from hashlib import sha256

        # Both JSON integers are exact in binary64. Even a comparison
        # by multiplication loses the one-unit difference here.
        base = 5_404_319_552_844_597
        above = (3 * base + 1) // 2
        self.assertEqual(above / base - 1, .5)
        self.assertEqual(2.0 * above, 3.0 * base)
        self.assertGreater(2 * above, 3 * base)
        a, b = 2**53, 2**53 + 1

        def encode(pairs):
            return b"".join((json.dumps(dict(id=i, bytes=n)) + "\n").encode()
                            for i, n in pairs)

        previous = encode([(a, 6_000_000_000_000_000), (b, base)])
        make = 'jsonl.sum_by(.id:int,.bytes,all)\njsonl.report("quote_wide")'
        report = sp.check_output([*self.args, "run", "-e", make], input=previous)
        arg = "prior=" + through_binary64(report).decode().strip()
        script = """r = jsonl.read(run, "quote_wide")
g = jsonl.group_by(r, .id:int, .bytes, growth_rate(.sum), reject_split_ties(1))
higher = jsonl.above(g, .sum, per_group($prior))
review = jsonl.above(higher, .growth_rate, ratio(1, $scale))
reply = await llm.analyze(review)
return report(run, review, reply)"""
        jobs = []
        for name, amount in [("under", above - 1), ("over", above)]:
            data = encode([(str(a), 9_000_000_000_000_000), (str(b), amount)])
            path = self.inputs / (name + ".jsonl")
            path.write_bytes(data)
            jobs.append(dict(id=name, input=path.name, input_sha256=sha256(data).hexdigest()))

        m = MCP(self.args)
        self.addCleanup(m.close)
        different = m.tool("check", script=script, args=[arg, "scale=3"], requests=jobs, pin=True)
        pin = m.tool("check", script=script, args=[arg, "scale=2"], requests=jobs, pin=True)
        key = pin["program_sha256"]
        self.assertNotEqual(key, different["program_sha256"])
        self.assertEqual(key, self.cli("check", "--pin", "-e", script, "--arg", arg,
                                       "--arg", "scale=2")["program_sha256"])
        self.assertEqual(pin["plan"]["rank_by"], {"growth_rate": "sum"})
        cutoff = dict(above=dict(numerator=1, denominator=2))
        self.assertEqual(pin["plan"]["min_growth_rate"], cutoff)
        with self.assertRaisesRegex(ValueError, "request does not match"):
            m.tool("submit", **jobs[0], program_sha256=key,
                   request=different["requests"][0]["request"])
        for job, receipt, state in zip(jobs, pin["requests"], ["done", "waiting"], strict=True):
            result = m.tool("submit", **job, request=receipt["request"], program_sha256=key)
            self.assertEqual(result["state"], state)
            self.assertEqual(result["summary"]["groups"], int(state == "waiting"))
            self.assertEqual(result["summary"]["min_growth_rate"], cutoff)
        m.close()

        again = MCP(self.args)
        self.addCleanup(again.close)
        saved, = again.tool("pending", details=True)["items"]
        receipt = pin["requests"][1]
        self.assertEqual(saved, again.tool("show", **receipt))
        self.assertEqual(saved, self.cli("show", "over"))
        self.assertEqual(saved["summary"]["top"],
                         [dict(key=str(b), count=1, sum=above, thresholds=dict(sum=base))])
        self.assertTrue(again.tool("resolve", **receipt, answer="review growth")["committed"])

    def test_excess_rank_before_wait(self):
        from hashlib import sha256

        # All values and sums are safe JSON integers. Dividing first loses
        # the distinction between growth by 2/3 and growth by 3/4.
        q = 2**50
        self.assertEqual((q+1) - (3*q+1)/3, (q+1) - (4*q+1)/4)
        def encode(pairs):
            return b"".join((json.dumps(dict(service=s, ns=v))+"\n").encode()
                            for s, v in pairs)
        past = encode((s, q+int(i == 0)) for s, n in [("a", 3), ("b", 3), ("z", 4)] for i in range(n))
        base = 'jsonl.group_by(.service,.ns,.mean,all)\njsonl.report("quote_wide")'
        prior = sp.check_output([*self.args, "run", "-e", base], input=past)
        arg = "old="+through_binary64(prior).decode().strip()
        script = """rows = jsonl.read(run)
g = jsonl.group_by(rows, .service, .ns, excess(.mean), reject_split_ties(1))
review = jsonl.above(g, .mean, per_group($old))
reply = await llm.analyze(review)
return report(run, review, reply)"""
        jobs = []
        for name, increases in [("unchanged", ""), ("tied", "ab"), ("growth", "az")]:
            data = encode((s, q+int(s in increases)) for s in "abz")
            (self.inputs/(name+".jsonl")).write_bytes(data)
            jobs.append(dict(id=name, input=name+".jsonl", input_sha256=sha256(data).hexdigest()))
        m = MCP(self.args)
        self.addCleanup(m.close)
        pin = m.tool("check", script=script, args=[arg], requests=jobs, pin=True)
        key = pin["program_sha256"]
        self.assertEqual(self.cli("check", "--pin", "-e", script, "--arg", arg)["program_sha256"], key)
        self.assertEqual(pin["plan"]["rank_by"], {"excess":"mean"})
        self.assertEqual(pin["output_integers"], "quote_wide")
        def submit(index):
            return m.tool("submit", **jobs[index], request=pin["requests"][index]["request"], program_sha256=key)

        unchanged = submit(0)
        self.assertEqual((unchanged["state"], unchanged["summary"]["groups"]), ("done", 0))
        with self.assertRaisesRegex(ValueError, r"limit splits a tie on excess\(\.mean\)"):
            submit(1)
        self.assertIn("job not found", self.cli("show", "tied", code=1)["error"])
        self.assertEqual(m.tool("status")["waiting"], 0)
        result = submit(2)
        self.assertEqual(result["state"], "waiting")
        self.assertEqual(result["summary"]["top"], [dict(key="z", sum=q+1, count=1,
                         thresholds=dict(mean=dict(numerator=4*q+1, denominator=4)))])
        m.close()
        reader = MCP(self.args)
        self.addCleanup(reader.close)
        receipt = pin["requests"][-1]
        saved, = reader.tool("pending", details=True)["items"]
        self.assertEqual(saved["summary"], result["summary"])
        self.assertEqual(saved, reader.tool("show", **receipt))
        self.assertEqual(saved, self.cli("show", "growth"))
        self.assertTrue(reader.tool("resolve", **receipt, answer="review z")["committed"])

    def test_approve_arguments_before_script_choice(self):
        from hashlib import sha256

        # The build is approved before a host picks which report to run.
        build = str(2**53 + 1)
        earlier = str(int(float(build)))
        self.assertNotEqual(earlier, build)
        raw = b"".join((json.dumps(dict(build=k, tool=tool, units=n)) + "\n").encode()
                       for k, tool, n in [(earlier, "old", 0), (build, "new", 7)])
        (self.inputs / "both.jsonl").write_bytes(raw)
        ordinary = "id=" + build
        prefix = "id@" + sha256(build.encode()).hexdigest() + "="
        safe, changed = prefix + build, prefix + earlier
        source = """r = jsonl.read(run, "quote_wide")
b = jsonl.equals(r, .build, $id: int)
g = jsonl.sum_by(b, .tool, .units, 1)
over = jsonl.above(g, .sum, 0)
reply = await llm.analyze(over)
return report(run, over, reply, "quote_wide")"""
        rule = self.home / "build.mica"
        rule.write_text(source)
        jobs = [dict(id=k, input="both.jsonl", input_sha256=sha256(raw).hexdigest())
                for k in ("usage", "review")]
        path = self.home / "jobs.json"
        path.write_text(json.dumps(jobs))
        m = MCP(self.args)
        self.addCleanup(m.close)
        pin = m.tool("check", script=source, args=[ordinary], pin=True, requests=jobs)
        self.assertEqual(self.cli("check", rule, "--arg", safe, "--pin", "--requests", path), pin)
        key = pin["program_sha256"]
        error = "argument $id SHA-256 mismatch"
        for name, pos in [("check", [rule]), ("submit", ["usage", "both.jsonl", "--script", rule]),
                          ("batch", [path, "--script", rule])]:
            self.assertEqual(self.cli(name, *pos, "--arg", changed, code=1), {"error": error})
        for name, kw in [("check", dict(pin=True, requests=jobs)), ("submit", jobs[0]), ("batch", dict(jobs=jobs))]:
            with self.assertRaises(ValueError) as failed:
                m.tool(name, script=source, args=[changed], **kw)
            self.assertEqual(str(failed.exception), error)
        with self.assertRaisesRegex(ValueError, "no matching pinned report"):
            m.tool("submit", **jobs[0], program_sha256=key)
        for job in jobs:
            self.assertIn("job not found", self.cli("show", job["id"], code=1)["error"])
        self.assertEqual(m.tool("check", script=source, args=[safe], pin=True, requests=jobs), pin)
        checked = [dict(job, **receipt) for job, receipt in zip(jobs, pin["requests"])]
        batch = m.tool("batch", jobs=checked, workers=1, program_sha256=key)
        self.assertEqual((batch["created"], batch["errors"]), (2, 0))
        self.assertEqual([r["state"] for r in batch["items"]], ["waiting", "waiting"])
        m.close()
        again = MCP(self.args)
        self.addCleanup(again.close)
        retry = again.tool("batch", jobs=checked, script=source, args=[ordinary], workers=1)
        self.assertEqual((retry["created"], retry["errors"]), (0, 0))
        for receipt in pin["requests"]:
            result = again.tool("show", **receipt)
            self.assertEqual(result["summary"]["top"], [dict(key="new", sum=7)])
            self.assertTrue(again.tool("resolve", **receipt, answer="review current build")["committed"])
        self.assertEqual(again.tool("status")["waiting"], 0)

    def test_complete_reference_handoff(self):
        from hashlib import sha256
        q = 2**53
        make = 'jsonl.require_unique(.id:int)\njsonl.sum_by(.id:int,.cap,all)\njsonl.report("quote_wide")'
        data = b"".join((json.dumps(dict(id=k, cap=v))+"\n").encode()
                        for k,v in [(q+1,q+7),(q,q+9)])
        raw = sp.check_output([*self.args, "run", "-e", make], input=data)
        approved = sha256(raw.rstrip(b"\n")).hexdigest()
        prior = through_binary64(raw).decode().strip()
        self.assertEqual([r["key"] for r in json.loads(prior)["top"]], [str(q), str(q+1)])
        # Two distinct identifiers become the same binary64 map key.
        self.assertEqual(float(q+1), float(q))
        rows = b"".join((json.dumps(dict(id=str(k), used=str(v)))+"\n").encode()
                        for k,v in [(q+1,q+8),(q,q+9)])
        (self.inputs/"now.jsonl").write_bytes(rows)
        job = dict(id="over", input="now.jsonl", input_sha256=sha256(rows).hexdigest())
        script = """r = jsonl.read(run, "quote_wide")
g = jsonl.sum_by(r, .id:int, .used, 1)
over = jsonl.above(g, .sum, per_group($caps))
reply = await llm.analyze(over)
return report(run, over, reply)"""
        arg = "caps="+prior
        m = MCP(self.args)
        self.addCleanup(m.close)
        pin = m.tool("check", script=script, args=[arg], requests=[job], pin=True)
        expected, = pin["requests"]
        key = pin["program_sha256"]
        self.assertEqual(pin["output_integers"], "quote_wide")
        ref = dict(groups=2, sha256=sha256(prior.encode()).hexdigest())
        self.assertEqual(pin["plan"]["per_group"],
                         [dict(measure="sum", bound=dict(above="$caps"), reference=ref)])
        self.assertEqual(self.cli("check", "-e", script, "--arg", arg, "--pin")["program_sha256"], key)
        # A host formatting just the totals with String(Number(value))
        # produces two well-formed wide strings, both for the wrong amount.
        rounded = json.loads(prior)
        for item in rounded["top"]:
            item["sum"] = str(int(float(item["sum"])))
        self.assertEqual([r["sum"] for r in rounded["top"]], [str(q+8), str(q+8)])
        changed = "caps=" + json.dumps(rounded, separators=(",", ":"))
        sync = 'jsonl.read("quote_wide")\njsonl.sum_by(.id:int,.used,1)\njsonl.above(.sum,per_group($caps))'
        wrong = sp.check_output([*self.args, "run", "-e", sync, "--arg", changed], input=rows)
        self.assertEqual(json.loads(wrong)["top"], [
            dict(key=str(q), sum=str(q+9), thresholds=dict(sum=str(q+8)))])
        checked = f"caps@{approved}=" + prior
        damaged = changed.replace("caps=", f"caps@{approved}=", 1)
        for consumer in [sync, sync.replace("sum_by(.id:int,.used,1)", "group_by(.id:int,.used,excess(.sum),all)")]:
            proc = sp.run([*self.args, "run", "-e", consumer, "--arg", damaged],
                          input=rows, capture_output=True)
            self.assertEqual((proc.returncode, proc.stdout), (1, b""))
            self.assertEqual(json.loads(proc.stderr), {"error": "argument $caps SHA-256 mismatch"})
            result = sp.check_output([*self.args, "run", "-e", consumer, "--arg", checked], input=rows)
            self.assertEqual([item["key"] for item in json.loads(result)["top"]], [str(q+1)])
        with self.assertRaisesRegex(ValueError, r"argument \$caps SHA-256 mismatch"):
            m.tool("check", script=script, args=[damaged], requests=[job], pin=True)
        self.assertEqual(m.tool("check", script=script, args=[checked], requests=[job], pin=True), pin)
        other = m.tool("check", script=script, args=[changed], requests=[job], pin=True)
        self.assertNotEqual(other["plan"]["per_group"][0]["reference"]["sha256"], ref["sha256"])
        self.assertNotEqual(other["requests"], pin["requests"])
        self.assertNotEqual(other["program_sha256"], key)
        with self.assertRaisesRegex(ValueError, "request does not match"):
            m.tool("submit", **job, program_sha256=other["program_sha256"], request=expected["request"])
        self.assertEqual(m.tool("check", script=script, args=[arg], requests=[job], pin=True), pin)
        path = self.home/"review.mica"
        path.write_text(script)
        self.assertIn("program SHA-256 mismatch",
                      self.cli("submit", "changed", "now.jsonl", "--script", path,
                               "--arg", changed, "--program-sha256", key, code=1)["error"])
        for i, bad in enumerate([rows.splitlines()[0], rows.replace(str(q+1).encode(),str(q+2).encode())]):
            (self.inputs/"bad.jsonl").write_bytes(bad)
            with self.assertRaisesRegex(ValueError, "per_group"):
                m.tool("submit", id=f"bad{i}", input="bad.jsonl", program_sha256=key)
        self.assertEqual(m.tool("status")["waiting"], 0)
        saved = m.tool("submit", **job, request=expected["request"], program_sha256=key)
        self.assertEqual(saved["state"], "waiting")
        self.assertEqual(saved["summary"]["top"],
                         [dict(key=str(q+1),sum=str(q+8),thresholds=dict(sum=str(q+7)))])
        self.assertEqual(saved["summary"]["per_group"], pin["plan"]["per_group"])
        self.assertNotIn(str(q+9), json.dumps(saved["summary"]))
        self.assertTrue(saved.pop("created"))
        m.close()
        reader = MCP(self.args)
        self.addCleanup(reader.close)
        self.assertEqual(reader.tool("show", **expected), saved)
        self.assertEqual(self.cli("show", job["id"]), saved)
        self.assertTrue(reader.tool("resolve", **expected, answer="review account")["committed"])

    def test_short_review_receipts(self):
        from hashlib import sha256
        q = 2**53
        rule = "jsonl.sum_by(.tool, .units, 1)\njsonl.above(.sum, $budget)\nawait llm.analyze()"
        path = self.home / "review.mica"
        path.write_text(rule)
        def part(name, units):
            data = (json.dumps(dict(tool="build",units=units))+"\n").encode()
            (self.inputs/name).write_bytes(data)
            return dict(input=name, input_sha256=sha256(data).hexdigest())
        first, last = part("one.jsonl",q-1), part("two.jsonl",2)
        jobs = [dict(id="under",**first), dict(id="over",input=[first,last])]
        manifest = self.home / "parts.json"
        manifest.write_text(json.dumps(jobs[1]["input"]))
        params = [f"budget={q}"]
        session = MCP(self.args)
        self.addCleanup(session.close)
        pin = session.tool("check",script=rule,args=params,requests=jobs,pin=True)
        self.assertTrue(pin["plan"]["wait"])
        self.assertEqual(pin["plan"]["output_integers"],"quote_wide")
        key = pin["program_sha256"]
        self.assertIn("cannot wait", self.cli("run",path,"--arg",params[0],code=1)["error"])
        skip, review = pin["requests"]
        for wrong in [None,1,"true"]:
            with self.assertRaises(ValueError):
                session.tool("submit", **jobs[0], receipt_only=wrong, program_sha256=key)
        self.assertEqual(session.tool("submit",**jobs[0],request=skip["request"],program_sha256=key,receipt_only=True),
                         dict(skip,state="done",created=True))
        flags = ["--script",path,"--arg",params[0],"--parts",manifest,"--program-sha256",key]
        self.assertIn("request",self.cli("submit","over",*flags,"--request",skip["request"],
                                         "--receipt-only",code=1)["error"])
        receipt = self.cli("submit","over",*flags,"--request",review["request"],"--receipt-only")
        self.assertEqual(receipt,dict(review,state="waiting",created=True))
        call = dict(**jobs[1],request=review["request"],program_sha256=key)
        self.assertEqual(session.tool("submit",**call,receipt_only=True),dict(receipt,created=False))
        self.assertEqual(session.tool("submit",**call,receipt_only=False),session.tool("submit",**call))
        session.close()
        saved = self.cli("show","over","--request",review["request"])
        self.assertEqual(saved["summary"]["top"],[dict(key="build",sum=str(q+1))])
        self.assertEqual(saved["summary"]["min_total"],dict(above=str(q)))
        self.assertTrue(self.cli("resolve","over",review["request"],"accepted")["committed"])
        self.assertEqual(self.cli("submit","over",*flags,"--receipt-only"),
                         dict(review,state="done",created=False))
        self.assertEqual(self.cli("show","over")["answer"],"accepted")
        # A shorter response still verifies the same input on replay.
        part("two.jsonl",1)
        self.assertIn("mismatch", self.cli("submit","over",*flags,"--receipt-only",code=1)["error"])

    def test_group_share_handoff(self):
        from hashlib import sha256
        # Each individual sum is safe in binary64, even the larger one.
        # Adding them first rounds up by one and erases a strict majority.
        n = 2**52 + 2
        self.assertEqual(float(n) / (float(n) + float(n-1)), 0.5)
        self.assertGreater(2*n, n+(n-1))
        jobs, reports = [], []
        for name, other in [("equal",n),("more",n-1)]:
            raw = (f'{{"tool":"build","units":{n}}}\n'
                   f'{{"tool":"lint","units":{other}}}\n').encode()
            path = self.inputs/(name+".jsonl")
            path.write_bytes(raw)
            jobs.append(dict(id=name, input=path.name, input_sha256=sha256(raw).hexdigest()))
            reports.append(sp.check_output([*self.args, "run", "-e", "jsonl.sum_by(.tool,.units,1)"], input=raw))
        self.assertEqual(reports[0], reports[1])
        rule = """r = jsonl.read(run)
g = jsonl.sum_by(r,.tool,.units,1)
u = jsonl.above(g,share(.sum),ratio(1,$den))
a = await llm.analyze(u)
return report(run,u,a)"""
        m = MCP(self.args)
        self.addCleanup(m.close)
        pin = m.tool("check", script=rule, args=["den=2"], pin=True, requests=jobs)
        self.assertEqual(pin["plan"]["min_sum_share"], dict(above=dict(numerator=1,denominator=2)))
        self.assertEqual(pin["output_integers"], "quote_wide")
        self.assertEqual(self.cli("check", "-e", rule, "--arg", "den=2", "--pin")["plan"], pin["plan"])
        for job, ticket, state in zip(jobs, pin["requests"], ["done","waiting"], strict=True):
            result = m.tool("submit", **job, request=ticket["request"], program_sha256=pin["program_sha256"])
            self.assertEqual(result["state"], state)
            summary = result["summary"]
            self.assertEqual(summary["top"], [] if state == "done" else [dict(key="build",sum=n)])
            self.assertEqual(summary["total_sum"], str(2*n - int(state == "waiting")))
            self.assertEqual(json.loads(through_binary64(json.dumps(summary).encode())), summary)
        m.close()

        reader = MCP(self.args)
        self.addCleanup(reader.close)
        saved, = reader.tool("pending", details=True)["items"]
        self.assertEqual(saved["summary"], summary)
        def reply(total):
            reviewed = dict(summary, total_sum=total)
            review = [ticket["id"], ticket["request"], reviewed, "build"]
            digest = sha256(json.dumps(review, sort_keys=True, separators=(",",":")).encode()).hexdigest()
            return reader.tool("resolve", **ticket, answer="build", review_sha256=digest)
        with self.assertRaisesRegex(ValueError, "review"):
            reply(str(int(float(summary["total_sum"]))))
        self.assertTrue(reply(summary["total_sum"])["committed"])
        self.assertFalse(reply(summary["total_sum"])["committed"])

    def test_upper_share_handoff(self):
        from hashlib import sha256
        from reuse import review_job_reply

        # Even the total is safe. Floating division admits a, one unit
        # past the limit when the two sides are scaled by ten.
        sizes = [900719925474099, 900719925474098, 7205759403792792]
        raw = b"".join((json.dumps(dict(edge=k, size=n))+"\n").encode()
                       for k,n in zip("abz", sizes, strict=True))
        self.assertLess(sum(sizes), 2**53)
        self.assertEqual(sizes[0] / sum(sizes), 0.1)
        self.assertEqual(10*sizes[0] - sum(sizes), 1)
        def run(script, data):
            return sp.check_output([*self.args, "run", "-e", script], input=data)
        cap = "jsonl.sum_by(.edge,.size,1)\njsonl.at_most(share(.sum),ratio(1,10))"
        out = json.loads(run(cap, raw))
        self.assertEqual(out["total_sum"], sum(sizes))
        self.assertEqual(out["top"], [dict(key="b", sum=sizes[1])])

        # An adjustment with no duration still changes the denominator.
        # Even all surviving groups plus the matched row count are identical.
        rows = (ROOT/"examples/usage.jsonl").read_bytes()
        changed = rows.replace(b'"units":-2', b'"units":10')
        source = ("jsonl.group_by(.stage,.duration_ms,.sum,all,count_if(.units > 0))\n"
                  "jsonl.at_least(.sum,1)")
        self.assertEqual(run(source, rows), run(source, changed))
        rule = (source.replace(",all,", ",1,") +
                "\njsonl.at_most(share(.count),ratio($n,$d))\nawait llm.analyze()")
        jobs = []
        for name,data in [("first",rows), ("second",changed)]:
            path = self.inputs/f"{name}.jsonl"
            path.write_bytes(data)
            jobs.append(dict(id=name,input=path.name,input_sha256=sha256(data).hexdigest()))
        m = MCP(self.args)
        self.addCleanup(m.close)
        args = ["n=1","d=3"]
        other = m.tool("check", script=rule.replace("at_most","below"), args=args, requests=jobs, pin=True)
        pin = m.tool("check", script=rule, args=args, requests=jobs, pin=True)
        self.assertNotEqual(pin["program_sha256"], other["program_sha256"])
        self.assertNotEqual(pin["requests"], other["requests"])
        limit = dict(numerator=1,denominator=3)
        self.assertEqual(pin["plan"]["max_count_share"], limit)
        self.assertEqual(other["plan"]["max_count_share"], dict(below=limit))
        self.assertEqual(pin["output_integers"], "quote_wide")
        self.assertEqual(pin["plan"], self.cli("check","-e",rule,"--arg",args[0],"--arg",args[1],"--pin")["plan"])
        for job,ticket,state in zip(jobs,pin["requests"],("done","waiting"),strict=True):
            receipt = m.tool("submit", **job, request=ticket["request"],
                             program_sha256=pin["program_sha256"], receipt_only=True)
            self.assertEqual(receipt["state"], state)
        m.close()
        reader = MCP(self.args)
        self.addCleanup(reader.close)
        first, second = [reader.tool("show", **t)["summary"] for t in pin["requests"]]
        self.assertEqual((first["total_count"],first["top"]),(5,[]))
        self.assertEqual((second["total_count"],second["top"]),(6,[dict(key="compile",count=2,sum=200)]))
        row, = reader.tool("pending",details=True)["items"]
        self.assertEqual(row["summary"], second)
        altered = dict(row, summary=dict(second, max_count_share=dict(below=limit)))
        with self.assertRaisesRegex(ValueError, "review"):
            reader.tool("resolve", **review_job_reply(altered, "compile"))
        for committed in (True,False):
            reply = reader.tool("resolve", **review_job_reply(row, "compile"))
            self.assertEqual(reply["committed"], committed)

    def test_top_ranges_before_wait(self):
        from hashlib import sha256
        from reuse import review_job_reply

        # One byte outside the selected set changes the decision. Binary64
        # division would accept the same two nodes on both inputs.
        base = ("jsonl.sum_by(.edge,.bytes,2)\n"
                "jsonl.at_most(share(.sum),ratio(1,10))")
        guard = "\njsonl.require_range(share(top(.sum)),0,ratio(1,$d))"
        script = base+guard+"\nawait llm.analyze()"
        jobs, outputs = [], []
        for n in (9007199254740989,9007199254740990):
            values = [450359962737050,450359962737049]
            values.append(n-sum(values))
            raw = b"".join((json.dumps(dict(edge=k,bytes=v))+"\n").encode()
                           for k,v in zip("abz",values,strict=True))
            out = sp.check_output([*self.args,"run","--top-only","-e",base],input=raw)
            outputs.append(out)
            amount = sum(i["sum"] for i in json.loads(out))
            self.assertEqual(amount/n,0.1)
            self.assertEqual(amount*10<=n,len(jobs)==1)
            proc = sp.run([*self.args,"run","--top-only","-e",base+guard,"--arg","d=10"],
                          input=raw,capture_output=True)
            if not jobs:
                self.assertEqual((proc.returncode,proc.stdout),(1,b""))
                self.assertIn(b"share(top(.sum))",proc.stderr)
            else:
                self.assertEqual((proc.returncode,proc.stdout),(0,out))
            name = f"edge{len(jobs)}"
            path = self.inputs/(name+".jsonl")
            path.write_bytes(raw)
            jobs.append(dict(id=name,input=path.name,input_sha256=sha256(raw).hexdigest()))
        self.assertEqual(outputs[0],outputs[1])

        m = MCP(self.args)
        self.addCleanup(m.close)
        def check(d):
            return m.tool("check",script=script,args=[f"d={d}"],requests=jobs,pin=True)
        other = check(9)
        pin = check(10)
        self.assertNotEqual(other["program_sha256"],pin["program_sha256"])
        self.assertNotEqual(other["requests"],pin["requests"])
        self.assertEqual(pin["plan"]["require_top"],[dict(sum_share=dict(min=0,max=dict(numerator=1,denominator=10)))])
        self.assertEqual(pin["plan"],self.cli("check","--pin","-e",script,"--arg","d=10")["plan"])
        def submit(i):
            return m.tool("submit",**jobs[i],request=pin["requests"][i]["request"],
                          program_sha256=pin["program_sha256"],receipt_only=True)
        with self.assertRaisesRegex(ValueError,r"share\(top\(\.sum\)\)"):
            submit(0)
        self.assertEqual((m.tool("status")["waiting"],m.tool("status")["done"]),(0,0))
        self.assertEqual(submit(1)["state"],"waiting")
        m.close()
        reader = MCP(self.args)
        self.addCleanup(reader.close)
        ticket = pin["requests"][1]
        job = reader.tool("show",**ticket)
        summary = job["summary"]
        self.assertEqual(summary["require_top"],pin["plan"]["require_top"])
        self.assertEqual(summary["top"],json.loads(outputs[1]))
        self.assertEqual((summary["top_sum"],summary["total_sum"]),(amount,10*amount))
        altered = dict(job,summary=dict(summary,total_sum=10*amount-1))
        with self.assertRaisesRegex(ValueError,"review"):
            reader.tool("resolve",**review_job_reply(altered,"a,b"))
        for committed in (True,False):
            self.assertEqual(reader.tool("resolve",**review_job_reply(job,"a,b"))["committed"],committed)

        # A full program checks the same list before delivery. Only the
        # combined size and its cap need quotes here.
        full = ("r = jsonl.read(run)\ng = jsonl.sum_by(r,.edge,.bytes,2)\n"
                "c = jsonl.require_range(g,top(.sum),0,$cap)\nreturn report(run,c)")
        wide = b'{"edge":"a","bytes":4503599627370496}\n{"edge":"b","bytes":4503599627370497}\n'
        args = [*self.args,"run","-e",full,"--arg"]
        fail = sp.run([*args,f"cap={2**53}"],input=wide,capture_output=True)
        self.assertEqual((fail.returncode,fail.stdout),(1,b""))
        data = sp.check_output([*args,f"cap={2**53+1}"],input=wide)
        result = json.loads(through_binary64(data))
        self.assertEqual(result["top_sum"],str(2**53+1))
        self.assertEqual(result["require_top"],[dict(sum=dict(min=0,max=str(2**53+1)))])

    def test_fixed_and_group_minima(self):
        from hashlib import sha256
        q = 2**53
        # An invisible runner-up crosses the cutoff by one unit.
        jobs, top = [], []
        base = "jsonl.group_by(.tool,.units,excess(.sum),1)\njsonl.above(.sum,per_group(.budget))"
        for name, total in [("equal", q), ("over", q+1)]:
            rows = [dict(tool="lint", units=q, budget=q-3),
                    dict(tool="build", units=total, budget=q-1)]
            raw = b"".join((json.dumps(row)+"\n").encode() for row in rows)
            top.append(sp.check_output([*self.args, "run", "-e", base], input=raw))
            path = self.inputs/(name+".jsonl")
            path.write_bytes(raw)
            jobs.append(dict(id=name, input=path.name, input_sha256=sha256(raw).hexdigest()))
        self.assertEqual(top[0], top[1])
        self.assertEqual(json.loads(top[0])["top"][0]["key"], "lint")
        rule = """r = jsonl.read(run)
g = jsonl.group_by(r,.tool,.units,excess(.sum),1)
over = jsonl.above(g,.sum,per_group(.budget))
review = jsonl.above(over,.sum,$floor)
reply = await llm.analyze(review)
return report(run,review,reply,"quote_wide")"""
        m = MCP(self.args)
        self.addCleanup(m.close)
        pin = m.tool("check", script=rule, args=[f"floor={q}"], requests=jobs, pin=True)
        self.assertEqual(pin["plan"]["min_sum"], dict(above=str(q)))
        self.assertEqual(pin["plan"]["per_group"], [dict(measure="sum", bound=dict(above="budget"))])
        for job, receipt, state in zip(jobs, pin["requests"], ["done","waiting"], strict=True):
            issued = m.tool("submit", **job, request=receipt["request"], program_sha256=pin["program_sha256"])
            self.assertEqual(issued["state"], state)
            report = issued["summary"]
            self.assertEqual(report["min_sum"], pin["plan"]["min_sum"])
            self.assertEqual(report["top"], [] if state == "done" else
                             [dict(key="build", count=1, sum=str(q+1), thresholds=dict(sum=q-1))])
            self.assertEqual(json.loads(through_binary64(json.dumps(report).encode())), report)
        m.close()
        self.assertEqual(self.cli("show", "over", "--request", receipt["request"])["summary"], report)
        self.assertEqual(self.cli("status")["waiting"], 1)

        # Largest rise in slow share among groups now above one half.
        now = (ROOT/"examples/latency.jsonl").read_bytes()
        old = [("auth",40), ("auth",45), ("auth",45), ("cart",90), ("cart",10)]
        rows = [dict(period="old", signature=k, duration_ms=ms) for k, ms in old]
        rows.extend(dict(json.loads(row), period="now") for row in now.splitlines())
        data = b"".join((json.dumps(row)+"\n").encode() for row in rows)
        compare = """jsonl.equals(.period,"now")
jsonl.group_by(.signature,indicator(.duration_ms >= 80),excess(.mean),1)
jsonl.above(.mean,same_metric(.period == "old"))"""
        def first(src):
            return json.loads(sp.check_output([*self.args, "run", "-e", src], input=data))["top"][0]
        self.assertEqual(first(compare)["key"], "auth")
        self.assertEqual(first(compare+"\njsonl.above(.mean,ratio(1,2))"),
                         dict(key="cart", count=3, sum=2, thresholds=dict(mean=dict(numerator=1, denominator=2))))

    def test_per_group_reference_handoff(self):
        from hashlib import sha256
        base = "jsonl.group_by(.signature, indicator(.duration_ms >= 80), .mean, 1)"
        threshold = "\njsonl.above(.mean, per_group(ratio(.target, 100)))"
        data = [json.loads(line) for line in (ROOT/"examples/latency.jsonl").read_bytes().splitlines()]
        raw = b"".join((json.dumps(dict(row, target=30 if row["signature"] == "auth" else 70))
                        +"\n").encode() for row in data)
        self.assertEqual(json.loads(sp.check_output([*self.args, "run", "-e", base],
                                                    input=raw))["top"][0]["key"], "cart")
        report = json.loads(sp.check_output([*self.args, "run", "-e", base+threshold], input=raw))
        self.assertEqual(report["top"], [dict(key="auth", count=3, sum=1,
                         thresholds=dict(mean=dict(numerator=30, denominator=100)))])

        # Quoted old totals come from the host's baseline for the same key.
        # A higher mean does not imply an increase, and binary64 loses 1/12.
        script = """r = jsonl.read(run, "quote_wide")
g = jsonl.group_by(r, .tool, .ns, .mean, 1)
review = jsonl.above(g, .mean, per_group(ratio(.old_sum, .old_count)))
reply = await llm.analyze(review)
return report(run, review, reply, "quote_wide")"""
        q = 2**52
        jobs = []
        for i, values in enumerate([[q+1, q], [q+1, q+1]]):
            name = f"part{i}.jsonl"
            rows = [dict(tool="unchanged", ns=values[0], old_sum=str(2*q+2), old_count=2),
                    dict(tool="slower", ns=values[1], old_sum=str(4*q+1), old_count=4)]
            if i:
                rows.append(dict(rows[1], ns=q))
            encoded = b"".join((json.dumps(r)+"\n").encode() for r in rows)
            (self.inputs/name).write_bytes(encoded)
            jobs.append(dict(input=name, input_sha256=sha256(encoded).hexdigest()))
        job = dict(id="delta", input=jobs)
        m = MCP(self.args)
        self.addCleanup(m.close)
        pin = m.tool("check", script=script, pin=True, requests=[job])
        self.assertEqual(pin["plan"]["per_group"], [dict(measure="mean", bound=dict(above="old_sum"),
                         denominator=dict(field="old_count"))])
        receipt, = pin["requests"]
        issued = m.tool("submit", **job, request=receipt["request"], program_sha256=pin["program_sha256"])
        self.assertEqual(issued["state"], "waiting")
        m.close()
        saved = self.cli("show", receipt["id"], "--request", receipt["request"])
        self.assertEqual(dict(saved, created=True), issued)
        self.assertEqual(saved["summary"]["top"], [dict(key="slower", count=3, sum=str(3*q+1),
                         thresholds=dict(mean=dict(numerator=str(4*q+1), denominator=4)))])
        self.assertEqual(float(3*q+1) / 3, float(4*q+1) / 4)
        self.assertEqual((3*q+1)*4 - (4*q+1)*3, 1)
        if shutil.which("node"):
            self.javascript("per_group_reference_handoff", json.dumps(saved).encode())

    def test_per_call_budget_handoff(self):
        from hashlib import sha256
        lines = (ROOT/"examples/latency.jsonl").read_bytes().splitlines()
        limits = [90, 40, 40, 80, 80, 80]
        rows = [dict(json.loads(line), budget_ms=limit)
                for line, limit in zip(lines, limits, strict=True)]
        raw = b"".join((json.dumps(r)+"\n").encode() for r in rows)
        fixed = """jsonl.group_by(.signature, indicator(.duration_ms >= 80), .mean, all)
jsonl.above(.mean, ratio(1,2))"""
        original = sp.check_output([*self.args, "run", "--top-only", "-e", fixed], input=raw)
        self.assertEqual(json.loads(original), [dict(key="cart", sum=2, count=3)])
        source = 'jsonl.select(.signature:text, .duration_ms:int, .budget_ms:int, "counted")'
        over = 'jsonl.above(.duration_ms, .budget_ms)\n' + source
        rule = """r = jsonl.read(run, "counted")
g = jsonl.group_by(r, .signature, indicator(.duration_ms > .budget_ms), .mean, all)
review = jsonl.above(g, .mean, ratio(1,2))
reply = await llm.analyze(review)
return report(run, review, reply)"""
        m = MCP(self.args)
        self.addCleanup(m.close)
        # A contradictory rule must not complete as if every call were on time.
        cycle = """jsonl.above(.duration_ms,.budget_ms)
jsonl.at_least(.budget_ms,.warn_ms)
jsonl.at_least(.warn_ms,.duration_ms)
jsonl.count_by(.signature,1)
await llm.analyze()"""
        message = self.cli("check", "--pin", "-e", cycle, code=1)["error"]
        self.assertIn("line 1, argument 1", message)
        self.assertIn(".duration_ms > .budget_ms >= .warn_ms >= .duration_ms", message)
        path = self.inputs / "limits.jsonl"
        path.write_text('{"signature":"auth","duration_ms":90,"budget_ms":90,"warn_ms":90}\n')
        with self.assertRaisesRegex(ValueError, "row filter cannot match"):
            m.tool("check", script=cycle, pin=True)
        with self.assertRaisesRegex(ValueError, "row filter cannot match"):
            m.tool("submit", id="limits", input=path.name, script=cycle)
        with self.assertRaisesRegex(ValueError, "job not found"):
            m.tool("show", id="limits")

        # The lower and upper endpoints meet. An overrun cannot reach review.
        cap = """jsonl.require_range(.duration_ms,0,$max)
jsonl.require_range(.budget_ms,90,150)
jsonl.above(.duration_ms,.budget_ms)
jsonl.count_by(.signature,1)
await llm.analyze()"""
        fixed = cap.replace("$max", "90")
        message = self.cli("check", "--pin", "-e", fixed, code=1)["error"]
        self.assertIn("line 3, argument 1", message)
        self.assertIn(".duration_ms >= 91", message)
        self.assertIn("maximum is 90", message)
        with self.assertRaisesRegex(ValueError, "row filter cannot match"):
            m.tool("submit", id="cap", input=path.name, script=cap, args=["max=90"])
        with self.assertRaisesRegex(ValueError, "job not found"):
            m.tool("show", id="cap")
        allowed = m.tool("check", script=cap, args=["max=91"], pin=True)
        self.assertEqual(allowed, self.cli("check", "--pin", "-e", cap, "--arg", "max=91"))
        self.assertEqual(allowed["plan"], self.cli("check", "--pin", "-e", cap.replace("$max", "91"))["plan"])
        empty = m.tool("submit", id="cap", input=path.name, program_sha256=allowed["program_sha256"])
        self.assertEqual((empty["state"], empty["summary"]["top"]), ("done", []))

        # A valid rule can still have no hits, or wait on a tie at the limit.
        valid = cycle.replace("jsonl.at_least(.warn_ms,.duration_ms)\n", "")
        empty = m.tool("submit", id="limits", input=path.name, script=valid)
        self.assertEqual((empty["state"], empty["summary"]["top"]), ("done", []))
        inclusive = cycle.replace("above", "at_least")
        pinned = m.tool("check", script=inclusive, pin=True)
        self.assertEqual(pinned, self.cli("check", "--pin", "-e", inclusive))
        tied = m.tool("submit", id="tie", input=path.name, program_sha256=pinned["program_sha256"])
        self.assertEqual((tied["state"], tied["summary"]["top"]), ("waiting", [dict(key="auth", count=1)]))
        m.tool("resolve", id="tie", request=tied["request"], answer="checked")

        sender = self.home/"forward.mica"
        sender.write_text(over)
        command = ["check", "--from-select", sender, "--preserve-matches", "--pin", "-e", rule]
        self.assertIn("may discard downstream matches", self.cli(*command, code=1)["error"])
        with self.assertRaisesRegex(ValueError, "may discard downstream matches"):
            m.tool("check", from_select=dict(script=over, preserve_matches=True), script=rule)
        sender.write_text(source)
        pair = m.tool("check", from_select=dict(script=source, preserve_matches=True), script=rule, pin=True)
        self.assertEqual(pair, self.cli(*command))
        delivered = sp.check_output([*self.args, "run", "-e", source], input=raw)
        (self.inputs/"budget.jsonl").write_bytes(delivered)
        job = dict(id="review", input="budget.jsonl", input_sha256=sha256(delivered).hexdigest())
        pin = m.tool("check", script=rule, pin=True, requests=[job])
        self.assertEqual(pin["program_sha256"], pair["consumer"]["program_sha256"])
        expected = dict(compare_int=dict(field="duration_ms", op="above", other="budget_ms"))
        self.assertEqual(pin["plan"]["indicator"], expected)
        receipt, = pin["requests"]
        first = m.tool("submit", **job, request=receipt["request"], program_sha256=pin["program_sha256"])
        self.assertEqual(first["state"], "waiting")
        self.assertEqual(first["summary"]["top"], [dict(key="auth", sum=2, count=3)])
        self.assertEqual(first["summary"]["matched"], 6)
        m.close()
        again = MCP(self.args)
        self.addCleanup(again.close)
        self.assertEqual(again.tool("show", **receipt)["summary"]["indicator"], expected)
        changed = rule.replace("> .budget_ms", ">= .budget_ms")
        other = again.tool("check", script=changed, pin=True, requests=[job])
        self.assertNotEqual(pin["program_sha256"], other["program_sha256"])
        self.assertNotEqual(receipt, other["requests"][0])
        with self.assertRaisesRegex(ValueError, "different input or program"):
            again.tool("submit", **job, program_sha256=other["program_sha256"])
        self.assertEqual(again.tool("submit", **job, script=rule), dict(first, created=False))
        for committed in (True, False):
            self.assertIs(again.tool("resolve", **receipt, answer="checked")["committed"], committed)

    def test_column_comparison_after_forwarding(self):
        def run(script, records):
            return sp.check_output([*self.args, "run", "-e", script], input=records)

        def encode(rows):
            return b"".join((json.dumps(row)+"\n").encode() for row in rows)

        # The host pairs two complete inventories by path before comparison.
        def files(name):
            rs = list(map(json.loads, (ROOT/"examples"/name).read_bytes().splitlines()))
            index = {r["path"]: r for r in rs}
            self.assertEqual(len(index), len(rs))
            return index

        old, new = files("files.jsonl"), files("files-grown.jsonl")
        self.assertEqual(old.keys(), new.keys())
        raw = encode(dict(r, previous=old[path]["bytes"]) for path, r in new.items())
        growth = """jsonl.group_by(.extension,.bytes,.sum,all,count_if(.bytes > .previous))
jsonl.above(.count,0)"""
        self.assertEqual(json.loads(run(growth, raw))["top"], [dict(key="js", sum=10240, count=1)])
        changed = "jsonl.above(.bytes,.previous)\njsonl.sum_by(.extension,.bytes,all)"
        self.assertEqual(json.loads(run(changed, raw))["top"], [dict(key="js", sum=8192)])
        q = 2**53
        records = encode([dict(tool="build", units=q+1, cap=q)]*2 +
                         [dict(tool="lint", units=q, cap=q), dict(tool="lint", units=q, cap=q-1)])
        source = "jsonl.select(.tool:text,.units:int,.cap:int)"
        check = """jsonl.group_by(.tool,indicator(.units > .cap),.mean,all)
jsonl.above(.mean,ratio(1,2))"""
        ordinary = through_binary64(run(source, records))
        self.assertEqual(json.loads(run(check, ordinary))["top"], [])
        protected = through_binary64(run(source[:-1]+', "quote_wide")', records))
        receiver = 'jsonl.read("quote_wide")\n' + check
        self.assertEqual(json.loads(run(receiver, protected))["top"], [dict(key="build", sum=2, count=2)])
        bad = sp.run([*self.args, "run", "-e", receiver], input=ordinary, capture_output=True)
        self.assertEqual((bad.returncode, bad.stdout), (1, b""))

    def test_partial_share_bounds(self):
        # A host mixed a cumulative hit count with the size of a single part.
        # Checking either column against its overall maximum misses 2 out of 1.
        rows = (ROOT/"examples/latency.jsonl").read_bytes().splitlines(keepends=True)
        script = "jsonl.group_by(.signature,indicator(.duration_ms >= 80),.count,all)"

        def partial(part):
            out = sp.check_output([*self.args, "run", "-e", script], input=b"".join(part))
            return next(r for r in json.loads(out)["top"] if r["key"] == "cart")

        a, b = partial(rows[:4]), partial(rows[4:])
        self.assertEqual((a["sum"], a["count"], b["sum"], b["count"]), (1, 1, 1, 2))
        rule = """jsonl.group_by(.key,totals(.sum,.count),.mean,all)
jsonl.above(.mean,ratio(7,10))"""
        guarded = "jsonl.require_range(.sum,$floor,.count)\n" + rule

        def data(x, y):
            return (json.dumps(x) + "\n" + json.dumps(y) + "\n").encode()

        wrong = data(dict(a, sum=2), b)
        args = [*self.args, "run", "--top-only", "-e"]
        legacy = "jsonl.require_range(.sum,0,2)\njsonl.require_range(.count,1,3)\n" + rule
        false_alarm = [dict(key="cart", count=3, sum=3)]
        self.assertEqual(json.loads(sp.check_output([*args, legacy], input=wrong)), false_alarm)
        cmd = [*args, guarded, "--arg", "floor=0"]
        rejected = sp.run(cmd, input=wrong, capture_output=True)
        self.assertEqual((rejected.returncode, rejected.stdout), (1, b""))
        self.assertIn(".sum exceeds .count", json.loads(rejected.stderr)["error"])
        self.assertEqual(json.loads(sp.check_output(cmd, input=data(a, b))), [])
        # Mixing the same cumulative value into the larger part is plausible.
        # No range check can establish that the reports cover disjoint events.
        self.assertEqual(json.loads(sp.check_output(cmd, input=data(a, dict(b, sum=2)))), false_alarm)

    def test_window_columns_before_wait(self):
        n = 1700000000000000000
        forward = ('jsonl.select(.build:int,.stage:text,.at:int,.start:int,.end:int,'
                   '"quote_wide","counted")')
        rule = """r = jsonl.read(run,"quote_wide","counted")
valid = jsonl.require_range(r,.at,.start,.end)
current = jsonl.equals(valid,.build,42)
g = jsonl.count_by(current,.stage,1)
reply = await llm.analyze(g)
return report(run,g,reply)"""

        def events(when):
            data = [dict(build=41, stage="publish", start=n-1, at=n, end=n),
                    dict(build=42, stage="publish", start=n+1, at=when, end=n+10)]
            raw = b"".join((json.dumps(r)+"\n").encode() for r in data)
            selected = sp.check_output([*self.args, "run", "-e", forward], input=raw)
            return through_binary64(selected)

        ok, early, late = events(n+1), events(n), events(n+11)
        self.assertEqual(int(float(n+1)), n)
        self.assertEqual(float(n+11), float(n+10))
        self.assertNotEqual(ok, early)
        client = MCP(self.args)
        self.addCleanup(client.close)
        sender = dict(script=forward, preserve_matches=True)
        with self.assertRaisesRegex(ValueError, r"unknown field \.deadline"):
            client.tool("check", from_select=sender, script=rule.replace(".end)", ".deadline)"))
        pair = client.tool("check", from_select=sender, script=rule, pin=True)
        pin = client.tool("check", script=rule, pin=True)
        self.assertEqual(pair["consumer"], pin)
        self.assertEqual(pin, self.cli("check", "--pin", "-e", rule))
        guards = [dict(field="at", min=dict(field="start"), max=dict(field="end"))]
        self.assertEqual(pin["plan"]["require_ranges"], guards)
        job = dict(id="window", input="window.jsonl", program_sha256=pin["program_sha256"])
        path = self.inputs/job["input"]
        for inp, message in [(early, r"\.start exceeds \.at"), (late, r"\.at exceeds \.end")]:
            path.write_bytes(inp)
            with self.assertRaisesRegex(ValueError, message):
                client.tool("submit", **job)
            self.assertIn("job not found", self.cli("show", "window", code=1)["error"])
        path.write_bytes(ok)
        waiting = client.tool("submit", **job)
        self.assertEqual(waiting["state"], "waiting")
        self.assertEqual(waiting["summary"]["top"], [dict(key="publish", count=1)])
        client.close()
        again = MCP(self.args)
        self.addCleanup(again.close)
        expected = dict(id="window", request=waiting["request"])
        self.assertEqual(again.tool("show", **expected)["summary"]["require_ranges"], guards)
        for first in (True, False):
            self.assertIs(again.tool("resolve", **expected, answer="checked")["committed"], first)

    def test_integer_group_handoff(self):
        edge = 2**53 + 1
        flag = "--quote-wide-ints"
        select = 'jsonl.select(.account: int, .tool: text, .units: int, "counted")'
        review = """r = jsonl.read(run, "quote_wide", "counted")
s = jsonl.sum_by(r, [.account: int, .tool], .units, all)
ready = jsonl.at_least(s, .sum, 9)
reply = await llm.analyze(ready)
return report(run, ready, reply)"""
        text = review.replace(".account: int", ".account")
        mixed = [dict(field="account", kind="int"), dict(field="tool", kind="text")]
        one = dict(account=edge, tool="build", units=6)
        two = dict(one, account=edge-1, units=4)

        def part(name, row):
            raw = (json.dumps(row) + "\n").encode()
            sent = sp.check_output([*self.args, flag, "run", "-e", select], input=raw)
            (self.inputs/name).write_bytes(through_binary64(sent))
            return dict(input=name)

        first = part("one.jsonl", one)
        other = part("other.jsonl", two)
        same = part("same.jsonl", dict(two, account=edge))
        client = MCP([*self.args, flag])
        self.addCleanup(client.close)
        producer = dict(script=select, quote_wide_ints=True, preserve_matches=True)
        pair = client.tool("check", script=review, from_select=producer, pin=True)
        self.assertEqual(pair["consumer"]["plan"]["sum_by"], mixed)
        with self.assertRaisesRegex(ValueError, "is int, used as text"):
            client.tool("check", script=text, from_select=producer)
        rule = client.tool("check", script=review, pin=True)
        self.assertEqual(rule, pair["consumer"])
        key = rule["program_sha256"]
        split = client.tool("submit", id="split", input=[first, other], program_sha256=key)
        self.assertEqual((split["state"], split["summary"]["top"]), ("done", []))
        job = dict(id="together", input=[first, same])
        result = client.tool("submit", **job, program_sha256=key)
        self.assertEqual(result["state"], "waiting")
        self.assertEqual(result["summary"]["top"], [dict(key=[str(edge), "build"], sum=10)])
        self.assertEqual(result["summary"]["sum_by"], mixed)
        # Identical quoted key bytes can have different meanings. The summary
        # and approval must retain the declared types even across restarts.
        old = client.tool("check", script=text, pin=True)
        self.assertNotEqual(key, old["program_sha256"])
        labels = client.tool("submit", id="labels", input=job["input"],
                             program_sha256=old["program_sha256"])
        self.assertEqual(labels["summary"]["top"], result["summary"]["top"])
        self.assertEqual(labels["summary"]["sum_by"], ["account", "tool"])
        client.close()
        for record, expected in [(result, edge), (labels, str(edge))]:
            shown = self.cli("show", record["id"])
            self.assertEqual(shown["summary"]["top"][0]["key"], [expected, "build"])
            self.assertEqual(shown["request"], record["request"])
        again = MCP([*self.args, flag])
        self.addCleanup(again.close)
        self.assertEqual(again.tool("submit", **job, script=review), dict(result, created=False))
        with self.assertRaisesRegex(ValueError, "different input or program"):
            again.tool("submit", **job, script=text)
        for record in (result, labels):
            for expected in [True, False]:
                reply = again.tool("resolve", id=record["id"], request=record["request"], answer="reviewed")
                self.assertEqual(reply["committed"], expected)

    def test_partial_totals_handoff(self):
        # The two pieces of build have means 100 and 0. Their original
        # three observations average 200/3 and pass the 60 ms threshold.
        lines = (ROOT/"examples/usage.jsonl").read_bytes().splitlines(keepends=True)
        source = 'jsonl.group_by(.tool, .duration_ms, .count, all)\njsonl.report("quote_wide")'
        pieces = []
        for i, rows in enumerate((lines[:3], lines[3:])):
            report = json.loads(sp.check_output([*self.args, "run", "-e", source], input=b"".join(rows)))
            self.assertEqual(len(report["top"]), report["groups"])
            name = f"part{i}.jsonl"
            data = [*report["top"], ["rows", report["groups"]]]
            (self.inputs/name).write_text("".join(json.dumps(row)+"\n" for row in data))
            pieces.append(dict(input=name))
        rule = """r = jsonl.read(run, "quote_wide", "counted")
g = jsonl.group_by(r, .key, totals(.sum, .count), .mean, 1)
sample = jsonl.at_least(g, .count, 2)
over = jsonl.at_least(sample, .mean, $minimum)
reply = await llm.analyze(over)
return report(run, over, reply, "quote_wide")"""
        client = MCP(self.args)
        self.addCleanup(client.close)
        for minimum, state in [(60, "waiting"), (67, "done")]:
            args = [f"minimum={minimum}"]
            pin = client.tool("check", script=rule, args=args, pin=True)
            self.assertEqual(pin, self.cli("check", "--pin", "-e", rule, "--arg", args[0]))
            self.assertEqual(pin["plan"]["totals"], dict(sum="sum", count="count"))
            result = client.tool("submit", input=pieces, id=f"cut{minimum}", program_sha256=pin["program_sha256"])
            self.assertEqual(result["state"], state)
            summary = result["summary"]
            self.assertEqual((summary["rows"], summary["matched"]), (5, 5))
            original = source.splitlines()[0].replace(".count, all", ".mean, 1")
            original += f"\njsonl.at_least(.count,2)\njsonl.at_least(.mean,{minimum})"
            direct = json.loads(sp.check_output([*self.args, "run", "-e", original], input=b"".join(lines)))
            self.assertEqual(summary["top"], direct["top"])
            if minimum == 60:
                self.assertEqual(summary["top"], [dict(key="build", sum=200, count=3)])
                expected = dict(id=result["id"], request=result["request"])
        client.close()
        again = MCP(self.args)
        self.addCleanup(again.close)
        self.assertEqual(again.tool("pending")["items"], [expected])
        replay = again.tool("submit", **expected, script=rule, input=pieces, args=["minimum=60"])
        self.assertFalse(replay["created"])
        for first in (True, False):
            self.assertIs(again.tool("resolve", **expected, answer="checked")["committed"], first)
        (self.inputs/"part1.jsonl").write_text('{"key":"ignored","sum":0,"count":0}\n["rows",1]\n')
        with self.assertRaisesRegex(ValueError, "totals count"):
            again.tool("submit", id="bad", input=pieces, script=rule, args=["minimum=60"])
        self.assertIn("job not found", self.cli("show", "bad", code=1)["error"])

    def test_partial_plan_handoff(self):
        sender = ROOT/"examples/size-partials.mica"
        writer = sender.read_text()
        reader = ('jsonl.read("quote_wide","counted")\n'
                  'jsonl.group_by(.key,totals(.sum,.count),.mean,$k)')
        fields = ".bytes:int, .extension:text"
        upstream = dict(script=writer, args=["min=0"])
        opts = dict(from_partials=upstream, args=["k=1"], fields=fields)
        cli = ["check", "--from-partials", sender, "--from-arg", "min=0", "--fields", fields, "--arg", "k=1"]
        client = MCP(self.args)
        self.addCleanup(client.close)
        for pin in (False, True):
            pair = client.tool("check", **opts, script=reader, pin=pin)
            self.assertEqual(pair, self.cli(*cli, "-e", reader, *(["--pin"] if pin else [])))
        self.assertEqual(pair["from_partials"], self.cli("check", "--pin", sender, "--arg", "min=0"))
        self.assertEqual(pair["consumer"], self.cli("check", "--pin", "-e", reader, "--arg", "k=1"))
        # Both permutations have integer operands. On positive sizes even
        # the reversed counts look valid, but the ranking is inverted.
        parts = (ROOT/"examples/files.jsonl").read_bytes().splitlines(keepends=True)
        records = []
        for part in (parts[:3], parts[3:]):
            output = sp.check_output([*self.args,"run",sender,"--arg","min=0"], input=b"".join(part))
            records.extend(json.loads(output)["top"])
        data = "".join(json.dumps(r)+"\n" for r in [*records, ["rows",len(records)]]).encode()
        def first(script):
            return json.loads(sp.check_output([*self.args,"run","-e",script,"--arg","k=1"],input=data))["top"][0]
        wrong = reader.replace(".sum,.count", ".count,.sum")
        self.assertEqual(first(wrong), dict(key="svg", count=380, sum=1))
        self.assertEqual(first(reader), dict(key="map", count=1, sum=8192))
        for bad, fragment in [
            (wrong, "totals(.sum, .count)"),
            (reader.replace(".key,", ".key:int,"), ".key is text, used as int"),
            (reader.replace("totals(.sum,.count)", ".sum"), "totals(.sum, .count)"),
            (reader.replace("jsonl.group_by", "jsonl.above(.count,1)\njsonl.group_by"), "row filters"),
        ]:
            error = self.cli(*cli, "--pin", "-e", bad, code=1)["error"]
            self.assertIn(fragment, error)
            with self.assertRaises(ValueError) as failure:
                client.tool("check", **opts, script=bad, pin=True)
            self.assertIn(error, str(failure.exception))
        for change in [
            dict(fields=".bytes:text,.extension:text"),
            dict(from_select=dict(script=writer)),
            dict(from_partials=upstream | dict(quote_wide_ints=True)),
            dict(from_partials=upstream | dict(preserve_matches=True)),
            dict(from_partials=upstream | dict(script=writer.replace(", all)",", 1)"))),
            dict(from_partials=[]),
        ]:
            with self.assertRaises(ValueError):
                client.tool("check", **(opts | change), script=reader)
        for flags in [["--from-select",sender], ["--from-quote-wide-ints"], ["--preserve-matches"]]:
            p = sp.run([*self.args,*cli,*flags,"-e",reader],capture_output=True)
            self.assertEqual((p.returncode,p.stdout),(2,b""))
        self.assertEqual(client.tool("status")["done"],0)

        # Even a failed check clears the reusable entry. A successful check
        # without pin must not leave behind the prior consumer either.
        for invalid in (True, False):
            approved = client.tool("check", **opts, script=reader, pin=True)
            if invalid:
                with self.assertRaises(ValueError):
                    client.tool("check", **opts, script=wrong, pin=True)
            else:
                client.tool("check", **opts, script=reader)
            with self.assertRaisesRegex(ValueError,"no matching pinned report"):
                client.tool("submit", id="stale", input="ci.jsonl",
                            program_sha256=approved["consumer"]["program_sha256"])

    def test_pin_partial_producer(self):
        from hashlib import sha256
        src = ROOT/"examples/size-partials.mica"
        writer = src.read_text()
        reader = ('jsonl.read("quote_wide","counted")\n'
                  'jsonl.group_by(.key,totals(.sum,.count),.mean,$k)')
        parts = (ROOT/"examples/files.jsonl").read_bytes().splitlines(keepends=True)
        data = [b"".join(parts[:3]),b"".join(parts[3:])]
        jobs = [dict(id=f"scan-{i}", input=f"file-{i}.jsonl", input_sha256=sha256(raw).hexdigest())
                for i,raw in enumerate(data)]
        manifest = self.home/"approved.json"
        manifest.write_text(json.dumps(jobs))
        cli = ["check","--from-partials",src,"--from-arg","min=0","--arg","k=1","-e",reader]
        checked = self.cli(*cli,"--pin","--from-requests",manifest)
        separate = self.cli("check","--pin",src,"--arg","min=0","--requests",manifest)
        self.assertEqual(checked["from_partials"],separate)
        self.assertEqual(checked["consumer"],self.cli(*cli,"--pin")["consumer"])
        unused = self.home/"unopened"
        checked_without_home = sp.check_output([EXE,"--home",unused,*cli,"--pin","--from-requests",manifest])
        self.assertEqual(json.loads(checked_without_home),checked)
        self.assertFalse(unused.exists())
        for flags in [cli, [*cli,"--pin","--requests",manifest], ["check",src,"--pin"]]:
            cmd = [*self.args,*flags,"--from-requests",manifest]
            p = sp.run(cmd, capture_output=True)
            self.assertEqual((p.returncode,p.stdout),(2,b""))
        m = MCP(self.args)
        self.addCleanup(m.close)
        producer = dict(script=writer,args=["min=0"],requests=jobs)
        options = dict(script=reader,args=["k=1"],from_partials=producer,pin=True)
        digest = separate["program_sha256"]
        # Even failed pair checks revoke the previous pin. Check before
        # creating the input files, including the receiver's column roles.
        for change in [dict(pin=False), dict(requests=jobs),
                       dict(script=reader.replace(".sum,.count",".count,.sum")),
                       *(dict(from_partials=producer | dict(requests=bad)) for bad in
                         (None,{},[],[{}],[jobs[0]]*2,[dict(jobs[0],input_sha256=None)]))]:
            self.assertEqual(m.tool("check",**options),checked)
            with self.assertRaises(ValueError):
                m.tool("check",**(options | change))
            with self.assertRaisesRegex(ValueError,"no matching pinned report"):
                m.tool("submit",**jobs[0],program_sha256=digest)
        self.assertEqual(m.tool("status")["done"],0)
        for job,raw in zip(jobs,data,strict=True):
            (self.inputs/job["input"]).write_bytes(raw)
        both = dict(id="both",input=[dict(input=j["input"],input_sha256=j["input_sha256"]) for j in jobs])
        joint = m.tool("check",**(options | dict(from_partials=dict(producer,requests=[both]))))
        ref, = joint["from_partials"]["requests"]
        with self.assertRaisesRegex(ValueError,"request"):
            m.tool("submit",id="both",input=both["input"][::-1],request=ref["request"],program_sha256=digest)
        self.assertEqual(m.tool("status")["done"],0)
        combined = m.tool("submit",**both,request=ref["request"],program_sha256=digest)
        self.assertEqual(combined["summary"]["rows"],6)
        pair = m.tool("check",**options)
        with self.assertRaisesRegex(ValueError,"no matching pinned report"):
            m.tool("submit",**jobs[0],program_sha256=pair["consumer"]["program_sha256"])
        approved = [dict(job,request=ref["request"])
                    for job,ref in zip(jobs,separate["requests"],strict=True)]
        receipts = m.tool("batch",jobs=approved,workers=2,program_sha256=digest)
        self.assertEqual((receipts["created"],receipts["errors"]),(2,0))
        done = [m.tool("show",**ref) for ref in reversed(separate["requests"])]
        rows = [dict(key=r["key"],sum=r["sum"],count=r["count"])
                for job in reversed(done) for r in job["summary"]["top"]]
        raw = b"".join((json.dumps(r,separators=(",",":"))+"\n").encode()
                       for r in [*rows,["rows",len(rows)]])
        if shutil.which("node"):
            js_output = self.javascript("pin_partial_producer", json.dumps([pair,done,separate]).encode())
            self.assertEqual(js_output,raw)
        (self.inputs/"totals.jsonl").write_bytes(raw)
        target = dict(id="top",input="totals.jsonl",input_sha256=sha256(raw).hexdigest())
        expected = pair["consumer"]["program_sha256"]
        changed = m.tool("check",script=reader,args=["k=2"],pin=True,requests=[target])
        with self.assertRaisesRegex(ValueError,"no matching pinned report"):
            m.tool("submit",**target,request=changed["requests"][0]["request"],program_sha256=expected)
        final = m.tool("check",script=reader,args=["k=1"],pin=True,requests=[target])
        self.assertEqual(final["program_sha256"],expected)
        with self.assertRaisesRegex(ValueError,"no matching pinned report"):
            m.tool("submit",**approved[0],program_sha256=digest)
        result = m.tool("submit",**target,program_sha256=expected,request=final["requests"][0]["request"])
        self.assertEqual(result["summary"]["top"],[dict(key="map",count=1,sum=8192)])
        # The same receiver can use the stored results, even after the batch.
        source = dict(partials=separate["requests"])
        native = m.tool("submit", id="stored-top", input=source, program_sha256=expected)
        self.assertEqual(native["summary"]["top"], result["summary"]["top"])
        # A multi-file job and a different job covering one of its files overlap.
        with self.assertRaisesRegex(ValueError, "same input file"):
            m.tool("submit", id="twice", input=dict(partials=[ref, source["partials"][0]]),
                   program_sha256=expected)

    def test_joint_partial_approval(self):
        from hashlib import sha256
        rows = (ROOT/"examples/usage.jsonl").read_bytes().splitlines(keepends=True)
        writer = 'jsonl.group_by(.tool,.units,.sum,all)\njsonl.report("quote_wide")'
        reader = """r = jsonl.read(run,"quote_wide","counted")
g = jsonl.group_by(r,.key,totals(.sum,.count),.sum,1)
u = jsonl.above(g,.sum,8)
a = await llm.analyze(u)
return report(run,u,a,"quote_wide")"""
        files = {"one": b"".join(rows[:3]), "two": b"".join(rows[3:])}
        files["next"] = files["one"].replace(b'"units":9', b'"units":7')
        jobs = [dict(id=k, input=k+".jsonl", input_sha256=sha256(v).hexdigest())
                for k,v in files.items()]
        source, dest = self.home/"source.mica", self.home/"dest.mica"
        source.write_text(writer)
        dest.write_text(reader)
        manifest = self.home/"jobs.json"
        manifest.write_text(json.dumps(jobs[:2]))
        # Neither check needs the source files or an existing receipt.
        cli = ["check", "--pin", dest, "--from-partials", source,
               "--from-requests", manifest, "--merge-id", "top", "--ttl-seconds", "600"]
        approved = ('jsonl.read("quote_wide","counted")\n'
                    'jsonl.group_by(.key,totals(.sum,.count),.sum,1)\n'
                    'jsonl.above(.sum,8)\nawait llm.analyze()')
        guard = dict(from_same_plan=writer, same_plan=approved)
        m = MCP(self.args)
        self.addCleanup(m.close)
        target = dict(id="top", ttl_seconds=600)
        spec = dict(script=writer, requests=jobs[:2], merge=target)
        def check(**changes):
            return m.tool("check", script=reader, pin=True, from_partials=spec | changes, **guard)
        pair = check()
        self.assertEqual(pair, self.cli(*cli))
        self.assertEqual(pair, self.cli(*cli, "--from-same-plan", writer, "--same-plan", approved))
        up, down = pair["from_partials"], pair["consumer"]
        refs = up["requests"]
        final, = down["requests"]
        tasks = [dict(j, request=r["request"]) for j,r in zip(jobs,refs)]
        batch = dict(jobs=tasks, program_sha256=up["program_sha256"], workers=2)
        submit = dict(**final, ttl_seconds=600, program_sha256=down["program_sha256"],
                      input=dict(partials="checked"))
        # A valid merge can rank latency instead of cost. The consumer
        # digest alone cannot distinguish the two source programs.
        wrong = writer.replace(".units", ".duration_ms")
        unguarded = m.tool("check", script=reader, pin=True, from_partials=dict(spec, script=wrong))
        self.assertEqual(unguarded["consumer"]["program_sha256"], down["program_sha256"])
        self.assertNotEqual(unguarded["consumer"]["requests"], [final])
        self.assertEqual(check(), pair)
        with self.assertRaisesRegex(ValueError, "partial producer: plan differs.*value"):
            check(script=wrong)
        for method, params in [("batch", batch), ("submit", submit)]:
            with self.assertRaisesRegex(ValueError, "no matching pinned report"):
                m.tool(method, **params)
        error = self.cli(*cli, "--from-same-plan", writer,
                         "--same-plan", approved.replace(".sum,8", ".sum,9"), code=1)
        self.assertIn("consumer: plan differs", error["error"])
        for invalid in [None, ["top"], {}, dict(id="one"), dict(target, ttl_seconds=None),
                        dict(target, input="other"), dict(target, ttl_seconds=0)]:
            with self.assertRaises(ValueError):
                check(merge=invalid)
        with self.assertRaises(ValueError):
            check(requests=[jobs[0], dict(jobs[0],id="again")])
        with self.assertRaises(ValueError):
            m.tool("check",script=reader,pin=True,from_partials=dict(script=writer,merge=target))
        for job in jobs:
            (self.inputs/job["input"]).write_bytes(files[job["id"]])
        for method,args in [("batch",batch), ("submit",submit)]:
            with self.assertRaisesRegex(ValueError,"no matching pinned report"):
                m.tool(method,**args)
        self.assertEqual(check(), pair)
        with self.assertRaisesRegex(ValueError, "partial job one"):
            m.tool("submit", **submit)
        # Using the sender digest under the final ID would permanently
        # occupy that ID with a partial, even if the consumer later refused.
        for job in [jobs[0], dict(jobs[0],id="top"), dict(tasks[0],request=refs[1]["request"])]:
            with self.assertRaisesRegex(ValueError, "approved source"):
                m.tool("submit", **job, program_sha256=up["program_sha256"])
        with self.assertRaisesRegex(ValueError, "approved source"):
            m.tool("batch", **dict(batch,jobs=[tasks[0],dict(tasks[1],id="top")]))
        self.assertEqual(m.tool("status")["done"],0)
        self.assertEqual(m.tool("batch", **batch)["created"], 2)
        # A delayed caller must not pick up a replacement approval, even
        # when both programs, the final ID and its TTL are identical.
        other = check(requests=[jobs[2], jobs[1]])
        self.assertEqual(other["consumer"]["program_sha256"],down["program_sha256"])
        self.assertNotEqual(other["consumer"]["requests"], [final])
        with self.assertRaisesRegex(ValueError,"request"):
            m.tool("submit", **submit)
        with self.assertRaisesRegex(ValueError,"request"):
            m.tool("submit", **{k:v for k,v in submit.items() if k != "request"})
        self.assertEqual(check(), pair)
        for change in [dict(id="alt"), dict(ttl_seconds=601), dict(input_sha256="0"*64),
                       dict(input={"partials":"checked","coverage":{}}),
                       dict(input=dict(partials=refs[::-1])), dict(input="one.jsonl")]:
            with self.assertRaises(ValueError):
                m.tool("submit", **(submit | change))
        with self.assertRaisesRegex(ValueError,"mica_submit"):
            m.tool("batch", **dict(batch,program_sha256=down["program_sha256"]))
        self.assertIn("job not found",self.cli("show","top",code=1)["error"])
        result = m.tool("submit", **submit)
        self.assertTrue(result["created"])
        self.assertEqual(result["request"],final["request"])
        self.assertEqual(result["state"],"waiting")
        self.assertEqual(result["summary"]["top"],[dict(key="lint",count=1,sum=9)])
        replay = dict(result, created=False)
        self.assertEqual(m.tool("submit",**submit,receipt_only=True),dict(final,created=False,state="waiting"))
        self.assertEqual(m.tool("submit",**dict(submit,input=dict(partials=refs))),replay)
        m.close()
        again = MCP(self.args)
        self.addCleanup(again.close)
        for method,args in [("batch",batch), ("submit",submit)]:
            with self.assertRaisesRegex(ValueError,"no matching pinned report"):
                again.tool(method,**args)
        manifest.write_text(json.dumps(dict(partials=refs)))
        flags = ["--partials",manifest,"--from-partials",source,"--from-program-sha256",
                 up["program_sha256"],"--program-sha256",down["program_sha256"]]
        self.assertEqual(self.cli("submit","top","--script",dest,*flags,
                                  "--request",final["request"],"--ttl-seconds","600"),replay)
        for once in (True,False):
            self.assertEqual(again.tool("resolve",**final,answer="inspect lint")["committed"],once)

    def test_partial_reference_decision(self):
        from hashlib import sha256
        m = MCP(self.args)
        self.addCleanup(m.close)
        scenarios = [
            ("usage",3,"tool",".units","sum","per_group","lint",
             dict(key="build",count=3,sum=8,thresholds=dict(sum=7))),
            ("latency",4,"signature","indicator(.duration_ms >= 80)","mean","same_metric","cart",
             dict(key="auth",count=3,sum=1,thresholds=dict(mean=dict(numerator=0,denominator=3))))
        ]
        for name,cut,key,value,metric,op,winner,expected in scenarios:
            rows = (ROOT/"examples"/(name+".jsonl")).read_bytes().splitlines(keepends=True)
            writer = f'jsonl.group_by(.{key},{value},.{metric},all)\njsonl.report("quote_wide")'
            if name=="usage":
                previous = [dict(tool=k,budget=n) for k,n in [
                    ("build",7),("test",0),("lint",9),("format, lint",2)]]
                baseline = ('jsonl.require_unique(.tool:text)\njsonl.sum_by(.tool,.budget,all)'
                            '\njsonl.report("quote_wide")')
            else:
                previous = [dict(json.loads(row),duration_ms=n)
                            for row,n in zip(rows,[40,45,45,90,80,10],strict=True)]
                baseline = writer
            def run(code,data,*opts):
                return self.inline(code, data, *opts).decode().strip()
            prior = b"".join(json.dumps(r).encode()+b"\n" for r in previous)
            ref = run(baseline,prior)
            digest = sha256(ref.encode()).hexdigest()
            arg = f"ref@{digest}={ref}"
            # A host comparing only the largest total/share skips review.
            high, = json.loads(run(writer.replace(",all)",",1)"),b"".join(rows)))["top"]
            limit, = [t for t in json.loads(ref)["top"] if t["key"]==winner]
            self.assertEqual(high["key"],winner)
            self.assertEqual(high["sum"]*limit.get("count",1),
                             limit["sum"]*(high["count"] if metric=="mean" else 1))
            reader = f"""r = jsonl.read(run,"quote_wide","counted")
g = jsonl.group_by(r,.key,totals(.sum,.count),excess(.{metric}),1)
u = jsonl.above(g,.{metric},{op}($ref))
a = await llm.analyze(u)
return report(run,u,a,"quote_wide")"""
            local = (f'jsonl.read("quote_wide","counted")\n'
                     f'jsonl.group_by(.key,totals(.sum,.count),excess(.{metric}),1)\n'
                     f'jsonl.above(.{metric},{op}($ref))')
            direct = local.split("\n",1)[1].replace(".key,totals(.sum,.count)",f".{key},{value}")
            truth = json.loads(run(direct,b"".join(rows),"--arg",arg))["top"]
            self.assertEqual(truth,[expected])
            jobs = []
            for suffix,chunk in [("a",rows[:cut]),("b",rows[cut:])]:
                part = name+suffix
                data = b"".join(chunk)
                (self.inputs/(part+".jsonl")).write_bytes(data)
                jobs.append(dict(id=part,input=part+".jsonl",input_sha256=sha256(data).hexdigest()))
            target = "review"+name
            source = dict(script=writer)
            options = dict(script=reader,args=[arg],pin=True,
                           from_partials=dict(source,requests=jobs,merge=dict(id=target)))
            with self.assertRaisesRegex(ValueError,"grouping"):
                m.tool("check", **dict(options,args=["ref="+ref.replace('"'+key+'"','"key"')]))
            with self.assertRaisesRegex(ValueError,"mismatch"):
                m.tool("check", **dict(options,args=[arg+" "]))
            if name=="latency":
                for bad in [writer.replace(">= 80","> 80"),writer.replace(value,".duration_ms")]:
                    with self.assertRaisesRegex(ValueError,"indicator|sum column"):
                        m.tool("check", **dict(options,args=["ref="+run(bad,prior)]))
                with self.assertRaisesRegex(ValueError,"share"):
                    m.tool("check", **dict(options,script=local+"\njsonl.above(.excess,ratio(1,1))"))
                # Compare a saved baseline with the original metric after merging.
                (self.inputs/"prior.jsonl").write_bytes(prior)
                job = m.tool("submit",id="prior",input="prior.jsonl",script=baseline)
                arg = f'ref@report=prior:{job["request"]}'
                options["args"] = [arg]
            else:
                with self.assertRaisesRegex(ValueError,"same sum column"):
                    m.tool("check", **dict(options,script=reader.replace("per_group","same_metric")))
                with self.assertRaisesRegex(ValueError,"reference report"):
                    m.tool("check", **dict(options,script=reader.replace("$ref",".sum"),args=[]))
            pair = m.tool("check",**options)
            # Approve the same rewrite with an inline budget or a saved
            # comparison period. The final request still names the proposal.
            guard = dict(from_same_plan=writer, same_plan=local+"\nawait llm.analyze()", same_args=[arg])
            if name=="latency":
                # Even the right receipt cannot authorize a different comparison.
                changed = dict(options, script=reader.replace("same_metric","per_group"))
                with self.assertRaisesRegex(ValueError, "consumer: plan differs.*per_group"):
                    m.tool("check", **changed, **guard)
            self.assertEqual(m.tool("check", **options, **guard), pair)
            up, down = pair["from_partials"], pair["consumer"]
            metric_source = down["plan"]["totals"]["from_partials"]
            self.assertEqual(metric_source["group_by"],key)
            reference = down["plan"]["per_group"][0]["reference"]
            self.assertEqual(reference["sha256"],digest)
            if name=="latency":
                self.assertEqual(reference["receipt"],dict(id="prior",request=job["request"]))
            else:
                self.assertNotIn("receipt",reference)
            if shutil.which("node") and name=="usage":
                self.javascript("partial_reference_decision", json.dumps(pair).encode())
            tasks = [dict(j,request=r["request"]) for j,r in zip(jobs,up["requests"],strict=True)]
            self.assertEqual(m.tool("batch",jobs=tasks,program_sha256=up["program_sha256"],
                                    workers=2)["created"],2)
            final, = down["requests"]
            submitted = m.tool("submit",**final,input=dict(partials="checked"),
                               program_sha256=down["program_sha256"])
            self.assertEqual(submitted["state"],"waiting")
            self.assertEqual(submitted["summary"]["top"],truth)
            self.assertEqual(submitted["summary"]["totals"],down["plan"]["totals"])
            self.assertEqual(submitted["summary"]["output_integers"],"quote_wide")
            path = self.home/"source.mica"
            path.write_text(writer)
            refs = self.home/"refs.json"
            refs.write_text(json.dumps(dict(partials=up["requests"])))
            self.assertEqual(self.cli("run","-e",local,"--arg",arg,"--partials",refs,
                                     "--from-partials",path),submitted["summary"])
            # With only the consumer pinned, a caller still cannot substitute a
            # forwarded file or batch for the original producer's receipts.
            checked = m.tool("check",script=reader,args=[arg],pin=True,from_partials=source)
            self.assertEqual(checked["consumer"]["program_sha256"],down["program_sha256"])
            with self.assertRaisesRegex(ValueError,"partial receipts"):
                m.tool("submit",**jobs[0],program_sha256=down["program_sha256"])
            with self.assertRaisesRegex(ValueError,"partial receipts"):
                m.tool("batch",jobs=tasks,program_sha256=down["program_sha256"])
            with self.assertRaisesRegex(ValueError,"partial receipts"):
                m.tool("check",script=reader,args=[arg],pin=True,from_partials=source,requests=jobs)
            self.assertEqual(self.cli("show",target,"--request",final["request"])["summary"],
                             submitted["summary"])
            self.assertTrue(m.tool("resolve",**final,answer="verified")["committed"])

    def test_checked_partial_rule(self):
        from hashlib import sha256
        m = MCP(self.args)
        self.addCleanup(m.close)
        source, refs = self.home/"source.mica", self.home/"receipts.json"
        for name,cut,key,value,other,rank,limit,field in [
                ("usage",3,"tool",".units",".duration_ms","sum","8","value"),
                ("usage",3,"tool",".units",None,"sum","8","above"),
                ("latency",4,"signature","indicator(.duration_ms >= 80)",
                 "indicator(.duration_ms > 80)","mean","ratio(1,2)","indicator")]:
            rows = (ROOT/"examples"/(name+".jsonl")).read_bytes().splitlines(keepends=True)
            writer = f'jsonl.group_by(.{key},{value},.{rank},all)\njsonl.report("quote_wide")'
            wrong = writer.replace(value,other) if other else "jsonl.above(.units,0)\n"+writer
            source.write_text(writer)
            reader = f"""jsonl.read("quote_wide","counted")
jsonl.group_by(.key,totals(.sum,.count),.{rank},1)
jsonl.above(.{rank},{limit})
jsonl.report("quote_wide")"""
            jobs = []
            for suffix,chunk in [("a",rows[:cut]), ("b",rows[cut:])]:
                raw = b"".join(chunk)
                part = field+suffix
                (self.inputs/(part+".jsonl")).write_bytes(raw)
                jobs.append(dict(id=part,input=part+".jsonl",input_sha256=sha256(raw).hexdigest()))
            # Each job and receipt is genuine and all reports agree with
            # one another. The entire set describes a different decision.
            pin = m.tool("check",script=wrong,pin=True,requests=jobs)
            tasks = [dict(j,request=r["request"]) for j,r in zip(jobs,pin["requests"])]
            m.tool("batch",jobs=tasks,program_sha256=pin["program_sha256"],workers=2)
            target = dict(id=field,input=dict(partials=pin["requests"]))
            pair = m.tool("check",script=reader,from_partials=dict(script=writer),
                          requests=[target],pin=True)
            plan = pair["consumer"]
            with self.assertRaisesRegex(ValueError,"checked producer at "+field):
                m.tool("submit",**target,program_sha256=plan["program_sha256"],
                       request=plan["requests"][0]["request"])
            refs.write_text(json.dumps(target["input"]))
            error = self.cli("run","-e",reader,"--partials",refs,"--from-partials",source,
                             "--from-program-sha256",pair["from_partials"]["program_sha256"],code=1)
            self.assertIn("checked producer at "+field,error["error"])
            self.assertIn("job not found",self.cli("show",field,code=1)["error"])

    def test_saved_partial_decision(self):
        from hashlib import sha256
        writer = 'jsonl.group_by(.tool,.units,.sum,all)\njsonl.report("quote_wide")'
        reader = """r = jsonl.read(run,"quote_wide","counted")
g = jsonl.group_by(r,.key,totals(.sum,.count),.sum,1)
u = jsonl.above(g,.sum,0)
a = await llm.analyze(u)
return report(run,u,a,"quote_wide")"""
        local = ('jsonl.read("quote_wide","counted")\njsonl.group_by(.key,totals(.sum,.count),.sum,1)'
                 '\njsonl.above(.sum,0)\njsonl.report("quote_wide")')
        jobs = []
        q = 2**53
        for name, values in [("charge", [q - 1, 2]), ("refund", [1 - q, -1])]:
            raw = b"".join((json.dumps(dict(tool="build",units=n))+"\n").encode() for n in values)
            job = dict(id=name, input=name+".jsonl", input_sha256=sha256(raw).hexdigest())
            (self.inputs / job["input"]).write_bytes(raw)
            jobs.append(job)
        m = MCP(self.args)
        self.addCleanup(m.close)
        pair = m.tool("check", script=reader, pin=True, from_partials=dict(script=writer,requests=jobs))
        producer = pair["from_partials"]
        refs = producer["requests"]
        approved = [dict(job, request=r["request"]) for job, r in zip(jobs,refs)]
        batch = m.tool("batch", jobs=approved, workers=2, program_sha256=producer["program_sha256"])
        self.assertEqual(batch["created"], 2)
        source = dict(partials=refs)
        target = dict(id="net",input=source)
        script = self.home / "net.mica"
        script.write_text(reader)
        manifest = self.home / "requests.json"
        manifest.write_text(json.dumps([target]))
        plan = self.cli("check",script,"--pin","--requests",manifest)
        merged, = plan["requests"]
        self.assertEqual(plan["program_sha256"],pair["consumer"]["program_sha256"])
        with self.assertRaisesRegex(ValueError, "totals"):
            m.tool("check",script=reader.replace(".sum,.count",".count,.sum"),pin=True,requests=[target])
        self.assertEqual(m.tool("check",script=reader,pin=True,requests=[target]),plan)
        pin = dict(program_sha256=plan["program_sha256"],**merged)
        missing = dict(partials=[refs[0],dict(refs[1],id="missing")])
        with self.assertRaisesRegex(ValueError,"request does not match"):
            m.tool("submit",**pin,input=missing)
        with self.assertRaisesRegex(ValueError,"partial job missing"):
            m.tool("submit",id="net",input=missing,program_sha256=pin["program_sha256"])
        for invalid in [[], refs[:1], refs[::-1], refs*2, [refs[0],dict(refs[1],request="0"*64)],
                        [list(refs[0].values())]]:
            with self.assertRaises(ValueError):
                m.tool("submit", **pin, input=dict(partials=invalid))
        self.assertIn("job not found",self.cli("show","net",code=1)["error"])
        path = self.home / "approved.json"
        path.write_text(json.dumps(source,sort_keys=True,indent=2))
        digest = sha256(json.dumps(source,separators=(",",":")).encode()).hexdigest()
        # Later files can reuse the names. Only the completed jobs are approved.
        for job in jobs:
            (self.inputs/job["input"]).write_text('{"tool":"next","units":10}\n')
        flags = ["--partials",path,"--input-sha256",digest]
        self.assertIn("mismatch",self.cli("run","-e",local,*flags[:-1],"0"*64,code=1)["error"])
        direct = self.cli("run","-e",local,*flags)
        self.assertEqual(direct["top"], [dict(key="build",count=4,sum=1)])
        job = m.tool("submit",**pin,input=source,input_sha256=digest)
        self.assertTrue(job.pop("created"))
        self.assertEqual(job["input"],dict(partials=["charge","refund"]))
        self.assertEqual((job["state"],job["summary"]),("waiting",direct))
        self.assertEqual(m.tool("pending",details=True)["items"],[job])
        m.close()
        again = MCP(self.args)
        self.addCleanup(again.close)
        self.assertEqual(again.tool("show",**merged),job)
        retry = self.cli("submit","net","--script",script,*flags,"--request",merged["request"])
        self.assertFalse(retry.pop("created"))
        self.assertEqual(retry,job)
        for once in (True,False):
            self.assertEqual(again.tool("resolve",**merged,answer="inspect build")["committed"],once)

    @unittest.skipUnless(shutil.which("node"), "Node.js required for the JavaScript example")
    def test_covered_partial_handoff(self):
        from hashlib import sha256
        base = 2**53-3
        rows = [dict(json.loads(line),offset=base+i)
                for i,line in enumerate((ROOT/"examples/latency.jsonl").read_bytes().splitlines())]
        writer = """jsonl.require_range(.offset,$lo,$hi,"complete")
jsonl.equals(.signature,"cart")
jsonl.group_by(.signature,indicator(.duration_ms >= 80),.count,all)
jsonl.report("quote_wide")"""
        reader = """jsonl.read("quote_wide","counted")
jsonl.group_by(.key,totals(.sum,.count),.mean,all)
jsonl.above(.mean,ratio(7,10))"""
        segments = []
        m = MCP(self.args)
        self.addCleanup(m.close)
        before = m.ident
        for name,lo,hi in [("none",0,2),("one",3,3),("end",4,5),("shift",3,4),("short",4,4)]:
            raw = "".join(json.dumps(row)+"\n" for row in reversed(rows[lo:hi+1])).encode()
            job = dict(id=name,input=name+".jsonl",input_sha256=sha256(raw).hexdigest())
            (self.inputs/job["input"]).write_bytes(raw)
            src = dict(script=writer,args=[f"lo={base+lo}",f"hi={base+hi}"])
            pair = m.tool("check",script=reader,from_partials=dict(src,requests=[job]),pin=True)
            pin = pair["from_partials"]
            ref, = pin["requests"]
            args = dict(job,request=ref["request"],program_sha256=pin["program_sha256"])
            saved = m.tool("submit", **args)
            segments.append(dict(pair=pair,job=saved))
        self.assertEqual(m.ident-before,2*len(segments))
        self.assertEqual(m.tool("submit", **args),dict(saved,created=False))
        m.close()
        again = MCP(self.args)
        self.addCleanup(again.close)
        with self.assertRaisesRegex(ValueError,"no matching pinned report"):
            again.tool("submit",**args)
        for segment in segments:
            ref, = segment["pair"]["from_partials"]["requests"]
            saved = again.tool("show",**ref)
            self.assertEqual(dict(saved,created=True),segment["job"])
        raw = self.javascript("covered_partial_handoff", json.dumps(segments).encode())
        self.assertEqual(json.loads(raw.splitlines()[-1]), ["rows",2])
        digest = segments[0]["pair"]["consumer"]["program_sha256"]
        def review(payload):
            return json.loads(sp.check_output([*self.args,"run","-e",reader,"--program-sha256",digest],
                                              input=payload))["top"]
        # Each segment is valid in isolation. The shifted slice double-counts
        # one slow call and drops one fast call, preserving the total row count.
        wrong = [segments[i]["job"]["summary"]["top"][0] for i in (1,3)]
        self.assertEqual(review(("".join(json.dumps(r)+"\n" for r in wrong)+'["rows",2]\n').encode()),
                         [dict(key="cart",count=3,sum=3)])
        self.assertEqual(review(raw),[])

        # The same stored reports can be read without JS decoding even one
        # key or sum. The caller supplies both endpoints independently.
        refs = [s["pair"]["from_partials"]["requests"][0] for s in segments]
        coverage = dict(field="offset",first=base,last=str(base+5))
        def selection(*indices):
            return dict(partials=[refs[i] for i in indices],coverage=coverage)
        selected = selection(2,0,1)
        target = dict(id="combined",input=selected)
        checked = again.tool("check",script=reader,pin=True,requests=[target])
        self.assertEqual(checked["program_sha256"],digest)
        expected = checked["requests"][0]["request"]
        for damaged in [
            selection(0,1,3), selection(0,1,4), selection(0,2), selection(1,2),
            dict(partials=refs[:3]), dict(selected,coverage=None),
            dict(selected,coverage=[base,str(base+5)]),
            *(dict(selected,coverage=dict(coverage,**bad)) for bad in
              [dict(last=base+5),dict(first=str(base)),dict(field="wrong"),dict(first=base-1)])
        ]:
            with self.assertRaises(ValueError):
                again.tool("submit",id="combined",input=damaged,program_sha256=digest)
        with self.assertRaisesRegex(ValueError,"request does not match"):
            again.tool("submit",id="combined",input=selection(0,1,2),request=expected,program_sha256=digest)
        self.assertIn("job not found",self.cli("show","combined",code=1)["error"])
        digest_list = sha256(json.dumps(selected,separators=(",",":")).encode()).hexdigest()
        complete = again.tool("submit",**target,request=expected,program_sha256=digest,input_sha256=digest_list)
        self.assertEqual(complete["input"],dict(partials=["end","none","one"],coverage=coverage))
        self.assertEqual(complete["summary"]["top"],[])
        self.assertEqual(complete["summary"]["rows"],2)
        self.assertEqual(complete["state"],"done")

    @unittest.skipUnless(shutil.which("node"), "Node.js required for the JavaScript example")
    def test_original_keys_after_merge(self):
        from hashlib import sha256
        from reuse import review_by_keys, review_job_reply, confirmed_items
        q = 2**53
        # Both directions exist and both totals pass the approved spending cap.
        # The host enumerates the requested fields in the opposite order.
        jobs = []
        for i, (forward, reverse) in enumerate([(35,14), (8,7)]):
            rows = [dict(region="west", queue="east", payer=q+1, payee=q, units=forward),
                    dict(region="east", queue="west", payer=q, payee=q+1, units=reverse)]
            raw = "".join(json.dumps(row)+"\n" for row in rows).encode()
            name = f"part{i}.jsonl"
            (self.inputs/name).write_bytes(raw)
            jobs.append(dict(id=f"part{i}", input=name, input_sha256=sha256(raw).hexdigest()))
        cases = [("route", "[.region,.queue]", dict(queue="west",region="east")),
                 ("funds", "[.payer:int,.payee:int]", dict(payee=q+1,payer=q))]
        first = MCP(self.args)
        pending = []
        try:
            for name, group, wanted in cases:
                writer = f'jsonl.group_by({group},.units,.sum,all)\njsonl.report("quote_wide")'
                reader = f"""jsonl.read("quote_wide","counted")
jsonl.group_by({group},totals(.sum,.count),.sum,all)
jsonl.require_range(selected(.sum),1,50)
await llm.analyze("positions")"""
                source = self.home/"sender.mica"
                source.write_text(writer)
                inputs = [dict(j, id=name+j["id"]) for j in jobs]
                approved = dict(script=writer, requests=inputs, merge=dict(id=name))
                left, right = group[1:-1].split(",")
                wrong = reader.replace(group, f"[{right},{left}]")
                with self.assertRaisesRegex(ValueError, "partial key in order"):
                    first.tool("check", script=wrong, pin=True, from_partials=approved)
                pin = first.tool("check", script=reader, pin=True, from_partials=approved)
                up, down = pin["from_partials"], pin["consumer"]
                cli = self.cli("check", "--pin", "--from-partials", source, "-e", reader)
                self.assertEqual(cli["consumer"]["program_sha256"], down["program_sha256"])
                self.assertEqual(down["plan"]["group_by"], up["plan"]["group_by"])
                tasks = [dict(j,request=r["request"]) for j,r in zip(inputs,up["requests"],strict=True)]
                first.tool("batch", jobs=tasks, workers=2, program_sha256=up["program_sha256"])
                ticket, = down["requests"]
                first.tool("submit", **ticket, input=dict(partials="checked"), receipt_only=True,
                           program_sha256=down["program_sha256"])
                forward = reader.split("jsonl.require_range")[0]+'jsonl.report("quote_wide")'
                pending.append((ticket, wanted, pin, forward))
        finally:
            first.close()
        client = MCP(self.args)
        self.addCleanup(client.close)
        for ticket, wanted, pin, forward in pending:
            job = client.tool("show", **ticket)
            summary = job["summary"]
            self.assertEqual(summary["group_by"], pin["from_partials"]["plan"]["group_by"])
            self.assertEqual([e["sum"] for e in summary["top"]], [43,21])
            with self.assertRaises(ValueError):
                review_by_keys(ticket, job, [dict(zip(("key1","key2"), wanted.values()))])
            reply = review_by_keys(ticket, job, [wanted])
            self.assertEqual(reply, review_job_reply(job, [2]))
            ack = client.tool("resolve", **reply, confirm_review=True)
            self.assertEqual(confirmed_items(reply, job, ack), [summary["top"][1]])
            if shutil.which("node"):
                segments = [client.tool("show", **t) for t in pin["from_partials"]["requests"]]
                raw = self.javascript("original_keys_after_merge", json.dumps([pin,segments,ticket,job,reply,ack]).encode())
                fields = list(reversed(wanted))
                keys = [list(json.loads(line).values())[:2] for line in raw.splitlines()[:-1]]
                self.assertEqual(list(json.loads(raw.splitlines()[0])), fields+["sum","count"])
                self.assertEqual(keys, [e["key"] for e in summary["top"]]*2)
                result = json.loads(sp.check_output([*self.args,"run","-e",forward], input=raw))
                self.assertEqual(result["input_bytes"], len(raw))
                self.assertEqual(result["top"], summary["top"])
                self.assertEqual(result["group_by"], summary["group_by"])

    def test_composite_partial_handoff(self):
        from hashlib import sha256
        q = 2**53
        rows = [[("a,b","c",q,9),("a","b,c",q,1),("a,b","c",q+1,5)],
                [("a,b","c",q,-7),("a","b,c",q,8),("a,b","c",q+1,3)]]
        parts = []
        jobs = []
        for i, part in enumerate(rows):
            raw = b"".join((json.dumps(dict(team=t,tool=k,id=n,units=v))+"\n").encode()
                           for t,k,n,v in part)
            name = f"part{i}.jsonl"
            parts.append(raw)
            (self.inputs/name).write_bytes(raw)
            jobs.append(dict(id=f"part{i}", input=name, input_sha256=sha256(raw).hexdigest()))
        keys = group_keys_sha256(dict(team="a,b", tool="c", id=q),
                                 dict(team="a", tool="b,c", id=q),
                                 dict(team="a,b", tool="c", id=q+1))
        writer = ('jsonl.group_by([.team,.tool,.id:int],.units,[.count,.sum],all)\n'
                  f'jsonl.require_group_keys("{keys}")\n'
                  'jsonl.report("quote_wide")')
        reader = """r = jsonl.read(run,"quote_wide","counted")
g = jsonl.group_by(r,[.key1,.key2,.key3:int],totals(.sum,.count),.sum,all)
over = jsonl.at_least(g,.sum,$min)
checked = jsonl.require_group_keys(over,$eligible)
reply = await llm.analyze(checked)
return report(run,checked,reply,"quote_wide")"""
        m = MCP(self.args)
        self.addCleanup(m.close)
        eligible = {10: group_keys_sha256(),
                    8: group_keys_sha256(dict(key1="a", key2="b,c", key3=q),
                                         dict(key1="a,b", key2="c", key3=q+1))}

        def check(n, script=reader, **extra):
            return m.tool("check", script=script, args=[f"min={n}", "eligible="+eligible[n]],
                          from_partials=dict(script=writer),
                          pin=True, **extra)
        with self.assertRaisesRegex(ValueError, "partial key in order"):
            check(10, reader.replace(".key1,.key2", ".key2,.key1"))
        pair = check(10)
        pin = m.tool("check", script=writer, pin=True, requests=jobs)
        self.assertEqual(pair["from_partials"]["program_sha256"],pin["program_sha256"])
        approved = [dict(j, request=e["request"]) for j,e in zip(jobs,pin["requests"],strict=True)]
        result = m.tool("batch", program_sha256=pin["program_sha256"], jobs=approved, workers=2)
        self.assertEqual(result["created"], 2)
        done = [m.tool("show", **e) for e in reversed(pin["requests"])]
        raw = self.javascript("composite_partial_handoff", json.dumps([pin,done,pair]).encode())
        self.assertEqual(json.loads(raw.splitlines()[-1]), ["rows",6])
        (self.inputs/"combined.jsonl").write_bytes(raw)
        previous = None
        for floor,state in [(10,"done"), (8,"waiting")]:
            job = dict(id=f"review{floor}", input="combined.jsonl", input_sha256=sha256(raw).hexdigest())
            pair = check(floor, requests=[job])
            consumer = pair["consumer"]
            for old in [pin["program_sha256"], *([previous] if previous else [])]:
                with self.assertRaisesRegex(ValueError, "no matching pinned report"):
                    m.tool("submit", **job, program_sha256=old)
            ref, = consumer["requests"]
            saved = m.tool("submit", **job, request=ref["request"], program_sha256=consumer["program_sha256"])
            self.assertEqual(saved["state"], state)
            previous = consumer["program_sha256"]
            retry = m.tool("submit", **job, request=ref["request"], program_sha256=previous)
            self.assertEqual(retry, dict(saved, created=False))
            self.assertEqual(saved["summary"]["group_keys_sha256"], eligible[floor])
            # The direct comparison uses all original rows and no segment contract.
            source = ('jsonl.group_by([.team,.tool,.id:int],.units,.sum,all)\n'
                      f'jsonl.at_least(.sum,{floor})\njsonl.report("quote_wide")')
            direct = json.loads(sp.check_output([*self.args, "run", "-e", source], input=b"".join(parts)))
            self.assertEqual(saved["summary"]["top"],direct["top"])
        self.assertEqual(saved["summary"]["top"],[
            dict(key=["a","b,c",str(q)],sum=9,count=2),dict(key=["a,b","c",str(q+1)],sum=8,count=2)])
        m.close()
        again = MCP(self.args)
        self.addCleanup(again.close)
        with self.assertRaisesRegex(ValueError, "no matching pinned report"):
            again.tool("submit", **job, program_sha256=previous)
        self.assertEqual(again.tool("show", **ref)["summary"],saved["summary"])
        for committed in (True, False):
            self.assertIs(again.tool("resolve", **ref, answer="checked")["committed"],committed)

    @unittest.skipUnless(shutil.which("node"), "Node.js required for the JavaScript example")
    def test_partial_node_reader(self):
        from hashlib import sha256
        q = 2**53
        jobs = []
        for i, values in enumerate([[(q, q+1), (q+1, 1)], [(q, -q), (q+1, 1)]]):
            data = b"".join((json.dumps(dict(account=k, units=v))+"\n").encode() for k,v in values)
            file = f"charges{i}.jsonl"
            (self.inputs/file).write_bytes(data)
            jobs.append(dict(id=f"charges{i}", input=file, input_sha256=sha256(data).hexdigest()))
        m = MCP(self.args)
        self.addCleanup(m.close)
        keys = group_keys_sha256(dict(account=q), dict(account=q+1))
        source = ('jsonl.group_by(.account: int,.units,.sum,all)\n'
                  f'jsonl.require_group_keys("{keys}")\n'
                  'jsonl.require_range(.groups,2,2)\njsonl.report("quote_wide")')
        pin = m.tool("check", script=source, pin=True, requests=jobs)
        batch = [dict(job, request=receipt["request"]) for job,receipt in zip(jobs,pin["requests"],strict=True)]
        created = m.tool("batch", program_sha256=pin["program_sha256"], jobs=batch, workers=2)
        self.assertEqual(created["created"], 2)
        actual = [m.tool("show", **e) for e in reversed(pin["requests"])]
        data = self.javascript("partial_node_reader", json.dumps([pin, actual]).encode())
        self.assertEqual(json.loads(data.splitlines()[-1]), ["rows", 4])
        rule = """jsonl.read("quote_wide", "counted")
jsonl.group_by(.key: int, totals(.sum,.count), .mean, all)
jsonl.report("quote_wide")"""
        merged = json.loads(sp.check_output([*self.args, "run", "-e", rule], input=data))
        self.assertEqual(merged["top"], [dict(key=str(q+1), sum=2, count=2), dict(key=str(q), sum=1, count=2)])

    def test_strict_group_handoff(self):
        from hashlib import sha256
        inventory = (ROOT/"examples/files.jsonl").read_bytes()
        share = """jsonl.group_by(.extension, indicator(.bytes >= 4096), .count, 1)
jsonl.above(.mean, ratio(1,2))"""
        # js is exactly at the threshold. Removing it after taking the first
        # group by count would leave no candidate, even though map qualifies.
        for op, key in [("at_least", "js"), ("above", "map")]:
            top = sp.check_output([*self.args, "run", "--top-only", "-e", share.replace("above", op)],
                                  input=inventory)
            self.assertEqual(json.loads(top)[0]["key"], key)

        source = """rows = jsonl.read(run)
g = jsonl.group_by(rows, .stage, .ns, .count, 1)
over = jsonl.above(g, .mean, ratio($sum, $count))
reply = await llm.analyze(over)
return report(run, over, reply, "quote_wide")"""
        m = MCP(self.args)
        self.addCleanup(m.close)
        kept = []
        for q in (2**50, 2**52):
            self.assertEqual((4*q+1)/4, (3*q+1)/3)
            self.assertGreater((3*q+1)*4, (4*q+1)*3)
            args = [f"sum={4*q+1}", "count=4"]
            jobs = []
            for label, count in [("same", 4), ("slower", 3)]:
                raw = b"".join((json.dumps(dict(stage=label, ns=q+(i == 0)))+"\n").encode()
                               for i in range(count))
                file = f"{label}{q}.jsonl"
                (self.inputs/file).write_bytes(raw)
                jobs.append(dict(input=file, input_sha256=sha256(raw).hexdigest()))
            approved = [dict(id=f"equal{q}", **jobs[0]), dict(id=f"both{q}", input=jobs)]
            old = m.tool("check", script=source.replace("above", "at_least"),
                         args=args, pin=True, requests=approved)
            pin = m.tool("check", script=source, args=args, pin=True, requests=approved)
            self.assertNotEqual(old["program_sha256"], pin["program_sha256"])
            self.assertNotEqual(old["requests"][0], pin["requests"][0])
            quote = str if q == 2**52 else int
            expected = dict(above=dict(numerator=quote(4*q+1), denominator=4))
            self.assertEqual(pin["plan"]["min_mean"], expected)
            for job, receipt, state in zip(approved, pin["requests"], ("done", "waiting"), strict=True):
                result = m.tool("submit", **job, request=receipt["request"], program_sha256=pin["program_sha256"])
                self.assertEqual(result["state"], state)
                summary = result["summary"]
                self.assertEqual(summary["min_mean"], expected)
                rows = [dict(key="slower", count=3, sum=quote(3*q+1))] if state == "waiting" else []
                self.assertEqual((summary["top"], summary["groups"]), (rows, len(rows)))
                kept.append((receipt, summary, state))
        m.close()
        again = MCP(self.args)
        self.addCleanup(again.close)
        self.assertEqual(again.tool("status")["waiting"], 2)
        for receipt, summary, state in kept:
            self.assertEqual(again.tool("show", **receipt)["summary"], summary)
            if state == "waiting":
                for first in [True, False]:
                    self.assertIs(again.tool("resolve", **receipt, answer="review")["committed"], first)

    def test_reference_mean_handoff(self):
        flag = "--quote-wide-ints"
        host = [*self.args, flag]
        prior = 'jsonl.group_by(.tool, .ns, .mean, 1)'
        source = """r = jsonl.read(run)
t = jsonl.group_by(r, .tool, .ns, .mean, 1)
ready = jsonl.at_least(t, .mean, ratio($old_sum, $old_count))
reply = await llm.analyze(ready)
return report(run, ready, reply)"""

        def encode(values):
            return b"".join((json.dumps(dict(tool="build", ns=n))+"\n").encode() for n in values)

        client = MCP(host)
        self.addCleanup(client.close)
        # Both sums fit in a binary64 integer in the first case. In the
        # second case the old sum itself must survive as a decimal string.
        waiting = []
        for q in (2**50, 2**52):
            baseline = encode([q+1, q, q])
            raw = sp.check_output([*host, "run", "-e", prior], input=baseline)
            item = json.loads(raw)["top"][0]
            self.assertEqual(item["key"], "build")
            self.assertEqual(item["sum"], 3*q+1 if q == 2**50 else str(3*q+1))
            self.assertLess((4*q+1)*3, (3*q+1)*4)
            self.assertEqual(float(4*q+1)/4, float(3*q+1)/3)
            args = [f"old_sum={item['sum']}", f"old_count={item['count']}"]
            pin = client.tool("check", script=source, args=args, pin=True)
            self.assertEqual(pin, self.cli(flag, "check", "--pin", "-e", source,
                                           "--arg", args[0], "--arg", args[1]))
            expected = dict(numerator=item["sum"], denominator=3)
            self.assertEqual(pin["plan"]["min_mean"], expected)
            name = f"head{q}.jsonl"
            (self.inputs/name).write_bytes(encode([q+1, q]))
            for count, state in [(2, "done"), (1, "waiting")]:
                tail = f"tail{q}-{count}.jsonl"
                (self.inputs/tail).write_bytes(encode([q]*count))
                parts = [dict(input=name), dict(input=tail)]
                job = dict(id=f"review{q}-{count}", input=parts)
                result = client.tool("submit", **job, program_sha256=pin["program_sha256"])
                self.assertEqual(result["state"], state)
                self.assertEqual(result["summary"]["min_mean"], expected)
                self.assertEqual(result["summary"]["top"], [item] if state == "waiting" else [])
                if state == "waiting":
                    waiting.append((job, args, result))
            with self.assertRaisesRegex(ValueError, "ratio denominator"):
                client.tool("check", script=source, args=[args[0], "old_count=0"], pin=True)
            with self.assertRaisesRegex(ValueError, "no matching pinned report"):
                client.tool("submit", id="missing", input=name, program_sha256=pin["program_sha256"])
            self.assertIn("job not found", self.cli("show", "missing", code=1)["error"])
        client.close()
        again = MCP(host)
        self.addCleanup(again.close)
        self.assertEqual(self.cli("status")["waiting"], 2)
        for job, args, prior_job in waiting:
            replay = again.tool("submit", **job, script=source, args=args)
            self.assertEqual(replay, dict(prior_job, created=False))
            with self.assertRaisesRegex(ValueError, "different input or program"):
                again.tool("submit", **job, script=source, args=[args[0], "old_count=4"])
            for expected in [True, False]:
                reply = again.tool("resolve", id=job["id"], request=prior_job["request"], answer="checked")
                self.assertIs(reply["committed"], expected)

    def test_indicator_handoff(self):
        raw = (ROOT/"examples/usage.jsonl").read_bytes()
        rule = """rows = jsonl.read(run)
g = jsonl.group_by(rows, .tool, indicator(.units >= $charge), .mean, 1)
enough = jsonl.at_least(g, .count, 3)
review = jsonl.at_least(enough, .mean, ratio($hits, $rows))
a = await llm.analyze(review)
return report(run, review, a)"""
        sender = "jsonl.select(.tool: text, .units: int)"
        early = "jsonl.at_least(.units, 1)\n" + sender
        session = MCP(self.args)
        self.addCleanup(session.close)
        args = ["charge=1", "hits=2", "rows=3"]
        check = dict(script=rule, args=args, pin=True)
        # Removing the refund before measuring the share loses a denominator row.
        with self.assertRaisesRegex(ValueError, "may discard downstream matches"):
            session.tool("check", **check, from_select=dict(script=early, preserve_matches=True))
        pair = session.tool("check", **check, from_select=dict(script=sender, preserve_matches=True))
        # A paired check verifies both programs. Pin the consumer separately.
        pin = session.tool("check", **check)
        self.assertEqual(pin, pair["consumer"])
        selected = sp.check_output([*self.args, "run", "-e", sender, "--program-sha256",
                                    pair["from_select"]["program_sha256"]], input=raw)
        lines = selected.splitlines(keepends=True)
        (self.inputs/"start.jsonl").write_bytes(b"".join(lines[:4]))
        (self.inputs/"rest.jsonl").write_bytes(b"".join(lines[4:]))
        parts = [dict(input="start.jsonl"), dict(input="rest.jsonl")]
        job = dict(id="exact", input=parts)
        exact = session.tool("submit", **job, program_sha256=pin["program_sha256"])
        self.assertEqual(exact["state"], "waiting")
        self.assertEqual(exact["summary"]["top"], [dict(key="build", sum=2, count=3)])
        self.assertEqual(exact["summary"]["matched"], 8)
        for msg in [pin["plan"], exact["summary"]]:
            self.assertEqual(msg["indicator"], dict(at_least=dict(field="units", value=1)))
            self.assertNotIn("count_if", msg)
            self.assertNotIn("value", msg)
        # A displayed percentage of 67 must not trigger a 67/100 threshold.
        item = exact["summary"]["top"][0]
        self.assertEqual(round(item["sum"] * 100 / item["count"]), 67)
        higher = ["charge=1", "hits=67", "rows=100"]
        other = session.tool("check", script=rule, args=higher, pin=True)
        self.assertNotEqual(pin["program_sha256"], other["program_sha256"])
        result = session.tool("submit", id="rounded", input=parts, program_sha256=other["program_sha256"])
        self.assertEqual((result["state"], result["summary"]["top"]), ("done", []))
        with self.assertRaisesRegex(ValueError, "between 0 and 1"):
            session.tool("check", script=rule, args=["charge=1", "hits=67", "rows=1"], pin=True)
        session.close()
        again = MCP(self.args)
        self.addCleanup(again.close)
        replay = again.tool("submit", **job, script=rule, args=args)
        self.assertEqual(replay, dict(exact, created=False))
        with self.assertRaisesRegex(ValueError, "different input or program"):
            again.tool("submit", **job, script=rule, args=["charge=0", *args[1:]])
        for committed in [True, False]:
            reply = again.tool("resolve", id=job["id"], request=exact["request"], answer="checked")
            self.assertIs(reply["committed"], committed)

    def test_reject_split_ties(self):
        usage = (ROOT/"examples/usage.jsonl").read_bytes()
        tests = (ROOT/"examples/latency.jsonl").read_bytes()
        for fields, clear, tied in [
            (".tool, .units", usage, usage.replace(b'"units":0', b'"units":9')),
            (".signature, .duration_ms", tests.replace(b':80}', b':79}'), tests),
        ]:
            def run(policy, raw):
                return self.inline(f"jsonl.sum_by({fields}, {policy})", raw)

            self.assertEqual(run(1, clear), run(1, tied))
            self.assertEqual(len(json.loads(run("with_ties(1)", tied))["top"]), 2)
            self.assertEqual(json.loads(run("reject_split_ties(1)", clear))["top"],
                             json.loads(run(1, clear))["top"])
            cmd = [*self.args, "run", "--top-only", "-e", f"jsonl.sum_by({fields}, reject_split_ties(1))"]
            failure = sp.run(cmd, input=tied, capture_output=True)
            self.assertEqual((failure.returncode, failure.stdout), (1, b""))
            self.assertIn("limit splits a tie on .sum", json.loads(failure.stderr)["error"])

        # Both sums fit in the host's safe range. Dividing first creates
        # a spurious tie. Adding a fourth row for a makes the tie real.
        q = 2**50
        self.assertEqual((3*q+1)/3, (4*q+1)/4)
        self.assertGreater((3*q+1)*4, (4*q+1)*3)
        def rows(n):
            return b"".join(json.dumps(dict(tool=k, ns=q+int(i == 0))).encode()+b"\n"
                            for k, count in [("a", n), ("b", 4)] for i in range(count))

        for name, n in [("clear", 3), ("tied", 4)]:
            (self.inputs/(name+".jsonl")).write_bytes(rows(n))
        rule = """r = jsonl.read(run)
g = jsonl.group_by(r, .tool, .ns, .mean, reject_split_ties($k))
reply = await llm.analyze(g)
return report(run, g, reply)"""
        m = MCP(self.args)
        self.addCleanup(m.close)
        pin = m.tool("check", script=rule, args=["k=1"], pin=True)
        self.assertEqual(pin, self.cli("check", "--pin", "-e", rule, "--arg", "k=1"))
        self.assertEqual(pin["plan"]["limit"], dict(reject_split_ties=1))
        jobs = [dict(id="winner", input="clear.jsonl"), dict(id="hold", input="tied.jsonl"),
                dict(id="again", input="tied.jsonl")]
        batch = m.tool("batch", program_sha256=pin["program_sha256"], jobs=jobs, workers=2)
        self.assertEqual((batch["created"], batch["errors"], batch["input_scans"]), (1, 2, 2))
        for item in batch["items"][1:]:
            self.assertIn("limit splits a tie on .mean", item["error"])
            self.assertIn("job not found", self.cli("show", item["id"], code=1)["error"])
        saved = self.cli("show", "winner")
        self.assertEqual(saved["summary"]["limit"], pin["plan"]["limit"])
        self.assertEqual(saved["summary"]["top"], [dict(key="a", sum=3*q+1, count=3)])
        self.assertEqual(self.cli("pending")["items"], [dict(id="winner", request=saved["request"])])
        m.close()
        restart = MCP(self.args)
        self.addCleanup(restart.close)
        replay = restart.tool("submit", script=rule, args=["k=1"], **jobs[0])
        self.assertFalse(replay["created"])
        self.assertEqual(replay["request"], saved["request"])
        with self.assertRaisesRegex(ValueError, "different input or program"):
            restart.tool("submit", script=rule.replace("reject_split_ties($k)", "$k"), args=["k=1"], **jobs[0])
        for expected in [True, False]:
            reply = restart.tool("resolve", id="winner", request=saved["request"], answer="checked")
            self.assertIs(reply["committed"], expected)

    def test_merged_handoff(self):
        usage = (ROOT/"examples/usage.jsonl").read_bytes()
        rows = usage.splitlines(keepends=True)
        # The refund changes a shared winner into two winners. Check the
        # shared capacity once after both files, before creating a request.
        (self.inputs/"charges.jsonl").write_bytes(b"".join(rows[:4]))
        (self.inputs/"rest.jsonl").write_bytes(b"".join(rows[4:]))
        parts = [dict(input="charges.jsonl"), dict(input="rest.jsonl")]

        query = "jsonl.group_by(.tool, .units, merged($slots), 1, count_if(.units >= 1))"
        rule = ("r = jsonl.read(run)\ng = " + query.replace("by(", "by(r, ") +
                "\na = await llm.analyze(g)\nreturn report(run, g, a)")
        m = MCP(self.args)
        self.addCleanup(m.close)
        pin = m.tool("check", script=rule, args=["slots=1"], pin=True)
        self.assertEqual(pin, self.cli("check", "--pin", "-e", rule, "--arg", "slots=1"))
        self.assertEqual(pin["plan"]["rank_by"], dict(merged=dict(max_groups=1)))
        (self.inputs/"all.jsonl").write_bytes(usage)
        (self.inputs/"adjusted.jsonl").write_bytes(usage.replace(b'"units":-2', b'"units":-1'))
        one = dict(id="one", input="adjusted.jsonl")
        two = dict(id="two", input=parts)
        error = "2 distinct groups exceed the shared limit"
        with self.assertRaisesRegex(ValueError, error):
            m.tool("submit", **two, program_sha256=pin["program_sha256"])
        batch = m.tool("batch", program_sha256=pin["program_sha256"],
                       jobs=[one, dict(id="two", input="all.jsonl")], workers=2)
        self.assertEqual((batch["created"], batch["errors"]), (1, 1))
        self.assertIn(error, batch["items"][1]["error"])
        self.assertIn("job not found", self.cli("show", "two", code=1)["error"])
        saved = self.cli("show", "one")
        self.assertEqual(saved["summary"]["top"], [
            dict(key="build", count=2, sum=9, count_position=1, sum_position=1)])
        self.assertEqual(self.cli("pending")["items"], [dict(id="one", request=saved["request"])])
        larger = m.tool("check", script=rule, args=["slots=2"], pin=True)
        self.assertNotEqual(pin["program_sha256"], larger["program_sha256"])
        issued = m.tool("submit", **two, program_sha256=larger["program_sha256"])
        self.assertEqual(issued["summary"]["top"], [
            dict(key="build", count=2, sum=8, count_position=1),
            dict(key="lint", count=1, sum=9, sum_position=1)])
        manifest = self.home/"parts.json"
        manifest.write_text(json.dumps(two["input"]))
        opts = ["run", "--parts", manifest, "-e", query]
        self.assertEqual(self.cli(*opts, "--arg", "slots=2"), issued["summary"])
        stopped = sp.run([*self.args, *opts, "--top-only", "--arg", "slots=1"], capture_output=True)
        self.assertEqual((stopped.returncode, stopped.stdout), (1, b""))
        self.assertIn(error, json.loads(stopped.stderr)["error"])
        m.close()
        again = MCP(self.args)
        self.addCleanup(again.close)
        replay = again.tool("submit", **two, script=rule, args=["slots=2"])
        self.assertEqual(replay, dict(issued, created=False))
        with self.assertRaisesRegex(ValueError, "different input or program"):
            again.tool("submit", **one, script=rule, args=["slots=2"])

        # Equal after binary64 rounding. The two integer keys require two slots.
        q = 2**53
        raw = b"".join(json.dumps(dict(id=k, tool="t", n=v)).encode()+b"\n"
                       for k, v in [(q, 2), (q, 2), (q+1, 6)])
        wide = "jsonl.group_by([.id: int,.tool], .n, merged(2), 1)"
        out = sp.check_output([*self.args, "--quote-wide-ints", "run", "-e", wide], input=raw)
        self.assertEqual([item["key"] for item in json.loads(out)["top"]], [[str(q), "t"], [str(q+1), "t"]])
        stopped = sp.run([*self.args, "run", "-e", wide.replace("merged(2)", "merged(1)")],
                         input=raw, capture_output=True)
        self.assertEqual((stopped.returncode, stopped.stdout), (1, b""))
        self.assertIn(error, json.loads(stopped.stderr)["error"])

        def inventory(n, mode):
            data = b"".join(json.dumps(dict(package="module-"+str(i)+"/"+"p"*82,
                                            path="out/bundle-"+str(i)+"-"+"x"*65+".js",
                                            bytes=10+i)).encode()+b"\n" for i in range(n))
            code = f"jsonl.group_by([.package,.path], .bytes, {mode}, all)"
            return sp.run([*self.args, "run", "--top-only", "-e", code], input=data, capture_output=True)

        winners = json.loads(inventory(20, "merged(20)").stdout)
        self.assertEqual(len(winners), 20)
        self.assertEqual([i["sum_position"] for i in winners], [20-i for i in sorted(range(20), key=str)])
        for result in [inventory(20, "separate"), inventory(40, "merged(40)")]:
            self.assertEqual((result.returncode, result.stdout), (1, b""))
            self.assertIn("summary over 8 KiB", json.loads(result.stderr)["error"])

    def test_declared_integer_delivery(self):
        # Every input is a JS safe integer. The saved sum is one byte over quota.
        q = 2**53
        flag = "--quote-wide-ints"
        raw = b"".join(json.dumps(dict(extension="map", bytes=v)).encode()+b"\n"
                       for v in [q//2, q//2+1])
        name = "size.jsonl"
        (self.inputs/name).write_bytes(raw)
        code = (ROOT/"examples/size.mica").read_text().replace("return report(run, sizes)",
            "reply = await llm.analyze(sizes)\nreturn report(run, sizes, reply)")
        durable = code.replace("sizes, reply)", 'sizes, reply, "quote_wide")')
        sender = MCP([*self.args, flag])
        self.addCleanup(sender.close)
        old = sender.tool("submit", script=code, input=name, id="old")
        pin = sender.tool("check", script=durable, pin=True)
        self.assertEqual(pin, self.cli("check", "-e", durable, "--pin"))
        self.assertEqual((pin["plan"]["output_integers"], pin["output_integers"]),
                         ("quote_wide", "quote_wide"))
        job = dict(input=name, id="size")
        new = sender.tool("submit", program_sha256=pin["program_sha256"], **job)
        self.assertEqual(new["summary"], dict(old["summary"], output_integers="quote_wide"))
        self.assertEqual(new["summary"]["top"][0]["sum"], str(q+1))
        sender.close()

        manifest = self.home/"size-jobs.json"
        manifest.write_text(json.dumps([job]))
        local = (ROOT/"examples/size-short.mica").read_text()+'\njsonl.report("quote_wide")'
        report = self.cli("run", "--manifest", manifest, "-e", local)
        self.assertEqual(report["items"][0]["summary"], new["summary"])

        # Recover in an ordinary process without the submitter's flag.
        reader = MCP(self.args)
        self.addCleanup(reader.close)
        before, saved = reader.tool("pending", details=True)["items"]
        self.assertEqual(before["summary"]["top"][0]["sum"], q+1)
        self.assertEqual(float(before["summary"]["top"][0]["sum"]), q)
        self.assertEqual(saved, self.cli("show", "size"))
        self.assertEqual(saved, reader.tool("show", id="size"))
        self.assertEqual(dict(saved, created=True), new)
        self.assertEqual(reader.tool("submit", script=durable, **job), dict(new, created=False))
        with self.assertRaisesRegex(ValueError, "different input or program"):
            reader.tool("submit", script=code, **job)
        for committed in [True, False]:
            result = reader.tool("resolve", id="size", request=new["request"], answer="review")
            self.assertIs(result["committed"], committed)
        final = self.cli("show", "size")
        self.assertEqual((final["state"], final["summary"]), ("done", new["summary"]))

        # Check the declared bytes before accepting a wait, even on a shared scan.
        def inventory(width):
            return "".join(json.dumps(dict(tool=f"{i:02}"+"x"*(width-2), units=q+1))+"\n"
                           for i in range(100))
        jobs = []
        for label, width in [("fits", 44), ("over", 45)]:
            file = label+".jsonl"
            (self.inputs/file).write_text(inventory(width))
            jobs.append(dict(input=file, id=label))
        short = "jsonl.sum_by(.tool, .units, all)"
        old_bytes = sp.check_output([*self.args, "run", "-e", short], input=inventory(45).encode())
        self.assertLess(len(old_bytes), 8192)
        quoted = short+'\njsonl.report("quote_wide")'
        fail = sp.run([*self.args, "run", "--top-only", "-e", quoted], input=inventory(45).encode(),
                      capture_output=True)
        self.assertEqual((fail.returncode, fail.stdout), (1, b""))
        self.assertIn("summary over 8 KiB", json.loads(fail.stderr)["error"])
        rule = """rows = jsonl.read(run)
g = jsonl.sum_by(rows, .tool, .units, all)
a = await llm.analyze(g)
return report(run, g, a, "quote_wide")"""
        batch = reader.tool("batch", script=rule, jobs=jobs+[dict(jobs[1], id="again")], workers=2)
        self.assertEqual((batch["created"], batch["errors"], batch["input_scans"]), (1, 2, 2))
        for item in batch["items"][1:]:
            self.assertIn("summary over 8 KiB", item["error"])
            self.assertIn("job not found", self.cli("show", item["id"], code=1)["error"])
        self.assertEqual(self.cli("show", "fits")["summary"]["top"][0]["sum"], str(q+1))

    def test_declared_integer_handoff(self):
        q = 2**53
        ids = [q, q+1]
        sender = 'jsonl.select(.id: int, .tool: text, .n: int, "quote_wide", "counted")'
        reader = 'jsonl.read("quote_wide", "counted")'
        body = 'jsonl.group_by([.id: int, .tool], .n, merged(2), 1)'
        short = reader+'\n'+body+'\njsonl.report("quote_wide")'
        rule = """r = jsonl.read(run, "quote_wide", "counted")
g = jsonl.group_by(r, [.id: int, .tool], .n, merged(2), 1)
reply = await llm.analyze(g)
return report(run, g, reply, "quote_wide")"""
        src = self.home/"rows.mica"
        src.write_text(sender)
        m = MCP(self.args)
        self.addCleanup(m.close)
        pair = m.tool("check", script=rule, from_select=dict(script=sender, preserve_matches=True), pin=True)
        self.assertEqual(pair, self.cli("check", "--pin", "--from-select", src,
                                        "--preserve-matches", "-e", rule))
        self.assertEqual(pair["from_select"], self.cli("check", "--pin", "-e", sender))
        self.assertEqual(pair["consumer"]["output_integers"], "quote_wide")
        with self.assertRaisesRegex(ValueError, "integer format mismatch"):
            m.tool("check", script=rule.replace('run, "quote_wide",', "run,"), from_select=dict(script=sender))
        pin = m.tool("check", script=rule, pin=True)
        self.assertEqual(pair["consumer"], pin)
        parts = []
        for i, entries in enumerate([[(q, 2), (q, 2)], [(q+1, 6)]]):
            raw = "".join(json.dumps(dict(id=k, tool="build", n=n))+"\n" for k, n in entries)
            data = sp.check_output([*self.args, "run", src, "--program-sha256",
                                    pair["from_select"]["program_sha256"]], input=raw.encode())
            self.assertEqual(json.loads(data.splitlines()[0])["id"], str(ids[i]))
            name = f"build-{i}.jsonl"
            (self.inputs/name).write_bytes(data)
            parts.append(dict(input=name))
        issued = m.tool("submit", id="builds", input=parts, program_sha256=pin["program_sha256"])
        manifest = self.home/"parts.json"
        manifest.write_text(json.dumps(parts))
        same = self.cli("run", "--parts", manifest, "-e", short)
        self.assertEqual(same, issued["summary"])
        self.assertEqual([item["key"][0] for item in same["top"]], list(map(str, ids)))
        self.assertEqual(self.cli("run", "--top-only", "--parts", manifest, "-e", short), same["top"])
        check = 'jsonl.at_least(.id, $id)\njsonl.count_by(.tool, 1)\njsonl.report("quote_wide")'
        arg = f"id={q+1}"
        bound = m.tool("check", script=check, args=[arg], pin=True)
        self.assertEqual(bound, self.cli("check", "-e", check, "--arg", arg, "--pin"))
        self.assertEqual(bound["plan"]["at_least"]["value"], str(q+1))
        self.assertEqual(bound["plan"], m.tool("check", script=check, args=[arg]))
        self.assertEqual(bound, self.cli("--quote-wide-ints", "check", "-e", check, "--arg", arg, "--pin"))
        ordinary = check.split("\njsonl.report")[0]
        rejected = sp.run([*self.args, "--quote-wide-ints", "run", "-e", ordinary, "--arg", arg,
                           "--program-sha256", bound["program_sha256"]], input=b"", capture_output=True)
        self.assertEqual((rejected.returncode, rejected.stdout), (1, b""))
        self.assertIn("program SHA-256 mismatch", json.loads(rejected.stderr)["error"])

    def test_expected_requests(self):
        from hashlib import sha256
        from selection import selected
        source = ROOT/"examples/repeat-review.mica"
        script = source.read_text()
        args = ["records=2", "floor=8"]
        opts = [f"--arg={v}" for v in args]
        raw = (ROOT/"examples/usage.jsonl").read_bytes()
        changed = raw.replace(b'"units":6', b'"units":7').replace(b'"units":4', b'"units":3')
        name = "usage.jsonl"
        job = dict(id="cost", input=name, input_sha256=sha256(raw).hexdigest(), ttl_seconds=600)
        other = dict(job, input_sha256=sha256(changed).hexdigest())
        path = self.home/"approved.json"
        path.write_text(json.dumps([job]))
        unused = self.home/"unused"
        checked = json.loads(sp.check_output([EXE, "--home", unused, "check", "--pin", source,
                                              "--requests", path, *reversed(opts)]))
        self.assertFalse(unused.exists())
        m = MCP(self.args)
        self.addCleanup(m.close)
        check = dict(script=script, args=args, pin=True)
        wrong = m.tool("check", **check, requests=[other])
        expected, = checked["requests"]
        mismatch, = wrong["requests"]
        self.assertNotEqual(expected, mismatch)
        key = checked["program_sha256"]
        self.assertEqual(key, wrong["program_sha256"])
        self.assertEqual(checked, m.tool("check", **check, requests=[job]))
        self.assertEqual(expected["request"], "06b253f49c94389cf228e504cfe8612e3403effa4cc497d5ef6b526c263de6a9")

        # The two files have different charges and identical group totals.
        # A failed check must not leave an earlier pin usable.
        for invalid in [[], [job, job], [dict(job, ttl_seconds=None)], [dict(job, ttl_seconds=604801)],
                        [dict(job, input_sha256=None)], [dict(job, extra=1)], [[job["id"], name]]]:
            with self.assertRaises(ValueError):
                m.tool("check", **check, requests=invalid)
        with self.assertRaisesRegex(ValueError, "no matching pinned report"):
            m.tool("submit", **job, program_sha256=key)
        with self.assertRaisesRegex(ValueError, "require pin"):
            m.tool("check", script=script, args=args, requests=[job])
        with self.assertRaisesRegex(ValueError, "require a report"):
            m.tool("check", script="jsonl.select(.tool: text)", pin=True, requests=[job])
        (self.inputs/name).write_bytes(raw)
        self.assertEqual(checked, m.tool("check", **check, requests=[job]))
        with self.assertRaisesRegex(ValueError, "request does not match"):
            m.tool("submit", **job, program_sha256=key, request=mismatch["request"])
        with self.assertRaisesRegex(ValueError, "request does not match"):
            m.tool("submit", **dict(job, ttl_seconds=601), program_sha256=key, request=expected["request"])
        self.assertIn("job not found", self.cli("show", "cost", code=1)["error"])
        receipt = m.tool("submit", **job, program_sha256=key, request=expected["request"])
        self.assertEqual(receipt["state"], "waiting")
        m.close()

        # The old input is no longer available. A direct read must use the
        # saved request. A new submission still checks the bytes it scans.
        (self.inputs/name).write_bytes(changed)
        again = MCP(self.args)
        self.addCleanup(again.close)
        saved = again.tool("show", **expected)
        self.assertEqual(saved, self.cli("show", "cost", "--request", expected["request"]))
        self.assertEqual(again.tool("pending")["items"], checked["requests"])
        self.assertEqual(selected(again.tool, checked["requests"], paged=True), [saved])
        with self.assertRaisesRegex(ValueError, "request does not match"):
            again.tool("show", **mismatch)
        blocked = sp.run([*self.args, "show", "cost", "--request", mismatch["request"]], capture_output=True)
        self.assertEqual((blocked.returncode, blocked.stdout), (1, b""))
        self.assertIn("request does not match", json.loads(blocked.stderr)["error"])
        with self.assertRaisesRegex(ValueError, "input SHA-256 mismatch"):
            again.tool("submit", **job, script=script, args=args)
        for committed in [True, False]:
            self.assertIs(again.tool("resolve", **expected, answer="reviewed")["committed"], committed)
        self.assertEqual(selected(again.tool, checked["requests"], paged=True)[0]["answer"], "reviewed")

        jobs = [dict(other, id="adjusted"), dict(other, id="held")]
        checked = again.tool("check", **check, requests=jobs)
        first, second = checked["requests"]
        batch = [dict(item, request=first["request"]) for item in jobs]
        for item in batch:
            del item["ttl_seconds"]
        result = again.tool("batch", jobs=batch, program_sha256=key, ttl_seconds=600, workers=2)
        self.assertEqual((result["created"], result["errors"], result["input_scans"]), (1, 1, 1))
        self.assertEqual(again.tool("show", **first)["summary"], saved["summary"])
        self.assertIn("request does not match", result["items"][1]["error"])
        self.assertIn("job not found", self.cli("show", "held", code=1)["error"])
        batch[1]["request"] = second["request"]
        path.write_text(json.dumps(batch))
        retried = self.cli("batch", path, "--script", source, *opts, "--ttl-seconds", "600", "--workers", "2")
        self.assertEqual((retried["created"], retried["errors"]), (1, 0))
        self.assertEqual([item["request"] for item in retried["items"]], [first["request"], second["request"]])
        self.assertIn("does not create requests",
                      self.cli("run", "-e", "jsonl.count_by(.tool, 1)", "--manifest", path, code=1)["error"])

    def test_expected_parts_request(self):
        from hashlib import sha256
        src = ROOT/"examples/size.mica"
        raw = (ROOT/"examples/files.jsonl").read_bytes()
        data = raw.split(b"\n", 1)
        parts = [dict(input=f"files-{i}.jsonl", input_sha256=sha256(chunk).hexdigest())
                 for i, chunk in enumerate(data)]
        digest = sha256(json.dumps(parts, separators=(",", ":")).encode()).hexdigest()
        target = dict(id="sizes", input=parts, input_sha256=digest.upper())
        m = MCP(self.args)
        self.addCleanup(m.close)
        check = dict(script=src.read_text(), pin=True)
        with self.assertRaisesRegex(ValueError, "input list SHA-256 mismatch"):
            m.tool("check", **check, requests=[dict(target, input=parts[::-1])])
        with self.assertRaisesRegex(ValueError, "input_sha256 is required"):
            m.tool("check", **check, requests=[dict(id="missing", input=[dict(input="files-0.jsonl")])])
        wrong = m.tool("check", **check, requests=[dict(id="sizes", input=parts[::-1])])
        reverse = wrong["requests"][0]["request"]
        paired = m.tool("check", **check, requests=[target], from_select=dict(
            script="jsonl.select(.extension: text, .bytes: int)"))
        self.assertNotIn("requests", paired["from_select"])
        checked = m.tool("check", **check, requests=[target])
        self.assertEqual(paired["consumer"], checked)
        predicted, = checked["requests"]
        self.assertNotEqual(predicted["request"], reverse)
        for part, chunk in zip(parts, data):
            (self.inputs/part["input"]).write_bytes(chunk)
        path = self.home/"parts.json"
        path.write_text(json.dumps([dict(input=p["input"]) for p in parts]))
        submit = ["submit", "sizes", "--parts", path, "--script", src,
                  "--program-sha256", checked["program_sha256"]]
        self.assertIn("request does not match", self.cli(*submit, "--request", reverse, code=1)["error"])
        self.assertEqual(self.store_version(), 3)
        actual = self.cli(*submit, "--request", predicted["request"])
        self.assertTrue(actual["created"])
        replay = m.tool("submit", **target, program_sha256=checked["program_sha256"],
                        request=predicted["request"])
        self.assertEqual(replay, dict(actual, created=False))
        with self.assertRaisesRegex(ValueError, "request does not match"):
            m.tool("submit", **target, program_sha256=checked["program_sha256"], request=reverse)

    def test_check_before_submission(self):
        from independent import call, session
        from short_queries import query

        examples = ROOT / "examples"
        files = ".extension: text, .bytes: int"
        usage = ".duration_ms: int, .tool: text, .units: int"
        source = (examples / "size.mica").read_text()
        waiting = source.replace("return report(run, sizes)",
                                 "reply = await llm.analyze(sizes)\nreturn report(run, sizes, reply)")
        scratch = self.home / "unused"
        cli = [EXE, "--home", scratch, "check"]
        client = MCP(self.args)
        self.addCleanup(client.close)
        for script, fields, error in [
            (waiting.replace(".bytes, 3", ".byte, 3"), files,
             "line 3, argument 3: unknown field .byte"),
            (query("tool-units").replace(".tool", ".duration_ms"), usage,
             "line 2, argument 1: .duration_ms is int, used as text"),
        ]:
            self.assertEqual(client.tool("check", script=script), self.cli("check", "-e", script))
            result = sp.run([*cli, "--fields", fields, "-e", script], capture_output=True)
            self.assertEqual((result.returncode, result.stdout), (1, b""))
            self.assertEqual(json.loads(result.stderr), {"error": error})
            response = client.rpc("tools/call", call("check", script=script, fields=fields))
            self.assertEqual(response, dict(isError=True, content=[dict(type="text", text=error)]))

        select = (examples / "paths.mica").read_text()
        self.assertEqual(json.loads(sp.check_output([*cli, "-e", select, "--fields",
                                                    ".path: text, .bytes: int"])),
                         self.cli("check", "-e", select))
        self.assertEqual(client.tool("check", script=select), self.cli("check", "-e", select))
        with self.assertRaisesRegex(ValueError, "needs run with stdin"):
            client.tool("submit", id="local-rows", input="files.jsonl", script=select)
        with self.assertRaisesRegex(ValueError, "declared fields require jsonl"):
            client.tool("check", script=(examples / "triage.mica").read_text(), fields=files)
        for bad in ["", ".bytes: float", ".bytes: int, .bytes: text", "x" * 4097]:
            with self.assertRaisesRegex(ValueError, "fields"):
                client.tool("check", script=waiting, fields=bad)
        for args in [{}, {"script": source, "input": "ci.jsonl"}, {"script": source, "fields": 1}]:
            self.assertTrue(client.rpc("tools/call", call("check", **args))["isError"])
        expected = dict(sum_by="extension", value="bytes", limit=3, wait=True,
                        at_least=dict(field="bytes", value=1024))
        self.assertEqual(json.loads(sp.check_output([*cli, "--fields", files, "-e", waiting])), expected)
        self.assertFalse(scratch.exists())
        self.assertEqual(client.tool("check", script=waiting, fields=files), expected)
        with self.assertRaisesRegex(ValueError, "unknown field .bytes"):
            client.tool("check", script=waiting, fields=".extension: text")
        # The host knows both text fields, but only approved grouping by extension.
        by_path = waiting.replace(".extension", ".path")
        proposed = client.tool("check", script=by_path, fields=files + ", .path: text")
        self.assertEqual(proposed, dict(expected, sum_by="path"))
        self.assertNotEqual(proposed, expected)
        # Both measures are integers. The filter still tests units in both cases.
        units = query("tool-units")
        milliseconds = units.replace("sum_by(.tool, .units", "sum_by(.tool, .duration_ms")
        approved = dict(sum_by="tool", value="units", limit=3, wait=False,
                        at_least=dict(field="units", value=1))
        self.assertEqual(client.tool("check", script=units, fields=usage), approved)
        self.assertEqual(client.tool("check", script=milliseconds, fields=usage),
                         dict(approved, value="duration_ms"))
        # A path identifies a file. Keeping it in the group key would
        # silently suppress every review for repeated extensions.
        repeated = """rows = jsonl.read(run)
checked = jsonl.require_unique(rows, .path: text)
counts = jsonl.count_by(checked, [.extension, .path], 3)
review = jsonl.at_least(counts, .count, $min)
reply = await llm.analyze(review)
return report(run, review, reply)"""
        fields = files + ", .path: text"
        opts = dict(script=repeated, fields=fields, pin=True)
        client.tool("check", **opts, args=["min=1"])
        error = self.cli("check", "-e", repeated, "--fields", fields, "--pin",
                         "--arg", "min=2", code=1)["error"]
        self.assertIn("line 4, argument 3: .count cannot exceed 1 per group", error)
        self.assertIn(".path", error)
        response = client.rpc("tools/call", call("check", **opts, args=["min=2"]))
        self.assertEqual(response, dict(isError=True, content=[dict(type="text", text=error)]))
        with self.assertRaisesRegex(ValueError, "cannot exceed 1 per group"):
            client.tool("submit", id="never", input="unused.jsonl", script=repeated, args=["min=2"])
        self.assertEqual(client.tool("status")["waiting"], 0)
        self.assertEqual(client.tool("status")["done"], 0)
        self.assertEqual(client.tool("check", script=waiting, fields=files), expected)
        shutil.copyfile(examples / "files.jsonl", self.inputs / "files.jsonl")
        job = client.tool("submit", id="review", input="files.jsonl", script=waiting)
        self.assertEqual((job["state"], job["summary"]["top"][0]), ("waiting", dict(key="map", sum=8192)))
        self.assertEqual(client.tool("check", script=waiting, fields=files), expected)
        changed = client.tool("submit", id="local", input="files.jsonl",
                              script=source.replace(".bytes, 3", ".bytes, 1"))
        self.assertEqual((changed["state"], len(changed["summary"]["top"])), ("done", 1))
        self.assertEqual(client.tool("check", script=waiting, fields=files), expected)
        (self.inputs / "files.jsonl").write_text('{"extension":"map"}\n')
        batch = client.tool("batch", jobs=[dict(id="missing", input="files.jsonl")], script=waiting)
        self.assertEqual((batch["created"], batch["errors"]), (0, 1))
        self.assertIn("missing integer field .bytes", batch["items"][0]["error"])
        wide = waiting.replace("1024", "9007199254740993")
        _, (plan,), _ = session([*self.args, "--quote-wide-ints"], [call("check", script=wide, fields=files)])
        self.assertEqual(plan["at_least"]["value"], "9007199254740993")

    def test_check_selection_handoff(self):
        from hashlib import sha256

        source = ('jsonl.equals(.stage, $label)\njsonl.at_least(.duration_ms, $n)\n'
                  'jsonl.select(.tool: text, .units: int)')
        fields = ".stage: text, .tool: text, .duration_ms: int, .units: int"
        receiver = ('rows = jsonl.read(run, "quote_wide")\n'
                    'totals = jsonl.sum_by(rows, .tool, .units, $n)\n'
                    'reply = await llm.analyze(totals)\nreturn report(run, totals, reply)')
        path = self.home / "send.mica"
        path.write_text(source)
        scratch = self.home / "no-input"
        cli = [EXE, "--home", scratch, "check", "--from-select", path,
               "--from-arg", "n=50", "--from-arg", "label=check",
               "--fields", fields, "--arg", "n=1", "-e", receiver]
        upstream = dict(script=source, args=["n=50", "label=check"], quote_wide_ints=True)
        check = dict(script=receiver, args=["n=1"], fields=fields, from_select=upstream)
        client = MCP(self.args)
        self.addCleanup(client.close)
        expected = dict(
            from_select=dict(select=[dict(field="tool", kind="text"), dict(field="units", kind="int")],
                             equals=dict(field="stage", value="check"),
                             at_least=dict(field="duration_ms", value=50)),
            output_integers="quote_wide",
            plan=dict(sum_by="tool", value="units", limit=1, wait=True, input_integers="quote_wide"))
        self.assertEqual(json.loads(sp.check_output([*cli, "--from-quote-wide-ints"])), expected)
        self.assertEqual(client.tool("check", **check), expected)
        # Each script has its own $n, with independently approved bytes.
        period = "n@" + sha256(b"50").hexdigest() + "=50"
        limit = "n@" + sha256(b"1").hexdigest() + "=1"
        approved = [period if token == "n=50" else limit if token == "n=1" else token for token in cli]
        self.assertEqual(json.loads(sp.check_output([*approved, "--from-quote-wide-ints"])), expected)
        guarded = dict(check, args=[limit], from_select=dict(upstream, args=[period, "label=check"]))
        self.assertEqual(client.tool("check", **guarded), expected)
        with self.assertRaisesRegex(ValueError, r"upstream selection: argument \$n SHA-256 mismatch"):
            bad = dict(upstream, args=[period[:-2] + "51", "label=check"])
            client.tool("check", **dict(guarded, from_select=bad))
        self.assertFalse(scratch.exists())
        # The format used to print the plan is independent of the selection's format.
        p = sp.run([*cli, "--quote-wide-ints"], capture_output=True)
        self.assertEqual((p.returncode, p.stdout), (1, b""))
        self.assertIn("integer format mismatch", json.loads(p.stderr)["error"])
        with self.assertRaisesRegex(ValueError, "integer format mismatch"):
            client.tool("check", **dict(check, from_select=dict(upstream, quote_wide_ints=False)))
        for wrong, message in [
            (receiver.replace(".tool", ".stage"), "line 2, argument 2: unknown field .stage"),
            (receiver.replace(".units", ".tool"), "line 2, argument 3: .tool is text, used as int"),
            (receiver.replace(".units", ".duration_ms"), "unknown field .duration_ms"),
        ]:
            with self.assertRaisesRegex(ValueError, message):
                client.tool("check", **dict(check, script=wrong))
        for invalid in [1, [], {}, dict(upstream, args=["n=50"]), dict(upstream, args=[123]),
                        dict(upstream, quote_wide_ints="yes"), dict(upstream, extra=True),
                        dict(script="jsonl.count_by(.tool, 1)")]:
            with self.assertRaises(ValueError):
                client.tool("check", **dict(check, from_select=invalid))
        with self.assertRaisesRegex(ValueError, "upstream selection"):
            client.tool("check", **dict(check, fields=".tool: text, .units: int"))
        self.assertEqual(client.tool("status")["waiting"], 0)

        # Quoted integer columns and numeric-looking text can otherwise change roles silently.
        for sender, consumer, error in [
            ("jsonl.select(.extension: text, .bytes: text)",
             'jsonl.read("quote_wide")\njsonl.sum_by(.extension, .bytes, 1)', ".bytes is text, used as int"),
            ("jsonl.select(.event_id: int, .units: int)",
             'jsonl.equals(.event_id, "9007199254740993")\njsonl.sum_by(.event_id, .units, 1)',
             ".event_id is int, used as text"),
        ]:
            with self.assertRaisesRegex(ValueError, error):
                client.tool("check", script=consumer, from_select=dict(script=sender, quote_wide_ints=True))
        # Checking a pair never runs its first stage on a later submission.
        (self.inputs / "original.jsonl").write_text('{"stage":"other"}\n')
        self.assertEqual(client.tool("check", **check), expected)
        with self.assertRaisesRegex(ValueError, "missing grouping field"):
            client.tool("submit", id="standalone", input="original.jsonl", script=receiver, args=["n=1"])
        self.assertEqual(client.tool("status")["waiting"], 0)

    def test_group_count_before_wait(self):
        from hashlib import sha256

        raw = (ROOT / "examples/usage.jsonl").read_bytes()
        small = b"".join(raw.splitlines(keepends=True)[:-1])
        source = 'jsonl.at_least(.units,1)\njsonl.sum_by(.tool,.units,$slots)'
        guard = source + '\njsonl.require_range(.groups,1,$slots)'
        cmd = [*self.args, "run", "--top-only", "--arg", "slots=3", "-e"]
        ranking = sp.check_output([*cmd, source], input=small)
        self.assertEqual(sp.check_output([*cmd, source], input=raw), ranking)
        self.assertEqual(sp.check_output([*cmd, guard], input=small), ranking)
        failure = sp.run([*cmd, guard], input=raw, capture_output=True)
        self.assertEqual((failure.returncode, failure.stdout), (1, b""))
        self.assertIn(b"4 qualifying groups", failure.stderr)

        jobs = []
        for name, data in [("fits", small), ("hidden", raw)]:
            path = self.inputs / (name + ".jsonl")
            path.write_bytes(data)
            jobs.append(dict(id=name, input=path.name, input_sha256=sha256(data).hexdigest()))
        review = guard + '\nawait llm.analyze("positions")'
        opts = ["--fields", ".tool:text,.units:int", "--arg", "slots=3", "--pin"]
        checked = self.cli("check", "-e", review, *opts)
        self.assertEqual(checked["plan"]["require_groups"], dict(min=1, max=3))
        self.assertNotEqual(checked["program_sha256"], self.cli(
            "check", "-e", source + '\nawait llm.analyze("positions")', *opts)["program_sha256"])
        host = MCP(self.args)
        self.addCleanup(host.close)
        pin = host.tool("check", script=review, args=["slots=3"], fields=opts[1], requests=jobs, pin=True)
        self.assertEqual(checked["program_sha256"], pin["program_sha256"])

        def submit(i):
            return host.tool("submit", **jobs[i], program_sha256=pin["program_sha256"],
                             request=pin["requests"][i]["request"])

        with self.assertRaisesRegex(ValueError, "4 qualifying groups"):
            submit(1)
        self.assertIn("job not found", self.cli("show", "hidden", code=1)["error"])
        self.assertEqual(submit(0)["state"], "waiting")
        host.close()
        ticket = pin["requests"][0]
        summary = self.cli("show", ticket["id"], "--request", ticket["request"])["summary"]
        self.assertEqual(summary["require_groups"], dict(min=1, max=3))
        self.assertEqual(summary["top"], json.loads(ranking))

    def check_waiting_keys(self, script, fields, args, pin_sha, raw, swapped, error):
        from hashlib import sha256

        jobs = []
        for name, data in [("original", raw), ("changed", swapped)]:
            path = self.inputs / (name+".jsonl")
            path.write_bytes(data)
            jobs.append(dict(id=name, input=path.name, input_sha256=sha256(data).hexdigest()))
        host = MCP(self.args)
        self.addCleanup(host.close)
        pin = host.tool("check", script=script, fields=fields, args=args, requests=jobs, pin=True)
        self.assertEqual(pin_sha, pin["program_sha256"])

        def submit(i):
            return host.tool("submit", **jobs[i], program_sha256=pin["program_sha256"],
                             request=pin["requests"][i]["request"])

        with self.assertRaisesRegex(ValueError, error):
            submit(1)
        self.assertEqual(host.tool("status")["waiting"], 0)
        self.assertEqual(submit(0)["state"], "waiting")
        host.close()
        ticket = pin["requests"][0]
        saved = self.cli("show", ticket["id"], "--request", ticket["request"])
        self.assertIn("job not found", self.cli("show", "changed", code=1)["error"])
        return ticket, saved["summary"]

    def test_group_keys_before_wait(self):
        raw = (ROOT / "examples/usage.jsonl").read_bytes()
        swapped = raw.replace(b'"units":2,', b'"units":5,').replace(
            b'"units":5,"duration_ms":40', b'"units":2,"duration_ms":40')
        expected = group_keys_sha256(dict(tool="test"), dict(tool="lint"), dict(tool="build"))
        other = group_keys_sha256(dict(tool="lint"), dict(tool="format, lint"), dict(tool="build"))
        base = ("jsonl.at_least(.units,1)\njsonl.sum_by(.tool,.units,2)\n"
                "jsonl.at_least(.sum,4)\njsonl.require_range(.groups,3,3)")
        cmd = [*self.args, "run"]
        full = sp.check_output([*cmd, "-e", base], input=raw)
        self.assertEqual(sp.check_output([*cmd, "-e", base], input=swapped), full)
        guard = base + "\njsonl.require_group_keys($keys)"
        args = ["keys="+expected]
        bad = sp.run([*cmd, "--top-only", "--arg", args[0], "-e", guard], input=swapped, capture_output=True)
        self.assertEqual((bad.returncode, bad.stdout), (1, b""))
        self.assertIn(b"qualifying group keys", bad.stderr)
        script = guard + '\nawait llm.analyze("positions")'
        fields = ".tool:text,.units:int"
        opts = ["check", "-e", script, "--fields", fields, "--pin", "--arg"]
        good = self.cli(*opts, args[0])
        self.assertEqual(good["plan"]["group_keys_sha256"], expected)
        self.assertNotEqual(good["program_sha256"], self.cli(*opts, "keys="+other)["program_sha256"])
        _, summary = self.check_waiting_keys(script, fields, args, good["program_sha256"],
                                             raw, swapped, "qualifying group keys")
        self.assertEqual(summary["group_keys_sha256"], expected)
        self.assertEqual(summary["top"], json.loads(full)["top"])

    def test_change_keys_before_wait(self):
        def usage(test, fmt):
            amounts = dict(build=45, lint=15, test=test, format=fmt)
            return b"".join((json.dumps(dict(tool=k, amount=v, budget=30))+"\n").encode()
                            for k, v in amounts.items())

        raw, swapped = usage(33, 27), usage(27, 33)
        expected = dict(increases=group_keys_sha256(dict(tool="build"), dict(tool="test")),
                        decreases=group_keys_sha256(dict(tool="format"), dict(tool="lint")))
        rule = """jsonl.group_by(.tool,.amount,changes(.sum,per_group(.budget)),1)
jsonl.require_group_keys(.increases,$up)
jsonl.require_group_keys(.decreases,$down)"""
        args = ["up="+expected["increases"], "down="+expected["decreases"]]
        bad = sp.run([*self.args, "run", "--top-only", "-e", rule, "--arg", args[0], "--arg", args[1]],
                     input=swapped, capture_output=True)
        self.assertEqual((bad.returncode, bad.stdout), (1, b""))
        self.assertIn(b".increases", bad.stderr)
        script = rule + "\nawait llm.analyze()"
        fields = ".tool:text,.amount:int,.budget:int"
        opts = ["check", "-e", script, "--fields", fields, "--pin", "--arg", args[0], "--arg"]
        good = self.cli(*opts, args[1])
        self.assertEqual(good["plan"]["change_keys_sha256"], expected)
        self.assertNotEqual(good["program_sha256"], self.cli(*opts, "down="+expected["increases"])["program_sha256"])
        ticket, summary = self.check_waiting_keys(script, fields, args, good["program_sha256"],
                                                  raw, swapped, r"\.increases")
        self.assertEqual(summary["change_keys_sha256"], expected)
        for committed in [True, False]:
            reply = self.cli("resolve", ticket["id"], ticket["request"], "OK")
            self.assertIs(reply["committed"], committed)

    def test_ranking_session(self):
        from hashlib import sha256
        from report_session import read_report, report_session

        n = 2**53 + 1
        raw = b"".join((json.dumps(dict(team=k, units=v))+"\n").encode()
                       for k, v in [('a, "b"', n), ("c", n-1)])
        src = 'jsonl.max_by(.team,.units,1)\njsonl.report("quote_wide")'
        cmd = [*self.args, "run", "--session", "--rankings"]

        def pack(obj):
            return (json.dumps(obj, separators=(",", ":"))+"\n").encode()

        item = dict(id="peak", jsonl=raw.decode(), input_sha256=sha256(raw).hexdigest())
        fixed = [*cmd, "-e", src]
        top = sp.check_output([*self.args, "run", "--top-only", "-e", src], input=raw)
        frame = sp.check_output(fixed, input=pack(item))
        self.assertEqual(frame, b'{"id":"peak","groups":2,"top":'+top.rstrip(b"\n")+b"}\n")
        result = read_report(through_binary64(frame), "peak", rankings=True)
        self.assertEqual(result, dict(groups=2, top=[dict(key='a, "b"', max=str(n))]))
        for bad in [dict(groups=True), dict(groups=0), dict(groups=2049), dict(top=None),
                    dict(top=[]), dict(top=dict(other=[])), dict(extra=1)]:
            with self.assertRaises(ValueError):
                read_report(pack(dict(result, id="peak", **bad)), "peak", rankings=True)

        def signed(code, name):
            digest = self.cli("check", "-e", code, "--pin")["program_sha256"]
            return dict(item, id=name, script=code, program_sha256=digest)

        first = signed(src, "peak")
        over = signed("jsonl.max_by(.team,.units,1)\njsonl.require_range(.groups,0,1)", "over")
        pair = signed('jsonl.group_by(.team,.units,separate,1)\njsonl.report("quote_wide")', "pair")
        jobs = [first, over, dict(first, id="bad", input_sha256="0"*64), pair]
        proc = sp.run([*cmd, "--scripts", "--receipts"], input=b"".join(map(pack, jobs)), capture_output=True)
        self.assertEqual(proc.returncode, 2)
        lines = proc.stdout.splitlines(keepends=True)
        self.assertEqual(len(lines), 4)
        approvals = {j["id"]: (j["program_sha256"], j["input_sha256"]) for j in jobs}
        self.assertEqual(read_report(lines[0], "peak", approvals["peak"], rankings=True), result)
        # A last-value-wins decoder could make an incomplete list look complete.
        for ambiguous in (b'{"groups":2,"groups":1,"top":[{"key":"a","sum":2}]}',
                          b'{"groups":1,"top":[{"key":"a","sum":92,"su\\u006d":2}]}'):
            with self.assertRaisesRegex(ValueError, "duplicate"):
                read_report(b'{"id":"peak",' + ambiguous[1:] + b"\n", "peak", rankings=True)
        # A forwarded decimal can round down to the exact budget in binary64.
        # Reject the token before a host decides whether the peak exceeds it.
        def peak(token):
            return b'{"id":"peak","groups":1,"top":[{"key":"a","max":' + token + b'}]}\n'

        self.assertEqual(json.loads(peak(b"9007199254740993.0"))["top"][0]["max"], 2**53)
        for token in (b"9007199254740993.0", b"9.007199254740993e15", b"1e400",
                      b"NaN", b"Infinity", b"-Infinity"):
            with self.assertRaisesRegex(ValueError, "JSON integer"):
                read_report(peak(token), "peak", rankings=True)
        for token, want in [(b"9007199254740993", 2**53+1), (b'"9007199254740993"', str(2**53+1))]:
            value = read_report(peak(token), "peak", rankings=True)["top"][0]["max"]
            self.assertIs(type(value), type(want))
            self.assertEqual(value, want)
        self.assertIn("2 qualifying groups", json.loads(lines[1])["error"])
        self.assertIn("mismatch", json.loads(lines[2])["error"])
        separate = read_report(lines[3], "pair", approvals["pair"], rankings=True)
        self.assertEqual(set(separate["top"]), {"count", "sum"})
        with report_session([*self.args, "run", "--scripts"], rankings=True, approvals=approvals) as send:
            self.assertEqual(send("peak", raw, script=src, program_sha256=first["program_sha256"]), result)

        # Only b and c changed. The unchanged key belongs to the population,
        # but never occupies a position in either direction of a change list.
        moves = b"".join(pack(dict(k=k, p=p, n=v)) for k,p,v in
                         [("a", 1, 5), ("a", 2, 5), ("b", 1, 2), ("c", 2, 3)])
        rule = ('jsonl.equals(.p,2)\njsonl.group_by(.k,.n,changes(.sum,same_metric(.p==1),"union"),1)'
                '\njsonl.require_range(.groups,2,2)\njsonl.require_group_keys("' +
                group_keys_sha256(dict(k="b"), dict(k="c")) + '")'
                '\njsonl.require_group_keys(.increases,"' + group_keys_sha256(dict(k="c")) + '")'
                '\njsonl.require_group_keys(.decreases,"' + group_keys_sha256(dict(k="b")) + '")')
        with report_session([*self.args, "run", "--scripts"], rankings=True) as send:
            changes = send("changes", moves, script=rule)
            self.assertEqual(changes["groups"], 2)
            self.assertEqual(changes["top"]["decreases"][0]["key"], "b")
            self.assertEqual(changes["top"]["increases"][0]["key"], "c")
            empty = send("empty", raw, script='jsonl.equals(.team,"no")\n' + src)
            self.assertEqual(empty, dict(groups=0, top=[]))

        for flags in [["--allow-select"], ["--summary-text"], ["--top-only"]]:
            invalid = sp.run([*fixed, *flags], input=pack(item), capture_output=True)
            self.assertEqual((invalid.returncode, invalid.stdout), (2, b""))
        invalid = sp.run([*cmd, "-e", "jsonl.select(.team:text)"], input=pack(item), capture_output=True)
        self.assertEqual((invalid.returncode, invalid.stdout), (1, b""))

    def test_top_only(self):
        home = self.home / "standalone"
        cmd = [EXE, "--home", home, "run", "--top-only"]
        examples = ROOT / "examples"
        for args, status in [([examples / "size.mica", "--manifest", "jobs.json"], 2),
                             ([examples / "triage.mica"], 1)]:
            p = sp.run([*cmd, *args], input=b"", capture_output=True)
            self.assertEqual((p.returncode, p.stdout), (status, b""))
            self.assertFalse(home.exists())

        # Embedded punctuation and a 64-bit integer survive an exact projection.
        group = '中文, "top":[]'
        row = dict(key=group, units=2**63 - 1)
        raw = json.dumps(row).encode() + b"\n"
        src = "jsonl.sum_by(.key, .units, 1)"
        result = sp.check_output([*cmd, "-e", src], input=raw)
        expected = [dict(key=group, sum=row["units"])]
        self.assertEqual(result, (json.dumps(expected, ensure_ascii=False, separators=(",", ":")) + "\n").encode())
        failure = sp.run([*cmd, "-e", src], input=raw + b'{"key":"x"}\n', capture_output=True)
        self.assertEqual((failure.returncode, failure.stdout), (1, b""))
        self.assertIn("row 2: missing sum field .units", json.loads(failure.stderr)["error"])

        script = examples / "summary.mica"
        ci = self.fixture.read_bytes()
        full = json.loads(sp.check_output([*self.args, "run", script], input=ci))
        self.assertEqual(json.loads(sp.check_output([*cmd, script], input=ci)), full["top"])
        self.assertFalse((home / "jobs.sqlite").exists())

    def test_select(self):
        script = ROOT / "examples/paths.mica"
        plan = self.cli("check", script)
        self.assertEqual(plan, dict(at_least=dict(field="bytes", value=1024),
                                    select=[dict(field="path", kind="text"), dict(field="bytes", kind="int")]))
        args = [*self.args, "run", script]
        row = b'{"path":"a","bytes":1024}\n'
        self.assertEqual(sp.check_output(args, input=row * 2), row * 2)
        self.assertEqual(sp.check_output(args, input=row.replace(b"1024", b"0")), b"")
        for flags, fragment in [([], "row 2"), (["--top-only"], "stdin"), (["--manifest", "jobs.json"], "stdin")]:
            r = sp.run([*args, *flags], input=row + b'{"bytes":0}\n', capture_output=True)
            self.assertEqual((r.returncode, r.stdout), (1, b""))
            self.assertIn(fragment, json.loads(r.stderr)["error"])
        error = self.cli("submit", "rows", self.fixture.name, "--script", script, code=1)
        self.assertIn("stdin", error["error"])
        self.assertEqual(self.cli("status")["done"], 0)

    def test_multiline_calls(self):
        from independent import call, session

        data = (ROOT / "examples/usage.jsonl").read_bytes()
        rank = ("jsonl.group_by(.tool, .units, [.sum, .count], 1,\n"
                "    count_if(.units >= 1))")
        single = rank.replace("\n    ", " ")
        run = [*self.args, "run", "--top-only", "-e"]
        actual = sp.check_output([*run, rank], input=data)
        self.assertEqual(actual, sp.check_output([*run, single], input=data))
        self.assertEqual(json.loads(actual), [dict(key="lint", sum=9, count=1)])

        # The wrapped receiver must still agree with the sender's integer format.
        sender = self.home / "columns.mica"
        sender.write_text("jsonl.select(\n .tool: text,\n .units: int\n)")
        receiver = 'jsonl.read(\n "quote_wide"\n)\n' + rank
        handoff = ["check", "--from-select", sender, "-e", receiver]
        self.assertIn("integer format mismatch", self.cli(*handoff, code=1)["error"])
        checked = self.cli(*handoff, "--from-quote-wide-ints")
        self.assertEqual(checked["plan"]["input_integers"], "quote_wide")
        wide = data.replace(b'"units":9,', b'"units":9007199254740993,')
        forwarded = sp.check_output([*self.args, "run", sender, "--quote-wide-ints"], input=wide)
        output = sp.check_output([*run, receiver, "--quote-wide-ints"], input=forwarded)
        self.assertEqual(json.loads(output), [dict(key="lint", sum="9007199254740993", count=1)])

        (self.inputs / "usage.jsonl").write_bytes(data)
        review = (ROOT / "examples/repeat-review.mica").read_text()
        source = review.replace(".sum, 1)", "[.sum, .count], 1,\n    count_if(.units >= 1)\n)")
        job = dict(id="wrapped", input="usage.jsonl", args=["records=2", "floor=8"])
        submit = call("submit", **job, script=source)
        check = call("check", script=source, args=job["args"], fields=".tool: text, .units: int")
        _, (plan, issued), _ = session(self.args, [check, submit])
        self.assertTrue(plan["wait"])
        self.assertEqual(issued["state"], "waiting")
        self.assertEqual(issued["summary"]["top"], [dict(key="build", count=2, sum=8)])
        client = MCP(self.args)
        self.addCleanup(client.close)
        retry = client.tool("submit", **job, script=source)
        self.assertFalse(retry["created"])
        self.assertEqual(retry["request"], issued["request"])
        with self.assertRaisesRegex(ValueError, "different input or program"):
            client.tool("submit", **job, script=source.replace("\n    count_if", " count_if"))
        resolved = client.tool("resolve", id=job["id"], request=issued["request"], answer="Reviewed")
        self.assertTrue(resolved["committed"])

    def test_short_queries(self):
        from independent import call, session

        short = ROOT / "examples/size-short.mica"
        full = ROOT / "examples/size.mica"
        data = (ROOT / "examples/files.jsonl").read_bytes()
        (self.inputs / "files.jsonl").write_bytes(data)
        self.assertEqual(self.cli("check", short), self.cli("check", full))
        expected = sp.check_output([*self.args, "run", full], input=data)
        for source in ([short], ["-e", short.read_text().strip()]):
            self.assertEqual(sp.check_output([*self.args, "run", *source], input=data), expected)
        submit = call("submit", id="sizes", input="files.jsonl", script=short.read_text())
        _, (job,), _ = session(self.args, [submit])
        self.assertTrue(job["created"])
        self.assertEqual(job["state"], "done")
        self.assertEqual(job["summary"], json.loads(expected))
        _, (retry,), _ = session(self.args, [submit])
        self.assertFalse(retry["created"])
        # Matching plans do not change the identity of a stored script.
        err = self.cli("submit", "sizes", "files.jsonl", "--script", full, code=1)
        self.assertIn("different input or program", err["error"])

    def test_argument_diagnostics(self):
        from independent import call

        valid = (ROOT / "examples/size.mica").read_text()
        shutil.copyfile(ROOT / "examples/files.jsonl", self.inputs / "files.jsonl")
        script = self.home / "size.mica"
        scratch = self.home / "local"
        client = MCP(self.args)
        self.addCleanup(client.close)
        for original, replacement, message in [
            (".extension", "extension", "line 3, argument 2 (group key) needs a leading dot"),
            (".bytes, 3", "bytes, 3", "line 3, argument 3 (value to sum) needs a leading dot"),
            (", 3)", ", -2)", "line 3, argument 4 (limit) must be an integer from 1 to 20, with_ties(k), reject_split_ties(k) or all"),
            ("1024", "1.5", "line 2, argument 3 (lower bound) must be a signed 64-bit integer"),
        ]:
            source = valid.replace(original, replacement)
            script.write_text(source)
            for command in ("check", "run"):
                proc = sp.run([EXE, "--home", scratch, command, script], input=b"", capture_output=True)
                self.assertEqual((proc.returncode, proc.stdout), (1, b""))
                self.assertEqual(json.loads(proc.stderr), {"error": message})
                inline = sp.run([EXE, "--home", scratch, command, "-e", source], input=b"", capture_output=True)
                self.assertEqual((inline.returncode, inline.stdout, inline.stderr), (1, b"", proc.stderr))
                self.assertFalse(scratch.exists())
            request = call("submit", id="sizes", input="files.jsonl", script=source)
            self.assertEqual(client.rpc("tools/call", request), dict(
                isError=True, content=[dict(type="text", text=message)]))
        # The same empty report with a quoted wide threshold just fits.
        # One extra byte leaves no room for the required report fields.
        filters = [f"jsonl.equals(.tag{i},$label)" for i in range(10)]
        rule = "\n".join(['jsonl.read("counted")', *filters, "jsonl.equals(.tag10,$tail)",
                          "jsonl.sum_by(.supplier,.cents,1)", "jsonl.at_least(.sum,$id)"])
        quoted = rule + '\njsonl.report("quote_wide")'
        values = ["label=" + "\x01"*128, "tail=" + "\x01"*2 + "ab", "id=9007199254740993"]
        opts = [part for value in values for part in ("--arg", value)]
        exact = self.cli("check", "--pin", "-e", quoted, *opts)
        self.assertEqual(client.tool("check", script=quoted, args=values, pin=True), exact)
        output = sp.check_output([*self.args, "run", "-e", quoted, *opts], input=b'["rows",0]')
        self.assertEqual(len(output), 8193)  # includes newline
        self.assertEqual(json.loads(output)["top"], [])
        values[1] += "c"
        opts = [part for value in values for part in ("--arg", value)]
        reason = "bound criteria and minimum report fields exceed the 8 KiB summary limit"
        self.assertEqual(self.cli("check", "--pin", "-e", quoted, *opts, code=1)["error"], reason)
        with self.assertRaisesRegex(ValueError, reason):
            client.tool("check", script=quoted, args=values, pin=True)
        with self.assertRaisesRegex(ValueError, reason):
            client.tool("submit", id="wide", input="files.jsonl", script=quoted, args=values)
        self.assertIn("job not found", self.cli("show", "wide", code=1)["error"])
        plain = self.cli("check", "--pin", "-e", rule, *opts)
        self.assertEqual(client.tool("check", script=rule, args=values, pin=True), plain)

        # The serialized policy is one byte longer at k=10. A rejected
        # binding must not issue a pin or create a waiting job.
        review = rule.replace(".cents,1)", ".cents,with_ties($k))") + "\nawait llm.analyze()"
        fits = ["label=" + "\x01"*127, "tail=" + "\x01"*8 + "ab", "id=9007199254740993", "k=9"]
        too_big = [*fits[:-1], "k=10"]
        first = client.tool("check", script=review, args=fits, pin=True)
        self.assertTrue(first["plan"]["wait"])
        self.assertEqual(first["plan"]["limit"], {"with_ties": 9})
        opts = [part for value in too_big for part in ("--arg", value)]
        self.assertEqual(self.cli("check", "--pin", "-e", review, *opts, code=1)["error"], reason)
        with self.assertRaisesRegex(ValueError, reason):
            client.tool("check", script=review, args=too_big, pin=True)
        with self.assertRaisesRegex(ValueError, reason):
            client.tool("submit", id="tied", input="files.jsonl", script=review, args=too_big)
        self.assertIn("job not found", self.cli("show", "tied", code=1)["error"])
        self.assertEqual(client.tool("check", script=review, args=fits, pin=True), first)

        # Require one fully stocked row for each site. The field descriptions
        # alone exceed the summary budget, even without any parameters.
        reason = "bound criteria alone exceed the 8 KiB summary limit"
        sites = [f"jsonl.require_row(.s=={i},.a>=.A,.b>=.B,.c>=.C,.d>=.D,.e>=.E,.f>=.F)"
                 for i in range(27)]
        stock = "\n".join([*sites, "jsonl.count_by(.team,1)", "await llm.analyze()"])
        self.assertLess(len(stock.encode()), 4096)
        with self.assertRaisesRegex(ValueError, reason):
            client.tool("check", script=stock, pin=True)
        with self.assertRaisesRegex(ValueError, reason):
            client.tool("submit", id="stock", input="files.jsonl", script=stock)
        with self.assertRaisesRegex(ValueError, "job not found"):
            client.tool("show", id="stock")

        # The input ceiling and the filtered minimum rule out every overrun.
        # Keep the denominator when the host has not required a positive hit.
        base = """jsonl.require_range(.ms,0,100)
jsonl.at_least(.limit,100)
jsonl.group_by(.service,indicator(.ms > .limit),.mean,all)"""
        bad = base + "\njsonl.above(.sum,0)\nawait llm.analyze()"
        message = "line 4, argument 2: indicator cannot be positive: jsonl.require_range and indicator disagree on .ms"
        self.assertEqual(self.cli("check", "--pin", "-e", bad, code=1)["error"], message)
        (self.inputs / "over.jsonl").write_bytes(b'{"service":"build","ms":100,"limit":100}\n')
        ticket = dict(id="over", input="over.jsonl")
        for call_name, fields in (("check", dict(pin=True)), ("submit", ticket)):
            with self.assertRaises(ValueError) as error:
                client.tool(call_name, script=bad, **fields)
            self.assertEqual(str(error.exception), message)
        with self.assertRaisesRegex(ValueError, "job not found"):
            client.tool("show", id="over")
        job = client.tool("submit", script=base + "\nawait llm.analyze()", **ticket)
        self.assertTrue(job["created"])
        self.assertEqual(job["state"], "waiting")
        self.assertEqual(job["summary"]["top"], [dict(key="build", count=1, sum=0)])

        # An indirect ceiling also applies to a scalar hit, even when
        # the minimum belongs to the final list or the host's selection.
        rows = """jsonl.require_range(.ms,0,.limit)
jsonl.require_range(.limit,0,100)
jsonl.group_by(.service,indicator(.ms >= 101),.mean,all)"""
        for scope in ("top", "selected"):
            request_rule = (rows + f"\njsonl.require_range({scope}(.sum),$min,10)"
                            + '\nawait llm.analyze("positions")')
            valid_check = client.tool("check", script=request_rule, args=["min=0"], pin=True)
            self.assertTrue(valid_check["plan"]["wait"])
            rejected = self.cli("check", "--pin", "-e", request_rule, "--arg", "min=1", code=1)
            self.assertIn("indicator cannot be positive", rejected["error"])
            ticket = dict(id="limit-" + scope, input="over.jsonl")
            for action, options in (("check", dict(pin=True)), ("submit", ticket)):
                with self.assertRaises(ValueError) as error:
                    client.tool(action, script=request_rule, args=["min=1"], **options)
                self.assertEqual(str(error.exception), rejected["error"])
            with self.assertRaisesRegex(ValueError, "job not found"):
                client.tool("show", id=ticket["id"])
            self.assertEqual(client.tool("check", script=request_rule, args=["min=0"], pin=True),
                             valid_check)

        # A syntactically valid selector can still be absent from the supplied rows.
        short = (ROOT / "examples/size-short.mica").read_text().replace(".bytes, 3", ".byte, 3")
        self.assertEqual(self.cli("check", "-e", short)["value"], "byte")
        raw = (self.inputs / "files.jsonl").read_bytes()
        proc = sp.run([*self.args, "run", "-e", short], input=raw, capture_output=True)
        self.assertEqual((proc.returncode, proc.stdout), (1, b""))
        message = "invalid record at row 1: missing sum field .byte at line 1 column 47"
        self.assertEqual(json.loads(proc.stderr), {"error": message})
        request = call("submit", id="sizes", input="files.jsonl", script=short)
        self.assertEqual(client.rpc("tools/call", request), dict(
            isError=True, content=[dict(type="text", text=message)]))
        # The same job ID is still available after correcting the source.
        saved = client.tool("submit", id="sizes", input="files.jsonl", script=valid)
        self.assertTrue(saved["created"])
        self.assertEqual(saved["state"], "done")
        self.assertEqual(saved["summary"]["top"][0], dict(key="map", sum=8192))

    def test_combined_filters(self):
        from independent import call, session

        example = ROOT / "examples/slow-checks.mica"
        data = (ROOT / "examples/usage.jsonl").read_bytes()
        (self.inputs / "usage.jsonl").write_bytes(data)
        result = json.loads(sp.check_output([*self.args, "run", example], input=data))
        self.assertEqual(result["matched"], 3)
        script = example.read_text().replace(
            "return report(run, tools)",
            "reply = await llm.analyze(tools)\nreturn report(run, tools, reply)")
        submit = call("submit", id="tools", input="usage.jsonl", script=script)
        empty = call("submit", id="none", input="usage.jsonl", script=script.replace("50)", "100)"))
        _, (job, none), _ = session(self.args, [submit, empty])
        self.assertEqual((job["state"], none["state"]), ("waiting", "done"))
        self.assertEqual(none["summary"]["matched"], 0)
        self.assertEqual(job["summary"], result)

        # Same plan, different source. A retry still needs the original script.
        reverse = self.home / "reverse.mica"
        reverse.write_text(script.replace(
            'checks = jsonl.equals(rows, .stage, "check")\nslow = jsonl.at_least(checks, .duration_ms, 50)',
            'long = jsonl.at_least(rows, .duration_ms, 50)\nslow = jsonl.equals(long, .stage, "check")'))
        err = self.cli("submit", "tools", "usage.jsonl", "--script", reverse, code=1)
        self.assertIn("different input or program", err["error"])
        reply = call("resolve", id="tools", request=job["request"], answer="Reviewed")
        _, (retry, first), _ = session(self.args, [submit, reply])
        self.assertFalse(retry["created"])
        self.assertTrue(first["committed"])
        _, (again,), _ = session(self.args, [reply])
        self.assertFalse(again["committed"])
        self.assertEqual(self.cli("show", "tools")["summary"], result)

    def test_bound_rules(self):
        raw = (ROOT / "examples/files.jsonl").read_bytes()
        source = ("jsonl.at_least(.bytes, 1024)\njsonl.sum_by(.extension, .bytes, 3)\n"
                  "jsonl.at_least(.sum, $floor)")
        checked = self.cli("check", "--arg", "floor=5120", "-e", source,
                           "--fields", ".extension: text, .bytes: int")
        self.assertEqual(checked["at_least"], dict(field="bytes", value=1024))
        self.assertEqual(checked["min_total"], 5120)
        result = sp.check_output([*self.args, "run", "-e", source, "--arg", "floor=5120"], input=raw)
        approved = source.replace("$floor", "5120")
        self.assertEqual(result, sp.check_output([*self.args, "run", "-e", approved], input=raw))
        self.assertEqual(json.loads(result)["groups"], 2)
        changed = source.replace("1024", "5120").replace("$floor", "5120")
        self.assertEqual(json.loads(sp.check_output([*self.args, "run", "-e", changed], input=raw))["groups"], 1)
        edge = 2**53 + 1
        wide = self.cli("check", "--quote-wide-ints", "-e", source, "--arg", f"floor={edge}")
        self.assertEqual(wide["min_total"], str(edge))
        for pair, reason in [("floor", "name=value"), ("=1", "name"), ("floor=" + "1" * 4091, "4096"),
                             ("floor=8.0", "line 3, argument 2"), ("floor=1\nother=2", "integer")]:
            self.assertIn(reason, self.cli("check", "-e", source, "--arg", pair, code=1)["error"])
        ci = "r = ci.read(run)\ns = ci.at_least_ms(r, $ms)\nt = ci.top(s, $limit)\nreturn report(run, t)"
        self.assertEqual(self.cli("check", "-e", ci, "--arg", "ms=80", "--arg", "limit=2"),
                         self.cli("check", "-e", ci.replace("$ms", "80").replace("$limit", "2")))
        for ms, limit in [("0", "1"), ("-1", "1"), ("1", "21")]:
            self.cli("check", "-e", ci, "--arg", "ms="+ms, "--arg", "limit="+limit, code=1)

    def test_bound_replay(self):
        from independent import call, session

        script = ("r = jsonl.read(run)\ns = jsonl.equals(r, .tool, $tool)\n"
                  "t = jsonl.sum_by(s, .tool, .units, $k)\np = jsonl.at_least(t, .sum, $floor)\n"
                  "reply = await llm.analyze(p)\nreturn report(run, p, reply)")
        path = self.home / "review.mica"
        path.write_text(script)
        shutil.copyfile(ROOT / "examples/usage.jsonl", self.inputs / "usage.jsonl")
        job = dict(id="review", input="usage.jsonl")
        values = ["tool=format, lint", "k=1", "floor=2"]
        fields = ".tool: text, .units: int"
        client = MCP(self.args)
        try:
            for args in [[], values[:-1], [*values, "n=3"], [*values, "k=1"], [*values, 4], {"k": 1}]:
                with self.assertRaises(ValueError):
                    client.tool("check", script=script, args=args, fields=fields)
            prior = client.tool("check", script=script, args=["tool=test", "k=1", "floor=1"])
            self.assertEqual(prior["equals"]["value"], "test")
            with self.assertRaisesRegex(ValueError, "missing argument"):
                client.tool("submit", **job, script=script)
            self.assertEqual(client.tool("status")["waiting"], 0)
            client.tool("check", script=script, args=["tool=test", "k=1", "floor=1"], fields=fields)
            issued = client.tool("submit", **job, script=script, args=values)
            self.assertEqual(issued["state"], "waiting")
            self.assertEqual(issued["summary"]["top"], [dict(key="format, lint", sum=2)])
            self.assertEqual(issued["summary"]["min_total"], 2)
            with self.assertRaisesRegex(ValueError, "different input or program"):
                # Even a changed limit giving an identical report needs a new ID.
                client.tool("submit", **job, script=script, args=[values[0], "k=2", values[2]])
        finally:
            client.close()

        options = ["--script", path, "--arg", values[2], "--arg", values[0], "--arg", values[1]]
        replay = self.cli("submit", "review", "usage.jsonl", *options)
        self.assertFalse(replay["created"])
        self.assertEqual(replay["request"], issued["request"])
        manifest = self.home / "jobs.json"
        manifest.write_text(json.dumps([job, dict(job, id="again")]))
        batch = self.cli("batch", manifest, *options)
        self.assertEqual((batch["created"], batch["errors"], batch["input_scans"]), (1, 0, 1))
        _, (repeat, pending), _ = session(self.args, [
            call("batch", script=script, jobs=[job], args=values), call("pending")])
        self.assertEqual((repeat["created"], repeat["errors"]), (0, 0))
        self.assertEqual([item["id"] for item in pending["items"]], ["again", "review"])
        self.assertEqual(self.cli("show", "review")["summary"], issued["summary"])

    def test_selection_digest_handoff(self):
        from hashlib import sha256
        q, start = 2**53, 1700000000000000000
        cases = [
            (".tool:text,.units:int", "units",
             [dict(tool="build",units=q+1),dict(tool="build",units=-q)],
             'jsonl.sum_by(.tool,.units,1)\njsonl.at_least(.sum,1)',
             [dict(key="build",sum=1)], []),
            (".account:int,.label:text,.units:int", "account",
             [dict(account=q+1,label="批次 β",units=8),dict(account=q,label="批次 β",units=9)],
             'jsonl.sum_by(.account:int,.units,1)\njsonl.report("quote_wide")',
             [dict(key=str(q),sum=9)], [dict(key=str(q),sum=17)]),
            (".signature:text,.status:text,.time_ns:int", "time_ns",
             [dict(signature="publish",status="passed",time_ns=start-1),
              dict(signature="other",status="failed",time_ns=start)],
             f'jsonl.require_row(.signature == "publish",.status == "passed",.time_ns >= {start})\n'
             f'jsonl.at_least(.time_ns,{start})\njsonl.equals(.status,"failed")\n'
             'jsonl.count_value(.signature,"publish")', None, []),
        ]
        def run(script, data, *opts, error=None):
            p = sp.run([*self.args,"run","-e",script,*opts],input=data,capture_output=True)
            if error:
                self.assertEqual((p.returncode,p.stdout),(1,b""))
                self.assertIn(error,json.loads(p.stderr)["error"])
            else:
                self.assertEqual(p.returncode,0,p.stderr)
                return json.loads(p.stdout)
        read = 'jsonl.read("quote_wide","counted")\n'
        for fields, key, rows, rule, expected, wrong in cases:
            writer = f'jsonl.select({fields},"quote_wide","counted")'
            raw = "".join(json.dumps(r)+"\n" for r in rows).encode()
            origin = sp.check_output([*self.args,"run","-e",writer],input=raw)
            digest = sha256(origin).hexdigest()
            # A relay changes member order and whitespace. If it coerces the
            # quoted integer into a double and back, the wire type still fits.
            def relay(rounded):
                lines = []
                for row in map(json.loads,origin.splitlines()):
                    if isinstance(row,dict):
                        row = dict(reversed(list(row.items())))
                        if rounded:
                            row[key] = str(int(float(row[key])))
                    lines.append(json.dumps(row)+"\r\n")
                return "".join(lines).encode()
            good, bad = relay(False), relay(True)
            self.assertNotEqual(good,bad)
            self.assertEqual(len(good),len(bad))
            self.assertEqual(run(read+rule,bad)["top"],wrong)
            checked = read+f"jsonl.require_selection($approved,{fields})\n"+rule
            opts = ["--arg","approved="+digest]
            if expected is None:
                run(checked,good,*opts,error="require_row 1")
            else:
                run(read+rule,good,"--input-sha256",digest,error="input SHA-256 mismatch")
                result = run(checked,good,*opts,"--input-sha256",sha256(good).hexdigest())
                self.assertEqual(result["top"],expected)
                self.assertEqual(result["input_bytes"],len(good))
                self.assertEqual(result["require_selection"]["sha256"],digest)
            run(checked,bad,*opts,error="selection SHA-256 mismatch")
            run(checked,bad,*opts,"--top-only",error="selection SHA-256 mismatch")

    def test_selection_digest_before_wait(self):
        from hashlib import sha256
        from reuse import review_by_keys, confirmed_items
        writer = 'jsonl.select(.tool:text,.units:int,"quote_wide","counted")'
        data = b'{"tool":"build","units":9007199254740993}\n{"tool":"build","units":-9007199254740992}\n'
        origin = sp.check_output([*self.args,"run","-e",writer],input=data)
        digest = sha256(origin).hexdigest()
        good = origin.replace(b'":', b'": ')
        bad = good.replace(b"9007199254740993",b"9007199254740992")
        script = """jsonl.read("quote_wide","counted")
jsonl.require_selection($approved,.tool:text,.units:int)
jsonl.sum_by(.tool,.units,1)
jsonl.at_least(.sum,1)
await llm.analyze("positions")"""
        path = self.home/"sender.mica"
        path.write_text(writer)
        args = ["approved="+digest]
        pair = self.cli("check","--pin","--from-select",path,"-e",script,"--arg",*args)
        m = MCP(self.args)
        try:
            upstream = dict(script=writer)
            self.assertEqual(pair,m.tool("check",from_select=upstream,script=script,args=args,pin=True))
            swapped = script.replace(".tool:text,.units:int",".units:int,.tool:text")
            with self.assertRaisesRegex(ValueError,"in order"):
                m.tool("check",from_select=upstream,script=swapped,args=args)
            for s in ["no",digest[:-1],"x"*64]:
                with self.assertRaisesRegex(ValueError,"SHA-256"):
                    m.tool("check",script=script,args=["approved="+s])
            changed = m.tool("check",script=script,args=["approved="+sha256(bad).hexdigest()],pin=True)
            jobs = []
            for name,content in [("bad",bad),("good",good)]:
                (self.inputs/(name+".jsonl")).write_bytes(content)
                jobs.append(dict(id=name,input=name+".jsonl",input_sha256=sha256(content).hexdigest()))
            pin = m.tool("check",script=script,args=args,requests=jobs,pin=True)
            self.assertNotEqual(pin["program_sha256"],changed["program_sha256"])
            self.assertEqual(pin["program_sha256"],pair["consumer"]["program_sha256"])
            rule = pin["plan"]["require_selection"]
            self.assertEqual(rule,dict(sha256=digest,fields=pair["from_select"]["plan"]["select"]))
            tasks = [dict(j,request=t["request"]) for j,t in zip(jobs,pin["requests"],strict=True)]
            with self.assertRaisesRegex(ValueError,"selection SHA-256 mismatch"):
                m.tool("submit",**tasks[0],program_sha256=pin["program_sha256"])
            status = m.tool("status")
            self.assertEqual((status["waiting"],status["done"]),(0,0))
            result = m.tool("batch",jobs=tasks,workers=2,program_sha256=pin["program_sha256"])
            self.assertEqual((result["created"],result["errors"]),(1,1))
            self.assertIn("selection SHA-256 mismatch",result["items"][0]["error"])
            ticket = pin["requests"][1]
        finally:
            m.close()
        self.assertIn("job not found",self.cli("show","bad",code=1)["error"])
        (self.inputs/"good.jsonl").unlink()
        client = MCP(self.args)
        self.addCleanup(client.close)
        job = client.tool("show",**ticket)
        self.assertEqual(job["summary"]["require_selection"],rule)
        reply = review_by_keys(ticket,job,[dict(tool="build")])
        ack = client.tool("resolve",**reply,confirm_review=True)
        self.assertEqual(confirmed_items(reply,job,ack),[dict(key="build",sum=1)])

    def test_input_sha256(self):
        from hashlib import sha256

        fields = "jsonl.select(.extension: text, .bytes: int)"
        rank = "jsonl.sum_by(.extension, .bytes, 1)"
        raw = (ROOT / "examples/files.jsonl").read_bytes()
        original = sp.check_output([*self.args, "run", "-e", fields], input=raw)
        approved = sha256(original).hexdigest()
        # Repeated JS charge in place of the other. Row and byte counts,
        # group count and even the winning total stay unchanged.
        received = original.replace(b"2048", b"4096")
        mismatch = sha256(received).hexdigest()
        expected = json.loads(sp.check_output([*self.args, "run", "-e", rank,
                                               "--input-sha256", approved.upper()], input=original))
        wrong = json.loads(sp.check_output([*self.args, "run", "-e", rank], input=received))
        self.assertEqual(expected["top"], [dict(key="map", sum=8192)])
        self.assertEqual(wrong, dict(expected, top=[dict(key="js", sum=8192)]))
        for script, opts in [(rank, []), (rank, ["--top-only"]), (fields, ["--quote-wide-ints"])]:
            p = sp.run([*self.args, "run", "-e", script, "--input-sha256", approved, *opts],
                       input=received, capture_output=True)
            self.assertEqual((p.returncode, p.stdout), (1, b""))
            self.assertEqual(json.loads(p.stderr), dict(error="input SHA-256 mismatch"))

        filename = "forwarded.jsonl"
        (self.inputs / filename).write_bytes(original)
        script = self.home / "review.mica"
        script.write_text("""rows = jsonl.read(run)
sizes = jsonl.sum_by(rows, .extension, .bytes, 1)
reply = await llm.analyze(sizes)
return report(run, sizes, reply)""")
        args = ["submit", "checked", filename, "--script", script]
        self.assertIn("mismatch", self.cli(*args, "--input-sha256", mismatch, code=1)["error"])
        self.assertIn("job not found", self.cli("show", "checked", code=1)["error"])
        first = self.cli(*args, "--input-sha256", approved)
        self.assertEqual((first["state"], first["summary"]), ("waiting", expected))
        self.assertEqual(self.cli(*args), dict(first, created=False))
        self.assertIn("mismatch", self.cli(*args, "--input-sha256", mismatch, code=1)["error"])

        plain = dict(id="plain", input=filename)
        good = dict(plain, id="good", input_sha256=approved)
        bad = dict(plain, id="stale", input_sha256=mismatch)
        manifest = self.home / "list.json"
        manifest.write_text(json.dumps([plain, good, bad]))
        local = [*self.args, "run", "-e", rank, "--manifest", manifest]
        result = sp.run(local, capture_output=True)
        self.assertEqual((result.returncode, result.stdout), (1, b""))
        self.assertIn("job stale: input SHA-256 mismatch", json.loads(result.stderr)["error"])
        self.assertEqual(sp.run([*local, "--input-sha256", approved], capture_output=True).returncode, 2)
        batch = self.cli("batch", manifest, "--script", script, code=2)
        self.assertEqual((batch["created"], batch["errors"], batch["input_scans"]), (2, 1, 1))
        self.assertEqual(batch["items"][2], dict(id="stale", error="input SHA-256 mismatch"))
        manifest.write_text(json.dumps([good, plain]))
        report = json.loads(sp.check_output(local))
        self.assertEqual(report["input_scans"], 1)
        self.assertEqual([item["summary"] for item in report["items"]], [expected, expected])

        client = MCP(self.args)
        self.addCleanup(client.close)
        source = script.read_text()
        again = client.tool("submit", id="checked", input=filename, script=source, input_sha256=approved)
        self.assertEqual(again, dict(first, created=False))
        with self.assertRaisesRegex(ValueError, "mismatch"):
            client.tool("submit", id="checked", input=filename, script=source, input_sha256=mismatch)
        # Reject malformed declarations before any job in the batch is created.
        for invalid in [None, "", "g"*64, approved[:-1], approved+"0", True]:
            with self.assertRaises(ValueError):
                client.tool("batch", jobs=[dict(plain, id="new"), dict(bad, input_sha256=invalid)])
            with self.assertRaises(ValueError):
                client.tool("submit", id="new", input=filename, input_sha256=invalid)
        self.assertIn("job not found", self.cli("show", "new", code=1)["error"])
        retry = client.tool("batch", jobs=[bad, good, plain], script=source)
        self.assertEqual((retry["created"], retry["errors"], retry["input_scans"]), (0, 1, 1))
        self.assertEqual(retry["items"][0], batch["items"][2])
        fixed = client.tool("submit", **dict(bad, input_sha256=approved), script=source)
        self.assertTrue(fixed["created"])
        self.assertEqual(fixed["summary"], expected)
        reply = dict(id="stale", request=fixed["request"], answer="Review map")
        self.assertTrue(client.tool("resolve", **reply)["committed"])
        self.assertFalse(client.tool("resolve", **reply)["committed"])

    def test_required_rows(self):
        from independent import call, session
        from hashlib import sha256

        run = self.inline

        def reject(script, raw, *opts):
            p = sp.run([*self.args, "run", "-e", script, *opts], input=raw, capture_output=True)
            self.assertEqual((p.returncode, p.stdout), (1, b""))
            self.assertIn("require_row 1", json.loads(p.stderr)["error"])

        files = (ROOT / "examples/files.jsonl").read_bytes()
        absent = files.replace(b"mark.svg", b"mask.svg")
        size = 'jsonl.at_least(.bytes, 1024)\njsonl.sum_value(.path, .bytes, "mark.svg")'
        self.assertEqual(run(size, files), run(size, absent))
        guard = 'jsonl.require_row(.path == "mark.svg")\n'
        self.assertEqual(json.loads(run(guard + size, files))["top"], [])
        reject(guard + size, absent, "--top-only")
        # The required file is filtered out. No row of an otherwise valid
        # projection can escape if an input requirement remains unsatisfied.
        select = "jsonl.at_least(.bytes, 1024)\njsonl.select(.extension: text, .bytes: int)"
        self.assertEqual(run(guard + select, files, select=True), run(select, files, select=True))
        reject(guard + select, absent)

        log = (ROOT / "examples/usage.jsonl").read_bytes()
        zero = log.replace(b'"units":5', b'"units":0')
        gone = zero.replace(b'"test","stage":"check"', b'"rest","stage":"check"')
        body = 'jsonl.equals(.stage, "check")\njsonl.at_least(.units, 1)\njsonl.count_value(.tool, "test")'
        self.assertEqual(run(body, zero), run(body, gone))
        prefix = 'jsonl.require_row(.tool == "test", .stage == "check")\n'
        reject(prefix + body, gone)
        source = """rows = jsonl.read(run)
seen = jsonl.require_row(rows,
    .tool == $target, .stage == "check")
stage = jsonl.equals(seen, .stage, "check")
paid = jsonl.at_least(stage, .units, 1)
hits = jsonl.count_value(paid, .tool, $target)
reply = await llm.analyze(hits)
return report(run, hits, reply)"""
        fields = ".tool: text, .stage: text, .units: int"
        args = ["target=test"]
        check = call("check", script=source, args=args, fields=fields)
        plan = self.cli("check", "-e", source, "--arg", args[0], "--fields", fields)
        self.assertEqual(plan["require_rows"], [dict(equals=[
            dict(field="stage", value="check"), dict(field="tool", value="test")])])
        bad = self.cli("check", "-e", source, "--arg", args[0], "--fields", ".stage: text", code=1)
        self.assertIn("line 3, argument 2: unknown field .tool", bad["error"])
        jobs = []
        for name, data in [("empty", zero), ("gone", gone), ("paid", log)]:
            (self.inputs / (name + ".jsonl")).write_bytes(data)
            jobs.append(dict(id=name, input=name + ".jsonl", input_sha256=sha256(data).hexdigest()))
        jobs.append(dict(jobs[1], id="copy"))
        batch = call("batch", script=source, args=args, jobs=jobs)
        _, (checked, receipt), _ = session(self.args, [check, batch])
        self.assertEqual(checked, plan)
        self.assertEqual((receipt["input_scans"], receipt["created"], receipt["errors"]), (3, 2, 2))
        empty, missing, paid, copy = receipt["items"]
        self.assertEqual((empty["state"], paid["state"]), ("done", "waiting"))
        for failed in (missing, copy):
            self.assertIn("require_row 1", failed["error"])
            self.assertIn("job not found", self.cli("show", failed["id"], code=1)["error"])
        self.assertEqual(self.cli("show", "empty")["summary"], json.loads(run(prefix+body, zero)))
        _, (page, retry), _ = session(self.args, [call("pending", details=True), batch])
        self.assertEqual((retry["created"], retry["errors"]), (0, 2))
        self.assertEqual(page["items"], [self.cli("show", "paid")])
        self.assertEqual(page["items"][0]["summary"], json.loads(run(prefix+body, log)))
        self.assertEqual(page["items"][0]["request"], paid["request"])
        reply = call("resolve", id="paid", request=paid["request"], answer="Reviewed")
        _, (one, two), _ = session(self.args, [reply, reply])
        self.assertEqual((one["committed"], two["committed"]), (True, False))

    def test_unique_input(self):
        from hashlib import sha256
        from independent import call, session

        run = self.inline

        def reject(script, data, expected, *opts):
            cmd = [*self.args, "run", "-e", script, "--input-sha256", sha256(data).hexdigest(), *opts]
            failure = sp.run(cmd, input=data, capture_output=True)
            self.assertEqual((failure.returncode, failure.stdout), (1, b""))
            self.assertIn(expected, json.loads(failure.stderr)["error"])

        # A replayed file looks like another file of the same size.
        raw = (ROOT / "examples/files.jsonl").read_bytes()
        first = raw.splitlines(keepends=True)[0]
        replay = raw + first
        fresh = raw + first.replace(b"app.js", b"dev.js")
        sizes = "jsonl.sum_by(.extension, .bytes, 1)"
        guard = "jsonl.require_unique(.path: text)\n"
        self.assertEqual(run(sizes, replay), run(sizes, fresh))
        for data, winner in [(raw, "map"), (fresh, "js")]:
            result = json.loads(run(guard + sizes, data))
            self.assertEqual(result["top"][0]["key"], winner)
            self.assertEqual(result["require_unique"], [dict(field="path", kind="text")])
        reject(guard + sizes, replay, "duplicate identity at rows 1 and 7", "--top-only")
        select = guard + "jsonl.select(.extension: text, .bytes: int)"
        self.assertNotIn(b"path", run(select, raw, select=True))
        reject(select, replay, "duplicate identity at rows 1 and 7")

        # These two ledgers have equal byte counts, charges, refunds and ranks.
        # Only one of the two extra charges has a new identity.
        log = (ROOT / "examples/usage.jsonl").read_bytes()
        rows = [dict(event_id=2**53 + i, **json.loads(line)) for i, line in enumerate(log.splitlines())]

        def encode(items):
            return b"".join((json.dumps(item, separators=(",", ":")) + "\n").encode() for item in items)

        billed = encode(rows + [dict(rows[0], event_id=2**53 + len(rows))])
        copied = encode(rows + [rows[0]])
        body = "jsonl.group_by(.tool, .units, .sum, all, count_if(.units >= 1))\njsonl.at_least(.sum, 11)"
        guarded = "jsonl.require_unique(.event_id: int)\n" + body
        self.assertEqual(run(body, billed), run(body, copied))
        reject(guarded, copied, "duplicate identity at rows 1 and 9")
        self.assertEqual(json.loads(run(guarded, encode(rows)))["top"], [])
        self.assertEqual(json.loads(run(guarded, billed))["top"], [dict(key="build", sum=14, count=3)])
        repeat = ("jsonl.require_unique(.event_id:int)\njsonl.above(.units,0)\n"
                  "jsonl.count_by(.tool,all)\njsonl.at_least(.count,2)")
        repeated = json.loads(run(repeat, encode(rows)))
        self.assertEqual((repeated["matched"], repeated["top"]), (5, [dict(key="build", count=2)]))
        split = repeat.replace("count_by(.tool", "count_by([.tool,.event_id:int]")
        reject(split, encode(rows), "line 4, argument 2: .count cannot exceed 1 per group")

        source = """rows = jsonl.read(run)
checked = jsonl.require_unique(rows, .event_id: int)
totals = jsonl.group_by(checked, .tool, .units, .sum, all, count_if(.units >= 1))
review = jsonl.at_least(totals, .sum, $floor)
reply = await llm.analyze(review)
return report(run, review, reply)"""
        fields = ".tool: text, .units: int, .event_id: int"
        plan = self.cli("check", "-e", source, "--fields", fields, "--arg", "floor=11")
        self.assertEqual(plan["require_unique"], [dict(field="event_id", kind="int")])
        jobs = []
        for name, data in [("base", encode(rows)), ("billed", billed), ("copy", copied)]:
            (self.inputs / (name + ".jsonl")).write_bytes(data)
            jobs.append(dict(id=name, input=name + ".jsonl", input_sha256=sha256(data).hexdigest()))
        jobs.append(dict(jobs[-1], id="again"))
        batch = call("batch", jobs=jobs, script=source, args=["floor=11"])
        check = call("check", fields=fields, script=source, args=["floor=11"])
        _, (checked, issued), _ = session(self.args, [check, batch])
        self.assertEqual(checked, plan)
        self.assertEqual((issued["input_scans"], issued["created"], issued["errors"]), (3, 2, 2))
        base, paid, *failed = issued["items"]
        self.assertEqual((base["state"], paid["state"]), ("done", "waiting"))
        for item in failed:
            self.assertIn("duplicate identity at rows 1 and 9", item["error"])
            self.assertIn("job not found", self.cli("show", item["id"], code=1)["error"])
        _, (pending, retry), _ = session(self.args, [call("pending", details=True), batch])
        self.assertEqual((retry["created"], retry["errors"]), (0, 2))
        self.assertEqual(pending["items"], [self.cli("show", "billed")])
        summary = pending["items"][0]["summary"]
        self.assertEqual(summary, json.loads(run(guarded, billed)))
        self.assertNotIn(str(2**53), json.dumps(summary))
        reply = call("resolve", id="billed", request=paid["request"], answer="Checked charge")
        _, (saved, repeated), _ = session(self.args, [reply, reply])
        self.assertTrue(saved["committed"])
        self.assertFalse(repeated["committed"])

    def test_composite_groups(self):
        from independent import call, session

        def run(script, data, *options):
            return sp.check_output([*self.args, "run", *options, "-e", script], input=data)

        def encode(rows):
            return b"".join((json.dumps(r, separators=(",", ":")) + "\n").encode() for r in rows)

        # Both one-column reports (including input size) are identical.
        # Only one ledger has a project/tool pair over its allowance.
        def ledger(diagonal, other):
            return encode(dict(project=p, tool=t, units=n)
                          for i, p in enumerate(("web", "ios"))
                          for j, t in enumerate(("build", "test"))
                          for n in (diagonal if i == j else other, -2))

        split, flat = ledger(14, 10), ledger(12, 12)
        query = "jsonl.sum_by([.project, .tool], .units, all)\njsonl.at_least(.sum, 11)"
        for key in [".project", ".tool"]:
            scalar = query.replace("[.project, .tool]", key)
            self.assertEqual(self.inline(scalar, split), self.inline(scalar, flat))
        top = [dict(key=["ios", "test"], sum=12), dict(key=["web", "build"], sum=12)]
        self.assertEqual(json.loads(run(query, split, "--top-only")), top)
        self.assertEqual(json.loads(run(query, flat, "--top-only")), [])
        bad = split + b'{"project":"web","units":12}\n'
        p = sp.run([*self.args, "run", "-e", query, "--top-only"], input=bad, capture_output=True)
        self.assertEqual((p.returncode, p.stdout), (1, b""))
        self.assertIn("missing grouping field .tool", json.loads(p.stderr)["error"])

        files = "jsonl.sum_by([.bundle, .extension], .bytes, all)\njsonl.at_least(.sum, 8192)"
        for diagonal, other, expected in [(8192, 4096, [["app", "css"], ["web", "js"]]), (6144, 6144, [])]:
            data = encode(dict(bundle=b, extension=e, bytes=diagonal if i == j else other)
                          for i, b in enumerate(("web", "app")) for j, e in enumerate(("js", "css")))
            self.assertEqual(json.loads(run(files, data, "--top-only")), [dict(key=k, sum=8192) for k in expected])

        # The pair that is over by one must survive both integer and key encoding.
        edge = 2**53 + 1
        wide = encode(dict(project=p, tool=t, units=n)
                      for p, t, delta in [("a", "b,c", 1), ("a,b", "c", 0)]
                      for n in [2**52, 2**52 + delta])
        report = json.loads(run(query.replace("11)", f"{edge})"), wide, "--quote-wide-ints"))
        self.assertEqual(report["sum_by"], ["project", "tool"])
        self.assertEqual(report["min_total"], str(edge))
        self.assertEqual(report["top"], [dict(key=["a", "b,c"], sum=str(edge))])

        source = (ROOT / "examples/repeat-review.mica").read_text().replace(
            ".tool, .units, .sum, 1)", "[.project, .tool], .units, .sum, all, count_if(.units >= 1))")
        fields = ".project: text, .tool: text, .units: int"
        args = ["records=1", "floor=11"]
        plan = self.cli("check", "-e", source, "--fields", fields, "--arg", args[0], "--arg", args[1])
        self.assertEqual(plan["group_by"], ["project", "tool"])
        jobs = []
        for name, data in [("split", split), ("flat", flat)]:
            (self.inputs / (name + ".jsonl")).write_bytes(data)
            jobs.append(dict(id=name, input=name + ".jsonl"))
        batch = call("batch", script=source, args=args, jobs=jobs)
        check = call("check", script=source, args=args, fields=fields)
        _, (checked, issued), _ = session(self.args, [check, batch])
        self.assertEqual(checked, plan)
        self.assertEqual([r["state"] for r in issued["items"]], ["waiting", "done"])
        _, (pending, retry), _ = session(self.args, [call("pending", details=True), batch])
        self.assertEqual((retry["created"], retry["errors"]), (0, 0))
        self.assertEqual(pending["items"], [self.cli("show", "split")])
        summary = pending["items"][0]["summary"]
        self.assertEqual((summary["group_by"], summary["matched"], summary["groups"]), (plan["group_by"], 8, 2))
        self.assertEqual(summary["top"], [dict(item, count=1) for item in top])
        reply = call("resolve", id="split", request=issued["items"][0]["request"], answer="Reviewed both pairs")
        _, (saved, replay), _ = session(self.args, [reply, reply])
        self.assertTrue(saved["committed"])
        self.assertFalse(replay["committed"])

    def test_every_qualifying_group(self):
        from independent import call, session

        def run(script, data, *options):
            return sp.check_output([*self.args, "run", *options, "-e", script], input=data)

        skipped = (ROOT / "examples/skipped.mica").read_text()
        six = (ROOT / "examples/six.jsonl").read_bytes()
        other = six.replace(b"publish", b"preview")
        self.assertEqual(self.inline(skipped, six), self.inline(skipped, other))
        for data, last in [(six, "publish"), (other, "preview")]:
            items = json.loads(run(skipped.replace(", 5)", ", all)"), data, "--top-only"))
            self.assertEqual((len(items), items[-1]), (6, dict(key=last, count=1)))

        # Two bills have identical top 20 reports, including rows and input size.
        leaders = b"".join(b'{"tool":"T%02d","units":10}\n' % i for i in reversed(range(20)))
        bill = leaders + b'{"tool":"build","units":9}\n'
        swap = bill.replace(b"build", b"cache")
        query = "jsonl.sum_by(.tool, .units, 20)\njsonl.at_least(.sum, 9)"
        self.assertEqual(self.inline(query, bill), self.inline(query, swap))
        complete = query.replace("20)", "all)")
        for data, last in [(bill, "build"), (swap, "cache")]:
            result = json.loads(self.inline(complete, data))
            expected = [dict(key=f"T{i:02}", sum=10) for i in range(20)] + [dict(key=last, sum=9)]
            self.assertEqual((result["groups"], result["limit"], result["top"]), (21, "all", expected))
            self.assertEqual(json.loads(run(complete, data, "--top-only")), expected)

        big = b"".join(b'{"tool":"%03d%s","units":9}\n' % (i, b"x"*116) for i in range(64))
        # The budget applies after group filtering but before projecting the array.
        none = big.replace(b":9}", b":8}")
        self.assertEqual(run(complete, none, "--top-only"), b"[]\n")
        jobs = []
        for name, data in [("bill", bill), ("big", big), ("none", none)]:
            (self.inputs / (name + ".jsonl")).write_bytes(data)
            jobs.append(dict(id=name, input=name + ".jsonl"))
        manifest = self.home / "jobs.json"
        manifest.write_text(json.dumps(jobs))
        for extra in [[], ["--top-only"], ["--manifest", manifest]]:
            p = sp.run([*self.args, "run", "-e", complete, *extra], input=big, capture_output=True)
            self.assertEqual((p.returncode, p.stdout), (1, b""))
            self.assertIn("summary over 8 KiB", json.loads(p.stderr)["error"])

        source = (ROOT / "examples/repeat-review.mica").read_text().replace(".sum, 1)", ".sum, all)")
        values = ["records=1", "floor=9"]
        plan = self.cli("check", "-e", source, "--arg", values[0], "--arg", values[1])
        self.assertEqual((plan["limit"], plan["wait"]), ("all", True))
        batch = call("batch", jobs=jobs, script=source, args=values)
        _, (checked, issued), _ = session(self.args, [call("check", script=source, args=values), batch])
        self.assertEqual(checked, plan)
        self.assertEqual((issued["created"], issued["errors"]), (2, 1))
        first, rejected, empty = issued["items"]
        self.assertEqual((first["state"], empty["state"]), ("waiting", "done"))
        self.assertIn("summary over 8 KiB", rejected["error"])
        self.assertIn("job not found", self.cli("show", "big", code=1)["error"])
        _, (pending, retry), _ = session(self.args, [call("pending", details=True), batch])
        self.assertEqual((retry["created"], retry["errors"]), (0, 1))
        self.assertEqual(pending["items"], [self.cli("show", "bill")])
        summary = pending["items"][0]["summary"]
        self.assertEqual((summary["limit"], summary["groups"], len(summary["top"])), ("all", 21, 21))
        self.assertEqual(summary["top"][-1], dict(key="build", count=1, sum=9))
        reply = call("resolve", id="bill", request=first["request"], answer="Checked 21 tools")
        _, (saved, replay), _ = session(self.args, [reply, reply])
        self.assertTrue(saved["committed"])
        self.assertFalse(replay["committed"])

    def test_group_minimum(self):
        from independent import call, session

        raw = (ROOT / "examples/files.jsonl").read_bytes()
        smaller = raw.replace(b"4096", b"2048")
        rank = "jsonl.sum_by(.extension, .bytes, 1)"
        local = rank + "\njsonl.at_least(.sum, 5120)"

        def run(script, data, *options):
            return sp.check_output([*self.args, "run", *options, "-e", script], input=data)

        # Identical row counts, byte counts and first place in the old reports.
        self.assertEqual(self.inline(rank, raw), self.inline(rank, smaller))
        top = [dict(key="map", sum=8192)]
        for data, groups in [(raw, 2), (smaller, 1)]:
            report = json.loads(self.inline(local, data))
            self.assertEqual(report, dict(rows=6, matched=6, groups=groups, input_bytes=len(data),
                                          sum_by="extension", value="bytes", min_total=5120, top=top))
            self.assertEqual(json.loads(run(local, data, "--top-only")), top)
        many = b"".join(b'{"extension":"x%d","bytes":5120}\n' % i for i in range(21))
        report = json.loads(self.inline(local, many))
        self.assertEqual((report["groups"], report["top"]), (21, [dict(key="x0", sum=5120)]))

        source = (ROOT / "examples/net-review.mica").read_text()
        usage = (ROOT / "examples/usage.jsonl").read_bytes()
        (self.inputs / "balanced.jsonl").write_bytes(usage)
        (self.inputs / "one.jsonl").write_bytes(usage.replace(b'"units":-5', b'"units":-4'))
        fields = ".tool: text, .units: int"
        expected = dict(sum_by="tool", value="units", only_key="test", min_total=1, limit=1, wait=True)
        self.assertEqual(self.cli("check", "-e", source, "--fields", fields), expected)
        jobs = [dict(id=name, input=name+".jsonl") for name in ("balanced", "one")]
        batch = call("batch", script=source, jobs=jobs, ttl_seconds=600)
        _, (checked, saved), _ = session(self.args, [call("check", script=source, fields=fields), batch])
        self.assertEqual(checked, expected)
        self.assertEqual([r["state"] for r in saved["items"]], ["done", "waiting"])
        _, (balanced, one, pending, retry), _ = session(self.args, [
            call("show", id="balanced"), call("show", id="one"), call("pending"), batch])
        self.assertIsNone(balanced["expires_at_ms"])
        self.assertIsNotNone(one["expires_at_ms"])
        self.assertEqual(pending["items"], [dict(id="one", request=one["request"])])
        self.assertEqual((retry["created"], retry["errors"]), (0, 0))
        for job, items in [(balanced, []), (one, [dict(key="test", sum=1)])]:
            report = job["summary"]
            self.assertEqual((report["matched"], report["groups"], report["top"]), (3, len(items), items))
            self.assertEqual(report["min_total"], 1)
        reply = call("resolve", id="one", request=one["request"], answer="Reviewed")
        _, (saved, replay), _ = session(self.args, [reply, reply])
        self.assertTrue(saved["committed"])
        self.assertFalse(replay["committed"])

        # Keep the threshold exact through compilation, comparison and restart.
        edge = 2**53 + 1
        wide = source.replace(".sum, 1)", f".sum, {edge})")
        host = [*self.args, "--quote-wide-ints"]
        for key, n in (("under", edge - 1), ("exact", edge)):
            path = key + ".jsonl"
            (self.inputs / path).write_text(json.dumps(dict(tool="test", units=n)) + "\n")
            _, (plan, submitted), _ = session(host, [
                call("check", script=wide, fields=fields), call("submit", id=key, input=path, script=wide)])
            self.assertEqual(plan, dict(expected, min_total=str(edge)))
            self.assertEqual(submitted["state"], "waiting" if n == edge else "done")
            stored = self.cli("show", key, "--quote-wide-ints")["summary"]
            self.assertEqual(stored, submitted["summary"])
            self.assertEqual(stored["min_total"], str(edge))
            self.assertEqual(stored["top"], [dict(key="test", sum=str(edge))] if n == edge else [])

    def test_cutoff_ties(self):
        from independent import call, session

        run = self.inline

        def reject(script, raw):
            p = sp.run([*self.args, "run", "--top-only", "-e", script], input=raw, capture_output=True)
            self.assertEqual((p.returncode, p.stdout), (1, b""))
            self.assertIn("summary over 8 KiB", json.loads(p.stderr)["error"])

        files = (ROOT / "examples/files-grown.jsonl").read_bytes()
        script = "jsonl.group_by(.extension, .bytes, separate, with_ties(1))"
        lists = json.loads(run(script, files, "--top-only"))
        self.assertEqual([v["key"] for v in lists["count"]], ["css", "js"])
        self.assertEqual([v["key"] for v in lists["sum"]], ["js"])
        self.assertEqual(json.loads(run(script.replace("separate", "[.count,.sum]"), files))["top"],
                         lists["sum"])

        def encode(rows):
            return b"".join(json.dumps(dict(tool=k, units=n)).encode()+b"\n" for k, n in rows)

        # The old top 20, input size and counts cannot identify the final peer.
        prefix = [(f"a{i:02}", 51) for i in range(19)] + [("cut", 50)]
        tail = [(f"z{i:03}", 1) for i in range(360)]
        old = "jsonl.sum_by(.tool, .units, 20)"
        tied = old.replace("20", "with_ties(20)")
        previous = None
        for x, y, peer in [(50, 49, "x"), (49, 50, "y")]:
            raw = encode(prefix + [("x", x), ("y", y)] + tail)
            fixed = run(old, raw)
            if previous is not None:
                self.assertEqual(previous, fixed)
            previous = fixed
            reject(old.replace("20", "all"), raw)
            report = json.loads(run(tied, raw))
            self.assertEqual(report["groups"], 382)
            self.assertEqual(report["limit"], dict(with_ties=20))
            self.assertEqual(report["top"], json.loads(fixed)["top"] + [dict(key=peer, sum=50)])

        # A large temporary tie below the true cutoff must not reject the
        # report. If the final cutoff includes it, never emit a partial list.
        large = encode(tail)
        reject(tied, large)
        (self.inputs / "large.jsonl").write_bytes(large)
        half = 2**52
        wide = encode([("a", half), ("b", half), ("c", half),
                       ("a", half), ("b", half+1), ("c", half+1)])
        (self.inputs / "wide.jsonl").write_bytes(wide)
        source = """rows = jsonl.read(run)
totals = jsonl.sum_by(rows, .tool, .units, with_ties($k))
reply = await llm.analyze(totals)
return report(run, totals, reply)"""
        args = ["k=1"]
        host = [*self.args, "--quote-wide-ints"]
        fields = ".tool: text, .units: int"
        check = call("check", script=source, args=args, fields=fields)
        batch = call("batch", script=source, args=args,
                     jobs=[dict(id=v, input=v+".jsonl") for v in ("wide", "large")])
        _, (plan, receipt), _ = session(host, [check, batch])
        self.assertEqual(plan, self.cli("check", "-e", source, "--fields", fields, "--arg", "k=1"))
        self.assertEqual((plan["limit"], plan["wait"]), (dict(with_ties=1), True))
        self.assertEqual((receipt["created"], receipt["errors"]), (1, 1))
        issued, failed = receipt["items"]
        self.assertIn("summary over 8 KiB", failed["error"])
        self.assertIn("job not found", self.cli("show", "large", code=1)["error"])
        _, (page,), _ = session(host, [call("pending", details=True)])
        self.assertEqual(page["items"], [self.cli("show", "wide", "--quote-wide-ints")])
        saved = page["items"][0]
        self.assertEqual(saved["request"], issued["request"])
        expected = [dict(key=k, sum=str(2**53+1)) for k in ("b", "c")]
        self.assertEqual(saved["summary"]["top"], expected)
        self.assertEqual(saved["summary"]["limit"], plan["limit"])
        same = call("submit", id="wide", input="wide.jsonl", script=source, args=args)
        reply = call("resolve", id="wide", request=issued["request"], answer="Reviewed both")
        _, (retry, first, second), _ = session(host, [same, reply, reply])
        self.assertFalse(retry["created"])
        self.assertEqual(retry["request"], issued["request"])
        self.assertEqual((first["committed"], second["committed"]), (True, False))

    def test_separate_rankings(self):
        from independent import call, session
        from hashlib import sha256

        def run(script, raw, *opts):
            return sp.check_output([*self.args, "run", "-e", script, *opts], input=raw)

        usage = (ROOT / "examples/usage.jsonl").read_bytes()
        query = "jsonl.group_by(.tool, .units, separate, 1, count_if(.units >= 1))"
        self.assertEqual(json.loads(run(query, usage, "--top-only")), dict(
            count=[dict(key="build", count=2, sum=8)], sum=[dict(key="lint", count=1, sum=9)]))
        files = (ROOT / "examples/files.jsonl").read_bytes()
        sizes = "jsonl.at_least(.bytes, 1024)\njsonl.group_by(.extension, .bytes, separate, 1)"
        self.assertEqual(json.loads(run(sizes, files, "--top-only")), dict(
            count=[dict(key="js", count=2, sum=6144)], sum=[dict(key="map", count=1, sum=8192)]))

        def ledger(x, y):
            charges = [(f"a{i:02}", 1) for i in range(20)] * 2
            charges += [(f"b{i:03}", 1) for i in range(250)] + [("x", x), ("y", y)]
            return b"".join(json.dumps(dict(tool=k, units=n)).encode() + b"\n" for k, n in charges)

        # Even an exact heavy-use tie-break cannot recover the highest total
        # from a count ranking. The complete list exceeds the summary budget.
        left, right = ledger(99, 51), ledger(51, 99)
        old = query.replace("separate, 1", "[.count, .sum], 20")
        self.assertEqual(run(old, left), run(old, right))
        for data, winner in [(left, "x"), (right, "y")]:
            out = json.loads(run(query.replace(", 1,", ", 20,"), data))
            self.assertEqual((out["groups"], out["matched"], out["input_bytes"]), (272, 292, len(data)))
            self.assertEqual(out["top"]["sum"][0]["key"], winner)
            for field in ("count", "sum"):
                single = query.replace("separate, 1", f".{field}, 20")
                self.assertEqual(out["top"][field], json.loads(run(single, data))["top"])
        # Each all-groups list would fit on its own. Together they must
        # succeed or fail as a single report, including with --top-only.
        midsize = b"".join(left.splitlines(keepends=True)[:160])
        for field in (".count", ".sum"):
            single = query.replace("separate, 1", f"{field}, all")
            self.assertEqual(len(json.loads(run(single, midsize))["top"]), 140)
        for mode, data in [(".count", left), ("separate", midsize)]:
            full = query.replace("separate, 1", f"{mode}, all")
            p = sp.run([*self.args, "run", "--top-only", "-e", full], input=data, capture_output=True)
            self.assertEqual((p.returncode, p.stdout), (1, b""))
            self.assertIn("summary over 8 KiB", json.loads(p.stderr)["error"])

        # Every input and both final sums fit in a JS safe integer. Rounding
        # before the refund would still lose the tie and pick lint.
        half = 2**52
        amounts = dict(build=[half, 1, half, -2], lint=[half, half-1])
        safe = b"".join(json.dumps(dict(tool=k, units=n)).encode()+b"\n"
                        for k, values in amounts.items() for n in values)
        self.assertEqual({sum(v) for v in amounts.values()}, {2**53-1})
        rounded = {}
        for k, values in amounts.items():
            rounded[k] = 0.0
            for n in values:
                rounded[k] += n
        self.assertGreater(rounded["lint"], rounded["build"])
        winner = [dict(key="build", count=3, sum=2**53-1)]
        self.assertEqual(json.loads(run(query, safe, "--top-only")), dict(count=winner, sum=winner))

        # A difference of one above the safe range must survive a restart.
        chunks = [[("build", half), ("lint", half), ("build", 1)],
                  [("build", half), ("build", -1), ("lint", half+1)]]
        parts, raw = [], b""
        for i, rows in enumerate(chunks):
            data = b"".join(json.dumps(dict(tool=k, units=n)).encode()+b"\n" for k, n in rows)
            raw += data
            name = f"{i}.jsonl"
            (self.inputs / name).write_bytes(data)
            parts.append(dict(input=name, input_sha256=sha256(data).hexdigest()))
        approved = sha256(json.dumps(parts, separators=(",", ":")).encode()).hexdigest()
        source = (ROOT / "examples/repeat-review.mica").read_text().replace(
            ".sum, 1)", "separate, $k, count_if(.units >= 1))")
        (self.inputs / "mid.jsonl").write_bytes(midsize)
        oversized = self.home / "oversized.mica"
        oversized.write_text(source.replace("$k", "all"))
        rejected = self.cli("submit", "large", "mid.jsonl", "--script", oversized,
                            "--arg", "records=1", "--arg", "floor=0", code=1)
        self.assertIn("summary over 8 KiB", rejected["error"])
        self.assertIn("job not found", self.cli("show", "large", code=1)["error"])
        args = ["k=1", "records=1", "floor=0"]
        fields = ".tool: text, .units: int"
        host = [*self.args, "--quote-wide-ints"]
        plan = self.cli("check", "-e", source, "--fields", fields, *[f"--arg={a}" for a in args])
        self.assertEqual((plan["rank_by"], plan["limit"], plan["wait"]), ("separate", 1, True))
        check = call("check", fields=fields, script=source, args=args)
        job = dict(input=parts, input_sha256=approved, script=source)
        submit = call("submit", id="two", **job, args=args)
        skip = call("submit", id="none", **job, args=["k=1", "records=4", "floor=0"])
        _, (checked, issued, empty), _ = session(host, [check, submit, skip])
        self.assertEqual(checked, plan)
        self.assertEqual((issued["state"], empty["state"]), ("waiting", "done"))
        self.assertEqual(empty["summary"]["top"], dict(count=[], sum=[]))
        self.assertEqual(issued["summary"]["top"], dict(
            count=[dict(key="build", count=3, sum=str(2**53))],
            sum=[dict(key="lint", count=2, sum=str(2**53 + 1))]))
        local = query + "\njsonl.at_least(.count, 1)\njsonl.at_least(.sum, 0)"
        self.assertEqual(issued["summary"], json.loads(run(local, raw, "--quote-wide-ints"), parse_int=float))
        _, (retry, page), _ = session(host, [submit, call("pending", details=True)])
        self.assertFalse(retry["created"])
        self.assertEqual(retry["request"], issued["request"])
        self.assertEqual(page["items"], [self.cli("show", "two", "--quote-wide-ints")])
        self.assertEqual(page["items"][0]["summary"], issued["summary"])
        reply = call("resolve", id="two", request=issued["request"], answer="Reviewed")
        _, (saved, repeated), _ = session(host, [reply, reply])
        self.assertTrue(saved["committed"])
        self.assertFalse(repeated["committed"])

    def test_group_upper_handoff(self):
        from hashlib import sha256
        from reuse import review_job_reply

        # Both rates and the limit round to the same binary64 value.
        rows = [dict(route=k, calls=n*100+1, failed=n) for k,n in [("a",20000001),("z",20000000)]]
        raw = b"".join((json.dumps(r)+"\n").encode() for r in rows)
        path = self.inputs/"rates.jsonl"
        path.write_bytes(raw)
        data = dict(input=path.name, input_sha256=sha256(raw).hexdigest())
        rule = ("jsonl.require_range(.failed,0,.calls)\n"
                "jsonl.group_by(.route,totals(.failed,.calls),.count,1)\n"
                "jsonl.at_most(.mean,ratio($loss,$calls))\nawait llm.analyze()")
        limit = dict(numerator=20000000, denominator=2000000001)
        m = MCP(self.args)
        self.addCleanup(m.close)
        def check(name, code):
            return m.tool("check", script=code, args=["loss=20000000","calls=2000000001"],
                          requests=[dict(id=name, **data)], pin=True)
        strict = rule.replace("at_most", "below")
        other = check("limit", strict)
        pin = check("limit", rule)
        for k in ("program_sha256", "requests"):
            self.assertNotEqual(pin[k], other[k])
        self.assertEqual(pin["plan"]["max_mean"], limit)
        self.assertEqual(other["plan"]["max_mean"], dict(below=limit))

        def submit(approval, source, state):
            ticket, = approval["requests"]
            out = m.tool("submit", **ticket, **source, program_sha256=approval["program_sha256"],
                         receipt_only=True)
            self.assertEqual(out["state"], state)
            return ticket
        exact = submit(pin, data, "waiting")
        empty = submit(check("strict", strict), data, "done")
        # An upper bound one past 2**53 must survive both the plan and review.
        budget = 2**53+1
        large = b"".join((json.dumps(dict(key=i, cost=i))+"\n").encode()
                         for i in (budget-1,budget,budget+1))
        path = self.inputs/"wide.jsonl"
        path.write_bytes(large)
        costs = dict(input=path.name, input_sha256=sha256(large).hexdigest())
        choice = m.tool("check", script="jsonl.sum_by(.key:int,.cost,1)\njsonl.at_most(.sum,$cap)\nawait llm.analyze()",
                        args=[f"cap={budget}"], pin=True, requests=[dict(id="wide", **costs)])
        self.assertEqual(choice["plan"]["max_sum"], str(budget))
        wide = submit(choice, costs, "waiting")
        m.close()
        again = MCP(self.args)
        self.addCleanup(again.close)
        self.assertEqual(again.tool("status")["waiting"], 2)
        self.assertEqual(again.tool("show", **empty)["summary"]["top"], [])
        big = again.tool("show", **wide)
        self.assertEqual(big["summary"]["max_sum"], str(budget))
        self.assertEqual(big["summary"]["top"], [dict(key=str(budget),sum=str(budget))])
        self.assertTrue(again.tool("resolve", **review_job_reply(big, str(budget)))["committed"])
        row = again.tool("show", **exact)
        report = row["summary"]
        self.assertEqual(report["max_mean"], limit)
        self.assertEqual(report["groups"], 1)
        self.assertEqual(report["top"], [dict(key="z",sum=20000000,count=2000000001)])
        changed = dict(row, summary=dict(report, max_mean=dict(below=limit)))
        with self.assertRaisesRegex(ValueError, "review SHA-256 mismatch"):
            again.tool("resolve", **review_job_reply(changed, "z"))
        for committed in (True, False):
            self.assertEqual(again.tool("resolve", **review_job_reply(row, "z"))["committed"], committed)

    def test_headroom_delivery(self):
        from fractions import Fraction
        from hashlib import sha256
        from reuse import review_job_reply

        # Both improvements exceed 1 ms. Dividing the safe integers first
        # would drop z and promote a, the smaller improvement.
        base = 2**40
        rows = [dict(route=k, ns=(n+1)*base+1, calls=n+1, old_ns=n*(base+1000000)+1, old_calls=n)
                for k,n in [("a",101), ("z",100)]]
        def encode(items):
            return b"".join((json.dumps(r)+"\n").encode() for r in items)
        raw = encode(rows)
        approx = [r["old_ns"]/r["old_calls"] - r["ns"]/r["calls"] for r in rows]
        exact = [Fraction(r["old_ns"],r["old_calls"]) - Fraction(r["ns"],r["calls"]) for r in rows]
        self.assertGreater(approx[0], approx[1])
        self.assertEqual(approx[1],1000000)
        self.assertGreater(exact[1],exact[0])
        self.assertGreater(exact[0],1000000)
        script = ("jsonl.group_by(.route,totals(.ns,.calls),headroom(.mean),reject_split_ties(1))\n"
                  "jsonl.below(.mean,per_group(ratio(.old_ns,.old_calls)))")
        expected = [dict(key="z",sum=rows[1]["ns"],count=101,
                         thresholds=dict(mean=dict(numerator=rows[1]["old_ns"],denominator=100)))]
        def run(code):
            return json.loads(sp.check_output([*self.args,"run","-e",code],input=raw))
        old = run(script.replace("headroom(.mean)","asc(.mean)"))
        self.assertEqual(old["top"][0]["key"],"a")
        direct = run(script+"\njsonl.above(.headroom,1000000)")
        self.assertEqual((direct["groups"],direct["top"]),(2,expected))
        name = "routes.jsonl"
        (self.inputs/name).write_bytes(raw)
        data = dict(input=name,input_sha256=sha256(raw).hexdigest())
        m = MCP(self.args)
        self.addCleanup(m.close)
        def check(op, ident):
            code = script+f"\njsonl.{op}(.headroom,ratio($n,$d))\nawait llm.analyze()"
            return m.tool("check",script=code,pin=True,requests=[dict(id=ident,**data)],
                          args=[f"n={exact[1].numerator}",f"d={exact[1].denominator}"])
        other = check("above","fast")
        approved = check("at_least","fast")
        for key in ("program_sha256","requests"):
            self.assertNotEqual(other[key],approved[key])
        self.assertEqual(approved["plan"]["rank_by"],dict(headroom="mean"))
        self.assertEqual(approved["plan"]["min_headroom"],dict(numerator=10100000001,denominator=10100))
        def submit(pin, state):
            ticket, = pin["requests"]
            receipt = m.tool("submit",**ticket,**data,program_sha256=pin["program_sha256"],receipt_only=True)
            self.assertEqual(receipt["state"],state)
            return ticket
        winner = submit(approved,"waiting")
        no_winner = submit(check("above","strict"),"done")
        m.close()
        again = MCP(self.args)
        self.addCleanup(again.close)
        self.assertEqual(again.tool("show",**no_winner)["summary"]["top"],[])
        job = again.tool("show",**winner)
        summary = job["summary"]
        self.assertEqual((summary["groups"],summary["top"]),(1,expected))
        for key in ("rank_by","min_headroom","per_group"):
            self.assertEqual(summary[key],approved["plan"][key])
        changed = dict(job,summary=dict(summary,rank_by=old["rank_by"]))
        with self.assertRaisesRegex(ValueError,"review SHA-256 mismatch"):
            again.tool("resolve",**review_job_reply(changed,"z"))
        for first in (True, False):
            self.assertEqual(again.tool("resolve",**review_job_reply(job,"z"))["committed"],first)

    def test_reference_caps_before_ranking(self):
        from fractions import Fraction
        from hashlib import sha256
        from reuse import review_job_reply

        # Each sum is a safe integer, but the two means round to the same float.
        base = 2**40
        self.assertEqual((base*100+1)/100, (base*101+1)/101)
        self.assertGreater(Fraction(base*100+1,100), Fraction(base*101+1,101))
        def data(period, k, count, extra):
            return [dict(period=period, route=k, ns=base+extra(i)) for i in range(count)]
        def period(p):
            old = p=="old"
            return (data(p,"a",101 if old else 100,lambda i: int(i==0)) +
                    data(p,"z",90,lambda i: 500+int(i==0)) +
                    data(p,"g",130 if old else 80,lambda i: int(old)))
        def encode(rows):
            return b"".join((json.dumps(r)+"\n").encode() for r in rows)
        before, current = period("old"), period("new")
        raw = encode(before+current)
        single = ('jsonl.equals(.period,"new")\njsonl.group_by(.route,.ns,.count,1)\n'
                  'jsonl.at_most(.mean,same_metric(.period == "old"))')
        def first(rule):
            return json.loads(self.inline(rule, raw))["top"][0]
        expected = first(single)
        self.assertEqual(expected, dict(key="z",sum=base*90+45001,count=90,
                                       thresholds=dict(mean=dict(numerator=base*90+45001,denominator=90))))
        self.assertEqual(first(single.replace("at_most","below"))["key"],"g")
        swapped = single.replace('"new"','"old"',1).replace('== "old"','== "new"').replace("at_most","at_least")
        self.assertEqual(first(swapped)["count"],130)  # Ranks the prior period.

        def save(name, rows):
            buf = encode(rows)
            path = self.inputs/(name+".jsonl")
            path.write_bytes(buf)
            return dict(id=name,input=path.name,input_sha256=sha256(buf).hexdigest())
        jobs = [save("left",current[::2]),save("right",current[1::2])]
        writer = 'jsonl.group_by(.route,.ns,.count,all)\njsonl.report("quote_wide")'
        reader = ('jsonl.read("quote_wide","counted")\n'
                  'jsonl.group_by(.key,totals(.sum,.count),.count,1)\n'
                  'jsonl.at_most(.mean,same_metric($prior))\nawait llm.analyze()')
        m = MCP(self.args)
        self.addCleanup(m.close)
        ref = m.tool("submit",**save("prior",before),script=writer)
        opts = dict(args=["prior@report=prior:"+ref["request"]],pin=True,
                    from_partials=dict(script=writer,requests=jobs,merge=dict(id="choose")))
        other = m.tool("check",script=reader.replace("at_most","below"),**opts)
        pair = m.tool("check",script=reader,**opts)
        up, down = pair["from_partials"], pair["consumer"]
        self.assertEqual(other["from_partials"],up)
        for k in ("requests","program_sha256"):
            self.assertNotEqual(other["consumer"][k],down[k])
        rule, = down["plan"]["per_group"]
        self.assertEqual(rule["bound"],dict(at_most="$prior"))
        self.assertTrue(rule["reference"]["same_metric"])
        self.assertEqual(rule["reference"]["receipt"],dict(id="prior",request=ref["request"]))
        tasks = [dict(j,request=r["request"]) for j,r in zip(jobs,up["requests"],strict=True)]
        m.tool("batch",jobs=tasks,workers=2,program_sha256=up["program_sha256"])
        ticket, = down["requests"]
        m.tool("submit",**ticket,input=dict(partials="checked"),program_sha256=down["program_sha256"],
               receipt_only=True)
        m.close()
        again = MCP(self.args)
        self.addCleanup(again.close)
        reviewed = again.tool("show",**ticket)
        summary = reviewed["summary"]
        self.assertEqual(summary["groups"],2)
        self.assertEqual(summary["top"],[expected])
        self.assertEqual(summary["per_group"],[rule])
        wrong = dict(reviewed,summary=dict(summary,per_group=other["consumer"]["plan"]["per_group"]))
        with self.assertRaisesRegex(ValueError,"review SHA-256 mismatch"):
            again.tool("resolve",**review_job_reply(wrong,"z"))
        for committed in (True,False):
            self.assertEqual(again.tool("resolve",**review_job_reply(reviewed,"z"))["committed"],committed)

    def test_group_upper_partials(self):
        from hashlib import sha256

        # Build uses 10 in the first segment. A refund later brings it to 8.
        rows = (ROOT/"examples/usage.jsonl").read_bytes().splitlines(keepends=True)
        jobs = []
        for i, part in enumerate((rows[:3],rows[3:])):
            raw = b"".join(part)
            path = self.inputs/f"net{i}.jsonl"
            path.write_bytes(raw)
            jobs.append(dict(id=path.stem, input=path.name, input_sha256=sha256(raw).hexdigest()))
        writer = 'jsonl.group_by(.tool,.units,.sum,all)\njsonl.report("quote_wide")'
        reader = ('jsonl.read("quote_wide","counted")\n'
                  'jsonl.group_by(.key,totals(.sum,.count),.sum,1)\n')
        m = MCP(self.args)
        self.addCleanup(m.close)
        def check(source, cap, args=None, name="net"):
            return m.tool("check", script=reader+cap, pin=True, args=args or [],
                          from_partials=dict(script=source, requests=jobs, merge=dict(id=name)))
        cap = "jsonl.at_most(.sum,8)"
        filtered = writer.replace("\n", "\njsonl.at_most(.sum,999)\n")
        with self.assertRaisesRegex(ValueError, "every group"):
            check(filtered, cap)
        indicator = writer.replace(".units", "indicator(.duration_ms>=80)")
        with self.assertRaisesRegex(ValueError, "indicator"):
            check(indicator, "jsonl.at_most(.mean,$rate)", ["rate=2"])
        pair = check(writer, cap)
        up, down = pair["from_partials"], pair["consumer"]
        tasks = [dict(j, request=r["request"]) for j,r in zip(jobs,up["requests"],strict=True)]
        m.tool("batch", jobs=tasks, workers=2, program_sha256=up["program_sha256"])
        ticket, = down["requests"]
        job = m.tool("submit", **ticket, input=dict(partials="checked"), program_sha256=down["program_sha256"])
        self.assertEqual(job["summary"]["max_sum"], 8)
        self.assertEqual(job["summary"]["top"], [dict(key="build",count=3,sum=8)])
        # A part has neither the full refund nor the overall total.
        share = "jsonl.at_most(share(.sum),ratio(8,19))"
        with self.assertRaisesRegex(ValueError, "every group"):
            check(writer.replace("jsonl.report",share+"\njsonl.report"), share)
        pair = check(writer, share, name="capped")
        self.assertEqual(pair["from_partials"]["requests"], up["requests"])
        down = pair["consumer"]
        ticket, = down["requests"]
        merged = m.tool("submit", **ticket, input=dict(partials="checked"), program_sha256=down["program_sha256"])
        self.assertEqual(merged["summary"]["total_sum"], 19)
        self.assertEqual(merged["summary"]["top"], job["summary"]["top"])
        # The selected pair costs 19 in the first segment and 17 overall.
        guard = "jsonl.require_range(top(.sum),0,17)"
        with self.assertRaisesRegex(ValueError, "after combining partials"):
            check(writer.replace("jsonl.report",guard+"\njsonl.report"), guard)
        reader = reader.replace(".sum,1)",".sum,2)")
        down = check(writer, guard+"\njsonl.require_range(share(top(.sum)),ratio(17,19),1)",name="pair")["consumer"]
        ticket, = down["requests"]
        pair = m.tool("submit", **ticket, input=dict(partials="checked"), program_sha256=down["program_sha256"])
        self.assertEqual((pair["summary"]["top_sum"],pair["summary"]["total_sum"]),(17,19))

    def test_ascending_handoff(self):
        from hashlib import sha256
        from reuse import review_job_reply

        # The most frequently used tools tie on count. Prefer the faster one.
        # A default count ranking keeps the same first item as the answer flips.
        data = (ROOT/"examples/usage.jsonl").read_bytes()
        changed = (data.replace(b'"duration_ms":62', b'"duration_ms":99')
                   .replace(b'"duration_ms":40', b'"duration_ms":99')
                   .replace(b'"units":-5,"duration_ms":0', b'"units":-5,"duration_ms":9'))
        run = self.inline
        old = "jsonl.group_by(.tool,.duration_ms,.count,1)"
        self.assertEqual(run(old, data), run(old, changed))
        query = old.replace(".count", "[.count,asc(.mean)]")
        expected = [dict(key="test", count=3, sum=102)]
        self.assertEqual(json.loads(run(query, data))["top"], expected)
        self.assertEqual(json.loads(run(query, changed))["top"], [dict(key="build", count=3, sum=200)])

        writer = "jsonl.group_by(.tool,.duration_ms,[asc(.mean),.count],all)"
        reader = ('jsonl.read("quote_wide","counted")\n'
                  'jsonl.group_by(.key,totals(.sum,.count),[.count,asc(.mean)],1)')
        previous = run(writer, data)
        compared = query+'\njsonl.at_least(.mean,same_metric($prev))'
        self.assertEqual(json.loads(run(compared, data, "--arg", "prev="+previous.decode()))["top"][0]["key"], "test")
        m = MCP(self.args)
        self.addCleanup(m.close)
        rows = data.splitlines(keepends=True)
        jobs = []
        for i in range(2):
            raw = b"".join(rows[i::2])
            path = self.inputs/f"part{i}.jsonl"
            path.write_bytes(raw)
            jobs.append(dict(id=path.stem, input=path.name, input_sha256=sha256(raw).hexdigest()))
        opts = dict(pin=True, from_partials=dict(script=writer, requests=jobs, merge=dict(id="pick")))
        def check(rule):
            return m.tool("check", script=rule+"\nawait llm.analyze()", **opts)
        opposite = check(reader.replace("asc(.mean)", ".mean"))
        pair = check(reader)
        up, down = pair["from_partials"], pair["consumer"]
        self.assertEqual(up["plan"]["rank_by"], [{"asc":"mean"}, "count"])
        self.assertEqual(down["plan"]["rank_by"], ["count", {"asc":"mean"}])
        for k in ("program_sha256", "requests"):
            self.assertNotEqual(down[k], opposite["consumer"][k])
        tasks = [dict(j, request=r["request"]) for j,r in zip(jobs,up["requests"],strict=True)]
        m.tool("batch", jobs=tasks, workers=2, program_sha256=up["program_sha256"])
        if shutil.which("node"):
            done = [m.tool("show", **r) for r in reversed(up["requests"])]
            packed = self.javascript("ascending_handoff", json.dumps([pair,done]).encode())
            self.assertEqual(json.loads(run(reader, packed))["top"], expected)
        ticket, = down["requests"]
        m.tool("submit", **ticket, program_sha256=down["program_sha256"],
               input=dict(partials="checked"), receipt_only=True)
        m.close()
        again = MCP(self.args)
        self.addCleanup(again.close)
        job = again.tool("show", **ticket)
        self.assertEqual(job["summary"]["top"], expected)
        self.assertEqual(job["summary"]["rank_by"], down["plan"]["rank_by"])
        reply = review_job_reply(job, expected[0]["key"])
        for committed in (True, False):
            self.assertEqual(again.tool("resolve", **reply)["committed"], committed)

    def test_ranking_priority(self):
        from independent import call, session

        run = self.inline

        files = (ROOT / "examples/files.jsonl").read_bytes()
        simple = "jsonl.group_by(.extension, .bytes, .count, 1)"
        priority = simple.replace(".count", "[.count, .sum]")
        self.assertEqual(json.loads(run(simple, files))["top"][0]["key"], "css")
        self.assertEqual(json.loads(run(priority, files, "--top-only")),
                         [dict(key="js", count=2, sum=6144)])

        def ledger(first, second):
            groups = {f"a-{i:02}": (42, -2) for i in range(20)}
            groups.update({f"h-{i:02}": (1, 1, 1) for i in range(20)})
            groups[first] = (21, 21, -2)
            groups[second] = (42, -2)
            groups.update({f"other-{i:03}": (1,) for i in range(192)})
            return b"".join((json.dumps(dict(tool=k, units=n), separators=(",", ":")) + "\n").encode()
                            for k, entries in groups.items() for n in entries)

        left, right = ledger("ios", "web"), ledger("web", "ios")
        query = "jsonl.group_by(.tool, .units, [.sum, .count], 1, count_if(.units >= 1))"
        # All charges fit in a JS safe integer. Only the totals leave that range.
        # A host comparing two independent candidates must not invent a tie.
        half = 2**52
        parts = [b"".join(json.dumps(dict(tool=k, units=n)).encode() + b"\n" for n in amounts)
                 for k, amounts in [("lint", [half, half + 1]), ("build", [half, half - 1, 1])]]
        self.assertEqual(json.loads(run(query, b"".join(parts)))["top"],
                         [dict(key="lint", count=2, sum=2**53 + 1)])

        def nominated(*opts):
            winners = [json.loads(run(query, part, "--top-only", *opts), parse_int=float)[0]
                       for part in parts]
            return max(winners, key=lambda x: (int(x["sum"]), x["count"]))["key"]

        self.assertEqual(nominated(), "build")
        self.assertEqual(nominated("--quote-wide-ints"), "lint")

        # Neither single ranking can see the winner, even with all 20 slots.
        for field in (".count", ".sum"):
            old = query.replace("[.sum, .count], 1", f"{field}, 20")
            raw = run(old, left)
            self.assertEqual(raw, run(old, right))
            self.assertTrue({"ios", "web"}.isdisjoint(t["key"] for t in json.loads(raw)["top"]))
        full = query.replace("], 1,", "], all,")
        rejected = sp.run([*self.args, "run", "-e", full], input=left, capture_output=True)
        self.assertEqual((rejected.returncode, rejected.stdout), (1, b""))
        self.assertIn("summary over 8 KiB", json.loads(rejected.stderr)["error"])

        jobs = []
        for name, data in [("ios", left), ("web", right)]:
            result = json.loads(run(query, data))
            self.assertEqual((result["groups"], result["matched"]), (234, 297))
            self.assertEqual(result["top"], [dict(key=name, count=2, sum=40)])
            (self.inputs / (name + ".jsonl")).write_bytes(data)
            jobs.append(dict(id=name, input=name + ".jsonl"))
        source = (ROOT / "examples/repeat-review.mica").read_text().replace(
            ".sum, 1)", "[.sum, .count], 1, count_if(.units >= 1))")
        args = ["records=1", "floor=0"]
        fields = ".tool: text, .units: int"
        plan = self.cli("check", "-e", source, "--fields", fields, "--arg", args[0], "--arg", args[1])
        self.assertEqual(plan["rank_by"], ["sum", "count"])
        check = call("check", fields=fields, script=source, args=args)
        batch = call("batch", jobs=jobs, script=source, args=args)
        _, (checked, issued), _ = session(self.args, [check, batch])
        self.assertEqual(checked, plan)
        self.assertEqual((issued["created"], issued["errors"]), (2, 0))
        _, (pending, retry), _ = session(self.args, [call("pending", details=True), batch])
        self.assertEqual((retry["created"], retry["errors"]), (0, 0))
        self.assertEqual(pending["items"], [self.cli("show", name) for name in ("ios", "web")])
        replies = []
        for row in pending["items"]:
            self.assertEqual(row["summary"]["rank_by"], plan["rank_by"])
            self.assertEqual(row["summary"]["top"], [dict(key=row["id"], count=2, sum=40)])
            replies.append(call("resolve", id=row["id"], request=row["request"], answer="Reviewed"))
        _, results, _ = session(self.args, replies + replies)
        self.assertEqual([r["committed"] for r in results], [True, True, False, False])

    def test_joint_review(self):
        from independent import call, session

        files = (ROOT / "examples/files.jsonl").read_bytes()
        first = files.replace(b":380,", b":2048,")
        second = files.replace(b":4096,", b":2048,").replace(b":380,", b":6144,")

        run = self.inline

        for script in ["jsonl.count_by(.extension, 1)\njsonl.at_least(.count, 2)",
                       "jsonl.sum_by(.extension, .bytes, 1)\njsonl.at_least(.sum, 5120)"]:
            self.assertEqual(run(script, first), run(script, second))
        joint = ("jsonl.group_by(.extension, .bytes, .sum, 1)\n"
                 "jsonl.at_least(.count, 2)\njsonl.at_least(.sum, 5120)")
        for data, top in [(first, [dict(key="js", count=2, sum=6144)]), (second, [])]:
            result = json.loads(run(joint, data))
            self.assertEqual(result, dict(rows=6, matched=6, input_bytes=len(data), groups=len(top),
                                          group_by="extension", value="bytes", rank_by="sum",
                                          min_count=2, min_sum=5120, top=top))

        source = (ROOT / "examples/repeat-review.mica").read_text()
        fields = ".tool: text, .units: int"
        args = ["records=2", "floor=8"]
        usage = (ROOT / "examples/usage.jsonl").read_bytes()
        changed = usage.replace(b'"units":-2,', b'"units":-3,').replace(b'"units":2,', b'"units":8,')
        (self.inputs / "first.jsonl").write_bytes(usage)
        (self.inputs / "second.jsonl").write_bytes(changed)
        expected = dict(group_by="tool", value="units", rank_by="sum", min_count=2, min_sum=8,
                        limit=1, wait=True)
        self.assertEqual(self.cli("check", "-e", source, "--fields", fields,
                                  "--arg", args[0], "--arg", args[1]), expected)
        jobs = [dict(id=name, input=name+".jsonl") for name in ("first", "second")]
        batch = call("batch", script=source, args=args, jobs=jobs)
        _, (plan, submitted), _ = session(self.args, [
            call("check", script=source, args=args, fields=fields), batch])
        self.assertEqual(plan, expected)
        self.assertEqual([j["state"] for j in submitted["items"]], ["waiting", "done"])
        _, (one, two, pending, retry), _ = session(self.args, [
            call("show", id="first"), call("show", id="second"), call("pending"), batch])
        self.assertEqual(pending["items"], [dict(id="first", request=one["request"])])
        self.assertEqual((retry["created"], retry["errors"]), (0, 0))
        for job, top in [(one, [dict(key="build", count=3, sum=8)]), (two, [])]:
            summary = job["summary"]
            self.assertEqual((summary["matched"], summary["groups"], summary["top"]), (8, len(top), top))

        # Every input is safe in binary64. The sums round to the same value
        # and the quoted decimal strings sort in the opposite order.
        edge = 10**16
        args = ["records=2", f"floor={edge}"]
        data = [dict(tool=k, units=n) for k in ("a", "z")
                for n in (edge//2, edge//2-1 + int(k == "z"))]
        leaders = []
        for pair in (data[:2], data[2:]):
            raw = "".join(json.dumps(r)+"\n" for r in pair).encode()
            result = sp.check_output([*self.args, "--quote-wide-ints", "run", "-e",
                                      "jsonl.group_by(.tool, .units, .sum, 1)\njsonl.at_least(.count, 2)"],
                                     input=raw)
            leaders.append(json.loads(result)["top"][0])
        self.assertEqual([item["sum"] for item in leaders], [str(edge-1), str(edge)])
        self.assertEqual(float(leaders[0]["sum"]), float(leaders[1]["sum"]))
        self.assertGreater(leaders[0]["sum"], leaders[1]["sum"])
        self.assertEqual(max(leaders, key=lambda item: int(item["sum"]))["key"], "z")
        (self.inputs / "large.jsonl").write_text("".join(json.dumps(r)+"\n" for r in data))
        host = [*self.args, "--quote-wide-ints"]
        _, (plan, saved), _ = session(host, [
            call("check", script=source, args=args, fields=fields),
            call("submit", id="large", input="large.jsonl", script=source, args=args)])
        self.assertEqual(plan, dict(expected, min_sum=str(edge)))
        stored = self.cli("show", "large", "--quote-wide-ints")["summary"]
        self.assertEqual(stored, saved["summary"])
        self.assertEqual((stored["groups"], stored["min_sum"]), (1, str(edge)))
        self.assertEqual(stored["top"], [dict(key="z", count=2, sum=str(edge))])

    def test_scoped_count(self):
        from independent import call, session

        data = (ROOT / "examples/files.jsonl").read_bytes()
        one = data.replace(b"4096", b"4097").replace(b"2048", b"2047")
        split = data.replace(b"4096", b"3072") + b'{"extension":"js","bytes":1024,"path":"part.js"}\n'
        base = ("jsonl.group_by(.extension, .bytes, .sum, 1)\n"
                "jsonl.at_least(.count, 2)\njsonl.at_least(.sum, 6144)")
        scoped = base.replace(".sum, 1)", ".sum, 1, count_if(.bytes >= 2048))")

        run = self.inline

        self.assertEqual(run(base, data), run(base, one))
        self.assertEqual(json.loads(run("jsonl.at_least(.bytes, 2048)\n"+base, split))["groups"], 0)
        for raw, top in [(data, True), (one, False), (split, True)]:
            report = json.loads(run(scoped, raw))
            self.assertEqual(report["matched"], len(raw.splitlines()))
            self.assertEqual(report["top"], [dict(key="js", count=2, sum=6144)] if top else [])

        usage = (ROOT / "examples/usage.jsonl").read_bytes()
        once = usage.replace(b":6,", b":9,").replace(b":4,", b":0,").replace(b":-2,", b":-1,")
        for name, raw in [("paid", usage), ("once", once), ("refund", usage.replace(b":-2,", b":-3,"))]:
            (self.inputs / (name+".jsonl")).write_bytes(raw)
        example = (ROOT / "examples/repeat-review.mica").read_text()
        source = example.replace(".sum, 1)", ".sum, 1, count_if(.units >= $price))")
        fields = ".tool: text, .units: int"
        args = ["price=1", "records=2", "floor=8"]
        jobs = [dict(id=k, input=k+".jsonl") for k in ("paid", "once", "refund")]
        submit = call("batch", jobs=jobs, script=source, args=args)
        _, (prior, batch), _ = session(self.args, [
            call("check", fields=fields, script=source, args=["price=0", *args[1:]]), submit])
        self.assertEqual(prior["count_if"], dict(at_least=dict(field="units", value=0)))
        self.assertEqual([j["state"] for j in batch["items"]], ["waiting", "done", "done"])
        _, (page, retry), _ = session(self.args, [call("pending", details=True), submit])
        self.assertEqual((retry["created"], retry["errors"]), (0, 0))
        self.assertEqual([j["id"] for j in page["items"]], ["paid"])
        kept = page["items"][0]
        self.assertEqual(kept["summary"]["count_if"], dict(at_least=dict(field="units", value=1)))
        self.assertEqual(kept["summary"]["top"], [dict(key="build", count=2, sum=8)])
        changed = call("batch", jobs=[jobs[0]], script=source, args=["price=2", *args[1:]])
        reply = call("resolve", id="paid", request=kept["request"], answer="Reviewed")
        _, (rejected, first, again), _ = session(self.args, [changed, reply, reply])
        self.assertIn("different input or program", rejected["items"][0]["error"])
        self.assertTrue(first["committed"])
        self.assertFalse(again["committed"])

        # Binary64 would count both events. A typed check keeps the boundary exact.
        edge = 2**53 + 1
        rule = "jsonl.group_by(.tool, .units, .count, 1, count_if(.event_id >= $start))"
        raw = "".join(json.dumps(dict(tool="build", units=1, event_id=n))+"\n"
                      for n in (edge-1, edge)).encode()
        options = ["--quote-wide-ints", "-e", rule, "--arg", f"start={edge}"]
        plan = self.cli("check", *options)
        result = json.loads(sp.check_output([*self.args, "run", *options], input=raw))
        self.assertEqual(plan["count_if"], dict(at_least=dict(field="event_id", value=str(edge))))
        self.assertEqual(result["count_if"], plan["count_if"])
        self.assertEqual(result["top"], [dict(key="build", count=1, sum=2)])

    def test_sum_resume(self):
        from independent import call, session
        from reuse import describe

        path = ROOT / "examples/size.mica"
        src = path.read_text()
        data = (ROOT / "examples/files.jsonl").read_bytes()
        self.assertEqual(self.cli("check", path), dict(
            sum_by="extension", value="bytes", limit=3, wait=False,
            at_least=dict(field="bytes", value=1024)))
        first = json.loads(sp.check_output([*self.args, "run", path], input=data))
        self.assertEqual(first["top"][0], dict(key="map", sum=8192))
        for name, raw in [("one", data), ("two", data.replace(b"4096", b"8192"))]:
            (self.inputs / f"{name}.jsonl").write_bytes(raw)
        script = src.replace(".bytes, 3)", ".bytes, 1)").replace(
            "return report(run, sizes)",
            "reply = await llm.analyze(sizes)\nreturn report(run, sizes, reply)")
        zero = 'r = jsonl.read(run)\ns = jsonl.equals(r, .tool, "test")\n' \
               't = jsonl.sum_by(s, .tool, .units, 2)\na = await llm.analyze(t)\nreturn report(run, t, a)'
        shutil.copyfile(ROOT / "examples/usage.jsonl", self.inputs / "usage.jsonl")
        submissions = [call("submit", id=name, input=name+".jsonl", script=script)
                       for name in ("one", "two")]
        submissions += [call("submit", id="zero", input="usage.jsonl", script=zero),
                        call("submit", id="empty", input="usage.jsonl", script=zero.replace('"test"', '"other"'))]
        _, jobs, _ = session(self.args, submissions)
        self.assertEqual([j["state"] for j in jobs], ["waiting", "waiting", "waiting", "done"])
        self.assertEqual(jobs[0]["summary"]["top"], first["top"][:1])
        self.assertEqual(describe(jobs[0]["summary"]), "Check map (showing 1 of 3 groups)")
        self.assertEqual(jobs[1]["summary"]["top"], [dict(key="js", sum=10240)])
        self.assertEqual(jobs[2]["summary"]["matched"], 3)
        self.assertEqual(jobs[2]["summary"]["top"], [dict(key="test", sum=0)])
        self.assertEqual(jobs[3]["summary"]["top"], [])
        replies = [call("resolve", id=j["id"], request=j["request"], answer="Reviewed " + j["id"])
                   for j in jobs[:3]]
        for expected in (True, False):
            _, results, _ = session(self.args, replies)
            self.assertEqual([r["committed"] for r in results], [expected]*3)
        for job in jobs:
            saved = self.cli("show", job["id"])
            self.assertEqual(saved["state"], "done")
            self.assertEqual(saved["summary"], job["summary"])

    def test_named_sum_resume(self):
        from independent import call, session
        from named_sum import fixtures

        path = ROOT / "examples/test-units.mica"
        source = path.read_text().replace("return report(run, usage)",
                                         "a = await llm.analyze(usage)\nreturn report(run, usage, a)")
        log = ROOT / "examples/usage.jsonl"
        result = sp.check_output([*self.args, "run", "--top-only", path], input=log.read_bytes())
        self.assertEqual(result, b'[{"key":"test","sum":5}]\n')
        calls = []
        for name, _, rows in fixtures():
            if name in ("net-zero", "absent"):
                data = "".join(json.dumps(row) + "\n" for row in rows)
                (self.inputs / f"{name}.jsonl").write_text(data)
                calls.append(call("submit", id=name, input=f"{name}.jsonl", script=source))
        _, (zero, absent), _ = session(self.args, calls)
        self.assertEqual((zero["state"], zero["summary"]["top"]),
                         ("waiting", [dict(key="test", sum=0)]))
        self.assertEqual((absent["state"], absent["summary"]["top"]), ("done", []))
        self.assertEqual(absent["summary"]["only_key"], "test")
        reply = call("resolve", id=zero["id"], request=zero["request"], answer="Net zero")
        for first in (True, False):
            _, (result, saved), _ = session(self.args, [reply, call("show", id=zero["id"])])
            self.assertEqual(result["committed"], first)
            self.assertEqual(saved["summary"], zero["summary"])
            self.assertEqual((saved["state"], saved["answer"]), ("done", "Net zero"))

    def test_named_count(self):
        from reuse import describe

        path = ROOT / "examples/publish.mica"
        top = ROOT / "examples/skipped.mica"
        raw = (ROOT / "examples/six.jsonl").read_bytes()
        (self.inputs / "first.jsonl").write_bytes(raw)
        (self.inputs / "second.jsonl").write_bytes(raw.replace(b"publish", b"preview"))
        self.assertEqual(self.cli("check", path), dict(
            count_by="signature", only_key="publish", limit=1, wait=False,
            equals=dict(field="status", value="skipped")))
        s = json.loads(sp.check_output([*self.args, "run", top], input=raw * 2))
        self.assertEqual(describe(s), "Check auth, build, cart, docs, login "
                         "(showing 5 of 6 groups and 10 of 12 matches)")
        src = path.read_text().replace("return report(run, hits)",
                                       "reply = await llm.analyze(hits)\nreturn report(run, hits, reply)")
        jobs = [dict(id="yes", input="first.jsonl"), dict(id="no", input="second.jsonl")]
        client = MCP(self.args)
        try:
            conflict = src.replace(".signature", ".status")
            message = "line 3, argument 2: conflicting values for .status in jsonl.equals and jsonl.count_value"
            for action in ("check", "run"):
                result = sp.run([*self.args, action, "-e", conflict], input=raw, capture_output=True)
                self.assertEqual((result.returncode, result.stdout), (1, b""))
                self.assertEqual(json.loads(result.stderr), {"error": message})
            for tool, args in [("submit", jobs[0]), ("batch", dict(jobs=jobs, workers=1))]:
                with self.assertRaises(ValueError) as rejected:
                    client.tool(tool, script=conflict, **args)
                self.assertEqual(str(rejected.exception), message)
            tickets = client.tool("batch", jobs=jobs, workers=1, script=src)["items"]
            self.assertTrue(all(ticket["created"] for ticket in tickets))
            self.assertEqual([t["state"] for t in tickets], ["waiting", "done"])
        finally:
            client.close()
        for job, ticket, data in zip(jobs, tickets, (raw, raw.replace(b"publish", b"preview")), strict=True):
            stored = self.cli("show", job["id"])
            self.assertEqual(stored["request"], ticket["request"])
            result = sp.check_output([*self.args, "run", path], input=data)
            self.assertEqual(stored["summary"], json.loads(result))
        self.assertEqual(self.cli("pending")["items"], [dict(id="yes", request=tickets[0]["request"])])
        for first in (True, False):
            out = self.cli("resolve", "yes", tickets[0]["request"], "Check publish")
            self.assertEqual(out["committed"], first)

    def test_text_selection(self):
        path = ROOT / "examples/skipped.mica"
        src = path.read_text()
        run = json.loads(sp.check_output([*self.args, "run", path], input=self.fixture.read_bytes()))
        self.assertEqual(run, dict(rows=6, matched=1, groups=1, input_bytes=self.fixture.stat().st_size,
                                   equals=dict(field="status", value="skipped"), count_by="signature",
                                   top=[dict(key="e2e", count=1)]))
        other = src.replace('.status, "skipped"', '.extension, "js"').replace(".signature", ".path")
        shutil.copyfile(ROOT / "examples/files.jsonl", self.inputs / "files.jsonl")
        wait = src.replace("return report(run, tests)",
                           "reply = await llm.analyze(tests)\nreturn report(run, tests, reply)")
        client = MCP(self.args)
        try:
            files = client.tool("submit", id="js", input="files.jsonl", script=other)
            self.assertEqual(files["summary"]["top"], [dict(key=p, count=1) for p in ("app.js", "vendor.js")])
            empty = client.tool("submit", id="none", input="ci.jsonl",
                                script=wait.replace('"skipped"', '"missing"'))
            self.assertEqual((empty["state"], empty["summary"]["top"]), ("done", []))
            job = client.tool("submit", id="missed", input="ci.jsonl", script=wait)
            self.assertEqual((job["state"], job["summary"]), ("waiting", run))
        finally:
            client.close()
        self.assertEqual(self.cli("show", "missed")["summary"], run)
        for first in (True, False):
            result = self.cli("resolve", "missed", job["request"], "review e2e")
            self.assertEqual(result["committed"], first)

    def test_record_columns(self):
        script = ROOT / "examples/files.mica"
        name = "files.jsonl"
        src = script.read_text()
        shutil.copyfile(ROOT / "examples" / name, self.inputs / name)
        local = self.cli("submit", "files", name, "--script", script)
        self.assertEqual(local["state"], "done")
        self.assertEqual(local["summary"], dict(
            rows=6, matched=4, groups=3, input_bytes=(self.inputs / name).stat().st_size,
            count_by="extension", at_least=dict(field="bytes", value=1024),
            top=[dict(key="js", count=2), dict(key="css", count=1), dict(key="map", count=1)]))
        client = MCP(self.args)
        self.addCleanup(client.close)
        # Same operators, another input schema. No CI-specific ranking.
        other = src.replace(".extension", ".status").replace(".bytes", ".duration_ms").replace("1024", "7")
        ci = client.tool("submit", id="states", input="ci.jsonl", script=other)
        self.assertEqual(ci["summary"]["top"], [dict(key="failed", count=4), dict(key="passed", count=1)])
        wait = src.replace("return report(run, counts)",
                           "reply = await llm.analyze(counts)\nreturn report(run, counts, reply)")
        empty = client.tool("submit", id="empty", input=name, script=wait.replace("1024", "8193"))
        self.assertEqual((empty["state"], empty["summary"]["matched"]), ("done", 0))
        job = client.tool("submit", id="review", input=name, script=wait)
        self.assertEqual((job["state"], job["summary"]), ("waiting", local["summary"]))
        self.assertFalse(client.tool("submit", id="review", input=name, script=wait)["created"])
        (self.inputs / name).unlink()
        pending = self.cli("pending", "--details")
        self.assertEqual(pending["items"], [self.cli("show", "review")])
        for first in (True, False):
            self.assertEqual(self.cli("resolve", "review", job["request"], "js")["committed"], first)
        self.assertEqual(self.cli("show", "review")["answer"], "js")

    def test_failure_streaks(self):
        path = ROOT / "examples/streaks.mica"
        self.assertEqual(self.cli("check", path), dict(
            failed_only=False, order="failure_streak", limit=5, wait=True))
        lines = (ROOT / "examples/auth-passed.jsonl").read_bytes().splitlines(keepends=True)
        self.fixture.write_bytes(b"".join(lines))
        first = self.cli("submit", "original", "ci.jsonl", "--script", path)
        swapped = self.inputs / "swapped.jsonl"
        lines[2], lines[3] = lines[3], lines[2]
        swapped.write_bytes(b"".join(lines))

        client = MCP(self.args)
        self.addCleanup(client.close)
        for legacy in ("triage", "leaders", "rate"):
            script = (ROOT / f"examples/{legacy}.mica").read_text()
            pair = [client.tool("submit", id=f"{legacy}-{i}", input=p.name, script=script)
                    for i, p in enumerate([self.fixture, swapped])]
            self.assertEqual(pair[0]["summary"], pair[1]["summary"])
        second = client.tool("submit", id="swapped", input=swapped.name, script=path.read_text())
        cart = dict(signature="cart", count=2, duration_ms=80)
        auth = dict(signature="auth", count=1, duration_ms=50)
        self.assertEqual(first["summary"]["top"], [cart])
        self.assertEqual(second["summary"]["top"], [cart, auth])
        self.assertEqual((first["state"], second["state"]), ("waiting", "waiting"))

        # Finish the last open streak. A later skip cannot re-open it.
        clean = self.inputs / "clean.jsonl"
        clean.write_bytes(self.fixture.read_bytes() +
                          b'{"status":"passed","signature":"cart","duration_ms":1}\n' + lines[-1])
        row = client.tool("submit", id="clean", input=clean.name, script=path.read_text(), ttl_seconds=600)
        self.assertEqual((row["summary"]["matched"], row["summary"]["top"]), (0, []))
        self.assertEqual((row["state"], row["answer"], row["expires_at_ms"]), ("done", None, None))
        for p in (self.fixture, swapped, clean):
            p.unlink()
        self.assertEqual(self.cli("show", "clean")["summary"], row["summary"])
        self.assertEqual(self.cli("show", "swapped")["summary"], second["summary"])

    def test_count_and_duration(self):
        script = ROOT / "examples/leaders.mica"
        self.assertEqual(self.cli("check", script), dict(
            failed_only=True, order="count_and_duration", limit=2, wait=True))
        self.fixture.write_bytes((ROOT / "examples/rare-failure.jsonl").read_bytes())
        job = self.cli("submit", "both", "ci.jsonl", "--script", script)
        self.assertTrue(job.pop("created"))
        self.assertEqual(job["summary"]["top"], [
            dict(signature="cache-timeout", count=2, duration_ms=413),
            dict(signature="schema-migration", count=1, duration_ms=8000),
        ])
        self.assertEqual((job["state"], job["summary"]["groups"]), ("waiting", 6))
        client = MCP(self.args)
        self.addCleanup(client.close)
        again = client.tool("submit", id="both", input="ci.jsonl", script=script.read_text())
        self.assertEqual(again, dict(job, created=False))
        self.fixture.write_text('{"status":"passed","signature":"healthy","duration_ms":3}\n')
        clean = client.tool("submit", id="clean", input="ci.jsonl", script=script.read_text())
        self.assertEqual((clean["state"], clean["summary"]["top"]), ("done", []))
        self.assertEqual(client.tool("pending", details=True)["items"], [job])
        answer = dict(id="both", request=job["request"], answer="review both")
        self.assertTrue(client.tool("resolve", **answer)["committed"])
        self.assertFalse(client.tool("resolve", **answer)["committed"])
        self.assertEqual(self.cli("show", "both"), dict(job, state="done", answer="review both"))

    def test_peak_summary(self):
        template = (ROOT / "examples/peak.mica").read_text()
        cases = {}
        client = MCP(self.args)
        try:
            for name in ("steady", "burst"):
                src = ROOT / "examples" / (name + ".jsonl")
                shutil.copyfile(src, self.inputs / src.name)
                with src.open() as rows:
                    failed = (r for r in map(json.loads, rows) if r["status"] == "failed")
                    slowest = min(failed, key=lambda r: (-r["duration_ms"], r["signature"]))
                for op in ("top", "by_time", "by_max_time"):
                    key = name + "-" + op
                    script = template.replace("ci.by_max_time", "ci." + op)
                    result = client.tool("submit", id=key, input=src.name, script=script)
                    self.assertTrue(result.pop("created"))
                    self.assertEqual(result["state"], "done")
                    cases[key] = result
                best = cases[name + "-by_max_time"]["summary"]["top"][0]
                self.assertEqual((best["signature"], best["max_duration_ms"]),
                                 (slowest["signature"], slowest["duration_ms"]))
        finally:
            client.close()
        for key, result in cases.items():
            self.assertEqual(self.cli("show", key), result)
        evidence = json.loads((ROOT / "evidence/peak.json").read_text())["fixtures"]
        for name in ("steady", "burst"):
            measured = evidence[name + ".jsonl"]
            peak = cases[name + "-by_max_time"]["summary"]
            total = cases[name + "-by_time"]["summary"]
            self.assertEqual(peak["top"], [measured["first"]])
            self.assertEqual(len(json.dumps(peak, separators=(",", ":")).encode()), measured["summary_bytes"])
            self.assertEqual(len(json.dumps(total, separators=(",", ":")).encode()), 149)
        for op in ("top", "by_time"):
            self.assertEqual(cases["steady-" + op]["summary"], cases["burst-" + op]["summary"])
            self.assertNotIn("max_duration_ms", cases["steady-" + op]["summary"]["top"][0])

    def test_batch_shares_scans_not_decisions(self):
        other = self.inputs / "other.jsonl"
        shutil.copyfile(self.fixture, other)
        manifest = self.home / "jobs.json"

        def submit(names, start=0):
            jobs = [{"id": f"t{i}", "input": f} for i, f in enumerate(names, start)]
            manifest.write_text(json.dumps(jobs))
            result = self.cli("batch", manifest, "--ttl-seconds", "600")
            self.assertEqual([r["id"] for r in result["items"]], [j["id"] for j in jobs])
            self.assertEqual(result["errors"], 0)
            return result

        # Same bytes under two names still require two independent scans.
        names = [other.name, self.fixture.name] * 2
        batch = submit(names)
        self.assertEqual((batch["input_scans"], batch["scan_workers"]), (2, 2))
        self.assertEqual((batch["created"], batch["worker_limit"]), (4, 4))
        self.assertEqual({p.name for p in self.home.glob(".scan-*.lock")},
                         {f".scan-{i}.lock" for i in range(4)})
        keys = [r["request"] for r in batch["items"]]
        self.assertEqual(len(set(keys)), 4)
        single = self.cli("submit", "t0", other.name, "--ttl-seconds", "600")
        self.assertFalse(single["created"])
        self.assertEqual(single["request"], keys[0])
        self.cli("resolve", "t0", keys[0], "keep this answer")
        self.cli("cancel", "t1", keys[1])
        retry = submit(names)
        self.assertEqual(retry["created"], 0)
        self.assertEqual([r["state"] for r in retry["items"]], ["done", "cancelled", "waiting", "waiting"])
        self.assertEqual(self.cli("show", "t0")["answer"], "keep this answer")
        self.assertEqual(self.cli("show", "t0")["expires_at_ms"], single["expires_at_ms"])
        # The next batch must see the current contents of the same filename.
        shutil.copyfile(ROOT / "examples/steady.jsonl", other)
        new = submit([other.name, other.name], start=4)
        self.assertEqual((new["input_scans"], new["scan_workers"]), (1, 1))
        self.assertEqual(self.cli("show", "t4")["summary"]["rows"], 3)
        self.assertEqual(self.cli("show", "t2")["summary"]["rows"], 6)

    def test_replay_mutation_cancel(self):
        task = self.cli("submit", "id", "ci.jsonl")
        self.assertFalse(self.cli("submit", "id", "ci.jsonl")["created"])
        self.fixture.write_bytes(self.fixture.read_bytes() * 2)
        self.cli("submit", "id", "ci.jsonl", code=1)
        self.cli("resolve", "id", "wrong-request", "ok", code=1)
        self.cli("resolve", "id", task["request"], "x"*4097, code=1)
        self.assertTrue(self.cli("cancel", "id", task["request"])["committed"])
        self.assertFalse(self.cli("cancel", "id", task["request"])["committed"])
        self.cli("resolve", "id", task["request"], "too late", code=1)

    def test_atomic_race(self):
        task = self.cli("submit", "race", "ci.jsonl")
        def resolve(_):
            return self.cli("resolve", "race", task["request"], "same")["committed"]
        with concurrent.futures.ThreadPoolExecutor(max_workers=4) as pool:
            self.assertEqual(sum(pool.map(resolve, range(8))), 1)
        self.cli("resolve", "race", task["request"], "changed", code=1)
        self.assertEqual(self.cli("show", "race")["answer"], "same")

    def test_batch_partial_and_retry(self):
        path = self.home / "manifest.json"
        jobs = [{"id": "a", "input": "ci.jsonl"}, {"id": "b", "input": "missing.jsonl"}]
        path.write_text(json.dumps(jobs))
        self.cli("batch", path, "--workers", "5", code=1)
        self.assertEqual(self.cli("batch", path, code=2)["errors"], 1)
        shutil.copyfile(self.fixture, self.inputs / "missing.jsonl")
        self.assertEqual(self.cli("batch", path)["created"], 1)
        path.write_text(json.dumps([jobs[0],jobs[0]]))
        self.cli("batch", path, code=1)

    @staticmethod
    def signed_positions(job, answer):
        # A matching digest even for a reply the example helpers would reject.
        # These jobs already encode all wide integers as strings.
        from hashlib import sha256
        fields = [job[k] for k in ("id", "request", "input", "expires_at_ms", "summary")]
        raw = json.dumps(fields + [answer], sort_keys=True, ensure_ascii=False, separators=(",", ":"))
        return dict(id=job["id"], request=job["request"], answer=answer,
                    review_sha256="job:" + sha256(raw.encode()).hexdigest())

    def check_selected_budget(self, client, ticket, limit, valid):
        from reuse import review_job_reply, selected_items

        job = client.tool("show", **ticket)
        summary = job["summary"]
        self.assertEqual(summary["reply"], "bounded_positions")
        field = "selected_limits" if "selected_limits" in summary else "require_selected"
        self.assertEqual(summary[field]["sum"], dict(min=0, max=limit))
        with self.assertRaisesRegex(ValueError, "outside required range"):
            review_job_reply(job, [1, 2])
        bad = self.signed_positions(job, "[1,2]")
        with self.assertRaisesRegex(ValueError, r"selected\(\.sum\) outside required range"):
            client.tool("resolve", **bad)
        self.assertEqual(client.tool("show", **ticket), job)
        reply = review_job_reply(job, valid)
        self.assertEqual(reply, self.signed_positions(job, reply["answer"]))
        forged = dict(summary[field], sum=dict(min=0, max=str(2**60)))
        wrong = dict(job, summary={**summary, field: forged})
        with self.assertRaisesRegex(ValueError, "review SHA-256 mismatch"):
            client.tool("resolve", **review_job_reply(wrong, valid))
        args = ["resolve", reply["id"], reply["request"], reply["answer"], "--review-sha256"]
        self.assertTrue(self.cli(*args, reply["review_sha256"])["committed"])
        self.assertFalse(client.tool("resolve", **reply)["committed"])
        done = client.tool("show", **ticket)
        expected = [summary["top"][p - 1] for p in valid]
        self.assertEqual(selected_items(reply, done), expected)
        with self.assertRaises(ValueError):
            selected_items(reply, dict(done, summary=wrong["summary"]))
        if shutil.which("node"):
            raw = self.javascript("check_selected_budget", json.dumps([ticket, job, done, valid]).encode())
            self.assertEqual(json.loads(raw), [reply, expected])

    def check_selected_mean(self, ticket, bad, good):
        from reuse import review_job_reply, selected_items

        client = MCP(self.args)
        self.addCleanup(client.close)
        job = client.tool("show", **ticket)
        summary = job["summary"]
        self.assertEqual(summary["reply"], "bounded_positions")
        limits = summary["require_selected"]["mean"]
        if "selected_limits" in summary:
            self.assertEqual(summary["selected_limits"]["mean"], limits)
        for positions in ([], bad):
            with self.assertRaisesRegex(ValueError, r"selected\(\.mean\)"):
                review_job_reply(job, positions)
            raw = json.dumps(positions, separators=(",", ":"))
            with self.assertRaisesRegex(ValueError, r"selected\(\.mean\)"):
                client.tool("resolve", **self.signed_positions(job, raw))
            self.assertEqual(client.tool("show", **ticket), job)
        reply = review_job_reply(job, good)
        self.assertTrue(self.cli("resolve", ticket["id"], ticket["request"], reply["answer"],
                                 "--review-sha256", reply["review_sha256"])["committed"])
        self.assertFalse(client.tool("resolve", **reply)["committed"])
        done = client.tool("show", **ticket)
        expected = [summary["top"][i-1] for i in good]
        self.assertEqual(selected_items(reply, done), expected)
        if shutil.which("node"):
            raw = self.javascript("check_selected_mean", json.dumps([ticket, job, done, bad, good]).encode())
            self.assertEqual(json.loads(raw), [reply, expected])

    def test_selected_mean_after_restart(self):
        from hashlib import sha256
        shutil.copyfile(ROOT/"examples"/"files-grown.jsonl", self.fixture)
        task = dict(id="files", input=self.fixture.name, input_sha256=sha256(self.fixture.read_bytes()).hexdigest())
        script = """jsonl.group_by(.extension,.bytes,.count,all)
jsonl.require_range(selected(.mean),0,$cap)
await llm.analyze("positions")"""
        first = MCP(self.args)
        try:
            opts = dict(script=script, pin=True, requests=[task])
            other = first.tool("check", args=["cap=3540"], **opts)
            pin = first.tool("check", args=["cap=3000"], **opts)
            self.assertNotEqual(pin["requests"], other["requests"])
            self.assertNotEqual(pin["program_sha256"], other["program_sha256"])
            self.assertEqual(pin["plan"]["require_selected"]["mean"], dict(min=0, max=3000))
            ticket, = pin["requests"]
            job = first.tool("submit", **task, request=ticket["request"], program_sha256=pin["program_sha256"])
            _, js, _, svg = job["summary"]["top"]
            self.assertEqual((js["sum"]/js["count"] + svg["sum"]/svg["count"])/2, 2750)
            self.assertEqual((js["sum"]+svg["sum"])/(js["count"]+svg["count"]), 3540)
        finally:
            first.close()
        self.check_selected_mean(ticket, [2,4], [1,4])

    def test_combined_rate_one_unit(self):
        self.fixture.write_bytes(b'{"route":"a","failed":10000000,"calls":1000000051}\n'
                                 b'{"route":"b","failed":10000001,"calls":1000000050}\n'
                                 b'{"route":"c","failed":0,"calls":1}\n')
        base = """jsonl.require_range(.failed,0,.calls)
jsonl.group_by(.route,totals(.failed,.calls),.count,all)"""
        guard = "\njsonl.require_range(top(.mean),0,ratio(20000000,2000000001))"
        select = guard.replace("top(", "selected(")+'\nawait llm.analyze("positions")'
        self.assertEqual(20000001/2000000101, 20000000/2000000001)
        self.assertEqual(20000001*2000000001 - 20000000*2000000101, 1)
        pair = base.replace(",all)", ",2)")
        proc = sp.run([*self.args, "run", "--top-only", "-e", pair+guard],
                      input=self.fixture.read_bytes(), capture_output=True)
        self.assertEqual((proc.returncode,proc.stdout), (1,b""))
        self.assertIn(b"top(.mean)", proc.stderr)
        first = MCP(self.args)
        try:
            with self.assertRaisesRegex(ValueError, r"top\(\.mean\)"):
                first.tool("submit", id="pair", input=self.fixture.name, script=pair+guard+select)
            empty = base+"\njsonl.at_least(.sum,20000000)"
            none = first.tool("submit", id="none", input=self.fixture.name, script=empty+select)
            self.assertEqual((none["state"],none["answer"]), ("done",None))
            self.assertEqual(first.tool("status")["waiting"], 0)
            job = first.tool("submit", id="rates", input=self.fixture.name, script=base+guard+select)
            self.assertEqual(job["summary"]["top_count"], 2000000102)
            self.assertEqual(job["summary"]["top_sum"], 20000001)
        finally:
            first.close()
        self.check_selected_mean({k:job[k] for k in ("id","request")}, [1,2], [1,3])

    def test_selected_mean_from_partials(self):
        from hashlib import sha256
        data = [("a",1),("a",0),("a",0),("a",0),("b",1),("c",0),("c",0)]
        jobs = []
        for i in range(2):
            name = f"part{i}"
            raw = "".join(json.dumps(dict(site=k, n=n))+"\n" for k,n in data[i::2]).encode()
            (self.inputs/(name+".jsonl")).write_bytes(raw)
            jobs.append(dict(id=name, input=name+".jsonl", input_sha256=sha256(raw).hexdigest()))
        writer = 'jsonl.group_by(.site,indicator(.n == 1),.count,all)\njsonl.report("quote_wide")'
        reader = """jsonl.read("quote_wide","counted")
jsonl.group_by(.key,totals(.sum,.count),.count,all)
jsonl.require_range(top(.mean),ratio(2,7),ratio(2,7))
jsonl.require_range(share(selected(.count)),0,1)
jsonl.require_range(selected(.mean),0,ratio($n,3))
await llm.analyze("positions")"""
        first = MCP(self.args)
        try:
            opts = dict(script=reader, pin=True,
                        from_partials=dict(script=writer, requests=jobs, merge=dict(id="ratio")))
            with self.assertRaisesRegex(ValueError, "indicator"):
                first.tool("check", args=["n=4"], **opts)
            pin = first.tool("check", args=["n=1"], **opts)
            up, down = pin["from_partials"], pin["consumer"]
            tasks = [dict(j,request=t["request"]) for j,t in zip(jobs,up["requests"],strict=True)]
            first.tool("batch", jobs=tasks, workers=2, program_sha256=up["program_sha256"])
            ticket, = down["requests"]
            job = first.tool("submit", **ticket, input=dict(partials="checked"), program_sha256=down["program_sha256"])
            self.assertEqual(job["summary"]["selected_limits"]["count"], dict(min=0, max=7))
            self.assertEqual((job["summary"]["top_sum"],job["summary"]["top_count"]), (2,7))
        finally:
            first.close()
        self.check_selected_mean(ticket, [1,3], [1,2])

    def test_selected_budget_after_restart(self):
        from hashlib import sha256
        data = (b'{"merchant":"a","units":4503599627370497}\n'
                b'{"merchant":"b","units":4503599627370496}\n'
                b'{"merchant":"c","units":-1}\n')
        self.fixture.write_bytes(data)
        task = dict(id="payout", input=self.fixture.name, input_sha256=sha256(data).hexdigest())
        script = """rows = jsonl.read(run)
g = jsonl.sum_by(rows,.merchant,.units,all)
t = jsonl.require_range(g,top(.sum),0,$cap)
s = jsonl.require_range(t,selected(.sum),0,$cap)
a = await llm.analyze(s,"positions")
return report(run,s,a)"""
        first = MCP(self.args)
        try:
            opts = dict(script=script, pin=True, requests=[task])
            other = first.tool("check", args=[f"cap={2**53+1}"], **opts)
            pin = first.tool("check", args=[f"cap={2**53}"], **opts)
            self.assertNotEqual(pin["requests"], other["requests"])
            self.assertNotEqual(pin["program_sha256"], other["program_sha256"])
            plan = pin["plan"]
            self.assertEqual(plan["reply"], "bounded_positions")
            self.assertEqual(plan["require_selected"], plan["require_top"][0])
            self.assertNotIn("selected_limits", plan)
            ticket, = pin["requests"]
            job = first.tool("submit", **task, request=ticket["request"], program_sha256=pin["program_sha256"])
            self.assertEqual(job["summary"]["top_sum"], str(2**53))
            self.assertEqual(self.store_version(), 5)
        finally:
            first.close()
        client = MCP(self.args)
        self.addCleanup(client.close)
        self.check_selected_budget(client, ticket, str(2**53), [1,3])

    def test_selected_share_from_partials(self):
        from hashlib import sha256
        traffic = [("a", 450359962737050), ("b", 450359962737049), ("c", 1), ("z", 8106479329266889)]
        jobs = []
        for i in range(2):
            name = f"part{i}"
            raw = "".join(json.dumps(dict(site=k, bytes=n))+"\n" for k,n in traffic[i::2]).encode()
            (self.inputs/(name+".jsonl")).write_bytes(raw)
            jobs.append(dict(id=name, input=name+".jsonl", input_sha256=sha256(raw).hexdigest()))
        writer = 'jsonl.group_by(.site,.bytes,.sum,all)\njsonl.report("quote_wide")'
        reader = """jsonl.read("quote_wide","counted")
jsonl.group_by(.key,totals(.sum,.count),.sum,all)
jsonl.at_most(share(.sum),ratio(1,10))
jsonl.require_range(selected(.count),2,2)
jsonl.require_range(share(selected(.sum)),0,ratio(1,10))
await llm.analyze("positions")"""
        first = MCP(self.args)
        try:
            pin = first.tool("check", script=reader, pin=True,
                             from_partials=dict(script=writer, requests=jobs, merge=dict(id="rollout")))
            up, down = pin["from_partials"], pin["consumer"]
            tasks = [dict(j,request=t["request"]) for j,t in zip(jobs,up["requests"],strict=True)]
            first.tool("batch", jobs=tasks, workers=2, program_sha256=up["program_sha256"])
            ticket, = down["requests"]
            first.tool("submit", **ticket, input=dict(partials="checked"),
                       program_sha256=down["program_sha256"], receipt_only=True)
        finally:
            first.close()
        client = MCP(self.args)
        self.addCleanup(client.close)
        job = client.tool("show", **ticket)
        self.assertEqual(job["summary"]["total_sum"], sum(n for _,n in traffic))
        self.assertEqual(job["summary"]["selected_limits"]["count"], dict(min=2, max=2))
        for answer in ["[]","[1]"]:
            with self.assertRaisesRegex(ValueError, r"selected\(\.count\)"):
                client.tool("resolve", **self.signed_positions(job, answer))
        self.check_selected_budget(client, ticket, 900719925474098, [1,3])

    def test_selected_impossible_and_empty(self):
        from reuse import review_job_reply
        client = MCP(self.args)
        self.addCleanup(client.close)
        self.fixture.write_text('{"key":"a","n":7}\n{"key":"b","n":-3}\n')
        source = "jsonl.group_by(.key,.n,.sum,all)\n"
        wait = '\nawait llm.analyze("positions")'
        for rule in ["selected(.count),3,4", "selected(.sum),8,10", "selected(.sum),-5,-4",
                     "share(selected(.count)),ratio(1,3),ratio(1,3)"]:
            with self.assertRaisesRegex(ValueError, "selected"):
                client.tool("submit", id="check", input=self.fixture.name,
                            script=source+f"jsonl.require_range({rule})"+wait)
        self.assertEqual(client.tool("status")["waiting"], 0)
        # An empty report generates no decision. A reviewer can explicitly
        # decline all entries only if zero lies inside the requested range.
        rule = "jsonl.require_range(selected(.sum),0,7)"
        empty = client.tool("submit", id="empty", input=self.fixture.name,
                            script=source+"jsonl.at_least(.sum,10)\n"+rule+wait)
        self.assertEqual((empty["state"], empty["answer"]), ("done", None))
        self.assertEqual(self.store_version(), 3)
        job = client.tool("submit", id="check", input=self.fixture.name, script=source+rule+wait)
        self.assertTrue(client.tool("resolve", **review_job_reply(job, []))["committed"])

    def test_review_by_keys_after_restart(self):
        from hashlib import sha256
        from reuse import review_by_keys, review_job_reply, selected_items, confirmed_items

        big = 2**53
        rows = [
            dict(account=big+1, team="a,b", tool="c", region="west", queue="east", units=30),
            dict(account=big, team="a", tool="b,c", region="east", queue="west", units=20),
            dict(account=1, team="z", tool="x", region="east", queue="east", units=1)]
        raw = "".join(json.dumps(row)+"\n" for row in rows).encode()
        self.fixture.write_bytes(raw)
        cases = [
            ("accounts", ".account:int", dict(account=big), dict(account=1)),
            ("tools", "[.team,.tool]", dict(tool="b,c", team="a"), dict(team="z", tool="x")),
            ("routing", "[.region,.queue]", dict(queue="west", region="east"), dict(region="east", queue="east"))]
        tickets = []
        first = MCP(self.args)
        try:
            for name, fields, _, _ in cases:
                task = dict(id=name, input=self.fixture.name, input_sha256=sha256(raw).hexdigest())
                script = (f'jsonl.sum_by({fields},.units,2)\njsonl.require_range(selected(.sum),10,40)\n'
                          'await llm.analyze("positions")')
                pin = first.tool("check", script=script, pin=True, requests=[task])
                ticket, = pin["requests"]
                tickets.append(ticket)
                first.tool("submit", **task, request=ticket["request"], program_sha256=pin["program_sha256"],
                           receipt_only=True)
        finally:
            first.close()
        self.fixture.unlink()
        client = MCP(self.args)
        self.addCleanup(client.close)
        cross = []
        for ticket, (name, _, wanted, absent) in zip(tickets, cases, strict=True):
            job = client.tool("show", **ticket)
            for invalid in ([wanted, wanted], [wanted, absent], [dict(wanted, typo=1)], [{}], [], [1]):
                with self.assertRaises(ValueError):
                    review_by_keys(ticket, job, invalid)
            with self.assertRaises(ValueError):
                review_by_keys(dict(ticket, request="0"*64), job, [wanted])
            if name == "accounts":
                for n in (True, float(big), str(big), 2**63, -2**63-1):
                    with self.assertRaises(ValueError):
                        review_by_keys(ticket, job, [dict(account=n)])
                with self.assertRaisesRegex(ValueError, "outside required range"):
                    review_by_keys(ticket, job, [dict(account=big+1), wanted])
            self.assertEqual(client.tool("show", **ticket), job)
            reply = review_by_keys(ticket, job, [wanted])
            self.assertEqual(reply, review_job_reply(job, [2]))
            receipt = self.cli("resolve", name, ticket["request"], reply["answer"],
                               "--review-sha256", reply["review_sha256"], "--confirm-review")
            selected = confirmed_items(reply, job, receipt)
            self.assertEqual(selected, [job["summary"]["top"][1]])
            self.assertEqual(selected[0]["sum"], 20)
            self.assertEqual(selected_items(reply, client.tool("show", **ticket)), selected)
            self.assertFalse(client.tool("resolve", **reply)["committed"])
            cross.append([ticket, job, reply, receipt])
        if shutil.which("node"):
            self.javascript("review_by_keys_after_restart", json.dumps(cross).encode())

    def test_review_by_mixed_keys(self):
        from reuse import review_by_keys, review_job_reply, confirmed_items

        data = [dict(name="9007199254740993", account=n, units=1) for n in (-2**63, 3, 2**63-1)]
        self.fixture.write_text("".join(json.dumps(row)+"\n" for row in data))
        client = MCP(self.args)
        self.addCleanup(client.close)
        script = ('jsonl.group_by([.name,.account:int],.units,.count,with_ties(1))\n'
                  'await llm.analyze("positions")')
        job = client.tool("submit", id="mixed", script=script, input=self.fixture.name)
        ticket = {k:job[k] for k in ("id","request")}
        name = data[0]["name"]
        selected = [dict(account=2**63-1, name=name), dict(name=name, account=-2**63)]
        reply = review_by_keys(ticket,job,selected)
        self.assertEqual(reply, review_job_reply(job,[1,3]))
        self.assertEqual(reply, review_by_keys(ticket,job,selected[::-1]))
        self.assertEqual(review_by_keys(ticket,job,[]), review_job_reply(job,[]))
        summary = job["summary"]
        for changes in [dict(top=summary["top"][:1]*2), dict(sum_by="name"), dict(group_by=["name"]),
                        dict(group_by=["name","name"]), dict(top=[dict(key=[name,2**63-1])])]:
            with self.assertRaises(ValueError):
                review_by_keys(ticket, dict(job, summary=dict(summary,**changes)), [])
        with self.assertRaises(ValueError):
            review_by_keys(ticket,job,[dict(name=int(name),account=3)])
        receipt = client.tool("resolve", **reply, confirm_review=True)
        self.assertEqual(confirmed_items(reply,job,receipt), summary["top"][::2])
        if shutil.which("node"):
            self.javascript("review_by_mixed_keys", json.dumps([ticket,job,reply]).encode())

    def test_confirm_review_after_restart(self):
        from hashlib import sha256
        from reuse import confirmed_items, review_job_reply, selected_items

        data = (b'{"account":9007199254740993,"units":30}\n'
                b'{"account":9007199254740992,"units":20}\n')
        script = """jsonl.sum_by(.account:int,.units,2)
jsonl.require_range(selected(.sum),10,30)
await llm.analyze("positions")"""
        task = dict(id="review", input=self.fixture.name, input_sha256=sha256(data).hexdigest())
        other = self.home / "other"
        sp.check_output([EXE, "--home", other, "init"])
        cases = []
        for pos, home in enumerate((self.home, other), 1):
            path = home / "inputs" / task["input"]
            path.write_bytes(data)
            prefix = [EXE, "--home", home]
            first = MCP(prefix)
            try:
                pin = first.tool("check", script=script, pin=True, requests=[task])
                ticket, = pin["requests"]
                first.tool("submit", **task, request=ticket["request"], program_sha256=pin["program_sha256"],
                           receipt_only=True)
                job, = first.tool("pending", details=True)["items"]
                self.assertEqual({k: job[k] for k in ticket}, ticket)
                reply = review_job_reply(job, [pos])
            finally:
                first.close()
            path.unlink()
            client = MCP(prefix)
            try:
                with self.assertRaisesRegex(ValueError, "selected"):
                    client.tool("resolve", **self.signed_positions(job, "[1,2]"), confirm_review=True)
                args = [*prefix, "resolve", ticket["id"], ticket["request"], reply["answer"],
                        "--review-sha256", reply["review_sha256"], "--confirm-review"]
                if pos == 1:
                    receipt = json.loads(sp.check_output(args))
                    replay = client.tool("resolve", **reply, confirm_review=True)
                else:
                    receipt = client.tool("resolve", **reply, confirm_review=True)
                    replay = json.loads(sp.check_output(args))
                self.assertEqual(receipt, dict(id=ticket["id"], state="done", committed=True,
                                               review_sha256=reply["review_sha256"]))
                self.assertEqual(replay, dict(receipt, committed=False))
                expected = [job["summary"]["top"][pos-1]]
                self.assertEqual(confirmed_items(reply, job, receipt), expected)
                self.assertEqual(confirmed_items(reply, job, replay), expected)
                with self.assertRaisesRegex(ValueError, "conflicting"):
                    client.tool("resolve", **review_job_reply(job, [3-pos]), confirm_review=True)
                plain = client.tool("resolve", **reply)
                self.assertEqual(plain, dict(id="review", state="done", committed=False))
                done = client.tool("show", **ticket)
                self.assertEqual(selected_items(reply, done), expected)
                cases.append((job, reply, receipt, expected))
            finally:
                client.close()
        # Two independent stores, identical job and request, different winners.
        job, reply, receipt, expected = cases[0]
        other_job, other_reply, other_receipt, other_expected = cases[1]
        self.assertEqual(job, other_job)
        self.assertNotEqual(expected, other_expected)
        for wrong in (other_receipt, plain, dict(receipt, committed=1), dict(receipt, id="elsewhere"),
                      dict(receipt, state="waiting")):
            with self.assertRaises(ValueError):
                confirmed_items(reply, job, wrong)
        for changed in [dict(job, input="other.jsonl"), dict(job, expires_at_ms=1),
                        dict(job, state="done"), dict(job, summary=dict(job["summary"], top=expected))]:
            with self.assertRaises(ValueError):
                confirmed_items(reply, changed, receipt)
        with self.assertRaises(ValueError):
            confirmed_items(dict(reply, answer=other_reply["answer"]), job, receipt)
        if shutil.which("node"):
            self.javascript("confirm_review_after_restart", json.dumps(cases).encode())

    def test_confirm_review_for_text(self):
        from hashlib import sha256
        from reuse import confirmed_items, review_job_reply

        client = MCP(self.args)
        self.addCleanup(client.close)
        job = client.tool("submit", id="text", input=self.fixture.name)
        reply = review_job_reply(job, "复核\n✓")
        unreviewed = {k: v for k,v in reply.items() if k != "review_sha256"}
        with self.assertRaisesRegex(ValueError, "requires review_sha256"):
            client.tool("resolve", **unreviewed, confirm_review=True)
        for bad in (None, "true", 1):
            with self.assertRaisesRegex(ValueError, "argument or type"):
                client.tool("resolve", **reply, confirm_review=bad)
        with self.assertRaisesRegex(ValueError, "mismatch"):
            client.tool("resolve", **unreviewed, review_sha256="0"*64, confirm_review=True)
        self.assertEqual(client.tool("status")["waiting"], 1)
        base = dict(id="text", state="done", committed=True)
        receipt = client.tool("resolve", **reply, confirm_review=True)
        self.assertEqual(receipt, dict(base, review_sha256=reply["review_sha256"]))
        self.assertEqual(client.tool("resolve", **reply, confirm_review=False), dict(base, committed=False))
        # A summary-only text review has its own scope, even on exact replay.
        parts = [job["id"], job["request"], job["summary"], reply["answer"]]
        raw = json.dumps(parts, sort_keys=True, ensure_ascii=False, separators=(",", ":"))
        digest = sha256(raw.encode()).hexdigest()
        brief = client.tool("resolve", **unreviewed, review_sha256=digest.upper(), confirm_review=True)
        self.assertEqual(brief, dict(base, committed=False, review_sha256=digest))
        with self.assertRaises(ValueError):
            confirmed_items(reply, job, receipt)

    def test_positions_review_after_restart(self):
        from hashlib import sha256
        from reuse import review_job_reply, selected_items

        payload = (b'{"account":9007199254740993,"units":30}\n'
                   b'{"account":9007199254740992,"units":20}\n')
        self.fixture.write_bytes(payload)
        task = dict(id="review", input=self.fixture.name, input_sha256=sha256(payload).hexdigest(),
                    ttl_seconds=600)
        script = """r = jsonl.read(run)
t = jsonl.sum_by(r, .account:int, .units, 2)
a = await llm.analyze(t, "positions")
return report(run, t, a)"""
        first = MCP(self.args)
        try:
            pin = first.tool("check", script=script, pin=True, requests=[task])
            self.assertTrue(pin["plan"]["wait"])
            self.assertEqual(pin["plan"]["reply"], "positions")
            self.assertEqual(pin["plan"]["output_integers"], "quote_wide")
            self.assertEqual(self.store_version(), 3)
            ticket, = pin["requests"]
            receipt = first.tool("submit", **task, request=ticket["request"],
                                 program_sha256=pin["program_sha256"], receipt_only=True)
            self.assertEqual(receipt, dict(ticket, state="waiting", created=True))
            self.assertEqual(self.store_version(), 5)
        finally:
            first.close()
        client = MCP(self.args)
        self.addCleanup(client.close)
        job = client.tool("show", **ticket)
        summary = job["summary"]
        self.assertEqual(summary["reply"], "positions")
        self.assertEqual([g["key"] for g in summary["top"]], ["9007199254740993", "9007199254740992"])
        reply = review_job_reply(job, [1])
        for bad in [[True], [1.0], [1, 1], [2, 1], [0], [3], "9007199254740992"]:
            with self.assertRaises(ValueError):
                review_job_reply(job, bad)

        # Send matching digests directly, independently of the host helper.
        for answer in ["9007199254740992", "[1.0]", "[0]", "[1,1]", "[2,1]", "[3]", '["1"]']:
            with self.assertRaisesRegex(ValueError, "positions"):
                client.tool("resolve", **self.signed_positions(job, answer))
        swapped = dict(summary, top=summary["top"][::-1])
        wrong = review_job_reply(dict(job, summary=swapped), [1])
        with self.assertRaisesRegex(ValueError, "review SHA-256 mismatch"):
            client.tool("resolve", **wrong)
        args = ["resolve", ticket["id"], ticket["request"], reply["answer"]]
        for committed in [True, False]:
            self.assertIn("job:", self.cli(*args, code=1)["error"])
            with self.assertRaisesRegex(ValueError, "job:"):
                client.tool("resolve", **dict(reply, review_sha256=reply["review_sha256"][4:]))
            self.assertEqual(client.tool("resolve", **reply)["committed"], committed)
        self.assertFalse(self.cli(*args, "--review-sha256", reply["review_sha256"])["committed"])
        done = client.tool("show", **ticket)
        self.assertEqual(selected_items(reply, done), summary["top"][:1])
        for changed in [job, dict(done, summary=swapped), dict(done, input="elsewhere.jsonl"),
                        dict(done, expires_at_ms=None), dict(done, answer="[2]")]:
            with self.assertRaises(ValueError):
                selected_items(reply, changed)
        if shutil.which("node"):
            actual = self.javascript("positions_review_after_restart", json.dumps([ticket, job, done]).encode())
            self.assertEqual(json.loads(actual), reply)

    def test_positions_use_the_actual_array(self):
        from reuse import review_job_reply, selected_items

        client = MCP(self.args)
        self.addCleanup(client.close)
        self.fixture.write_text('{"team":"a,b","tool":"c","n":1}\n{"team":"a","tool":"b,c","n":1}\n')
        script = 'jsonl.sum_by([.team,.tool],.n,with_ties(1))'
        wait = '\nawait llm.analyze("positions")'
        empty = client.tool("submit", id="empty", input=self.fixture.name,
                            script=script+"\njsonl.at_least(.sum,100)"+wait)
        self.assertEqual((empty["state"], empty["answer"]), ("done", None))
        self.assertEqual(self.store_version(), 3)
        text = client.tool("submit", id="text", input=[dict(input=self.fixture.name)],
                           script=script+"\nawait llm.analyze()")
        self.assertEqual(self.store_version(), 4)
        job = client.tool("submit", id="tied", input=self.fixture.name, script=script+wait)
        self.assertEqual(self.store_version(), 5)
        self.assertTrue(client.tool("resolve", id="text", request=text["request"], answer="ok")["committed"])
        self.assertIn("waiting jobs", self.cli("prune-input", self.fixture.name, code=1)["error"])
        left, right = job["summary"]["top"]
        self.assertEqual(",".join(left["key"]), ",".join(right["key"]))
        reply = review_job_reply(job, [2])
        self.assertTrue(client.tool("resolve", **reply)["committed"])
        done = client.tool("show", id=job["id"], request=job["request"])
        self.assertEqual(selected_items(reply, done)[0]["key"], ["a,b", "c"])

        shutil.copyfile(ROOT/"examples"/"usage.jsonl", self.fixture)
        merged = "jsonl.group_by(.tool,.units,merged(3),2)"
        job = client.tool("submit", id="both", input=self.fixture.name, script=merged+wait)
        self.assertEqual(job["summary"]["groups"], 4)
        with self.assertRaises(ValueError):
            review_job_reply(job, [4])
        reply = review_job_reply(job, [1, 3])
        self.assertEqual(reply["answer"], "[1,3]")
        self.assertTrue(client.tool("resolve", **reply)["committed"])
        done = client.tool("show", id=job["id"], request=job["request"])
        self.assertEqual([x["key"] for x in selected_items(reply, done)], ["build", "lint"])
        decline = client.tool("submit", id="none", input=self.fixture.name, script=merged+wait)
        reply = review_job_reply(decline, [])
        self.assertTrue(client.tool("resolve", **reply)["committed"])
        done = client.tool("show", id=decline["id"], request=decline["request"])
        self.assertEqual((done["answer"], selected_items(reply, done)), ("[]", []))
        with self.assertRaises(ValueError):
            selected_items(reply, empty)
        cancel = client.tool("submit", id="later", input=self.fixture.name, script=merged+wait)
        self.assertTrue(client.tool("cancel", id=cancel["id"], request=cancel["request"])["committed"])

    def test_reviewed_decision_handoff(self):
        from hashlib import sha256

        # The account used for billing and the build selected for release
        # can each change by one without altering the reported amount.
        q = 2**53
        billing = [dict(team="a,b", account=q+1, units=8), dict(team="a,b", account=q, units=7)]
        release = [dict(json.loads(line), build=b) for b in (q, q+1)
                   for line in (ROOT/"examples/files-grown.jsonl").read_bytes().splitlines()]
        cases = [
            ("billing", billing, "r = jsonl.read(run)", "[.team,.account:int],.units"),
            ("release", release, f"src = jsonl.read(run)\nr = jsonl.equals(src,.build,{q+1})",
             ".extension,.bytes"),
        ]
        m = MCP(self.args)
        self.addCleanup(m.close)
        receipts = {}
        for name, records, read, columns in cases:
            data = b"".join(json.dumps(row).encode()+b"\n" for row in records)
            path = self.inputs/(name+".jsonl")
            path.write_bytes(data)
            rule = (read + f"\ng = jsonl.sum_by(r,{columns},1)\n"
                    'a = await llm.analyze(g)\nreturn report(run,g,a,"quote_wide")')
            job = dict(id=name, input=path.name, input_sha256=sha256(data).hexdigest())
            pin = m.tool("check", script=rule, pin=True, requests=[job])
            receipts[name], = pin["requests"]
            m.tool("submit", **job, request=receipts[name]["request"], program_sha256=pin["program_sha256"])
            path.unlink()
        m.close()
        answer = '复核 “中文”\n😀'

        def digest(row):
            reviewed = [row["id"], row["request"], row["summary"], answer]
            return sha256(json.dumps(reviewed, ensure_ascii=False, sort_keys=True,
                                     separators=(",", ":")).encode()).hexdigest()

        session = MCP(self.args)
        self.addCleanup(session.close)
        pending = session.tool("pending", details=True)["items"]
        self.assertEqual([row["id"] for row in pending], ["billing", "release"])
        replies = []
        for row in pending:
            name = row["id"]
            ticket = receipts[name]
            self.assertEqual(session.tool("show", **ticket), row)
            bad = json.loads(json.dumps(row))
            if name == "billing":
                key = bad["summary"]["top"][0]["key"]
                self.assertEqual(key, ["a,b", str(q+1)])
                key[1] = str(int(float(key[1])))
            else:
                eq = bad["summary"]["equals_int"]
                self.assertEqual(eq["value"], str(q+1))
                eq["value"] = str(q)
                self.assertEqual(row["summary"]["top"], bad["summary"]["top"])
            options = dict(**ticket, answer=answer, review_sha256=digest(row))
            replies.append(options)
            if shutil.which("node"):
                actual = self.javascript("reviewed_decision_handoff", json.dumps([ticket, row, answer]).encode())
                self.assertEqual(json.loads(actual), [options, dict(options, review_sha256=digest(bad))])
            with self.assertRaisesRegex(ValueError, "review SHA-256 mismatch"):
                session.tool("resolve", **dict(options, review_sha256=digest(bad)))
            with self.assertRaisesRegex(ValueError, "review SHA-256 mismatch"):
                session.tool("resolve", **dict(options, answer=answer+" "))
            with self.assertRaisesRegex(ValueError, "unexpected argument"):
                session.tool("resolve", **dict(options, review_sha256=None))
            self.assertEqual(session.tool("show", **ticket), row)
            args = ["resolve", name, ticket["request"], answer, "--review-sha256"]
            self.assertIn("mismatch", self.cli(*args, digest(bad), code=1)["error"])
            if name == "billing":
                self.assertTrue(session.tool("resolve", **options)["committed"])
            else:
                self.assertTrue(self.cli(*args, digest(row).upper())["committed"])
            self.assertIn("mismatch", self.cli(*args, digest(bad), code=1)["error"])
            self.assertFalse(self.cli(*args, digest(row))["committed"])
        session.close()
        again = MCP(self.args)
        self.addCleanup(again.close)
        for reply in replies:
            self.assertFalse(again.tool("resolve", **reply)["committed"])
            self.assertEqual(again.tool("show", **receipts[reply["id"]])["answer"], answer)
        self.assertEqual(again.tool("status")["waiting"], 0)

    def test_reviewed_resume_offset(self):
        from hashlib import sha256
        from reuse import review_job_reply

        # The last offset belongs to the covered input, outside the ranking.
        # Both the total and the receipt survive a rounded cursor unchanged.
        base = 2**53 - 2
        readings = (ROOT/"examples/latency.jsonl").read_bytes().splitlines()
        rows = [dict(json.loads(line), offset=base+i) for i, line in enumerate(readings)]
        writer = """jsonl.require_range(.offset,$lo,$hi,"complete")
jsonl.equals(.signature,"cart")
jsonl.group_by(.signature,indicator(.duration_ms >= 80),.count,all)
jsonl.report("quote_wide")"""
        reader = """jsonl.read("quote_wide","counted")
jsonl.group_by(.key,totals(.sum,.count),.mean,all)
jsonl.above(.mean,ratio(6,10))
await llm.analyze()"""
        m = MCP(self.args)
        self.addCleanup(m.close)
        refs = []
        for name, lo in [("auth", 0), ("cart", 3)]:
            data = "".join(json.dumps(r)+"\n" for r in rows[lo:lo+3]).encode()
            item = dict(id=name, input=name+".jsonl", input_sha256=sha256(data).hexdigest())
            (self.inputs/item["input"]).write_bytes(data)
            pin = m.tool("check", script=writer, args=[f"lo={base+lo}", f"hi={base+lo+2}"],
                         pin=True, requests=[item])
            ref, = pin["requests"]
            refs.append(ref)
            m.tool("submit", **item, request=ref["request"], program_sha256=pin["program_sha256"])
        coverage = dict(field="offset", first=base, last=str(base+5))
        task = dict(id="monitor", input=dict(partials=refs, coverage=coverage), ttl_seconds=600)
        pin = m.tool("check", script=reader, pin=True, requests=[task])
        ticket, = pin["requests"]
        m.tool("submit", **task, request=ticket["request"], program_sha256=pin["program_sha256"],
               receipt_only=True)
        m.close()

        client = MCP(self.args)
        self.addCleanup(client.close)
        job = client.tool("show", **ticket)
        self.assertEqual(job["input"], dict(partials=["auth", "cart"], coverage=coverage))
        self.assertEqual(job["summary"]["top"], [dict(key="cart", count=3, sum=2)])
        rounded = dict(coverage, last=str(int(float(coverage["last"]))))
        shifted = dict(job, input=dict(job["input"], coverage=rounded))
        good = review_job_reply(job, f"Resume at {base+6}")
        bad = review_job_reply(shifted, f"Resume at {base+7}")
        if shutil.which("node"):
            actual = self.javascript("reviewed_resume_offset", json.dumps([ticket, job]).encode())
            self.assertEqual(json.loads(actual), [good, bad])
        same_answer = review_job_reply(shifted, good["answer"])
        for wrong in [bad, same_answer, review_job_reply(dict(job, expires_at_ms=None), good["answer"]),
                      dict(good, review_sha256=good["review_sha256"][4:])]:
            with self.assertRaisesRegex(ValueError, "review SHA-256 mismatch"):
                client.tool("resolve", **wrong)
        self.assertEqual(client.tool("show", **ticket), job)
        self.assertTrue(client.tool("resolve", **good)["committed"])
        client.close()
        args = ["resolve", ticket["id"], ticket["request"], good["answer"], "--review-sha256"]
        self.assertIn("mismatch", self.cli(*args, same_answer["review_sha256"], code=1)["error"])
        self.assertFalse(self.cli(*args, good["review_sha256"])["committed"])

    def test_mcp_tool_contract(self):
        home = self.home / "new-session"
        session = MCP([EXE, "--home", home, "--quote-wide-ints"])
        self.addCleanup(session.close)
        self.assertFalse(home.exists())
        listing = session.rpc("tools/list", {})["tools"]
        expected = {
            "mica_submit": (["id", "input"], ["script", "ttl_seconds", "args", "input_sha256", "program_sha256", "request", "receipt_only"]),
            "mica_show": (["id"], ["request"]),
            "mica_pending": ([], ["after", "limit", "details"]),
            "mica_resolve": (["id", "request", "answer"], ["review_sha256", "confirm_review"]),
            "mica_cancel": (["id", "request"], []),
            "mica_status": ([], []),
            "mica_batch": (["jobs"], ["script", "ttl_seconds", "workers", "args", "program_sha256"]),
            "mica_check": (["script"], ["fields", "same_plan", "same_args", "from_same_plan", "from_same_args", "args", "from_select", "from_partials", "pin", "requests"]),
        }
        self.assertEqual([t["name"] for t in listing], list(expected))
        for tool in listing:
            required, optional = expected[tool["name"]]
            schema = tool["inputSchema"]
            self.assertEqual(schema["required"], required)
            self.assertIs(schema["additionalProperties"], False)
            fields = {k: v["type"] for k, v in schema["properties"].items()}
            if tool["name"] == "mica_resolve":
                self.assertEqual(schema["properties"]["review_sha256"]["pattern"], "^(job:)?[0-9A-Fa-f]{64}$")
                self.assertIs(schema["properties"]["confirm_review"]["default"], False)
            types = {"ttl_seconds": "integer", "limit": "integer", "details": "boolean", "args": "array",
                     "same_args": "array", "from_same_args": "array",
                     "jobs": "array", "workers": "integer", "from_select": "object", "pin": "boolean",
                     "requests": "array", "from_partials": "object", "receipt_only": "boolean",
                     "confirm_review": "boolean"}
            if tool["name"] == "mica_check":
                requests = schema["properties"]["requests"]
                self.assertEqual((requests["minItems"], requests["maxItems"]), (1, 100))
                self.assertEqual(requests["items"]["required"], ["id", "input"])
                inputs = requests["items"]["properties"]["input"]
                self.assertEqual(inputs["type"], ["string", "array", "object"])
                self.assertEqual(inputs["items"]["required"], ["input", "input_sha256"])
            if tool["name"] == "mica_submit":
                self.assertIs(schema["properties"]["receipt_only"]["default"], False)
                types["input"] = ["string", "array", "object"]
                parts = schema["properties"]["input"]
                self.assertEqual((parts["minItems"], parts["maxItems"]), (1, 100))
                self.assertEqual(parts["items"]["required"], ["input"])
                self.assertIs(parts["items"]["additionalProperties"], False)
                self.assertEqual(set(parts["items"]["properties"]), {"input", "input_sha256"})
            if tool["name"] in ("mica_submit", "mica_check"):
                source = parts if tool["name"] == "mica_submit" else inputs
                self.assertEqual(source["required"], ["partials"])
                self.assertIs(source["additionalProperties"], False)
                receipts = source["properties"]["partials"]
                if tool["name"] == "mica_submit":
                    self.assertEqual(receipts["type"], ["array", "string"])
                    self.assertEqual(receipts["pattern"], "^checked$")
                else:
                    self.assertEqual(receipts["type"], "array")
                coverage = source["properties"]["coverage"]
                self.assertEqual(coverage["required"],["field","first","last"])
                self.assertIs(coverage["additionalProperties"], False)
                self.assertEqual((receipts["minItems"], receipts["maxItems"]), (1, 100))
                self.assertEqual(receipts["items"]["required"], ["id", "request"])
                self.assertIs(receipts["items"]["additionalProperties"], False)
                self.assertNotRegex("A5"*32, receipts["items"]["properties"]["request"]["pattern"])
            self.assertEqual(fields, {k: types.get(k, "string") for k in required + optional})
            if "program_sha256" in fields:
                pattern = schema["properties"]["program_sha256"]["pattern"]
                self.assertRegex("f5"*32, pattern)
                self.assertNotRegex("g"*64, pattern)
            if "args" in fields:
                self.assertEqual(schema["properties"]["args"]["items"], {"type": "string"})
            if "from_select" in fields:
                for prop in ("same_args", "from_same_args"):
                    self.assertEqual(schema["properties"][prop]["items"], {"type":"string"})
                partials = schema["properties"]["from_partials"]
                self.assertEqual(partials["required"], ["script"])
                self.assertIs(partials["additionalProperties"], False)
                self.assertEqual(set(partials["properties"]), {"script", "args", "requests", "merge"})
                merge = partials["properties"]["merge"]
                self.assertEqual(merge["required"], ["id"])
                self.assertIs(merge["additionalProperties"],False)
                self.assertEqual(merge["properties"]["ttl_seconds"], listing[0]["inputSchema"]["properties"]["ttl_seconds"])
                producer = partials["properties"]["requests"]
                for key in ("type","minItems","maxItems"):
                    self.assertEqual(producer[key],requests[key])
                path = producer["items"]["$ref"]
                self.assertTrue(path.startswith("#/"))
                field = schema
                for name in path[2:].split("/"):
                    field = field[name]
                self.assertEqual(field,requests["items"])
                previous = schema["properties"]["from_select"]
                self.assertEqual(previous["required"], ["script"])
                self.assertIs(previous["additionalProperties"], False)
                self.assertEqual({k: v["type"] for k, v in previous["properties"].items()},
                                 dict(script="string", args="array", quote_wide_ints="boolean",
                                      preserve_matches="boolean"))
            if "id" in fields:
                pattern = schema["properties"]["id"]["pattern"]
                self.assertRegex("b_1." + "-" * 76, pattern)
                for invalid in ["-b", "a b", "b" * 81]:
                    self.assertNotRegex(invalid, pattern)
            if tool["name"] == "mica_batch":
                jobs = schema["properties"]["jobs"]
                self.assertEqual((jobs["minItems"], jobs["maxItems"]), (1, 100))
                self.assertEqual(jobs["items"]["required"], ["id", "input"])
                self.assertIs(jobs["items"]["additionalProperties"], False)
                digest = jobs["items"]["properties"]["input_sha256"]
                self.assertEqual(jobs["items"]["properties"]["request"]["type"], "string")
                self.assertEqual(digest, listing[0]["inputSchema"]["properties"]["input_sha256"])
                self.assertRegex("A5"*32, digest["pattern"])
                self.assertNotRegex("a"*63, digest["pattern"])
                workers = schema["properties"]["workers"]
                self.assertEqual((workers["minimum"], workers["default"], workers["maximum"]), (1, 4, 4))
        script = (ROOT / "examples/triage.mica").read_text()
        self.assertEqual(session.rpc("ping", {}), {})
        with self.assertRaisesRegex(ValueError, "unexpected argument or type"):
            session.tool("check", script=script, pin="yes")
        session.tool("check", script=script)
        self.assertFalse(home.exists())
        # A missing reference must not silently initialize an empty database.
        home.mkdir(mode=0o700)
        compare = "jsonl.sum_by(.tool,.units,1)\njsonl.above(.sum,per_group($ref))"
        with self.assertRaisesRegex(ValueError, "missing report database"):
            session.tool("check", script=compare, args=["ref@report=prior:" + "a" * 64])
        pin = session.tool("check", script=script, pin=True)
        self.assertEqual(list(home.iterdir()), [])
        # The first job operation opens the store without replacing the pin.
        self.assertEqual(session.tool("status")["waiting"], 0)
        self.assertTrue((home / "jobs.sqlite").is_file())
        shutil.copyfile(EXAMPLE, home / "inputs/ci.jsonl")
        job = session.tool("submit", id="b", input="ci.jsonl",
                           program_sha256=pin["program_sha256"], ttl_seconds=600)
        self.assertEqual(session.tool("pending", after="a")["items"],
                         [{"id": "b", "request": job["request"]}])
        self.assertEqual(session.tool("pending", after="b")["items"], [])
        self.assertIsNotNone(session.tool("show", id="b")["expires_at_ms"])
        # Wide integer quoting applies to tool results. The envelope must
        # echo the original ID, even across a large reply and a short one.
        for method, ident, result in [
            ("tools/list", "9007199254740993", {"tools": listing}),
            ("ping", 9007199254740992, {}),
            ("ping", 9007199254740993, {}),
        ]:
            session.p.stdin.write(frame(method, {}, ident))
            session.p.stdin.flush()
            expected = {"id": ident, "jsonrpc": "2.0", "result": result}
            wire = json.dumps(expected, sort_keys=True, ensure_ascii=False, separators=(",", ":"))
            self.assertEqual(session.p.stdout.readline(), (wire + "\n").encode())
        with self.assertRaisesRegex(ValueError, "unexpected argument or type"):
            session.tool("status", extra="ignored")
        self.assertEqual(session.rpc("ping", {}), {})

    def test_mcp_batch(self):
        jobs = [{"id": k, "input": "ci.jsonl"} for k in ("c", "a", "b")]
        client = MCP(self.args)
        self.addCleanup(client.close)
        for fields in (
            {}, {"jobs": []}, {"jobs": jobs[:1] * 2}, {"jobs": [dict(jobs[0], extra=True)]},
            {"jobs": [{"id": "incomplete"}]}, {"jobs": jobs, "workers": 0},
            {"jobs": jobs, "workers": "2"}, {"jobs": jobs, "ttl_seconds": 0},
        ):
            with self.assertRaises(ValueError):
                client.tool("batch", **fields)
        self.assertEqual(client.tool("pending")["items"], [])

        source = (ROOT / "examples/triage.mica").read_text()
        first = client.tool("batch", jobs=jobs, ttl_seconds=600, script=source)
        self.assertEqual((first["created"], first["errors"], first["input_scans"]), (3, 0, 1))
        self.assertEqual((first["worker_limit"], first["scan_workers"]), (3, 1))
        # The initial grant covers three lanes even though one scan is shared.
        def scan_files():
            return {p.name: p.stat().st_ino for p in self.home.glob(".scan-*.lock")}

        locks = scan_files()
        self.assertEqual(set(locks), {f".scan-{i}.lock" for i in range(3)})
        self.assertEqual([t["id"] for t in first["items"]], ["c", "a", "b"])
        self.assertTrue(all("summary" not in t for t in first["items"]))
        saved = client.tool("show", id="c")
        self.assertIsNotNone(saved["expires_at_ms"])
        self.assertTrue(client.tool("resolve", id="c", request=saved["request"], answer="keep")["committed"])

        # A conflict on one existing ID must not discard a valid new job.
        mixed = [jobs[0], {"id": "d", "input": "ci.jsonl"}]
        result = client.tool("batch", jobs=mixed, workers=1)
        self.assertEqual((result["errors"], result["created"]), (1, 1))
        self.assertIn("different input or program", result["items"][0]["error"])
        self.assertTrue(result["items"][1]["created"])
        self.assertEqual(client.tool("show", id="c"), dict(saved, state="done", answer="keep"))

        path = self.home / "jobs.json"
        path.write_text(json.dumps(jobs))
        cli = self.cli("batch", path, "--workers", "1", "--ttl-seconds", "600")
        retry = client.tool("batch", jobs=jobs, workers=1, ttl_seconds=600)
        self.assertEqual(retry, cli)
        self.assertEqual(scan_files(), locks)
        self.assertEqual(retry["created"], 0)
        self.assertEqual([item["state"] for item in retry["items"]], ["done", "waiting", "waiting"])
        self.assertEqual([item["request"] for item in retry["items"]],
                         [item["request"] for item in first["items"]])
        self.assertEqual(client.tool("show", id="c")["expires_at_ms"], saved["expires_at_ms"])

        # A shared scan must still check each request against its own job.
        pinned = [dict(job, request=receipt["request"])
                  for job, receipt in zip(jobs, retry["items"], strict=True)]
        pinned[1]["request"] = pinned[0]["request"]
        verified = client.tool("batch", jobs=pinned, ttl_seconds=600)
        self.assertEqual((verified["created"], verified["errors"], verified["input_scans"]), (0, 1, 1))
        self.assertEqual(verified["items"], [retry["items"][0],
                                             dict(id="a", error="request does not match this job"),
                                             retry["items"][2]])

        # A scan failure applies to every alias, in manifest order.
        self.fixture.write_bytes(b'{"status":"failed","signature":"x","duration_ms":3,"note":"\xff"}\n')
        invalid = client.tool("batch", jobs=jobs, ttl_seconds=600)
        self.assertEqual((invalid["created"], invalid["errors"], invalid["input_scans"]), (0, 3, 1))
        self.assertEqual([r["id"] for r in invalid["items"]], ["c", "a", "b"])
        self.assertTrue(all("invalid record at row 1" in r["error"] for r in invalid["items"]))
        self.assertEqual(scan_files(), locks)

        self.fixture.write_bytes(EXAMPLE.read_bytes() * 2)
        changed = client.tool("batch", jobs=[jobs[0], {"id": "new", "input": "ci.jsonl"}],
                              ttl_seconds=600)
        self.assertEqual((changed["errors"], changed["created"], changed["input_scans"]), (1, 1, 1))
        self.assertIn("different input or program", changed["items"][0]["error"])
        self.assertEqual(client.tool("show", id="new")["summary"]["rows"], 12)
        self.assertEqual(client.tool("show", id="c")["summary"]["rows"], 6)

    def test_analysis_per_pass(self):
        from equality import REVIEW
        from reuse import describe, direct, review_job_reply, reviews
        from selection import waiting

        other = "other.jsonl"
        shutil.copyfile(self.fixture, self.inputs / other)
        jobs = [dict(id="b", input=other), dict(id="a", input=self.fixture.name)]
        calls = []

        def analyze(data):
            calls.append(data)
            return describe(json.loads(data))

        client = MCP(self.args)
        self.addCleanup(client.close)
        receipts = client.tool("batch", jobs=jobs, script=REVIEW, workers=1)["items"]

        def page(name, **kwargs):
            return client.tool(name, limit=1, **kwargs)

        rows = list(reviews(waiting(page, receipts), analyze))
        self.assertEqual(len(calls), 1)
        self.assertEqual([(r["id"], text) for r, text in rows],
                         [("a", "Check e2e in ci.jsonl"), ("b", "Check e2e in other.jsonl")])
        self.assertNotEqual(rows[0][0]["request"], rows[1][0]["request"])
        # A manifest is in submission order. Pending rows are in ID order.
        # Restoring filenames by position would swap two identical summaries.
        for (row, text), original in zip(rows, jobs, strict=True):
            swapped = dict(row, input=original["input"])
            self.assertNotEqual(direct(swapped), text)
            with self.assertRaisesRegex(ValueError, "review SHA-256 mismatch"):
                client.tool("resolve", **review_job_reply(swapped, direct(swapped)))
        # A new pass has no cached result. Keep the two commits independent.
        for row, text in reviews(waiting(page, receipts), analyze):
            receipt = client.tool("resolve", **review_job_reply(row, text))
            self.assertTrue(receipt["committed"])
        self.assertEqual(len(calls), 2)
        self.assertEqual(list(reviews(waiting(page, receipts), analyze)), [])
        self.assertEqual(len(calls), 2)
        for row, text in rows:
            self.assertEqual(self.cli("show", row["id"])["answer"], text)

    def test_selected_receipts(self):
        from selection import selected, waiting

        client = MCP(self.args)
        self.addCleanup(client.close)
        jobs = [dict(id=k, input="ci.jsonl") for k in ("c", "a", "d", "b", "e")]
        receipts = client.tool("batch", jobs=jobs)["items"]
        # Read only c, a and b, in that order. The original receipts still
        # describe a and b as waiting, and d/e belong to the other work.
        wanted = [receipts[i] for i in (0, 1, 3)]
        client.tool("resolve", id="a", request=wanted[1]["request"], answer="kept")
        client.tool("cancel", id="b", request=wanted[2]["request"])
        direct = selected(client.tool, wanted)
        self.assertEqual([(r["id"], r["state"]) for r in direct],
                         [("c", "waiting"), ("a", "done"), ("b", "cancelled")])
        self.assertEqual(direct[1]["answer"], "kept")
        self.assertEqual(selected(client.tool, wanted, paged=True), direct)
        wrong = [dict(wanted[0], request=wanted[1]["request"])]
        with self.assertRaisesRegex(RuntimeError, "receipt mismatch"):
            selected(client.tool, wrong, paged=True)
        self.assertEqual(list(waiting(client.tool, wanted)), [direct[0]])
        with self.assertRaisesRegex(RuntimeError, "receipt mismatch"):
            list(waiting(client.tool, wrong))

        # Leave e outside our batch. Settle each page's only item before
        # following its cursor. A second pass should do no work.
        def one_at_a_time(name, **args):
            self.assertEqual(name, "pending")
            return client.tool(name, limit=1, **args)

        mine = receipts[:4]
        completed = []
        for row in waiting(one_at_a_time, mine):
            result = client.tool("resolve", id=row["id"], request=row["request"], answer="ok")
            self.assertTrue(result["committed"])
            completed.append(row["id"])
        self.assertEqual(completed, ["c", "d"])
        self.assertEqual(list(waiting(one_at_a_time, mine)), [])
        self.assertEqual(client.tool("show", id="e")["state"], "waiting")

    def test_pending_detail_cursor(self):
        jobs = [{"id": k, "input": "ci.jsonl"} for k in "edcba"]
        path = self.home / "jobs.json"
        path.write_text(json.dumps(jobs))
        self.cli("batch", path, "--ttl-seconds", "600")
        self.fixture.unlink()  # Recovery needs only the saved rows.
        client = MCP(self.args)
        self.addCleanup(client.close)
        saved = [client.tool("show", id=k) for k in "abcde"]
        brief = {"items": [{"id": v["id"], "request": v["request"]} for v in saved]}
        self.assertEqual(self.cli("pending"), brief)
        self.assertEqual(client.tool("pending", details=False), brief)
        self.assertEqual(client.tool("pending", limit=2), {"items": brief["items"][:2]})
        first = {"items": saved[:2], "next_after": "b"}
        self.assertEqual(self.cli("pending", "--details", "--limit", "2"), first)
        self.assertEqual(client.tool("pending", details=True, limit=2), first)
        # A cursor remains valid after its own job leaves the waiting set.
        client.tool("resolve", id="b", request=saved[1]["request"], answer="saved")
        client.tool("cancel", id="c", request=saved[2]["request"])
        last = {"items": saved[3:], "next_after": None}
        self.assertEqual(client.tool("pending", after="b", limit=2, details=True), last)
        self.assertEqual(self.cli("pending", "--after", "b", "--limit", "2", "--details"), last)
        self.assertEqual(client.tool("pending", details=True, after="e"),
                         {"items": [], "next_after": None})

    def test_pending_detail_bytes(self):
        rows = [{"status": "failed", "signature": f'checkout "{i}" · 库存校验', "duration_ms": i}
                for i in range(20)]
        self.fixture.write_text("".join(json.dumps(row) + "\n" for row in rows))
        script = self.home / "long.mica"
        source = (ROOT / "examples/triage.mica").read_text()
        script.write_text(source.replace("ci.top(failed, 5)", "ci.by_max_time(failed, 20)"))
        # Tune only ID lengths. The first eleven items fill the byte budget
        # exactly, and the next eleven (starting at index 1) exceed it by one.
        padding = [64] + [63] * 10 + [65] + [0] * 12
        ids = [f"ci-{i:03}" + "x" * n for i, n in enumerate(padding)]
        path = self.home / "jobs.json"
        path.write_text(json.dumps([{"id": k, "input": "ci.jsonl"} for k in ids]))
        self.cli("batch", path, "--script", script)
        client = MCP(self.args)
        self.addCleanup(client.close)
        expected = [client.tool("show", id=k) for k in ids]

        def size(items):
            return len(json.dumps(items, ensure_ascii=False, separators=(",", ":")).encode())

        self.assertEqual(size(expected[:11]), 24576)
        self.assertEqual(size(expected[1:12]), 24577)
        exact = {"items": expected[:11], "next_after": ids[10]}
        over = {"items": expected[1:11], "next_after": ids[10]}
        self.assertEqual(client.tool("pending", details=True), exact)
        self.assertEqual(self.cli("pending", "--details", "--after", ids[0]), over)
        self.assertEqual(client.tool("pending", details=True, after=ids[0]), over)
        seen, after = [], ""
        while len(seen) < len(ids):
            page = client.tool("pending", details=True, after=after)
            self.assertEqual(page, self.cli("pending", "--details", "--after", after))
            items = page["items"]
            self.assertTrue(items)
            self.assertLessEqual(size(items), 24576)
            seen.extend(items)
            if len(seen) < len(ids):
                self.assertGreater(size(items + [expected[len(seen)]]), 24576)
                self.assertEqual(page["next_after"], items[-1]["id"])
                after = page["next_after"]
            else:
                self.assertIsNone(page["next_after"])
        self.assertEqual(seen, expected)

    def test_mcp_tools_and_invalid_source(self):
        # A notification has no reply. Preserve the negotiated version,
        # integer convention and original ID even across a protocol error.
        raw = b"".join((
            frame("initialize", {"protocolVersion": "2025-03-26"}, "start"),
            frame("notifications/initialized", {}),
            frame("tools/call", {"name": "unknown"}, "9007199254740993"),
            frame("ping", {}, 3),
        ))
        result = sp.check_output([*self.args, "--quote-wide-ints", "serve"], input=raw)
        init, error, ping = map(json.loads, result.splitlines())
        self.assertEqual(init["id"], "start")
        self.assertEqual(init["result"]["protocolVersion"], "2025-03-26")
        self.assertEqual(init["result"]["capabilities"], {"tools": {"listChanged": False}})
        self.assertIn("decimal strings", init["result"]["instructions"])
        self.assertEqual(error, {"jsonrpc": "2.0", "id": "9007199254740993",
                                 "error": {"code": -32602, "message": "unknown tool"}})
        self.assertEqual(ping, {"jsonrpc": "2.0", "id": 3, "result": {}})

        session = MCP(self.args)
        try:
            with self.assertRaises(ValueError):
                session.tool("submit", id="a", input="ci.jsonl", script="x = ci.read(run)\ny = await llm.analyze(x)")
            with self.assertRaises(ValueError):
                session.tool("status", extra="forbidden")
            task = session.tool("submit", id="a", input="ci.jsonl")
            self.assertEqual(task["summary"]["matched"], 4)
            self.assertEqual(session.tool("pending")["items"][0]["id"], "a")
            self.assertTrue(session.tool("cancel", id="a", request=task["request"])["committed"])
        finally:
            session.close()

    def test_100_across_forced_restart(self):
        path = self.home / "batch.json"
        path.write_text(json.dumps([{"id": f"t{i:03}", "input": "ci.jsonl"} for i in range(100)]))
        result = self.cli("batch", path)
        self.assertEqual((result["created"],result["worker_limit"]), (100,4))
        self.assertEqual(len(self.cli("pending", "--after", "t049")["items"]), 50)
        self.fixture.unlink()  # recovery must not need the original input
        session = MCP(self.args)
        try:
            for item in result["items"][:37]:
                self.assertTrue(session.tool("resolve", id=item["id"], request=item["request"], answer="ok")["committed"])
        finally:
            session.close(crash=True)
        session = MCP(self.args)
        try:
            self.assertEqual(session.tool("status")["waiting"], 63)
            for item in result["items"]:
                committed=session.tool("resolve", id=item["id"], request=item["request"], answer="ok")["committed"]
                self.assertEqual(committed, item["id"] >= "t037")
            self.assertEqual(session.tool("status")["done"], 100)
            self.assertEqual(session.tool("pending")["items"], [])
        finally:
            session.close()

    def test_junit_import(self):
        import errno
        from io import BytesIO
        from xml.parsers.expat import ExpatError

        cmd = [sys.executable, ROOT/"scripts/import_junit.py", "--home", self.home]
        data = (ROOT/"examples/junit.xml").read_bytes()
        first = sp.run(cmd+["fresh.jsonl"], input=data, capture_output=True, check=True)
        self.assertEqual(json.loads(first.stdout), {"input":"fresh.jsonl", "rows":4})
        self.assertEqual(first.stderr, b"")

        def snapshot():
            return {p.name: p.read_bytes() for p in self.inputs.iterdir()}

        saved = snapshot()
        self.assertNotIn(b"stack trace", saved["fresh.jsonl"])
        summary = self.cli("submit", "from-xml", "fresh.jsonl")["summary"]
        self.assertEqual(summary["top"], [{"signature":"Cart::stock","count":2,"duration_ms":1066}])

        def rejected(name, source, code, reason):
            result = sp.run(cmd+[name], input=source, capture_output=True)
            self.assertEqual((result.returncode, result.stdout), (code, b""), result.stderr)
            self.assertIn(reason.encode(), result.stderr)
            self.assertNotIn(b"Traceback", result.stderr)
            self.assertEqual(snapshot(), saved)

        # Keep an independent CLI invocation for each exit status. Only the
        # reviewed daily list reuses Python for additional XML rejections.
        rejected("fresh.jsonl", data, 1, f"[Errno {errno.EEXIST}]")
        rejected("../no.jsonl", data, 2, "use one plain name ending in .jsonl")
        self.assertFalse((self.home/"no.jsonl").exists())
        for source, error, reason in [
            (b"<testsuite><testcase>", ValueError, "missing or invalid testcase name"),
            (b"<!DOCTYPE a><a/>", ValueError, "DTD and custom entities are unsupported"),
            # A valid case has already been written to the temporary file.
            (b'<testsuite><testcase name="first"/>', ExpatError, "no element found"),
        ]:
            with self.subTest(reason=reason):
                if self.daily_reuse:
                    from import_junit import main
                    with self.assertRaisesRegex(error, reason):
                        main(["--home", str(self.home), "bad.jsonl"], stdin=BytesIO(source))
                    self.assertEqual(snapshot(), saved)
                else:
                    rejected("bad.jsonl", source, 1, reason)

    def test_socket_restart(self):
        # Distinguish a host that disallows binding UNIX sockets from a runtime failure.
        try:
            with socket.socket(socket.AF_UNIX) as probe:
                probe.bind(str(self.home / "probe.sock"))
        except PermissionError as exc:
            if os.environ.get("MICA_REQUIRE_SOCKET") == "1":
                raise
            self.skipTest(f"host disallows Unix socket bind: {exc}")
        sock = self.home / "mica.sock"
        for _ in range(2):
            p=subprocess.Popen([*self.args, "daemon"], stderr=subprocess.PIPE)
            try:
                with socket.socket(socket.AF_UNIX) as c:
                    c.settimeout(3)
                    for _ in range(150):
                        if p.poll() is not None:
                            self.fail(p.stderr.read().decode())
                        try:
                            c.connect(str(sock))
                            break
                        except (FileNotFoundError, ConnectionRefusedError):
                            time.sleep(.02)
                    self.assertEqual(sock.stat().st_mode & 0o777,0o600)
                    # Three held frames must leave a worker for the fourth peer.
                    c.sendall(b"{")
                    with ExitStack() as stack:
                        for _ in range(2):
                            slow = stack.enter_context(socket.socket(socket.AF_UNIX))
                            slow.settimeout(3)
                            slow.connect(str(sock))
                            slow.sendall(b"{")
                        with socket.socket(socket.AF_UNIX) as ready:
                            ready.settimeout(3)
                            ready.connect(str(sock))
                            ready.sendall(frame("ping", {}, 23))
                            with ready.makefile("rb") as f:
                                self.assertEqual(json.loads(f.readline())["id"], 23)
                        # An idle peer can still finish its original request.
                        c.sendall(frame("ping", {}, 24)[1:])
                        with c.makefile("rb") as f:
                            self.assertEqual(json.loads(f.readline())["id"], 24)
            finally:
                if p.poll() is None:
                    p.terminate()
                p.wait(timeout=4)
                p.stderr.close()


def run_daily(argv, *, child=False):
    # Each test creates its own home. Never let an empty list trigger
    # unittest discovery, including in the separate scheduling process.
    options = []
    if argv[-2:] == ["--durations", "0"]:
        argv, options = argv[:-2], argv[-2:]
    # Three independent lists plus the deadline checks use at most four
    # workers. The last list needs its own workers and runs after the join.
    parallel = 3
    groups = [[]]
    seen = set()
    for arg in argv:
        if arg == "--next":
            groups.append([])
        elif len(groups) == parallel + 1:
            groups[-1].append(arg)
        else:
            name = arg.removeprefix("Acceptance.")
            if (name == arg or not name.startswith("test_") or not name.isidentifier()
                    or not callable(getattr(Acceptance, name, None)) or arg in seen):
                raise SystemExit(f"invalid or repeated acceptance test: {arg}")
            groups[-1].append(arg)
            seen.add(arg)
    if len(groups) != (1 if child else parallel + 2) or not all(groups):
        raise SystemExit("expected explicit nonempty daily lists")

    def run(names):
        program = unittest.main(argv=[sys.argv[0], *names, *options], verbosity=2, exit=False)
        return program.result.wasSuccessful()

    Acceptance.daily_reuse = os.environ.get("MICA_TEST_SERIAL") != "1"
    if child:
        raise SystemExit(0 if run(groups[0]) else 1)
    first, *others, deadlines, serial = groups
    if deadlines != ["Scheduling.test_deadline_persistence_replay_and_conflict",
                     "Scheduling.test_expired_replies_are_not_accepted"]:
        raise SystemExit("expected only the two daily deadline checks")
    schedule = [sys.executable, ROOT / "tests/scheduling.py", *deadlines, *options]
    if not Acceptance.daily_reuse:
        results = [run(names) for names in groups[:parallel]]
        results.append(subprocess.run(schedule).returncode == 0)
    else:
        # Keep the real expiry wait. Drain in list order without interleaving
        # tracebacks. Reap all children before any test with its own workers.
        peers = [[sys.executable, __file__, "--isolated", *names, *options] for names in others]
        with ExitStack() as stack:
            children = []
            for command in [*peers, schedule]:
                out = stack.enter_context(tempfile.TemporaryFile())
                proc = stack.enter_context(subprocess.Popen(command, stdout=out, stderr=subprocess.STDOUT))
                children.append((proc, out))
            results = [run(first)]
            for proc, out in children:
                results.append(proc.wait() == 0)
                out.seek(0)
                shutil.copyfileobj(out, sys.stderr.buffer)
                sys.stderr.buffer.flush()
    # Only the final list shares a JS interpreter. It blocks on stdin
    # between requests and never reads a Mica home or starts another job.
    if Acceptance.daily_reuse and shutil.which("node"):
        with node_checks() as check:
            Acceptance.shared_node = check
            try:
                results.append(run(serial))
            finally:
                Acceptance.shared_node = None
    else:
        results.append(run(serial))
    if not all(results):
        raise SystemExit(1)


if __name__ == "__main__":
    if sys.argv[1:2] == ["--isolated"]:
        run_daily(sys.argv[2:], child=True)
    elif "--next" in sys.argv:
        run_daily(sys.argv[1:])
    else:
        unittest.main(verbosity=2)

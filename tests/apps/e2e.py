"""Exercise the installed Rust CLI, independently of the public Python oracle."""
import json
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[2]
CLI = ROOT / "target/release/mica"
APPS = ROOT / "examples/apps"
GRANT = ["--allow", "stdin"]
SMALL = """needs stdin;
fn twice(x: int) -> int { return x + x; }
fn main(n: int) -> int { return twice(n); }
"""


class Applications(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.folder = Path(directory.name)
        self.entry = self.folder / "main.mica"
        self.entry.write_text(SMALL)

    def invoke(self, action, *flags, data=b"4", grant=True):
        cmd = [CLI, "app", action, self.entry, *flags]
        if grant:
            cmd.extend(GRANT)
        return subprocess.run(cmd, input=data, capture_output=True, cwd=self.folder, timeout=8)

    def ok(self, action, *flags, **opts):
        result = self.invoke(action, *flags, **opts)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertFalse(result.stderr)
        return json.loads(result.stdout)

    def refused(self, code, phase, action, *flags, **opts):
        result = self.invoke(action, *flags, **opts)
        self.assertEqual(result.returncode, 1, result.stderr)
        self.assertFalse(result.stdout)
        err = json.loads(result.stderr)
        self.assertEqual((err["code"], err["phase"]), (code, phase), err)
        self.assertTrue(err["file"].endswith(".mica"))
        self.assertGreaterEqual(min(err["line"], err["column"]), 1)
        self.assertTrue(err["message"] and err["hint"])
        return err

    def test_check_does_not_execute(self):
        self.entry.write_text('needs stdin;\nfn main(n: int) -> int { fail "expected"; }')
        self.assertTrue(self.ok("check", data=b"not JSON")["checked"])
        self.refused("E_REJECT", "runtime", "run")
        for expr, code in [('n + "1"', "E_TYPE"), ("absent(n)", "E_NAME")]:
            self.entry.write_text(SMALL.replace("twice(n)", expr))
            err = self.refused(code, "static", "check")
            self.assertEqual(err["line"], 3)
        self.entry.write_text(SMALL)
        self.assertEqual(self.ok("run"), 8)

    def test_budgets_inclusive(self):
        self.assertEqual(self.ok("profile"), {
            "source_bytes": len(SMALL.encode()), "input_bytes": 1,
            "steps": 7, "depth": 2, "result": 8,
        })
        for flag, exact in [("--source-bytes", len(SMALL.encode())), ("--input-bytes", 1),
                            ("--depth", 2), ("--steps", 7), ("--output-bytes", 2)]:
            self.assertEqual(self.ok("run", flag, str(exact)), 8)
            phase = "static" if flag == "--source-bytes" else "runtime"
            self.refused("E_LIMIT", phase, "run", flag, str(exact - 1))
        self.entry.write_text(SMALL.replace("x + x", "twice(x)"))
        self.refused("E_LIMIT", "runtime", "run", "--depth", "3")

    def test_grants_and_old_entry(self):
        self.refused("E_CAP", "static", "check", grant=False)
        self.refused("E_CAP", "static", "run", grant=False)
        self.entry.write_text(SMALL.replace("needs stdin;", ""))
        self.refused("E_CAP", "static", "run")
        for effect in ("file", "network", "process", "model"):
            self.entry.write_text("needs " + effect + ";\n" + SMALL)
            self.refused("E_CAP", "static", "run")
            self.refused("E_CAP", "static", "run", "--allow", effect, grant=False)
            self.entry.write_text(SMALL.replace("twice(n)", effect + "(n)"))
            self.refused("E_NAME", "static", "check")
        self.entry.write_text(SMALL)
        legacy = subprocess.run([CLI, "check", self.entry], capture_output=True, cwd=self.folder)
        self.assertEqual(legacy.returncode, 1)
        self.assertIn("expected a tool call", json.loads(legacy.stderr)["error"])
        self.assertFalse((self.folder / ".mica").exists())

    def test_source_boundary_and_runtime_failures(self):
        self.entry.write_text("import absent;\n" + SMALL)
        self.refused("E_MODULE", "static", "check")
        (self.folder / "absent.mica").symlink_to(self.entry)
        self.refused("E_MODULE", "static", "check")
        self.entry.write_text(SMALL.replace("twice(n)", "recover(twice(n), 0)"))
        self.refused("E_ARITH", "runtime", "run", data=b"9223372036854775807")
        self.refused("E_LIMIT", "runtime", "run", "--depth", "1")
        self.refused("E_INPUT", "runtime", "run", data=b"true")
        self.assertEqual(self.ok("run", "--quote-wide-ints", data=b"4503599627370497"),
                         "9007199254740994")
        self.entry.write_text(SMALL + "\ntest broken { return main(1) == 3; }\n")
        self.refused("E_TEST", "runtime", "test", grant=False)

    def test_scope_and_mutation(self):
        shutil.copytree(APPS / "booking", self.folder, dirs_exist_ok=True)
        (self.folder / "other.mica").write_text(
            'fn unrelated(n: int) -> text { return "' + "UNRELATED" * 2100 + '"; }\n')
        self.entry.write_text("import other;\n" + self.entry.read_text())
        context = self.ok("context", "conflicts", grant=False)
        self.assertIn("admit", context["callers"])
        self.assertEqual(context["needs"], ["stdin"])
        self.assertIn("Op", [item["name"] for item in context["dependencies"]])
        self.assertNotIn("UNRELATED", json.dumps(context))
        self.assertFalse(context["incomplete"] or context["truncated"])
        self.assertIn("a.room", self.ok("context", "conflicts", "--expand")["source"])
        limited = self.refused("E_LIMIT", "runtime", "context", "conflicts", "--output-bytes", "16")
        self.assertTrue(limited["impact"]["truncated"])
        full = self.ok("test", grant=False)["passed"]
        self.assertIn("adjacent", context["tests"])
        self.assertTrue(set(context["tests"]) <= set(full))
        rules = self.folder / "rules.mica"
        source = rules.read_text()
        rules.write_text(source.replace("fn conflicts(", "fn conflicts(extra: int, "))
        error = self.refused("E_TYPE", "static", "impact", "conflicts")
        self.assertTrue(error["impact"]["incomplete"])
        self.assertEqual(error["impact"]["tests"], full)
        self.refused("E_TYPE", "static", "test")
        rules.write_text(source.replace("a.room == b.room", "true"))
        self.refused("E_TEST", "runtime", "test")
        rules.write_text(source)
        self.assertEqual(self.ok("test")["passed"], full)

    def test_original_inputs_and_bad_tail(self):
        self.entry = APPS / "decision/main.mica"
        for name, minimum, expected in [("files", 8192, "clear"), ("files-grown", 8192, "review"),
                                        ("files-grown", 2048, "split")]:
            raw = (ROOT / "examples" / (name + ".jsonl")).read_text()
            request = {"minimum": minimum, "jsonl": raw}
            self.assertEqual(self.ok("run", data=json.dumps(request).encode()), {"decision": expected})
        request["jsonl"] += '{"bytes":'
        self.refused("E_SCAN", "runtime", "run", data=json.dumps(request).encode())
        self.refused("E_INPUT", "runtime", "run", data=b'{"jsonl":"","minimum":0,"minimum":1}')
        self.refused("E_REJECT", "runtime", "run", data=b'{"jsonl":"","minimum":-1}')

    def test_deterministic_request_and_state(self):
        self.entry = APPS / "booking/main.mica"
        raw = b'{"ops":[{"id":"x","op":"book","room":"A","start":1,"end":2},{"id":"x","op":"get"}]}'
        first = self.invoke("run", data=raw)
        self.assertEqual(first.returncode, 0)
        self.assertEqual(json.loads(first.stdout), {"active": ["x"], "events": ["booked", "present"]})
        self.assertEqual(self.invoke("run", data=raw).stdout, first.stdout)
        self.assertEqual(self.ok("run", data=b'{"ops":[{"id":"x","op":"get"}]}'),
                         {"active": [], "events": ["missing"]})
        self.refused("E_REJECT", "runtime", "run", data=raw.replace(b'"get"', b'"unknown"'))
        self.refused("E_INPUT", "runtime", "run", data=raw.replace(b'"get"', b'false'))


if __name__ == "__main__":
    unittest.main(verbosity=2)

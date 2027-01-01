"""Exercise the installed Rust CLI, independently of the public Python oracle."""
from contextlib import closing, contextmanager, ExitStack
from hashlib import sha256
import json
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "examples/transactions"))
import host

CLI = ROOT / "target/release/mica"
APPS = ROOT / "examples/apps"
GRANT = ["--allow", "stdin"]
SMALL = """needs stdin;
fn twice(x: int) -> int { return x + x; }
fn main(n: int) -> int { return twice(n); }
"""


def declared_tests(*paths):
    """Read test headers independently from the selected example sources."""
    names = set()
    for path in paths:
        # A JSON string or a line comment can itself contain a test header.
        code = re.sub(r'//[^\n]*|"(?:\\.|[^"\\])*"', " ", path.read_bytes().decode())
        for name in re.findall(r"\btest\s+([A-Za-z_]\w*)\s*\{", code, re.ASCII):
            if name in names:
                raise AssertionError(f"duplicate test {name} in {path}")
            names.add(name)
    return names


def check_impact(case, impact, declared, required):
    # Keep the historical dependencies. A new independent test still has to run.
    case.assertFalse(impact["incomplete"] or impact["truncated"])
    case.assertCountEqual(impact["tests"], declared.intersection(impact["affected"]))
    for name in required:
        case.assertIn(name, impact["tests"])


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
        plain = self.ok("check", data=b"not JSON")
        self.assertTrue(plain["checked"])
        self.assertNotIn("input", plain)
        self.assertEqual(self.ok("check", "--expand", data=b"not JSON"),
                         dict(plain, input={"type": "int"}, output={"type": "int"}))
        self.refused("E_CAP", "static", "check", "--expand", grant=False)
        self.refused("E_NAME", "static", "run", "--expand")
        self.refused("E_REJECT", "runtime", "run")
        for expr, code in [('n + "1"', "E_TYPE"), ("absent(n)", "E_NAME")]:
            self.entry.write_text(SMALL.replace("twice(n)", expr))
            err = self.refused(code, "static", "check")
            self.assertEqual(err["line"], 3)
        self.entry.write_text(SMALL)
        self.assertEqual(self.ok("run"), 8)

    def test_rejection_selects_numeric_details(self):
        code = """needs stdin;
record Batch { amounts: [int], limit: int }
record Excess { row: int, total: int }
fn audit(input: Batch) -> int {
    let row: int = 0;
    let total: int = 0;
    for n in input.amounts {
        row = row + 1;
        total = total + n;
        if total > input.limit { fail "over limit", Excess { row: row, total: total }; }
    }
    return total;
}
fn main(input: Batch) -> int { return audit(input); }
"""
        data = b'{"amounts":[9007199254740991,2],"limit":9007199254740991}'
        self.entry.write_text(code)
        self.assertTrue(self.ok("check", data=b"")["checked"])
        self.assertIn("audit", self.ok("impact", "Excess", grant=False)["callers"])
        self.entry.write_text(code.replace("record Batch", "record Orders"))
        error = self.refused("E_NAME", "static", "impact", "Batch", grant=False)
        self.assertEqual(error.pop("impact"), dict(symbol="Batch", callers=["audit", "main"],
                                                   incomplete=True, check_all=True))
        self.assertEqual(error, self.refused("E_NAME", "static", "check"))
        self.entry.write_text(code)
        issue = self.refused("E_REJECT", "runtime", "run", data=data)
        self.assertEqual(issue["message"], "over limit")
        line = code.splitlines()[issue["line"] - 1]
        self.assertTrue(line[issue["column"] - 1:].startswith('fail "over limit"'))
        self.assertEqual(issue["details"], {"row": 2, "total": 9007199254740993})
        quoted = self.refused("E_REJECT", "runtime", "profile", "--quote-wide-ints", data=data)
        self.assertEqual(quoted["details"], {"row": 2, "total": "9007199254740993"})
        self.entry.write_text(code.replace("return audit(input);", "return recover(audit(input), -1);"))
        self.assertEqual(self.ok("run", data=data), -1)
        self.refused("E_ARITH", "runtime", "run",
                     data=b'{"amounts":[9223372036854775807,1],"limit":9223372036854775807}')

    def test_rejection_requires_explicit_integer_fields(self):
        code = """needs stdin;
record Item { n: int = 0 }
fn main(x: Item) -> int {
    if x.n < 0 { fail "negative", Item { n: x.n }; }
    return x.n;
}
"""
        for expr in ["x", "x.n", "Item {}", "[x.n]", "Item { n: true }"]:
            self.entry.write_text(code.replace("Item { n: x.n }", expr))
            self.refused("E_TYPE", "static", "check")
        for extra in ["name: text", "copy: Item", "flags: [int]", "ok: bool"]:
            self.entry.write_text(code.replace("n: int = 0", "n: int, " + extra).replace(
                "n: x.n", "n: x.n, " + extra.split(":")[0] + ": x." + extra.split(":")[0]))
            self.refused("E_TYPE", "static", "check")
        self.entry.write_text(code.replace("n: x.n", "n: x.n - 1"))
        self.refused("E_ARITH", "runtime", "run", data=b'{"n":-9223372036854775808}')
        self.entry.write_text(code.replace(", Item { n: x.n }", ""))
        self.assertNotIn("details", self.refused("E_REJECT", "runtime", "run", data=b'{"n":-1}'))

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

    def test_rebinding_one_argument_keeps_its_alias_and_the_caller(self):
        self.entry.write_text("""needs stdin;
record View { edited: [text], other: [text], ordered: [text] }
fn edit(x: [text], y: [text]) -> View {
    let ordered: [text] = sorted(x);
    x = append(x, "c");
    return View { edited: x, other: y, ordered: ordered };
}
fn both(xs: [text]) -> View { return edit(xs, xs); }
fn main(xs: [text]) -> View {
    let v: View = both(xs);
    if v.other != xs { fail "caller changed"; }
    return v;
}
""")
        data = b'["b","a"]'
        expected = {"edited": ["b", "a", "c"], "other": ["b", "a"], "ordered": ["a", "b"]}
        self.assertEqual(self.ok("run", "--steps", "26", "--depth", "3", data=data), expected)
        for limit, value in [("--steps", "25"), ("--depth", "2")]:
            self.refused("E_LIMIT", "runtime", "run", limit, value, data=data)

    def test_field_reads_preserve_value_and_step_boundaries(self):
        self.entry.write_text("""needs stdin;
record Order { amount: int, notes: [text] }
record Request { order: Order }
fn identity(x: Order) -> Order { return x; }
fn main(x: Request) -> int { return x.order.amount + identity(x.order).amount; }
""")
        data = b'{"order":{"amount":12,"notes":["a","b"]}}'
        # Both paths read the same input. Neither may take a field out of it.
        profile = self.ok("profile", data=data)
        self.assertEqual((profile["result"], profile["steps"]), (24, 11))
        self.assertEqual(self.ok("run", "--steps", "11", data=data), 24)
        for limit in ("4", "10"):
            self.refused("E_LIMIT", "runtime", "run", "--steps", limit, data=data)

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

    def test_shared_sources_match_the_staged_ticket_application(self):
        tickets = ROOT / "examples/transactions/tickets"
        entry = tickets / "checked/main.mica"
        modules = [tickets / "calendar.mica", APPS / "booking/rules.mica"]
        selected = ["--module", modules[1], "--module", modules[0]]
        data = b'{"state":[],"config":{},"contract":"","reviewing":false,' \
               b'"request":{"action":{"op":"get","id":"x"}}}'
        with host.application([entry, *modules, entry.with_name("tests.mica")]) as (staged, _):
            for mode in ("check", "context", "impact", "test", "profile", "run"):
                args = ["conflicts", "--expand"] if mode in ("context", "impact") else []
                grant = mode in ("check", "profile", "run")
                self.entry = staged
                expected = self.ok(mode, *args, data=data, grant=grant)
                self.entry = entry
                actual = self.ok(mode, *args, *selected, data=data, grant=grant)
                self.assertEqual(actual, expected, mode)
                if mode == "context":
                    self.assertEqual(actual["location"]["file"], "rules.mica")
                    self.assertIn("review_gap_after_cancellation", actual["tests"])
                if mode == "run":
                    self.assertEqual(actual["result"][0]["event"], "missing")
        self.refused("E_CAP", "static", "run", *selected, data=data, grant=False)

    def test_external_suite_adds_to_local_tests_and_impact(self):
        folder = ROOT / "examples/transactions"
        self.entry = folder / "checked/main.mica"
        modules = [APPS / "booking/rules.mica", APPS / "booking/state.mica"]
        imports = [arg for path in modules for arg in ("--module", path)]
        suite = folder / "tests.mica"
        flags = [*imports, "--suite", suite]
        local = self.ok("test", *imports, grant=False)
        files = [self.entry, self.entry.with_name("tests.mica"), *modules]
        declared = declared_tests(*files)
        self.assertCountEqual(local["passed"], declared)
        whole = self.ok("test", *flags, grant=False)
        external = declared_tests(suite)
        self.assertFalse(declared & external)
        expected = declared | external
        self.assertIn("release_and_retry", external)
        self.assertEqual(whole["suite_passed"], len(external))
        self.assertCountEqual(whole["passed"], expected)
        impact = self.ok("impact", "conflicts", *flags, grant=False)
        check_impact(self, impact, expected, ["reject_until_cancelled", "review_and_admit_at_the_boundary",
                                              "release_and_retry"])
        context = self.ok("context", "release_and_retry", *flags, grant=False)
        self.assertEqual(context["location"]["file"], "@suite.mica")
        size = self.ok("check", *imports)["source_bytes"] + suite.stat().st_size
        self.assertEqual(self.ok("check", *flags, "--source-bytes", str(size))["source_bytes"], size)
        self.refused("E_LIMIT", "static", "check", *flags, "--source-bytes", str(size - 1))
        self.ok("test", *flags, "--steps", str(whole["steps"]), grant=False)
        self.refused("E_LIMIT", "runtime", "test", *flags, "--steps", str(whole["steps"] - 1), grant=False)

    def test_failed_condition_follows_the_decisive_expression(self):
        program = SMALL + """fn stop() -> bool { fail "unexpected"; }
fn qualifies(n: int) -> bool {
    return n > 0
        && n == 1
        && stop();
}
"""
        self.entry.write_text(program)
        suite = self.folder / "review.mica"
        flags = ["--suite", suite]
        suite.write_text("import main;\ntest decision { return qualifies(2) && stop(); }")
        issue = self.refused("E_TEST", "runtime", "test", *flags, grant=False)
        self.assertEqual((issue["file"], issue["line"]), ("@suite.mica", 2))
        line = program.splitlines().index("        && n == 1") + 1
        self.assertEqual(issue.get("condition"), dict(file="main.mica", line=line, column=14))

        for expr, token in [("qualifies(2) || false", "||"), ("!true", "!"),
                            ("qualifies(2) == true", "=="), ('ascii("é")', "ascii"),
                            ("recover(stop(), false)", "false")]:
            with self.subTest(expr=expr):
                body = "    return " + expr + ";"
                suite.write_text("import main;\ntest decision {\n" + body + "\n}")
                issue = self.refused("E_TEST", "runtime", "test", *flags, grant=False)
                self.assertEqual(issue["condition"], dict(file="@suite.mica", line=3,
                                                          column=body.index(token) + 1))
        suite.write_text("import main;\ntest decision { return qualifies(1); }")
        for code, limits in [("E_REJECT", []), ("E_LIMIT", ["--steps", "1"])]:
            issue = self.refused(code, "runtime", "test", *flags, *limits, grant=False)
            self.assertNotIn("condition", issue)
            self.assertNotIn("difference_path", issue)

        self.entry.write_text(program + """record Grant { job: text, units: int }
record Book { active: [Grant] }
fn same() -> bool {
    let a: Grant = Grant { job: "private-name", units: 3 };
    let b: Grant = Grant { job: "private-name", units: 4 };
    return Book { active: [a, b] } == Book { active: [a, a] };
}
""")
        for expr, path in [
            ("true && same() && stop()", ["active", 1, "units"]),
            ("recover(stop(), same())", ["active", 1, "units"]),
            ("[1, 2] == [1]", [1]),
            ("[1] == [3, 2]", [0]),
            ("same() || false", None),
            ("same() == true", None),
            ("[1] != [1]", None),
            ("saved", None),
        ]:
            with self.subTest(expr=expr):
                suite.write_text("import main; test decision { let saved: bool = same(); return " + expr + "; }")
                issue = self.refused("E_TEST", "runtime", "test", *flags, grant=False)
                self.assertNotIn("private-name", json.dumps(issue))
                if path is None:
                    self.assertNotIn("difference_path", issue)
                else:
                    self.assertEqual(issue.get("difference_path"), path)

    def test_external_suite_must_contribute_its_own_tests(self):
        self.entry.write_text(SMALL + "\ntest smoke { return true; }\n")
        suite = self.folder / "review.mica"
        flags = ["--suite", suite]
        suite.write_text("import main;\n// Helpers alone cannot certify the candidate.\n")
        for mode in ("check", "test"):
            issue = self.refused("E_TEST", "static", mode, *flags)
            self.assertEqual(issue["file"], "@suite.mica")
        suite.write_text("import main;\ntest independent { return main(2) == 5; }\n")
        self.ok("check", *flags)
        issue = self.refused("E_TEST", "runtime", "test", *flags, grant=False)
        self.assertEqual((issue["file"], issue["line"]), ("@suite.mica", 2))
        suite.write_text("test independent { return true; }\n")
        self.entry.with_name("tests.mica").write_text("test broken { return false; }\n")
        self.assertEqual(self.refused("E_TEST", "runtime", "test", *flags)["file"], "tests.mica")
        self.entry.with_name("tests.mica").unlink()
        suite.write_text("test smoke { return true; }\n")
        self.refused("E_NAME", "static", "test", *flags)

    def test_external_suite_is_not_a_runtime_import(self):
        folder = self.folder / "shared"
        folder.mkdir()
        suite = folder / "review.mica"
        flags = ["--suite", suite]
        suite.write_text("import rule;\ntest independent { return rule(1) == 1; }\n")
        rule = self.folder / "rule.mica"
        rule.write_text("fn rule(n: int) -> int { return n; }\n")
        (folder / "rule.mica").write_text("fn rule(n: int) -> int { return 0; }\n")
        self.refused("E_MODULE", "static", "test", *flags)
        self.assertEqual(self.ok("test", *flags, "--module", rule, grant=False)["passed"], ["independent"])
        for mode in ("run", "profile"):
            self.refused("E_MODULE", "static", mode, *flags)
        self.assertEqual(self.ok("run"), 8)
        suite.write_text("needs network;\ntest independent { return true; }\n")
        self.refused("E_CAP", "static", "test", *flags)
        link = self.folder / "other.mica"
        link.symlink_to(suite)
        self.refused("E_MODULE", "static", "test", "--suite", link)

    def test_explicit_imports_cannot_pick_up_an_unselected_rule(self):
        shared = self.folder / "shared"
        shared.mkdir()
        self.entry.write_text("needs stdin;\nimport bill;\nfn main(n: int) -> int { return price(n); }\n")
        bill = shared / "bill.mica"
        bill.write_text("\n  import rate;\nfn price(n: int) -> int { return rate(n); }\n")
        rate = self.folder / "rate.mica"
        rate.write_text("fn rate(n: int) -> int { return n; }\n")
        chosen = shared / "rate.mica"
        chosen.write_text("fn rate(n: int) -> int { return n + n; }\n")
        missing = self.refused("E_MODULE", "static", "check")
        self.assertEqual((missing["file"], missing["line"]), ("main.mica", 2))
        self.assertIn("bill.mica", missing["message"])
        self.assertIn("--module", missing["hint"])
        absent = self.refused("E_MODULE", "static", "impact", "price", "--module", bill, grant=False)
        self.assertEqual((absent["file"], absent["line"], absent["column"]), ("bill.mica", 2, 3))
        self.assertIn("rate.mica", absent["message"])
        self.assertTrue(absent["impact"]["check_all"])
        exact = ["--module", bill, "--module", chosen]
        self.assertEqual(self.ok("run", *exact), 8)
        self.assertEqual(self.ok("run", "--module", rate, "--module", bill), 4)
        (self.folder / "unused.mica").write_text("fn unused() -> int { return 0; }\n")
        for extra in (rate, chosen, self.entry, self.folder / "tests.mica", self.folder / "unused.mica"):
            self.refused("E_MODULE", "static", "check", *exact, "--module", extra)
        self.entry.write_text(self.entry.read_text().replace("price(n)", "rate(n)"))
        issue = self.refused("E_MODULE", "static", "check", *exact)
        self.assertIn("import rate;", issue["message"])
        self.entry.write_text("import rate;\n" + self.entry.read_text())
        self.assertEqual(self.ok("run", *exact), 8)

    def test_shared_sources_keep_file_and_byte_limits(self):
        shared = self.folder / "shared"
        shared.mkdir()
        rule = shared / "rule.mica"
        self.entry.write_text("needs stdin;\nimport rule;\nfn main(n: int) -> int { return twice(n); }\n")
        flags = ["--module", rule]
        self.assertIn("rule.mica", self.refused("E_MODULE", "static", "check", *flags)["message"])
        rule.write_bytes(b"\xff")
        self.assertIn("UTF-8", self.refused("E_MODULE", "static", "check", *flags)["message"])
        rule.write_text("fn twice(n: int) -> int { return n + n; }\n")
        size = self.entry.stat().st_size + rule.stat().st_size
        self.assertEqual(self.ok("check", *flags, "--source-bytes", str(size))["source_bytes"], size)
        self.refused("E_LIMIT", "static", "check", *flags, "--source-bytes", str(size - 1))
        link = self.folder / "rule.mica"
        link.symlink_to(rule)
        self.refused("E_MODULE", "static", "check", "--module", link)
        self.entry.with_name("tests.mica").write_text("test bad { return false; }\n")
        self.refused("E_TEST", "runtime", "test", *flags, grant=False)
        self.assertEqual(self.ok("run", *flags, "--source-bytes", str(size)), 8)
        # A dependency cannot make a sibling test file an implicit source for a run.
        rule.write_text("import tests;\nfn twice(n: int) -> int { return old(n); }\n")
        self.entry.with_name("tests.mica").write_text("fn old(n: int) -> int { return n; }\n")
        for mode in ("check", "profile", "run"):
            failure = self.refused("E_MODULE", "static", mode, *flags)
            self.assertIn("tests.mica", failure["message"])
            self.assertEqual(failure["file"], "rule.mica")

        # The existing module budget includes the entry and any discovered tests.
        flags = []
        imports = []
        for i in range(31):
            path = shared / f"part{i}.mica"
            path.write_text(f"fn value{i}() -> int {{ return {i}; }}\n")
            flags.extend(["--module", path])
            imports.append(f"import part{i};\n")
        self.entry.write_text("".join(imports) + SMALL)
        self.assertEqual(self.ok("run", *flags), 8)
        self.refused("E_LIMIT", "static", "check", *flags)
        self.entry.write_text("".join(imports[:-1]) + SMALL)
        self.assertEqual(len(self.ok("check", *flags[:-2])["modules"]), 32)

    def check_definition_boundaries(self):
        record = 'record Label { name: text = "页 // }" }'
        signature = "fn main(x: Label) -> text"
        function = signature + " // inside\n{ return x.name; }"
        source = f"needs stdin;\n{record}\n{function}\n"
        self.entry.write_text(source)
        limit = len(self.invoke("context", "Label", grant=False).stdout)
        annotated = source.replace(record, record + " // about main") + "// end of file"
        self.entry.write_text(annotated)
        label = self.ok("context", "Label", "--output-bytes", str(limit), grant=False)
        self.assertEqual(label["signature"], record)
        limited = self.refused("E_LIMIT", "runtime", "context", "Label", "--output-bytes", str(limit - 1))
        self.assertTrue(limited["impact"]["truncated"])
        main = self.ok("impact", "main", "--expand", grant=False)
        self.assertEqual(main["dependencies"][0]["signature"], record)
        self.assertEqual(main["signature"], signature)
        self.assertEqual(main["source"], function)
        self.assertEqual(self.ok("check")["entry"], signature)

    def test_scope_and_mutation(self):
        self.check_definition_boundaries()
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
        # Renaming the definition alone leaves calls in both code and tests.
        rules.write_text(source.replace("fn conflicts(", "fn overlaps("))
        problem = self.refused("E_NAME", "static", "check")
        line = (self.folder / problem["file"]).read_text().splitlines()[problem["line"] - 1]
        self.assertTrue(line[problem["column"] - 1:].startswith("conflicts("))
        for mode in ("context", "impact"):
            error = self.refused("E_NAME", "static", mode, "conflicts", "--expand", grant=False)
            report = error.pop("impact")
            self.assertEqual(error, problem)
            self.assertEqual(report, dict(symbol="conflicts", callers=["adjacent", "admit"],
                                          incomplete=True, check_all=True))
        absent = self.refused("E_NAME", "static", "impact", "unrelated_typo", grant=False)
        self.assertEqual(absent["impact"], dict(incomplete=True, check_all=True))
        self.assertIn("unrelated_typo", absent["message"])
        rules.write_text(source.replace("fn conflicts(", "fn conflicts(extra: int, "))
        error = self.refused("E_TYPE", "static", "impact", "conflicts")
        self.assertTrue(error["impact"]["incomplete"])
        self.assertEqual(error["impact"]["tests"], full)
        self.refused("E_TYPE", "static", "test")
        rules.write_text(source.replace("a.room == b.room", "true"))
        self.refused("E_TEST", "runtime", "test")
        rules.write_text(source)
        self.assertEqual(self.ok("test")["passed"], full)

    def test_input_path_uses_the_declared_field(self):
        self.entry = APPS / "decision/main.mica"
        for field in ("minimum", "review_limit"):
            data = host.encode(dict({"minimum": 1, "jsonl": "", "review_limit": 1}, **{field: False}))
            error = self.refused("E_INPUT", "runtime", "run", data=data)
            self.assertEqual(error["input_path"], [field])
        missing = self.refused("E_INPUT", "runtime", "run", data=b'{"jsonl":""}')
        self.assertEqual(missing["input_path"], ["minimum"])
        rejected = self.refused("E_REJECT", "runtime", "run", data=b'{"minimum":-1,"jsonl":""}')
        self.assertNotIn("input_path", rejected)

    def test_input_path_locates_the_operation(self):
        self.entry = APPS / "booking/main.mica"
        for i in (0, 1):
            for field in ("start", "end"):
                ops = [{"id": name, "op": "get"} for name in ("a", "b")]
                ops[i][field] = False
                err = self.refused("E_INPUT", "runtime", "profile", "--quote-wide-ints",
                                   data=host.encode({"ops": ops}))
                self.assertEqual(err["file"], "rules.mica")
                self.assertEqual(err["input_path"], ["ops", i, field])
        missing = self.refused("E_INPUT", "runtime", "run", data=b'{"ops":[{"op":"get"}]}')
        self.assertEqual(missing["input_path"], ["ops", 0, "id"])

    def test_input_path_stops_at_the_known_container(self):
        self.entry = APPS / "booking/main.mica"
        for data, path in [(b'{"ops":[{"op":"get","id":"x","unknown":2}]}', ["ops", 0]),
                           (b'{"ops":[{"op":"get","op":"book"}]}', ["ops", 0]),
                           (b'{"ops":[null]}', ["ops", 0]), (b'{"ops":{}}', ["ops"]),
                           (b'{"ops":[', []), (b'\xff', [])]:
            error = self.refused("E_INPUT", "runtime", "run", data=data)
            self.assertEqual(error["input_path"], path)
        limited = self.refused("E_LIMIT", "runtime", "run", "--input-bytes", "1", data=b"{}")
        self.assertNotIn("input_path", limited)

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

    def test_matched_checks_the_complete_record_before_running(self):
        def program(fields, query):
            return f"""needs stdin;
record Bindings {{ {fields} }}
record Input {{ rows: text, params: Bindings }}
fn main(i: Input) -> int {{
    if i.rows == "" {{ return 0; }}
    return matched(i.rows, {json.dumps(query)}, i.params);
}}
"""

        query = 'jsonl.at_least(.amount,$minimum:int)\njsonl.count_value(.account,$id)'
        for fields, script, reason in [
            ("id: text", query, "$minimum"),
            ("id: text, minimum: int, extra: int", query, "$extra"),
            ("id: int, minimum: int", query, "$id"),
            ("id: text, minimum: text", query, "$minimum"),
            ("", "jsonl.select(.amount: int)", "report"),
            ("prior: text", "jsonl.sum_by(.name,.amount,1)\njsonl.above(.sum,per_group($prior: report))",
             "$prior"),
        ]:
            self.entry.write_text(program(fields, script))
            issue = self.refused("E_SCAN", "static", "check")
            self.assertEqual(issue["line"], 6)
            self.assertIn(reason, issue["message"])
            self.assertEqual(self.refused("E_SCAN", "static", "run", data=b"")["message"], issue["message"])
        self.entry.write_text(program("id: text, minimum: int", query))
        self.ok("check")
        self.entry.write_text(program("id: text, minimum: int", query + "\nawait llm.analyze()"))
        self.refused("E_SCAN", "static", "check")

    def test_matched_binds_exact_text_and_integer_values(self):
        self.entry.write_text(r'''needs stdin;
record Criteria { minimum: int, account: text }
record Input { rows: text, params: Criteria }
fn main(i: Input) -> int {
    return matched(i.rows,
        "jsonl.at_least(.amount,$minimum:int)\njsonl.count_value(.account,$account:text)", i.params);
}
''')
        accounts = ["007", "7", ' x=é "a" ', "$minimum:int", "é", "e\u0301"]
        limit = 2**53 + 1
        rows = [{"account": name, "amount": limit} for name in accounts]
        rows += [{"account": "007", "amount": limit - 1}, {"account": "7", "amount": limit + 1}]
        data = {"rows": "".join(json.dumps(r) + "\n" for r in rows)}
        for account in accounts + ["missing"]:
            data["params"] = {"minimum": limit, "account": account}
            expected = sum(r["amount"] >= limit and r["account"] == account for r in rows)
            self.assertEqual(self.ok("run", data=json.dumps(data).encode()), expected)
        data["params"]["account"] = 7
        self.assertEqual(self.refused("E_INPUT", "runtime", "run", data=json.dumps(data).encode())["input_path"],
                         ["params", "account"])

    def test_matched_rebinds_the_same_query_for_each_call(self):
        self.entry.write_text(r'''needs stdin;
record Key { name: text }
record Batch { rows: text, names: [text] }
fn main(batch: Batch) -> [int] {
    let results: [int] = [];
    for name in batch.names {
        let n: int = matched(batch.rows, "jsonl.count_value(.name,$name)", Key { name: name });
        results = append(results, n);
    }
    return results;
}
''')
        data = {"rows": '{"name":"a"}\n{"name":"b"}\n{"name":"a"}\n', "names": ["a", "c", "b", "a"]}
        self.assertEqual(self.ok("run", data=json.dumps(data).encode()), [2, 0, 1, 2])
        data["rows"] += "{"
        self.refused("E_SCAN", "runtime", "run", data=json.dumps(data).encode())

    def test_matched_counts_groups_before_the_cutoff(self):
        program = r"""needs stdin;
record Params { minimum: int }
fn main(rows: text) -> int {
    return matched(rows, "jsonl.count_by(.service,1)\njsonl.at_least(.count,$minimum)",
                   Params { minimum: 2 }, "groups");
}
"""
        for selector in [', "groups"', '']:
            self.entry.write_text(program.replace(', "groups"', selector))
            self.ok("check")
            self.refused("E_SCAN", "runtime", "run", data=b'""')
            for keys, groups in [("ab", 0), ("aa", 1), ("aabb", 2)]:
                rows = "".join(json.dumps({"service": k}) + "\n" for k in keys)
                got = self.ok("run", data=json.dumps(rows).encode())
                self.assertEqual(got, groups if selector else len(keys))
        self.entry.write_text(program.replace(".service,1", ".service,reject_split_ties(1)"))
        self.refused("E_SCAN", "runtime", "run", data=json.dumps(rows).encode())

    def test_matched_checks_net_totals_before_returning_groups(self):
        self.entry.write_text(r"""needs stdin;
record Params { currency: text }
fn main(rows: text) -> int {
    return matched(rows,
        "jsonl.equals(.currency,$currency)\njsonl.sum_by(.account,.amount,1)\njsonl.at_least(.sum,1)",
        Params { currency: "EUR" }, "groups");
}
""")
        self.ok("check")
        rows = '{"account":"007","amount":25,"currency":"EUR"}\n'
        rows += '{"account":"7","amount":25,"currency":"USD"}\n'
        self.assertEqual(self.ok("run", data=json.dumps(rows).encode()), 1)
        rows += '{"account":"007","amount":-25,"currency":"EUR"}\n'
        self.assertEqual(self.ok("run", data=json.dumps(rows).encode()), 0)
        self.refused("E_SCAN", "runtime", "run", data=json.dumps(rows + "{").encode())

    def test_matched_groups_requires_a_literal_and_exact_fields(self):
        program = r"""needs stdin;
record Params { minimum: int }
fn main(rows: text) -> int {
    if rows == "" { return 0; }
    return matched(rows, "jsonl.count_by(.service,1)\njsonl.at_least(.count,$minimum)",
                   Params { minimum: 2 }, "groups");
}
"""
        for mode in ['"top"', "rows", "1"]:
            self.entry.write_text(program.replace('"groups"', mode))
            issue = self.refused("E_TYPE", "static", "check")
            self.assertIn("groups", issue["message"])
            self.assertEqual(issue["line"], 6)
        self.entry.write_text(program.replace("$minimum", "$min"))
        self.refused("E_SCAN", "static", "check")
        self.entry.write_text(program.replace(', "groups"', ', "groups", "groups"'))
        self.refused("E_TYPE", "static", "check")

    def test_reuse_field_checks_the_encoded_answer(self):
        self.entry.write_text("""needs stdin;
record Page { cursor: int }
fn main(p: Page) -> Page { return p; }
""")
        opts = ("--reuse-field", "cursor")
        self.ok("check", *opts)
        self.refused("E_TYPE", "static", "check", "--reuse-field", "missing")
        self.refused("E_CAP", "static", "run", *opts, grant=False)
        self.refused("E_NAME", "static", "test", *opts)
        page = {"type": "Page", "required": {"cursor": "int"}, "defaulted": {}}
        info = self.ok("check", "--expand", *opts)
        self.assertEqual((info["input"], info["output"]), (page, page))
        self.refused("E_LIMIT", "runtime", "check", "--expand", *opts,
                     "--output-bytes", str(len(self.invoke("check", *opts).stdout)))
        raw = b'{"cursor":9007199254740993}'
        self.assertEqual(self.ok("run", *opts, data=raw), {"cursor": 2**53 + 1})
        self.assertEqual(self.ok("run", "--quote-wide-ints", data=raw), {"cursor": "9007199254740993"})
        self.assertEqual(self.ok("run", *opts, "--quote-wide-ints", data=b'{"cursor":0}'), {"cursor": 0})
        for mode in ("run", "profile"):
            issue = self.refused("E_OUTPUT", "runtime", mode, *opts, "--quote-wide-ints", data=raw)
            self.assertEqual(issue["output_path"], ["cursor"])
            self.assertNotIn("input_path", issue)
            self.assertNotIn("9007199254740993", issue["message"])
        issue = self.refused("E_INPUT", "runtime", "run", *opts, data=b'{"cursor":"wrong"}')
        self.assertEqual(issue["input_path"], ["cursor"])
        self.assertNotIn("output_path", issue)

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


class StoreCase(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.folder = Path(directory.name)
        self.store = self.folder / "book.sqlite"
        self.sources = [ROOT / "examples/transactions/main.mica",
                        APPS / "booking/rules.mica", APPS / "booking/state.mica"]
        self.first, self.second = [row["input"]["ops"][0] for row in json.loads(
            (ROOT / "docs/apps/results/independent.json").read_bytes())]

    def check_policy_tests(self, sources, symbol, required):
        files = [*sources, sources[0].with_name("tests.mica")]
        with self.subTest(entry=sources[0], symbol=symbol), host.application(files) as (entry, _):
            passed = host.invoke(entry, "test")["passed"]
            expected = declared_tests(*files)
            self.assertCountEqual(passed, expected)
            report = subprocess.check_output([CLI, "app", "impact", entry, symbol])
            check_impact(self, json.loads(report), expected, required)

    def prepare_store(self):
        # Build each empty fixture through the same host and real Mica check.
        # Keep explicit CLI checks and process restarts in the test bodies.
        with host.application(self.sources) as app:
            host.initialize(self.store, app, b"{}")

    def call(self, *args, data=b"", error=False, program=host.__file__, full_error=False):
        sources = [] if args[0] in ("store-id", "receipt", "change-receipt") else self.sources
        cmd = [sys.executable, program, args[0], self.store, *args[1:], *sources]
        p = subprocess.run(cmd, input=data, capture_output=True, cwd=self.folder, timeout=10)
        if error or full_error:
            self.assertEqual((p.returncode, p.stdout), (1, b""))
            problem = json.loads(p.stderr)
            self.assertEqual(problem["code"], "E_TRANSACTION")
            return problem if full_error else problem["message"]
        self.assertEqual((p.returncode, p.stderr), (0, b""))
        return p.stdout

    def request(self, key, op, event, revision):
        result = self.call("submit", key, data=host.encode(op))
        self.assertEqual(json.loads(result), {"revision": revision, "result": event})
        return result

    def saved(self):
        with closing(host.connect(self.store)) as db:
            state = db.execute("SELECT revision,state FROM snapshot").fetchone()
            rows = db.execute("SELECT id,request,response FROM receipts ORDER BY id").fetchall()
            return state[0], json.loads(state[1]), rows


class DeploymentChecks(StoreCase):
    def command(self, *args, data=b"", error=None):
        p = subprocess.run([sys.executable, host.__file__, *args], input=data,
                           capture_output=True, cwd=self.folder, timeout=10)
        if error:
            self.assertEqual((p.returncode, p.stdout), (1, b""), p.stderr)
            problem = json.loads(p.stderr)
            self.assertEqual(problem["code"], error)
            return problem
        self.assertEqual((p.returncode, p.stderr), (0, b""), p.stderr)
        return p.stdout

    def test_transaction_reports_the_failing_input_without_spending_the_id(self):
        folder = ROOT / "examples/transactions/tickets"
        self.sources = [folder / "checked/main.mica", folder / "calendar.mica", self.sources[1]]
        self.call("init", "--context")
        invalid = host.encode({"action": dict(self.first, start=False)})
        problem = self.call("submit", "a", "--context", data=invalid, full_error=True)
        self.assertEqual(problem["input_path"], ["request", "action", "start"])
        self.assertEqual(problem["input_path"], json.loads(problem["message"])["input_path"])
        self.assertEqual(self.saved(), (0, [], []))
        raw = host.encode({"action": self.first})
        saved = self.call("submit", "a", "--context", data=raw)
        self.assertEqual(json.loads(saved)["result"]["event"], "booked")
        reused = self.call("submit", "a", "--context", data=invalid, full_error=True)
        self.assertNotIn("input_path", reused)
        self.assertEqual(self.call("submit", "a", "--context", data=raw), saved)

    def test_review_input_path_keeps_the_snapshot(self):
        self.sources[0] = ROOT / "examples/transactions/checked/main.mica"
        check = '{"op":"verify","id":"all"}'
        self.call("init", "--check", check)
        self.request("first", self.first, "booked", 1)
        before = self.store.read_bytes()
        args = ("upgrade", "--check", check, "--set-config", "gap", "false")
        problem = self.call(*args, full_error=True)
        self.assertEqual(problem["input_path"], ["config", "gap"])
        with host.application(self.sources) as app, closing(host.connect(self.store, readonly=True)) as db:
            state = host.snapshot(db)[3]
            with self.assertRaises(host.ReviewError) as caught:
                host.change(db, app, None, check=check.encode(), set_config=("gap", b"false"))
        self.assertEqual(caught.exception.input_path, problem["input_path"])
        self.assertEqual(problem["review"], {"revision": 1, "state": sha256(state).hexdigest()})
        self.assertEqual(caught.exception.review, problem["review"])
        self.assertEqual(str(caught.exception), problem["message"])
        self.assertEqual(self.store.read_bytes(), before)

    def test_only_runtime_input_errors_supply_paths(self):
        issue = {"code": "E_INPUT", "phase": "runtime", "input_path": []}
        self.assertEqual(host.ApplicationError(json.dumps(issue)).input_path, [])
        for message in ("invalid configuration", "{}", json.dumps(dict(issue, phase="static")),
                        json.dumps(dict(issue, input_path=["state", True])),
                        json.dumps(dict(issue, code="E_REJECT"))):
            self.assertIsNone(host.ApplicationError(message).input_path)
        ordinary = ValueError(json.dumps(issue))
        self.assertIsNone(host.ReviewError(ordinary, 1, b"[]").input_path)

    def test_initial_policy_and_check_must_each_be_unique(self):
        self.sources[0] = ROOT / "examples/transactions/checked/main.mica"
        check = '{"op":"verify","id":"all"}'
        for repeated in [("--config", '{"gap":15}'), ("--check", check)]:
            message = self.call("init", *repeated, "--config", '{"gap":5}', "--check", check, error=True)
            self.assertIn(repeated[0], message)
            self.assertFalse(self.store.exists())
        # Empty input is not the same as the default configuration.
        self.call("init", "--config", "", error=True)
        self.assertFalse(self.store.exists())
        self.call("init", "--config", '{"gap":5}', "--check", check)

    def test_initial_review_before_creating_a_store(self):
        self.assertIn(b"deployment", self.command("--help"))
        usage = self.command("init", "-h")
        for flag in (b"--deployment", b"--check", b"--config"):
            self.assertIn(flag, usage)
        self.assertFalse(self.store.exists())
        self.sources[0] = ROOT / "examples/transactions/checked/main.mica"
        probe = '{"op":"verify","id":"all"}'
        pin = json.loads(self.command("check", *self.sources))["deployment"]
        init = ["init", "--deployment", pin, "--check", probe]
        for config, reason in [('{"gap":-1}', "E_REJECT"), ('{"gap":"5"}', "E_INPUT")]:
            issue = self.call(*init, "--config", config, full_error=True)
            self.assertIn(reason, issue["message"])
            if reason == "E_INPUT":
                self.assertEqual(issue["input_path"], ["config", "gap"])
            else:
                self.assertNotIn("input_path", issue)
            self.assertFalse(self.store.exists())
        self.assertIn("compatible", self.call("init", "--check", json.dumps(self.first), error=True))
        self.assertFalse(self.store.exists())
        self.call(*init, "--config", '{"gap":5}')
        self.assertEqual(self.saved(), (0, [], []))
        self.request("first", self.first, "booked", 1)
        self.request("close", dict(self.second, start=19, end=30), "conflict", 1)
        self.request("exact", dict(self.second, start=20, end=30), "booked", 2)

    def test_initial_review_uses_pinned_inputs(self):
        folder = ROOT / "examples/transactions/tickets"
        paths = [folder / "checked/main.mica", folder / "calendar.mica", self.sources[1]]
        config = bytearray(b'{"gap":5}')
        check = bytearray(b'{"action":{"op":"verify","id":"all"}}')
        original = host.invoke

        def reuse(*args, **options):
            config[:] = b'{"gap":-1}'
            check[:] = b'{}'
            return original(*args, **options)

        with host.application(paths, context=True) as app, patch.object(host, "invoke", reuse):
            host.initialize(self.store, app, config, check=check)
        self.assertEqual(self.saved(), (0, [], []))
        with closing(host.connect(self.store)) as db:
            self.assertEqual(db.execute("SELECT config FROM snapshot").fetchone()[0], b'{"gap":5}')

    def test_initial_review_cannot_seed_state(self):
        main = self.folder / "main.mica"
        main.write_text("""needs stdin;
record Request { state: [int], config: int, request: bool }
record Answer { state: [int], result: text }
fn main(input: Request) -> Answer {
    return Answer { state: [input.config], result: "compatible" };
}
""")
        target = self.folder / "new.sqlite"
        with host.application([main]) as app:
            with self.assertRaisesRegex(ValueError, "empty state"):
                host.initialize(target, app, b"7", check=b"true")
        self.assertFalse(target.exists())

        # No probe is needed to reject a shape the host can never exchange.
        source = main.read_text()
        for old, new, field in [
            ("request: bool", "action: bool", "request"),
            ("request: bool", "request: bool, user: text", "user"),
            ("state: [int], config", "state: int, config", "state"),
            ("result: text", 'result: text, tag: text = ""', "tag"),
        ]:
            main.write_text(source.replace(old, new))
            with host.application([main]) as app:
                with self.assertRaisesRegex(ValueError, field + ".*without --context"):
                    host.initialize(target, app, b"7")
            self.assertFalse(target.exists())

    def test_reviewed_initialization(self):
        rule = self.folder / "rules.mica"
        original = self.sources[1].read_bytes()
        rule.write_bytes(original)
        self.sources[1] = rule
        review = json.loads(self.command("check", *self.sources))
        files = {path.name: sha256(path.read_bytes()).hexdigest() for path in self.sources}
        binary = sha256(CLI.read_bytes()).hexdigest()
        identity = host.encode(["v1", binary, sorted(files.items())])
        pin = sha256(identity).hexdigest()
        self.assertEqual(review["deployment"], pin)
        self.assertEqual(review["sources"], files)
        self.assertEqual(review["executable"], binary)
        self.assertFalse(review["context"])
        self.assertFalse(self.store.exists())

        rule.write_bytes(original.replace(b"a.room == b.room", b"a.room != b.room"))
        changed = json.loads(self.command("check", *self.sources))
        self.assertEqual(review["check"], changed["check"])
        self.assertNotEqual(changed["deployment"], pin)
        self.assertIn("deployment", self.call("init", "--deployment", pin, error=True))
        self.assertFalse(self.store.exists())
        rule.write_bytes(original)
        self.assertIn("deployment", self.call("init", "--context", "--deployment", pin, error=True))
        self.assertFalse(self.store.exists())
        self.call("init", "--deployment", pin)
        with closing(host.connect(self.store)) as db:
            self.assertEqual(db.execute("SELECT deployment FROM snapshot").fetchone()[0], identity)
        self.request("first", self.first, "booked", 1)
        self.request("second", self.second, "conflict", 1)
        revision, active, receipts = self.saved()
        self.assertEqual((revision, active, len(receipts)), (1, [self.first], 2))

    def test_checked_run_binds_imports_before_input(self):
        main = self.folder / "main.mica"
        main.write_text("needs stdin; import fee; fn main(n: int) -> int { return price(n); }")
        module = self.folder / "fee.mica"
        code = "fn price(n: int) -> int { return n + n; }"
        module.write_text(code)
        reviewed = json.loads(self.command("check", main, module))
        pin = reviewed["deployment"]
        run = ["run", "--deployment", pin, module, main]
        self.assertEqual(self.command(*run, data=b"4"), b"8\n")
        self.assertEqual(self.command(*run, "--quote-wide-ints", data=b"4503599627370497"),
                         b'"9007199254740994"\n')
        self.command(*run, data=b"invalid", error="E_INPUT")
        module.write_text(code.replace("+", "-"))
        current = json.loads(self.command("check", module, main))
        self.assertEqual(reviewed["check"], current["check"])
        self.assertNotEqual(pin, current["deployment"])
        for data in (b"4", b"invalid"):
            err = self.command(*run, data=data, error="E_TRANSACTION")
            self.assertIn("deployment", err["message"])
        self.command(*run, "--deployment", current["deployment"], data=b"4", error="E_TRANSACTION")
        self.assertFalse(self.store.exists())

    def test_same_size_entry_edit_and_context_selection(self):
        main = self.folder / "main.mica"
        code = (APPS / "decision/main.mica").read_text()
        main.write_text(code)
        review = json.loads(self.command("check", main))
        cmd = ["run", main, "--deployment", review["deployment"]]
        request = host.encode({"minimum": 4, "jsonl": '{"extension":"js","bytes":4}\n'})
        self.assertEqual(json.loads(self.command(*cmd, data=request)), {"decision": "review"})
        main.write_text(code.replace("hits <= limit", "hits <  limit"))
        changed = json.loads(self.command("check", main))
        self.assertEqual(review["check"], changed["check"])
        self.command(*cmd, data=request, error="E_TRANSACTION")

        self.sources = [ROOT / "examples/transactions/checked/main.mica", *self.sources[1:]]
        context = json.loads(self.command("check", "--context", *self.sources))
        self.assertTrue(context["context"])
        self.command("run", *self.sources, "--deployment", context["deployment"], error="E_TRANSACTION")
        self.assertIn("--context", self.call("init", "--context", "--deployment",
                                             context["deployment"], error=True))
        self.assertFalse(self.store.exists())

        folder = ROOT / "examples/transactions/tickets"
        self.sources = [folder / "checked/main.mica", folder / "calendar.mica", self.sources[1]]
        self.assertIn("--context", self.call("init", error=True))
        self.assertFalse(self.store.exists())
        context = json.loads(self.command("check", "--context", *self.sources))
        self.call("init", "--context", "--deployment", context["deployment"])
        self.assertEqual(self.saved(), (0, [], []))


class Transactions(StoreCase):
    def test_delayed_cancel_cannot_remove_a_reused_id_with_a_revision_guard(self):
        self.call("init")
        cancel = host.encode({"op": "cancel", "id": "first"})
        self.request("book", self.first, "booked", 1)
        self.request("other", json.loads(cancel), "cancelled", 2)
        replacement = dict(self.first, room="B", start=90, end=105)
        self.request("again", replacement, "booked", 3)
        before = self.store.read_bytes()
        stale = ("submit", "cancel", "--if-revision", "1")
        self.assertIn("revision", self.call(*stale, data=cancel, error=True))
        # Adding a second condition must never authorize the replacement.
        for first, second in [(1, 3), (3, 1), (3, 3)]:
            error = self.call("submit", "cancel", "--if-revision", str(first),
                              "--if-revision", str(second), data=cancel, error=True)
            self.assertIn("one revision condition", error)
        self.assertEqual(self.store.read_bytes(), before)
        self.assertEqual(self.saved()[1], [replacement])
        # A match against a rejected request must not look like a committed receipt.
        self.call("receipt", "cancel", data=cancel, error=True)
        self.request("still-there", {"op": "get", "id": "first"}, "present", 3)
        current = ("submit", "confirmed", "--if-revision", "3")
        reply = self.call(*current, data=cancel)
        self.assertEqual(json.loads(reply), {"if_revision": 3, "revision": 4, "result": "cancelled"})
        self.request("later", self.first, "booked", 5)
        before = self.store.read_bytes()
        self.assertEqual(self.call(*current, data=cancel), reply)
        self.assertEqual(self.call("receipt", "confirmed", data=cancel), reply)
        self.assertEqual(self.call("receipt", "confirmed", "--if-revision", "3", data=cancel), reply)
        self.assertEqual(json.loads(self.call("receipt", "other", "--unguarded", data=cancel))["revision"], 2)
        self.call("receipt", "other", "--if-revision", "1", data=cancel, error=True)
        for flags in [("--if-revision", "4"), ("--unguarded",), ("--if-revision", "5", "--if-revision", "3"),
                      ("--unguarded", "--if-revision", "3"), ("--if-revision", "3", "--unguarded")]:
            self.call("receipt", "confirmed", *flags, data=cancel, error=True)
        with closing(host.connect(self.store, readonly=True)) as db:
            self.assertEqual(host.replay(db, "confirmed", cancel, 3), reply)
            for invalid in (True, 3.0, -1, 2**63):
                with self.assertRaisesRegex(ValueError, "invalid state revision"):
                    host.replay(db, "confirmed", cancel, invalid)
        for flags in [(), ("--if-revision", "5")]:
            self.call("submit", "confirmed", *flags, data=cancel, error=True)
        self.call("submit", "other", "--if-revision", "1", data=cancel, error=True)
        self.call(*current, data=cancel + b" ", error=True)
        self.assertEqual(self.store.read_bytes(), before)

    def test_recheck_keeps_the_original_revision_condition(self):
        self.call("init")
        self.request("first", self.first, "booked", 1)
        replacement = dict(self.first, room="B")
        cancel = {"op": "cancel", "id": "first"}
        original = host.evaluate
        calls = []

        def before_commit(*args):
            calls.append(1)
            result = original(*args)
            self.request("second", cancel, "cancelled", 2)
            self.request("third", replacement, "booked", 3)
            return result

        with host.application(self.sources) as app, closing(host.connect(self.store)) as db:
            with patch.object(host, "evaluate", before_commit):
                with self.assertRaisesRegex(ValueError, "revision"):
                    host.submit(db, app, "late", host.encode(cancel), if_revision=1)
            self.assertEqual(calls, [1])
            self.assertEqual(db.total_changes, 0)
        self.assertEqual(self.saved()[:2], (3, [replacement]))

    def test_revision_zero_and_racing_identical_submissions(self):
        self.call("init")
        raw = host.encode(self.first)
        original = host.evaluate
        replies = []

        def other_writer(*args):
            result = original(*args)
            replies.append(self.call("submit", "one", "--if-revision", "0", data=raw))
            return result

        with host.application(self.sources) as app, closing(host.connect(self.store)) as db:
            for bad in [False, 0.0, -1, 2**63]:
                with self.assertRaisesRegex(ValueError, "revision"):
                    host.submit(db, app, "one", raw, if_revision=bad)
            with patch.object(host, "evaluate", other_writer):
                reply = host.submit(db, app, "one", raw, if_revision=0)
            self.assertEqual(replies, [reply])
            self.assertEqual(json.loads(reply), {"revision": 1, "if_revision": 0, "result": "booked"})
            self.assertEqual(host.replay(db, "one", raw, 0), reply)
            with self.assertRaisesRegex(ValueError, "different revision condition"):
                host.replay(db, "one", raw, None)
            self.assertEqual(db.total_changes, 0)
        self.assertEqual(len(self.saved()[2]), 1)

    def test_resident_host_reuses_an_input_buffer(self):
        self.call("init", "--config", '{"gap":15}')
        first = host.encode(self.first)
        cancel = host.encode({"id": "first", "op": "cancel"})
        incoming = bytearray(first)
        original = host.evaluate

        def next_message(*args):
            decision = original(*args)
            incoming[:] = cancel
            return decision

        with host.application(self.sources) as app, closing(host.connect(self.store)) as db:
            with patch.object(host, "evaluate", next_message):
                booked = host.submit(db, app, "r1", incoming)
            self.assertEqual(json.loads(booked), {"revision": 1, "result": "booked"})
            self.assertEqual(host.submit(db, app, "r1", first), booked)
            with self.assertRaisesRegex(ValueError, "different bytes"):
                host.submit(db, app, "r1", incoming)
        self.assertEqual(self.call("receipt", "r1", data=first), booked)
        self.request("r2", {"id": "first", "op": "cancel"}, "cancelled", 2)

    def test_receipt_compares_the_original_lookup_bytes(self):
        self.call("init")
        first = self.request("1", self.first, "booked", 1)
        second = self.request("01", self.first, "duplicate", 1)
        query = bytearray(host.encode(self.second))
        booked = host.encode(self.first)
        with closing(host.connect(self.store, readonly=True)) as db:
            # The request bytes and revisions agree, but the decisions differ.
            for read in (host.receipt, host.replay):
                self.assertEqual(read(db, "1", booked, if_revision=None), first)
                self.assertEqual(read(db, "01", booked, if_revision=None), second)
                self.assertIsNone(read(db, "001", booked, if_revision=None))
                for key in (1, True, b"1", "", "a b", "x" * 81):
                    with self.subTest(reader=read.__name__, key=repr(key)):
                        with self.assertRaisesRegex(ValueError, "request ID"):
                            read(db, key, booked, if_revision=None)

            class Reader:
                def execute(self, *args):
                    rows = db.execute(*args)
                    query[:] = booked
                    return rows

            with self.assertRaisesRegex(ValueError, "different bytes"):
                host.receipt(Reader(), "1", query)

    def test_initial_configuration_is_pinned_before_checking_sources(self):
        initial = bytearray(b'{"gap":15}')
        original = host.invoke

        def reuse(*args, **options):
            value = original(*args, **options)
            initial[:] = b'{"gap":0}'
            return value

        with host.application(self.sources) as app, patch.object(host, "invoke", reuse):
            host.initialize(self.store, app, initial)
        self.request("r1", self.first, "booked", 1)
        self.request("r2", dict(self.second, start=15, end=30), "conflict", 1)

    def test_restart_replay_and_release(self):
        raw = host.encode(self.first)
        self.call("submit", "r1", data=raw, error=True)
        self.assertFalse(self.store.exists())
        self.call("init")
        first = self.request("r1", self.first, "booked", 1)
        rejected = self.request("r2", self.second, "conflict", 1)
        self.request("r3", {"op": "cancel", "id": "first"}, "cancelled", 2)
        self.request("r4", self.second, "booked", 3)
        self.request("r5", {"op": "get", "id": "first"}, "missing", 3)
        self.request("r6", {"op": "get", "id": "second"}, "present", 3)
        saved = self.saved()
        self.assertEqual(saved[:2], (3, [self.second]))
        self.assertEqual(len(saved[2]), 6)
        self.assertEqual(self.call("submit", "r1", data=raw), first)
        self.assertEqual(self.call("submit", "r2", data=host.encode(self.second)), rejected)
        for data in [host.encode(self.second), raw + b" "]:
            message = self.call("submit", "r1", data=data, error=True)
            self.assertIn("different bytes", message)
        self.call("init", error=True)
        self.assertEqual(self.saved(), saved)

    def test_history_without_an_installed_application(self):
        if sys.platform != "win32":
            # These are literal filename characters, including the percent escape.
            self.store = self.folder / "预约 %2F #1?mode=ro.sqlite"
        raw = host.encode(self.first)
        self.call("init")
        original = self.request("r1", self.first, "booked", 1)
        self.request("r2", {"op": "cancel", "id": "first"}, "cancelled", 2)
        snapshot = self.store.read_bytes()
        # A separate checkout with just the host, no CLI or application files.
        reader = self.folder / "reader/examples/transactions/host.py"
        reader.parent.mkdir(parents=True)
        shutil.copyfile(host.__file__, reader)
        self.assertEqual(self.call("receipt", "r1", data=raw, program=reader), original)
        selected = self.call("store-id", program=reader).decode().strip()
        with closing(host.connect(self.store, readonly=True, expected_store=selected)) as db:
            self.assertEqual(selected, host.store_id(db, required=True))
        pin = ("--expect-store", selected)
        self.assertEqual(self.call("receipt", "r1", *pin, data=raw, program=reader), original)
        self.assertIn("only once", self.call("receipt", "r1", *pin, *pin, data=raw, error=True))
        with self.assertRaisesRegex(ValueError, "store"):
            host.connect(self.store, expected_store=selected[:12])
        for key, data in [("unknown", raw), ("r1", raw + b" ")]:
            self.call("receipt", key, data=data, error=True, program=reader)
        self.assertEqual(self.store.read_bytes(), snapshot)
        self.assertEqual(self.saved()[:2], (2, []))

    def test_denied_quota_request_stays_denied_after_a_release(self):
        total = ROOT / "examples/transactions/total/main.mica"
        self.check_policy_tests([total.parent / "allocations/main.mica"], "Limits", [
            "a_second_release_cannot_spend_another_job", "a_new_allocation_needs_its_own_ticket",
            "reject_unreviewed_or_partial_release", "review_the_entire_ledger", "never_wrap_a_total_or_ticket",
            "review_takes_after_restoring_a_snapshot", "resize_keeps_the_original_on_denial",
        ])
        self.sources = [total]
        self.call("init")
        first = self.request("start", 10, 10, 1)
        entry = total.parent / "quota/main.mica"
        self.check_policy_tests([entry], "Limits", [
            "keep_denied_state_and_allow_a_fresh_request", "check_both_ends_before_adding",
            "preserve_only_compatible_totals",
        ])
        self.sources = [entry]
        change = ("upgrade", "--context", "--check", "0", "--suite", entry.with_name("tests.mica"))
        before = self.store.read_bytes()
        self.assertIn("outside quota", self.call(*change, "--config", '{"limit":9}', error=True))
        command = (*change, "--config", '{"limit":10}')
        preview = json.loads(self.call(*command))
        self.assertEqual(preview["suite_passed"], len(declared_tests(entry.with_name("tests.mica"))))
        self.assertEqual(self.store.read_bytes(), before)
        self.call(*command, "--approve", preview["approval"])
        self.assertEqual(self.call("submit", "start", "--context", data=b"10"), first)
        self.sources = [total]
        self.assertFalse(json.loads(self.call("rollback"))["applied"])

        self.sources = [entry]
        flags = ("--context", "--if-policy", preview["target"], preview["target_config"])
        with closing(host.connect(self.store, readonly=True)) as db, host.application([entry], context=True) as app:
            before = host.snapshot(db)
            view = json.loads(host.observe(db, app, b"1", if_policy=flags[2:]))
            self.assertEqual(view["observation"], {"accepted": False, "total": 10})
            with self.assertRaisesRegex(ValueError, "policy"):
                host.observe(db, app, b"1", if_policy=(preview["target"], "0" * 64))
            self.assertEqual(host.snapshot(db), before)
        denied = self.call("submit", "queued", *flags, data=b"1")
        self.assertEqual(json.loads(denied)["result"], {"accepted": False, "total": 10})
        self.assertEqual(self.saved()[:2], (2, [10]))
        self.sources = [total]
        self.assertIn("no unused deployment", self.call("rollback", error=True))
        self.sources = [entry]
        release = self.call("submit", "release", *flags, data=b"-1")
        self.assertEqual(json.loads(release)["result"], {"accepted": True, "total": 9})
        self.assertEqual(self.call("submit", "queued", *flags, data=b"1"), denied)
        self.assertEqual(self.call("receipt", "queued", *flags[1:], data=b"1"), denied)
        # History can match a subset of conditions. A retry must match their absence too.
        self.assertEqual(self.call("receipt", "queued", "--unguarded", data=b"1"), denied)
        exact = ("receipt", "queued", "--match-retry")
        self.assertIn("policy", self.call(*exact, data=b"1", error=True))
        self.assertEqual(self.call(*exact, *flags[1:], data=b"1"), denied)
        self.assertEqual(self.call("receipt", "start", "--match-retry", data=b"10"), first)
        self.assertEqual(self.saved()[:2], (3, [9]))
        fresh = self.call("submit", "fresh", *flags, data=b"1")
        self.assertEqual(json.loads(fresh)["result"], {"accepted": True, "total": 10})
        self.assertEqual(self.saved()[:2], (4, [10]))

    def test_same_host_preserves_exact_totals_and_rejects_overflow(self):
        self.sources = [ROOT / "examples/transactions/total/main.mica"]
        self.call("init")
        amount = 9007199254740993
        initial = self.request("p1", amount, amount, 1)
        before = self.saved()
        error = self.call("submit", "p2", data=b"9223372036854775807", error=True)
        self.assertIn("E_ARITH", error)
        self.assertEqual(self.saved(), before)
        self.request("p2", -1, amount - 1, 2)
        self.assertEqual(self.call("submit", "p1", data=host.encode(amount)), initial)
        self.assertEqual(self.saved()[:2], (2, [amount - 1]))

    def test_unreadable_state_cannot_spend_a_request_id(self):
        entry = self.folder / "main.mica"
        entry.write_text("""needs stdin;
record Order { id: int, units: int }
record Saved { id: int }
record Input { state: [Order], config: int, request: Order }
record Commit { state: [Saved], result: text }
fn main(input: Input) -> Commit {
    if input.request.units == 0 { return Commit { state: [], result: "empty" }; }
    let line: Saved = Saved { id: input.request.id };
    return Commit { state: [line], result: "accepted" };
}
""")
        self.sources = [entry]
        self.call("init", "--config", "0")
        before = self.store.read_bytes()
        issue = self.call("submit", "first", data=b'{"id":1,"units":3}', full_error=True)
        self.assertEqual(json.loads(issue["message"])["code"], "E_OUTPUT")
        self.assertEqual(issue["output_path"], ["state", 0, "units"])
        self.assertNotIn("input_path", issue)
        self.assertEqual(self.store.read_bytes(), before)
        self.assertEqual(self.saved(), (0, [], []))
        data = {"id": 1, "units": 0}
        response = self.request("first", data, "empty", 0)
        self.assertEqual(self.call("receipt", "first", data=host.encode(data)), response)

    def test_state_can_use_a_different_record_with_defaults(self):
        entry = self.folder / "main.mica"
        entry.write_text("""needs stdin;
record Order { id: int, units: int = 1 }
record Saved { id: int }
record Input { state: [Order], config: int, request: int, contract: text = "local" }
record Commit { state: [Saved], result: int }
fn main(input: Input) -> Commit {
    let units: int = 0;
    for item in input.state { units = units + item.units; }
    return Commit { state: [Saved { id: input.request }], result: units };
}
""")
        self.sources = [entry]
        self.call("init", "--config", "0")
        self.request("one", 11, 0, 1)
        self.assertEqual(self.saved()[1], [{"id": 11}])
        self.request("two", 12, 1, 2)
        self.assertEqual(self.saved()[1], [{"id": 12}])

    def test_quoted_total_and_original_receipt_survive_restart(self):
        self.sources = [ROOT / "examples/transactions/total/main.mica"]
        self.call("init")
        self.request("first", 2**52, 2**52, 1)
        raw = host.encode(2**52 + 1)
        args = ("submit", "second", "--if-revision", "1")
        flag = "--quote-wide-ints"
        shown = self.call(*args, flag, data=raw)
        self.assertEqual(json.loads(shown), {"revision": 2, "if_revision": 1, "result": "9007199254740993"})
        before = self.store.read_bytes()
        self.assertEqual(json.loads(self.call("observe", flag, data=b"0")),
                         {"revision": 2, "observation": "9007199254740993"})
        self.assertEqual(self.store.read_bytes(), before)
        original = self.call("receipt", "second", data=raw)
        self.assertEqual(json.loads(original)["result"], 2**53 + 1)
        self.assertEqual(json.loads(original, parse_int=float)["result"], 2**53)
        self.request("third", -2, 2**53 - 1, 3)
        before = self.store.read_bytes()
        self.assertEqual(self.call(*args, data=raw), original)
        self.assertEqual(self.call(*args, flag, data=raw), shown)
        self.call("submit", "second", flag, data=raw, error=True)
        self.call("receipt", "second", flag, data=raw + b" ", error=True)
        reader = self.folder / "reader/examples/transactions/host.py"
        reader.parent.mkdir(parents=True)
        shutil.copyfile(host.__file__, reader)
        self.assertEqual(self.call("receipt", "second", flag, data=raw, program=reader), shown)
        self.assertEqual(self.call("receipt", "second", flag, "--if-revision", "1",
                                   data=raw, program=reader), shown)
        self.call("receipt", "second", flag, "--if-revision", "2", data=raw, program=reader, error=True)
        self.assertEqual(self.store.read_bytes(), before)
        self.check_quoted_rejection()

    def check_quoted_rejection(self):
        entry = self.folder / "main.mica"
        entry.write_text("""needs stdin;
record Config {}
record Input { state: [int], config: Config, request: int }
record Commit { state: [int], result: int }
record Excess { total: int, limit: int, row: int }
fn main(x: Input) -> Commit {
    let total: int = x.request;
    for prior in x.state { total = total + prior; }
    if total > 9007199254740992 {
        fail "over limit", Excess { total: total, limit: 9007199254740992, row: 1 };
    }
    return Commit { state: [total], result: total };
}
""")
        self.sources = [entry]
        self.store = self.folder / "audit.sqlite"
        self.call("init")
        self.request("initial", 2**53, 2**53, 1)
        before = self.store.read_bytes()
        for args in [("submit", "over"), ("observe",)]:
            raw = self.call(*args, data=b"1", error=True)
            issue = json.loads(raw)
            self.assertEqual(issue["code"], "E_REJECT")
            self.assertEqual(issue["details"], {"total": 2**53 + 1, "limit": 2**53, "row": 1})
            rounded = json.loads(raw, parse_int=float)["details"]
            self.assertEqual(rounded["total"], rounded["limit"])
            shown = self.call(*args, "--quote-wide-ints", data=b"1", error=True)
            issue["details"] = {"total": "9007199254740993", "limit": "9007199254740992", "row": 1}
            self.assertEqual(json.loads(shown), issue)
            self.assertEqual(self.store.read_bytes(), before)

    @contextmanager
    def echo_store(self):
        entry = self.folder / "main.mica"
        entry.write_text("""needs stdin;
record Data { values: [int], flag: bool, note: text }
record Input { state: [int], config: int, request: Data }
record Commit { state: [int], result: Data }
fn main(x: Input) -> Commit {
    return Commit { state: x.request.values, result: x.request };
}
""")
        with host.application([entry]) as app:
            host.initialize(self.store, app, b"0")
            with closing(host.connect(self.store)) as db:
                yield app, db

    def test_quoted_nested_values_leave_typed_state_and_receipt_intact(self):
        values = [-(2**63), -(2**53), 1 - 2**53, 0, 2**53 - 1, 2**53, 2**53 + 1, 2**63 - 1]
        data = {"values": values, "flag": True, "note": "9007199254740993"}
        raw = host.encode(data)
        expected = dict(data, values=["-9223372036854775808", "-9007199254740992", 1 - 2**53, 0,
                                      2**53 - 1, "9007199254740992", "9007199254740993", "9223372036854775807"])
        with self.echo_store() as (app, db):
            shown = host.submit(db, app, "event", raw, quote_wide_ints=True)
            self.assertEqual(json.loads(shown), {"revision": 1, "result": expected})
            self.assertEqual(host.receipt(db, "event", raw, quote_wide_ints=True), shown)
            self.assertEqual(json.loads(host.receipt(db, "event", raw))["result"], data)
        self.assertEqual(self.saved()[1], values)

    def test_policy_evidence_counts_towards_the_quoted_reply_limit(self):
        wide = 2**53 + 1
        with self.echo_store() as (app, db):
            policy = (sha256(app[1]).hexdigest(), sha256(b"0").hexdigest())
            proof = {"deployment": policy[0], "config": policy[1]}
            empty = {"revision": 1, "result": {"values": [str(wide)], "flag": True, "note": ""},
                     "if_policy": proof}
            size = 65536 - len(host.encode(empty)) - 1
            payload = {"values": [wide], "flag": True, "note": "x" * size}
            with self.assertRaisesRegex(ValueError, "budget"):
                extra = host.encode(dict(payload, note=payload["note"] + "x"))
                host.submit(db, app, "one", extra, if_policy=policy, quote_wide_ints=True)
            self.assertEqual(db.total_changes, 0)
            raw = host.encode(payload)
            answer = host.submit(db, app, "one", raw, if_policy=policy, quote_wide_ints=True)
            self.assertEqual(len(answer), 65536)
            self.assertEqual(host.receipt(db, "one", raw, if_policy=policy, quote_wide_ints=True), answer)
            self.assertEqual(json.loads(host.receipt(db, "one", raw))["result"]["values"], [wide])

    def test_quoted_response_limit_precedes_commit(self):
        wide = 2**53 + 1

        def message(size):
            return {"values": [wide], "flag": False, "note": "x" * size}

        # Keep the app result (including state) below its own limit. The host
        # adds the revision guard, then quoting needs two more bytes.
        empty = {"revision": 1, "result": dict(message(0), values=[str(wide)]), "if_revision": 0}
        overhead = len(host.encode(empty)) + 1
        exact = host.encode(message(65536 - overhead))
        too_big = host.encode(message(65537 - overhead))
        with self.echo_store() as (app, db):
            with self.assertRaisesRegex(ValueError, "budget"):
                host.submit(db, app, "one", too_big, if_revision=0, quote_wide_ints=True)
            self.assertEqual(db.total_changes, 0)
            self.assertEqual(self.saved(), (0, [], []))
            reply = host.submit(db, app, "one", exact, if_revision=0, quote_wide_ints=True)
            self.assertEqual(len(reply), 65536)
            original = host.submit(db, app, "two", too_big, if_revision=1)
            before = db.total_changes
            with self.assertRaisesRegex(ValueError, "budget"):
                host.receipt(db, "two", too_big, quote_wide_ints=True)
            self.assertEqual(host.receipt(db, "two", too_big), original)
            self.assertEqual(db.total_changes, before)

    def test_rejections_and_deployment(self):
        self.call("init", "--config", '{"gap":10}')
        self.request("r1", self.first, "booked", 1)
        self.request("r2", dict(self.second, start=24, end=30), "conflict", 1)
        self.request("r3", dict(self.second, start=25, end=30), "booked", 2)
        self.request("r4", dict(self.second, start=30, end=30), "invalid", 2)
        saved = self.saved()
        self.assertEqual(saved[:2], (2, [self.first, dict(self.second, start=25, end=30)]))
        for raw, reason in [(b'{"op":"other","id":"x"}', "E_REJECT"),
                            (b'{"op":"get","id":"x","id":"first"}', "duplicate field"),
                            (b'{"op":"get","id":"x"},"state":[]', "Extra data")]:
            self.assertIn(reason, self.call("submit", "r5", data=raw, error=True))
        changed = self.folder / "main.mica"
        changed.write_bytes(self.sources[0].read_bytes() + b"\n// different deployment\n")
        self.sources[0] = changed
        self.assertIn("deployment mismatch", self.call("submit", "r5", data=b'{}', error=True))
        self.assertEqual(self.saved(), saved)

    def interleave(self, contender, key="later"):
        """Finish an independent process between a real evaluation and its commit."""
        evaluated = []
        original = host.evaluate

        def delayed(*args):
            proposal = original(*args)
            evaluated.append(proposal[1])
            if len(evaluated) == 1:
                self.request("winner", self.first, "booked", 1)
            return proposal

        self.call("init")
        with host.application(self.sources) as app, closing(host.connect(self.store)) as db:
            with patch.object(host, "evaluate", delayed):
                reply = host.submit(db, app, key, host.encode(contender))
                writes = db.total_changes
                self.assertEqual(host.submit(db, app, key, host.encode(contender)), reply)
                self.assertEqual(db.total_changes, writes)
        return evaluated, json.loads(reply), writes

    def test_stale_booking_is_rechecked(self):
        proposals, reply, writes = self.interleave(self.second)
        self.assertEqual(proposals, ["booked", "conflict"])
        self.assertEqual(reply, {"revision": 1, "result": "conflict"})
        revision, state, rows = self.saved()
        self.assertEqual((revision, state, len(rows), writes), (1, [self.first], 2, 1))

    def test_recheck_keeps_independent_changes(self):
        other = dict(self.second, room="B")
        proposals, reply, writes = self.interleave(other)
        self.assertEqual(proposals, ["booked", "booked"])
        self.assertEqual(reply, {"revision": 2, "result": "booked"})
        revision, state, rows = self.saved()
        self.assertEqual((revision, state, len(rows), writes), (2, [self.first, other], 2, 2))

    def test_same_request_wins_during_evaluation(self):
        proposals, reply, writes = self.interleave(self.first, "winner")
        self.assertEqual(proposals, ["booked"])
        self.assertEqual(reply, {"revision": 1, "result": "booked"})
        self.assertEqual((writes, len(self.saved()[2])), (0, 1))

    def test_conflicting_request_id_during_evaluation(self):
        with self.assertRaisesRegex(ValueError, "different bytes"):
            self.interleave(self.second, "winner")
        revision, state, rows = self.saved()
        self.assertEqual((revision, state, len(rows)), (1, [self.first], 1))


class BookingTickets(StoreCase):
    def setUp(self):
        super().setUp()
        folder = ROOT / "examples/transactions/tickets"
        self.sources = [folder / "main.mica", folder / "calendar.mica", APPS / "booking/rules.mica"]
        self.checked = [folder / "checked/main.mica", *self.sources[1:]]
        self.prepare_store()
        self.cancel = {"action": {"op": "cancel", "id": "first"}, "ticket": 1}
        self.other = dict(self.second, room="B")
        self.expected = {"event": "booked", "ticket": 1, "room": "A", "start": 0, "end": 15}
        self.request("book", {"action": self.first}, self.expected, 1)

    def test_other_room_does_not_invalidate_a_reviewed_booking(self):
        lookup = {"action": {"op": "get", "id": "first"}}
        self.request("review", lookup, dict(self.expected, event="present"), 1)
        self.request("other", {"action": self.other}, dict(self.expected, ticket=2, room="B"), 2)
        before = self.saved()
        for request in [{"action": self.cancel["action"]}, dict(self.cancel, ticket=-1),
                        dict(self.cancel, ticket=2), dict(lookup, ticket=1)]:
            raw = host.encode(request)
            self.assertIn("ticket", self.call("submit", "wrong", data=raw, error=True))
        self.assertEqual(self.saved(), before)
        result = self.request("ok", self.cancel, dict(self.expected, event="cancelled"), 3)
        self.request("again", {"action": self.first}, dict(self.expected, ticket=3), 4)
        after = self.saved()
        self.assertEqual(self.call("submit", "ok", data=host.encode(self.cancel)), result)
        self.assertEqual(self.call("receipt", "ok", data=host.encode(self.cancel)), result)
        self.call("submit", "ok", data=host.encode(dict(self.cancel, ticket=3)), error=True)
        self.assertIn("ticket", self.call("submit", "late", data=host.encode(self.cancel), error=True))
        self.assertEqual(self.saved(), after)
        self.request("check", lookup, dict(self.expected, event="present", ticket=3), 4)

    def test_recheck_cannot_cancel_an_identical_replacement(self):
        original = host.evaluate
        seen = []

        def before_commit(*args):
            seen.append(args[1])
            result = original(*args)
            if len(seen) == 1:
                self.request("released", self.cancel, dict(self.expected, event="cancelled"), 2)
                self.request("again", {"action": self.first}, dict(self.expected, ticket=2), 3)
            return result

        raw = host.encode(self.cancel)
        with host.application(self.sources) as app, closing(host.connect(self.store)) as db:
            with patch.object(host, "evaluate", before_commit):
                with self.assertRaisesRegex(ValueError, "ticket"):
                    host.submit(db, app, "late", raw)
            self.assertEqual(db.total_changes, 0)
        self.assertEqual(len(seen), 2)
        self.call("receipt", "late", data=raw, error=True)
        self.request("check", {"action": {"op": "get", "id": "first"}},
                     dict(self.expected, event="present", ticket=2), 3)

    def test_plain_lookup_cannot_authorize_a_policy_change(self):
        self.check_policy_tests(self.sources, "Policy", [
            "empty_calendar_keeps_last_ticket", "only_successful_bookings_issue_tickets", "last_exact_ticket",
        ])
        before = self.store.read_bytes()
        lookup = host.encode({"action": {"op": "get", "id": "first"}})
        # A successful lookup cannot authorize a deployment change.
        error = self.call("upgrade", "--config", '{"gap":5}', "--check", lookup.decode(), error=True)
        self.assertIn("compatible", error)
        self.sources = [ROOT / "examples/transactions/checked/main.mica",
                        APPS / "booking/rules.mica", APPS / "booking/state.mica"]
        self.assertIn("deployment", self.call("submit", "old", data=host.encode(self.first), error=True))
        self.call("upgrade", "--check", '{"op":"verify","id":"all"}', error=True)
        self.assertEqual(self.store.read_bytes(), before)

    def change_gap(self, gap, **policy):
        check = '{"action":{"op":"verify","id":"all"}}'
        args = ("upgrade", "--context", "--check", check, "--config", json.dumps(dict(gap=gap, **policy)))
        preview = json.loads(self.call(*args))
        self.assertEqual(json.loads(self.call(*args, "--approve", preview["approval"])),
                         dict(preview, applied=True))

    def test_ticket_survives_an_upgrade_but_cancel_requires_review_of_new_rules(self):
        old = self.saved()
        self.sources = self.checked
        self.change_gap(5)
        self.assertEqual(self.saved(), (2, *old[1:]))
        self.assertEqual(self.call("submit", "book", "--context", data=host.encode({"action": self.first})),
                         old[2][0][2])
        lookup = host.encode({"action": {"op": "get", "id": "first"}})
        before = self.store.read_bytes()
        store = self.call("store-id").decode().strip()
        args = ("observe", "--context", "--expect-store", store, "--if-revision", "2")
        view = json.loads(self.call(*args, data=lookup))
        self.assertEqual(view, {"revision": 2, "observation": dict(self.expected, event="present"),
                                "contract": view["contract"]})
        cancel = host.encode(dict(self.cancel, contract=view["contract"]))
        self.assertIn("change state", self.call(*args, data=cancel, error=True))
        self.assertIn("revision", self.call("observe", "--context", "--if-revision", "1",
                                            data=lookup, error=True))
        self.assertEqual(self.store.read_bytes(), before)
        seen = self.call("submit", "look", "--context", data=lookup)
        self.assertEqual(json.loads(seen)["contract"], view["contract"])
        intent = host.encode(dict(self.cancel, contract=json.loads(seen)["contract"]))
        self.change_gap(10)
        before = self.store.read_bytes()
        self.assertEqual(self.call("submit", "look", "--context", data=lookup), seen)
        for data, message in [(intent, "store and policy"), (host.encode(self.cancel), "missing reviewed"),
                              (b'{"action":{"op":"verify","id":"all"}}', "unknown operation")]:
            self.assertIn(message, self.call("submit", "late", "--context", data=data, error=True))
        self.assertIn("deployment", self.call("submit", "wrong", data=lookup, error=True))
        self.assertEqual(self.store.read_bytes(), before)
        now = json.loads(self.call("submit", "fresh", "--context", data=lookup))
        self.assertEqual(now["result"], json.loads(seen)["result"])
        self.assertNotEqual(now["contract"], json.loads(seen)["contract"])
        self.call("submit", "other", "--context", data=host.encode({"action": self.other}))
        confirmed = host.encode(dict(self.cancel, contract=now["contract"]))
        args = ("submit", "ok", "--context")
        reply = self.call(*args, data=confirmed)
        self.assertEqual(json.loads(reply), {"revision": 5, "result": dict(self.expected, event="cancelled"),
                                             "contract": now["contract"]})
        self.assertEqual(self.call(*args, data=confirmed), reply)
        self.call(*args, data=intent, error=True)
        self.call("rollback", "--context", error=True)

    def test_ticket_review_rechecks_admission_and_can_return_to_plain_entry(self):
        near = dict(self.second, start=20, end=30)
        self.request("near", {"action": near}, dict(self.expected, start=20, end=30, ticket=2), 2)
        plain = self.sources
        self.sources = self.checked
        before = self.saved()
        check = '{"action":{"op":"verify","id":"all"}}'
        for probe, message in [(check, "conflict"), ('{"action":{"op":"get","id":"first"}}', "verify all")]:
            error = self.call("upgrade", "--context", "--check", probe, "--config", '{"gap":6}',
                              full_error=True)
            self.assertEqual(error["review"]["revision"], 2)
            self.assertIn(message, error["message"])
            diagnostic = json.loads(error["message"])
            if message == "conflict":
                self.assertEqual(diagnostic["details"], {"prior_ticket": 1, "current_ticket": 2})
            else:
                self.assertNotIn("details", diagnostic)
        self.assertEqual(self.saved(), before)
        self.change_gap(5)
        self.sources = plain
        back = json.loads(self.call("rollback"))
        self.call("rollback", "--approve", back["approval"])
        self.assertEqual(self.saved(), (4, *before[1:]))
        self.request("ok", self.cancel, dict(self.expected, event="cancelled"), 5)

    def test_review_identifies_tickets_after_cancellation_without_closing_rollback(self):
        plain = self.sources
        for ticket, room, start in [(2, "B", 0), (3, "A", 40), (4, "A", 20)]:
            op = dict(self.first, room=room, id=f"private-{ticket}", start=start, end=start + 15)
            self.request(str(ticket), {"action": op},
                         dict(self.expected, ticket=ticket, room=room, start=start, end=start + 15), ticket)
        self.request("cancel", self.cancel, dict(self.expected, event="cancelled"), 5)
        self.sources = self.checked
        self.change_gap(5)
        before = self.store.read_bytes()
        with closing(host.connect(self.store, readonly=True)) as db:
            state = host.snapshot(db)[3]
        failure = self.call("upgrade", "--context", "--check", '{"action":{"op":"verify","id":"all"}}',
                            "--set-config", "gap", "6", full_error=True)
        self.assertEqual(failure["review"], {"revision": 6, "state": sha256(state).hexdigest()})
        diag = json.loads(failure["message"])
        self.assertEqual((diag["code"], diag["message"]), ("E_REJECT", "conflict"))
        self.assertEqual(diag["details"], {"prior_ticket": 3, "current_ticket": 4})
        self.assertNotIn("private-", failure["message"])
        self.assertEqual(self.store.read_bytes(), before)
        self.sources = plain
        back = json.loads(self.call("rollback"))
        self.call("rollback", "--approve", back["approval"])
        self.assertEqual(self.saved()[0:2], (7, json.loads(state)))

    def test_cancel_cannot_cross_stores_with_the_same_ticket_and_revision(self):
        plain = self.sources
        self.sources = self.checked
        self.change_gap(5)
        first = self.store
        lookup = host.encode({"action": {"op": "get", "id": "first"}})
        observed = json.loads(self.call("submit", "look", "--context", data=lookup))
        intent = host.encode(dict(self.cancel, contract=observed["contract"]))
        self.store = self.folder / "second.sqlite"
        self.sources = plain
        self.call("init")
        self.request("book", {"action": dict(self.first, room="B")}, dict(self.expected, room="B"), 1)
        self.sources = self.checked
        self.change_gap(5)
        other = json.loads(self.call("submit", "look", "--context", data=lookup))
        self.assertEqual(other["revision"], observed["revision"])
        self.assertEqual(other["result"], dict(observed["result"], room="B"))
        before = self.store.read_bytes()
        args = ("submit", "cancel", "--context", "--if-revision", str(observed["revision"]))
        self.assertIn("review", self.call(*args, data=intent, error=True))
        self.assertEqual(self.store.read_bytes(), before)
        self.assertNotEqual(other["contract"], observed["contract"])
        self.store = first
        reply = self.call(*args, data=intent)
        self.assertEqual(json.loads(reply)["result"], dict(self.expected, event="cancelled"))
        self.assertEqual(self.call(*args, data=intent), reply)

    def test_ticket_contract_checks_both_the_file_history_and_location(self):
        self.sources = self.checked
        self.store = self.folder / "original.sqlite"
        path = self.store
        lookup = host.encode({"action": {"op": "get", "id": "first"}})

        def start(room):
            self.call("init", "--context")
            book = host.encode({"action": dict(self.first, room=room)})
            self.call("submit", "first", "--context", data=book)
            return self.call("submit", "read", "--context", data=lookup)

        seen = start("A")
        intent = host.encode(dict(self.cancel, contract=json.loads(seen)["contract"]))
        self.store = self.folder / "moved.sqlite"
        path.rename(self.store)
        self.assertEqual(self.call("submit", "read", "--context", data=lookup), seen)
        self.assertIn("review", self.call("submit", "late", "--context", data=intent, error=True))
        self.store = path
        other = start("B")
        self.assertNotEqual(json.loads(seen)["contract"], json.loads(other)["contract"])
        before = self.store.read_bytes()
        self.assertIn("review", self.call("submit", "late", "--context", data=intent, error=True))
        self.assertEqual(self.store.read_bytes(), before)
        accepted = host.encode(dict(self.cancel, contract=json.loads(other)["contract"]))
        reply = self.call("submit", "fresh", "--context", data=accepted)
        self.assertEqual(json.loads(reply)["result"]["room"], "B")

    def test_recovery_cannot_turn_a_lost_conflict_into_a_booking(self):
        self.sources = self.checked
        self.change_gap(0)
        lookup = host.encode({"action": {"op": "get", "id": "second"}})
        old = self.call("submit", "look", "--context", data=lookup)
        backup = self.folder / "restored.sqlite"
        shutil.copyfile(self.store, backup)
        blocker = dict(self.other, id="occupied")
        self.call("submit", "block", "--context", data=host.encode({"action": blocker}))
        raw = host.encode({"action": self.other})
        args = ("submit", "lost", "--context", "--if-revision", "3")
        conflict = self.call(*args, data=raw)
        self.assertEqual(json.loads(conflict)["result"]["event"], "conflict")
        self.assertEqual(self.call("receipt", "lost", data=raw), conflict)

        self.store = backup
        self.change_gap(0, recovery_id="restore-1")
        self.assertEqual(self.saved()[0], 3)
        before = self.store.read_bytes()
        self.assertIn("no committed receipt", self.call("receipt", "lost", data=raw, error=True))
        self.assertIn("missing reviewed contract", self.call(*args, data=raw, error=True))
        self.assertEqual(self.call("submit", "look", "--context", data=lookup), old)
        stale = host.encode({"action": self.other, "contract": json.loads(old)["contract"]})
        self.assertIn("store and policy", self.call("submit", "stale", "--context", data=stale, error=True))
        self.assertEqual(self.store.read_bytes(), before)

        fresh = json.loads(self.call("submit", "fresh", "--context", data=lookup))
        self.assertEqual(fresh["result"]["event"], "missing")
        request = host.encode({"action": self.other, "contract": fresh["contract"]})
        reply = self.call("submit", "new", "--context", data=request)
        self.assertEqual(json.loads(reply)["result"]["event"], "booked")
        self.assertEqual(self.call("submit", "new", "--context", data=request), reply)
        self.assertEqual(self.saved()[0], 4)

    def test_changing_the_gap_preserves_recovery_unless_explicitly_replaced(self):
        self.sources = self.checked
        self.change_gap(5, recovery_id="restore-1")
        args = ("upgrade", "--context", "--check", '{"action":{"op":"verify","id":"all"}}')
        replace = (*args, "--config", '{"gap":10}')
        update = (*args, "--set-config", "gap", "10")
        before = self.store.read_bytes()
        removal = json.loads(self.call(*replace))
        self.assertEqual(removal["removed_config_fields"], ["recovery_id"])
        review = json.loads(self.call(*update))
        self.assertEqual(review["set_config"], "gap")
        self.assertNotIn("removed_config_fields", review)
        self.assertEqual(review["target_config"], sha256(b'{"gap": 10, "recovery_id": "restore-1"}').hexdigest())
        self.assertIn("approval", self.call(*replace, "--approve", review["approval"], error=True))
        self.assertEqual(self.store.read_bytes(), before)
        self.call(*update, "--approve", review["approval"])
        self.assertIn("already active", self.call(*args, "--set-config", "gap", " 10 ", error=True))
        raw = host.encode({"action": self.other})
        self.assertIn("missing reviewed", self.call("submit", "old", "--context", data=raw, error=True))
        self.assertIn("approval", self.call(*replace, "--approve", removal["approval"], error=True))
        rollback = json.loads(self.call("rollback", "--context"))
        self.call("rollback", "--context", "--approve", rollback["approval"])
        with closing(host.connect(self.store, readonly=True)) as db:
            self.assertEqual(host.snapshot(db)[1], b'{"gap": 5, "recovery_id": "restore-1"}')

    def test_a_new_recovery_id_expires_the_previous_contract_at_the_same_path(self):
        self.sources = self.checked
        self.change_gap(5, recovery_id="restore-1")
        lookup = host.encode({"action": {"op": "get", "id": "second"}})
        seen = json.loads(self.call("submit", "look", "--context", data=lookup))
        backup = self.folder / "backup.sqlite"
        shutil.copyfile(self.store, backup)
        intent = host.encode({"action": self.other, "contract": seen["contract"]})
        prior = self.call("submit", "late", "--context", data=intent)
        self.assertEqual(json.loads(prior)["result"]["event"], "booked")
        self.store.rename(self.folder / "original.sqlite")
        backup.rename(self.store)
        self.change_gap(5, recovery_id="restore-2")
        before = self.store.read_bytes()
        self.assertIn("store and policy", self.call("submit", "late", "--context", data=intent, error=True))
        self.assertEqual(self.store.read_bytes(), before)
        now = json.loads(self.call("submit", "fresh", "--context", data=lookup))
        self.assertNotEqual(now["contract"], seen["contract"])
        self.assertEqual(now["result"]["event"], "missing")

    def test_checked_policy_impact_and_mica_tests(self):
        self.check_policy_tests(self.checked, "CheckedPolicy", [
            "require_review_after_restore", "keep_gap_and_ticket_checks", "review_gap_after_cancellation",
            "move_keeps_the_original_on_conflict",
        ])

    def test_context_distinguishes_a_text_reply_from_a_review(self):
        entry = self.folder / "main.mica"
        entry.write_text("""needs stdin;
record Config { start: int = 0 }
record Input { state: [int], config: Config, request: int, contract: text, reviewing: bool }
record Decision { state: [int], result: [text], review: text = "" }
fn main(x: Input) -> Decision {
    if x.request == 1 { return Decision { state: x.state, result: ["compatible"] }; }
    if x.request == 2 {
        return Decision { state: x.state, result: ["ok"], review: "compatible" };
    }
    return Decision { state: x.state, result: [], review: "compatible" };
}
""")
        self.store = self.folder / "text.sqlite"
        self.sources = [entry]
        source = entry.read_text()
        for old, new, field in [
            ("contract: text", "contract: int", "contract"),
            ("reviewing: bool", "reviewing: text", "reviewing"),
            ("result: [text]", "result: text", "result"),
            ('review: text = ""', "review: bool", "review"),
        ]:
            # Keep each variant well typed even with a different output record.
            header = source.split("fn main")[0].replace(old, new)
            entry.write_text(header + 'fn main(x: Input) -> Decision { fail "never run"; }')
            problem = self.call("init", "--context", error=True)
            self.assertIn(field, problem)
            self.assertIn("with --context", problem)
            self.assertFalse(self.store.exists())
        entry.write_text(source)
        self.call("init", "--context")
        reply = self.call("submit", "text", "--context", data=b"1")
        self.assertEqual(json.loads(reply)["result"], "compatible")
        before = self.store.read_bytes()
        change = ("upgrade", "--context", "--config", '{"start":1}', "--check")
        for value in ("1", "2"):
            self.assertIn("without a reply", self.call(*change, value, error=True))
        for value in (b"2", b"3"):
            problem = self.call("submit", "mixed", "--context", data=value, error=True)
            self.assertIn("without a review", problem)
        self.assertFalse(json.loads(self.call(*change, "3"))["applied"])
        self.assertEqual(self.store.read_bytes(), before)


class Upgrades(StoreCase):
    proposal = ('upgrade', '--check', '{"op":"verify","id":"all"}', '--config', '{"gap":15}')

    def setUp(self):
        super().setUp()
        self.old = self.sources
        self.target = [self.old[0].parent / "checked/main.mica", *self.old[1:]]
        self.prepare_store()

    def preview(self, *args):
        before = self.store.read_bytes()
        result = json.loads(self.call(*args))
        self.assertFalse(result["applied"])
        self.assertEqual(self.store.read_bytes(), before)
        return result["approval"]

    def activate(self, key):
        result = json.loads(self.call(*self.proposal, "--approve", key))
        self.assertTrue(result["applied"])
        return result["revision"]

    def gap_probe(self):
        # Check the same two diagnostics even if another test fails first in the live suite.
        suite = self.folder / "gap.mica"
        suite.write_text("""import main;
import rules;
test check_gap {
    let a: Op = Op { op: "book", id: "a", room: "A", start: 0, end: 15 };
    let b: Op = Op { op: "book", id: "b", room: "A", start: 20, end: 30 };
    let check: Op = Op { op: "verify", id: "all" };
    let saved: Commit = main(Input { state: [a, b], config: Policy { gap: 5 }, request: check });
    let denied: Commit = main(Input { state: [a], config: Policy { gap: 6 }, request: b });
    return saved.result == "compatible"
        && denied == Commit { state: [a], result: "conflict" };
}
""")
        return suite

    def test_upgrade_conflict_identifies_the_suite_or_the_reviewed_snapshot(self):
        self.request("first", self.first, "booked", 1)
        rules = self.folder / "rules.mica"
        rules.write_text(self.target[1].read_text().replace("b.start - a.end < gap", "b.start - a.end <= gap"))
        suite = self.gap_probe()

        def conflict(selected):
            self.sources = [self.target[0], rules, self.target[2]]
            before = self.store.read_bytes()
            error = self.call(*self.proposal[:-1], '{"gap":5}', "--suite", selected, full_error=True)
            self.assertEqual(self.store.read_bytes(), before)
            self.assertNotIn("approval", error)
            return error

        actual = self.target[0].with_name("tests.mica")
        self.assertEqual(conflict(actual).get("suite_sha256"), sha256(actual.read_bytes()).hexdigest())
        synthetic = conflict(suite)
        self.sources = self.old
        self.request("late", dict(self.second, start=20, end=30), "booked", 2)
        live = conflict(suite)
        self.assertEqual(synthetic["message"], live["message"])
        self.assertEqual(json.loads(live["message"])["details"], {"prior": 1, "current": 2})
        self.assertEqual(live["review"]["revision"], 2)
        self.assertNotIn("suite_sha256", live)
        self.assertNotIn("review", synthetic)
        self.assertEqual(synthetic.get("suite_sha256"), sha256(suite.read_bytes()).hexdigest())

    def test_upgrade_tests_use_the_candidate_before_the_first_new_receipt(self):
        first = self.request("first", self.first, "booked", 1)
        suite = self.target[0].with_name("tests.mica")
        before = self.store.read_bytes()
        original = self.target[0].read_text()
        entry = self.folder / "main.mica"
        # Existing appointments are checked with the new gap, new bookings ignore it.
        entry.write_text(original.replace("apply(input.state, input.request, input.config.gap)",
                                          "apply(input.state, input.request, 0)"))
        self.sources = [entry, *self.target[1:]]
        args = (*self.proposal, "--suite", suite)
        self.preview(*self.proposal)
        error = self.call(*args, full_error=True)
        self.assertNotIn("approval", error)
        self.assertEqual(error["suite_sha256"], sha256(suite.read_bytes()).hexdigest())
        self.assertEqual(self.store.read_bytes(), before)

        probe = self.gap_probe()
        focused = self.call(*self.proposal, "--suite", probe, full_error=True)
        self.assertNotIn("approval", focused)
        self.assertEqual(focused["suite_sha256"], sha256(probe.read_bytes()).hexdigest())
        problem = json.loads(focused["message"])
        self.assertEqual(problem["code"], "E_TEST")
        self.assertIn("check_gap", problem["message"])
        condition = problem["condition"]
        self.assertEqual(condition["file"], "@suite.mica")
        self.assertIn("denied ==", probe.read_text().splitlines()[condition["line"] - 1])
        self.assertEqual(problem.get("difference_path"), ["result"])
        self.assertEqual(self.store.read_bytes(), before)

        self.sources = self.target
        proposal = json.loads(self.call(*args))
        self.assertEqual(proposal["suite_sha256"], sha256(suite.read_bytes()).hexdigest())
        self.assertEqual(proposal["suite_passed"], len(declared_tests(suite)))
        self.assertEqual(self.store.read_bytes(), before)
        key = proposal["approval"]
        self.assertEqual(json.loads(self.call(*args, "--approve", key)), dict(proposal, applied=True))
        self.assertEqual(json.loads(self.call("change-receipt", key)), dict(proposal, applied=True))
        self.assertEqual(self.saved()[2], [("first", host.encode(self.first), first)])
        self.assertEqual(self.call("submit", "first", data=host.encode(self.first)), first)
        self.sources = self.old
        self.preview("rollback")
        self.sources = self.target
        self.request("near", dict(self.second, start=29, end=45), "conflict", 2)
        self.request("far", dict(self.second, start=30, end=45), "booked", 3)

    def test_upgrade_tests_cannot_be_swapped_skipped_or_added_after_review(self):
        self.sources = self.target
        suite = self.folder / "tests.mica"
        original = self.old[0].with_name("tests.mica").read_bytes()
        suite.write_bytes(original)
        args = (*self.proposal, "--suite", suite)
        before = self.store.read_bytes()
        plain = self.preview(*self.proposal)
        key = self.preview(*args)
        self.assertNotEqual(plain, key)
        for command, wrong in [(args, plain), (self.proposal, key)]:
            self.assertIn("approval", self.call(*command, "--approve", wrong, error=True))
        self.assertIn("once", self.call(*args, "--suite", suite, error=True))
        suite.write_bytes(original + b"\n")
        self.assertIn("approval", self.call(*args, "--approve", key, error=True))
        suite.write_text("test regression { return false; }\n")
        self.assertIn("regression", self.call(*args, "--approve", key, error=True))
        suite.write_text("import absent;\ntest example { return true; }\n")
        self.assertIn("E_MODULE", self.call(*args, error=True))
        self.assertEqual(self.store.read_bytes(), before)
        suite.write_bytes(original)
        self.call(*args, "--approve", key)
        self.sources = self.old
        approval = self.preview("rollback")
        self.call("rollback", "--approve", approval)
        self.request("first", self.first, "booked", 3)

    def test_upgrade_test_bytes_and_runtime_files_are_separate(self):
        suite = self.target[0].with_name("tests.mica")
        source = bytearray(suite.read_bytes())
        expected = sha256(source).hexdigest()
        invoke = host.invoke

        def reuse(*args, **kw):
            if args[1] == "test":
                source[:] = b"test changed { return false; }"
            return invoke(*args, **kw)

        with host.application(self.target) as app, closing(host.connect(self.store)) as db:
            options = dict(check=b'{"op":"verify","id":"all"}')
            with patch.object(host, "invoke", reuse):
                report = host.change(db, app, None, suite=source, **options)
            self.assertEqual(report["suite_sha256"], expected)
            self.assertNotEqual(expected, sha256(source).hexdigest())
            self.assertFalse(app[0].with_name("tests.mica").exists())
            with self.assertRaisesRegex(host.ApplicationError, "changed") as failure:
                host.change(db, app, report["approval"], suite=source, **options)
            self.assertEqual(failure.exception.suite_sha256, sha256(source).hexdigest())
            with self.assertRaisesRegex(ValueError, "upgrade"):
                host.change(db, app, None, suite=suite.read_bytes())
            self.assertEqual(db.total_changes, 0)
        with host.application([*self.target, suite]) as app, closing(host.connect(self.store)) as db:
            with self.assertRaisesRegex(ValueError, "duplicate"):
                host.change(db, app, None, suite=suite.read_bytes(), **options)
            self.assertEqual(db.total_changes, 0)
        entry = self.folder / "main.mica"
        entry.write_text(self.target[0].read_text() + "\ntest smoke { return true; }\n")
        with host.application([entry, *self.target[1:]]) as app, closing(host.connect(self.store)) as db:
            with self.assertRaisesRegex(ValueError, "E_TEST"):
                host.change(db, app, None, suite=b"import main;", **options)
            self.assertEqual(db.total_changes, 0)

    def test_policy_and_check_match_the_bytes_actually_evaluated(self):
        self.request("first", self.first, "booked", 1)
        self.request("late", dict(self.second, start=30, end=45), "booked", 2)
        self.sources = self.target
        approved = self.preview(*self.proposal)
        config = bytearray(self.proposal[4].encode())
        check = bytearray(self.proposal[2].encode())
        original = host.evaluate

        def reuse(*args):
            result = original(*args)
            config[:] = b'{"gap":16}'
            check[:] = b'{}'
            return result

        with host.application(self.sources) as app, closing(host.connect(self.store)) as db:
            with patch.object(host, "evaluate", reuse):
                report = host.change(db, app, approved, config=config, check=check)
            self.assertTrue(report["applied"])
            self.assertEqual(host.snapshot(db)[1], b'{"gap":15}')

    def test_one_setting_keeps_other_tokens_and_uses_the_reviewed_bytes(self):
        entry = self.folder / "main.mica"
        entry.write_text("""needs stdin;
record Details { cap: int, note: text = "" }
record Config { details: Details, gap: int }
record Input { state: [int], config: Config, request: int }
record Result { state: [int], result: text }
fn main(i: Input) -> Result {
    if i.config.details.cap != 9007199254740993 { fail "wrong cap"; }
    return Result { state: i.state, result: "compatible" };
}
""")
        self.store = self.folder / "settings.sqlite"
        self.sources = [entry]
        policy = r' { "details":{"note":"房间 }, \"gap\":3", "cap":9007199254740993}, "g\u0061p" : 3 } '
        self.call("init", "--config", policy)
        expected = policy.replace(" : 3 }", " : 12 }").encode()
        raw = bytearray(b"12")
        options = dict(check=b"1", set_config=("gap", raw))
        original = host.evaluate

        def reuse(*args):
            raw[:] = b"13"
            return original(*args)

        with host.application(self.sources) as app, closing(host.connect(self.store)) as db:
            preview = host.change(db, app, None, **options)
            self.assertEqual(preview["target_config"], sha256(expected).hexdigest())
            with patch.object(host, "evaluate", reuse):
                host.change(db, app, preview["approval"], **options)
            self.assertEqual(host.snapshot(db)[1], expected)

        # Replacing the parent would silently select the default note.
        change = ("upgrade", "--check", "1", "--set-config", "details.note", '"已核对"')
        before = self.store.read_bytes()
        proposal = json.loads(self.call(*change))
        amended = expected.replace(r'"房间 }, \"gap\":3"'.encode(), '"已核对"'.encode())
        self.assertEqual(proposal["set_config"], "details.note")
        self.assertEqual(proposal["target_config"], sha256(amended).hexdigest())
        self.assertNotIn("removed_config_members", proposal)
        parent = '{"cap":9007199254740993}'
        replace = ("upgrade", "--check", "1", "--set-config", "details", parent)
        warning = json.loads(self.call(*replace))
        self.assertEqual(warning["removed_config_members"], {"details": {"note": True}})
        self.assertIn("approval", self.call(*replace, "--approve", proposal["approval"], error=True))
        for path in ("details..note", "missing.note", "details.cap.note", ".note", "details."):
            self.call(*change[:-2], path, '"other"', error=True)
        self.assertEqual(self.store.read_bytes(), before)
        applied = self.call(*change, "--approve", proposal["approval"])
        self.assertEqual(self.call("change-receipt", proposal["approval"]), applied)
        with closing(host.connect(self.store, readonly=True)) as db:
            self.assertEqual(host.snapshot(db)[1], amended)
        self.call("rollback", "--approve", self.preview("rollback"))
        with closing(host.connect(self.store, readonly=True)) as db:
            self.assertEqual(host.snapshot(db)[1], expected)

    def test_setting_rejects_ambiguous_input_and_stale_approval(self):
        self.sources = self.target
        args = self.proposal[:3]
        change = (*args, "--set-config", "gap", "15")
        approved = self.preview(*change)
        before = self.store.read_bytes()
        self.assertIn("E_INPUT", self.call(*args, "--set-config", "gap", "-0", error=True))
        for extra in [("--set-config", "gap", "1.5"), ("--set-config", "gap", "9223372036854775808"),
                      ("--set-config", "gap", '1,"gap":2'), ("--set-config", "gap.x", "1"),
                      ("--set-config", "unknown", "0"), ("--set-config", "gap", "true"),
                      (*change[3:], "--config", "{}"), (*change[3:], *change[3:])]:
            self.call(*args, *extra, error=True)
        self.assertEqual(self.store.read_bytes(), before)
        self.sources = self.old
        self.request("first", self.first, "booked", 1)
        self.sources = self.target
        self.assertIn("approval", self.call(*change, "--approve", approved, error=True))
        self.call(*change, "--approve", self.preview(*change))
        with closing(host.connect(self.store, readonly=True)) as db:
            self.assertEqual(host.snapshot(db)[1], b'{"gap":15}')
        self.store = self.folder / "duplicate.sqlite"
        self.call("init", "--config", r'{"gap":3,"g\u0061p":5}')
        self.assertIn("duplicate", self.call(*change, error=True))

    def test_present_does_not_mean_still_admissible(self):
        self.request("late", dict(self.second, start=15, end=30), "booked", 1)
        self.request("early", self.first, "booked", 2)
        before = self.store.read_bytes()
        self.sources = self.target
        self.assertIn("conflict", self.call(*self.proposal, error=True))
        self.assertEqual(self.store.read_bytes(), before)
        self.sources = self.old
        self.request("lookup", {"op": "get", "id": "first"}, "present", 2)

    def test_conflict_positions_refer_to_the_reviewed_state(self):
        other = dict(self.first, id="unrelated", room="other-room")
        late = dict(self.second, start=15, end=30, id="private-late")
        last = dict(self.second, start=30, end=45, id="private-last")
        for i, op in enumerate([other, late, self.first, last], 1):
            self.request(str(i), op, "booked", i)

        def conflict(revision, prior, current):
            self.sources = self.target
            before = self.store.read_bytes()
            error = self.call(*self.proposal, full_error=True)
            self.assertEqual(self.store.read_bytes(), before)
            self.assertNotIn("approval", error)
            for text in ("private-", "unrelated", "other-room"):
                self.assertNotIn(text, json.dumps(error))
            issue = json.loads(error["message"])
            self.assertEqual((issue["code"], issue["message"]), ("E_REJECT", "conflict"))
            self.assertEqual(issue["details"], {"prior": prior, "current": current})
            with closing(host.connect(self.store, readonly=True)) as db:
                state = db.execute("SELECT state FROM snapshot").fetchone()[0]
            self.assertEqual(error["review"]["revision"], revision)
            self.assertEqual(error["review"]["state"], sha256(state).hexdigest())
            return error["review"]

        original = conflict(4, 2, 3)
        self.sources = self.old
        self.request("cancel", {"op": "cancel", "id": other["id"]}, "cancelled", 5)
        self.assertNotEqual(conflict(5, 1, 2), original)
        self.sources = self.old
        self.request("release", {"op": "cancel", "id": late["id"]}, "cancelled", 6)
        self.sources = self.target
        self.assertEqual(self.activate(self.preview(*self.proposal)), 7)

    def test_rejected_review_keeps_its_original_snapshot(self):
        self.request("first", self.first, "booked", 1)
        self.request("next", dict(self.second, start=15, end=30), "booked", 2)
        original = host.evaluate

        def cancel_between_read_and_check(*args):
            self.request("cancel", {"op": "cancel", "id": "first"}, "cancelled", 3)
            return original(*args)

        with host.application(self.target) as app, closing(host.connect(self.store, readonly=True)) as db:
            state = host.snapshot(db)[3]
            with patch.object(host, "evaluate", cancel_between_read_and_check):
                with self.assertRaises(host.ReviewError) as failure:
                    host.change(db, app, None, check=self.proposal[2].encode(),
                                config=self.proposal[4].encode())
            self.assertEqual(json.loads(str(failure.exception))["details"], {"prior": 1, "current": 2})
            self.assertEqual(failure.exception.review, {"revision": 2, "state": sha256(state).hexdigest()})
            self.assertEqual(host.snapshot(db)[2], 3)
        self.sources = self.target
        self.preview(*self.proposal)

    def test_upgrade_and_guarded_return_to_exact_previous_deployment(self):
        result = self.request("first", self.first, "booked", 1)
        self.request("late", dict(self.second, start=30, end=45), "booked", 2)
        old = self.saved()
        self.sources = self.target
        approval = self.preview(*self.proposal)
        self.assertEqual(self.activate(approval), 3)
        self.assertEqual(self.saved(), (3, *old[1:]))
        self.assertEqual(self.call("submit", "first", data=host.encode(self.first)), result)
        self.call("submit", "first", data=host.encode(self.second), error=True)
        self.call(*self.proposal, "--approve", approval, error=True)
        self.call("rollback", error=True)
        self.sources = self.old
        self.call("submit", "other", data=host.encode(self.second), error=True)
        key = self.preview("rollback")
        self.assertEqual(json.loads(self.call("rollback", "--approve", key))["revision"], 4)
        self.assertEqual(self.saved(), (4, *old[1:]))
        self.request("middle", dict(self.first, start=15, end=30, id="third"), "booked", 5)

    def test_conflicting_instructions_cannot_select_the_last_approval(self):
        reply = self.request("first", self.first, "booked", 1)
        self.sources = self.target
        five = self.preview(*self.proposal[:3], "--config", '{"gap":5}')
        fifteen = self.preview(*self.proposal)
        self.assertNotEqual(five, fifteen)
        before = self.store.read_bytes()
        self.call(*self.proposal, "--approve", five, error=True)
        for extra in [("--config", '{"gap":5}'), ("--check", '{"op":"get","id":"all"}'),
                      ("--approve", five), ("--approve", fifteen)]:
            message = self.call("upgrade", *extra, *self.proposal[1:], "--approve", fifteen, error=True)
            self.assertIn(extra[0], message)
        self.assertEqual(self.store.read_bytes(), before)
        self.call("change-receipt", fifteen, error=True)
        self.assertEqual(self.activate(fifteen), 2)
        change = self.call("change-receipt", fifteen)
        self.sources = self.old
        back = self.preview("rollback")
        before = self.store.read_bytes()
        self.call("rollback", "--approve", fifteen, "--approve", back, error=True)
        self.assertEqual(self.store.read_bytes(), before)
        self.call("change-receipt", back, error=True)
        self.call("rollback", "--approve", back)
        self.assertEqual(self.call("change-receipt", fifteen), change)
        self.assertEqual(self.call("receipt", "first", data=host.encode(self.first)), reply)
        self.assertEqual(self.saved()[:2], (3, [self.first]))

    def test_rollback_cannot_ignore_a_replacement_configuration(self):
        self.sources = self.target
        self.activate(self.preview(*self.proposal))
        self.sources = self.old
        back = self.preview("rollback")
        before = self.store.read_bytes()
        with host.application(self.old) as app, closing(host.connect(self.store)) as db:
            for approval in (None, back):
                with self.assertRaisesRegex(ValueError, "configuration"):
                    host.change(db, app, approval, config=b'{"gap":5}')
            self.assertEqual(db.total_changes, 0)
            self.assertIsNone(host.change_receipt(db, back))
        self.assertEqual(self.store.read_bytes(), before)
        self.call("rollback", "--approve", back)

    def test_same_target_does_not_identify_the_committed_approval(self):
        self.sources = self.target
        update = (*self.proposal[:3], "--set-config", "gap", "15")
        full = json.loads(self.call(*self.proposal))
        field = json.loads(self.call(*update))
        self.assertEqual(full["target_config"], field["target_config"])
        key = field["approval"]
        self.assertNotEqual(full["approval"], key)
        before = self.store.read_bytes()
        self.assertIn("no committed change", self.call("change-receipt", key, error=True))
        self.assertEqual(self.store.read_bytes(), before)
        answer = self.call(*update, "--approve", key)
        self.assertEqual(json.loads(answer), dict(field, applied=True))
        self.assertIn("already active", self.call(*self.proposal, "--approve", full["approval"], error=True))
        reader = self.folder / "reader/examples/transactions/host.py"
        reader.parent.mkdir(parents=True)
        shutil.copyfile(host.__file__, reader)
        before = self.store.read_bytes()
        self.assertEqual(self.call("change-receipt", key, program=reader), answer)
        self.call("change-receipt", full["approval"], error=True)
        self.call("change-receipt", key[:12], error=True)
        self.call("receipt", key, data=b"{}", error=True)
        self.assertEqual(self.store.read_bytes(), before)
        self.sources = self.old
        back = self.preview("rollback")
        restored = self.call("rollback", "--approve", back)
        # Client request IDs and change approvals have independent histories.
        booked = self.request(key, self.first, "booked", 3)
        before = self.store.read_bytes()
        self.assertEqual(self.call("receipt", key, data=host.encode(self.first)), booked)
        self.assertEqual(self.call("change-receipt", key), answer)
        self.assertEqual(self.call("change-receipt", back), restored)
        self.assertEqual(self.store.read_bytes(), before)

    def test_only_the_winning_change_has_a_receipt(self):
        self.sources = self.target
        field = (*self.proposal[:3], "--set-config", "gap", "15")
        winner = self.preview(*field)
        pending = self.preview(*self.proposal)
        original = host.evaluate
        replies = []

        def competing_approval(*args):
            reviewed = original(*args)
            replies.append(self.call(*field, "--approve", winner))
            return reviewed

        with host.application(self.sources) as app, closing(host.connect(self.store)) as db:
            with patch.object(host, "evaluate", competing_approval):
                with self.assertRaisesRegex(ValueError, "changed during review"):
                    host.change(db, app, pending, check=self.proposal[2].encode(),
                                config=self.proposal[4].encode())
            self.assertEqual(db.total_changes, 0)
            self.assertIsNone(host.change_receipt(db, pending))
            self.assertEqual([host.change_receipt(db, winner)], replies)
            self.assertEqual(host.snapshot(db)[1:], (b'{"gap":15}', 1, b"[]", 0))

    def test_stale_approval_and_intervening_receipt(self):
        self.request("first", self.first, "booked", 1)
        self.sources = self.target
        approval = self.preview(*self.proposal)
        for change in [(*self.proposal[:-1], '{"gap":14}'),
                       ("upgrade", "--check", '{"id":"all","op":"verify"}', *self.proposal[3:])]:
            self.assertIn("approval", self.call(*change, "--approve", approval, error=True))
        self.sources = self.old
        self.request("late", dict(self.second, start=30, end=45), "booked", 2)
        self.sources = self.target
        self.assertIn("approval", self.call(*self.proposal, "--approve", approval, error=True))
        self.activate(self.preview(*self.proposal))
        self.sources = self.old
        back = self.preview("rollback")
        self.sources = self.target
        near = dict(self.first, start=15, end=20, id="third")
        # The same conflict can be observed or committed. Only a receipt closes rollback.
        self.assertEqual(json.loads(self.call("observe", data=host.encode(near))),
                         {"revision": 3, "observation": "conflict"})
        self.sources = self.old
        self.assertEqual(self.preview("rollback"), back)
        self.sources = self.target
        self.request("near", near, "conflict", 3)
        self.sources = self.old
        before = self.store.read_bytes()
        self.call("rollback", "--approve", back, error=True)
        self.assertEqual(self.store.read_bytes(), before)

    def test_untrusted_result_cannot_rewrite_state(self):
        self.request("first", self.first, "booked", 1)
        before = self.store.read_bytes()
        entry = self.folder / "main.mica"
        self.sources = [entry, *self.old[1:]]
        code = self.target[0].read_text()
        for edited in [code.replace('verify(input.state, input.config.gap)', '[]'),
                       code.replace('"compatible"', '"booked"')]:
            entry.write_text(edited)
            self.assertIn("compatible", self.call(*self.proposal, error=True))
        self.assertEqual(self.store.read_bytes(), before)

    def seat_change(self):
        # Independent expectation, including key order in Mica's stored JSON.
        def fingerprint(booking):
            data = json.dumps([booking], sort_keys=True, separators=(",", ":")).encode()
            return sha256(data).hexdigest()

        rules = self.folder / "rules.mica"
        rules.write_text(self.old[1].read_text().replace(
            "end: int = -1 }", "end: int = -1, seats: int = 1 }").replace(
            "if entry.room", 'if entry.seats < 1 { fail "invalid seats"; }\n    if entry.room'))
        self.sources = [self.target[0], rules, self.old[2]]
        return fingerprint(self.first), fingerprint(dict(self.first, seats=1))

    def test_state_change_requires_independent_bytes_in_both_directions(self):
        raw = host.encode(self.first)
        reply = self.request("first", self.first, "booked", 1)
        old = self.saved()
        source, target = self.seat_change()
        before = self.store.read_bytes()
        self.assertIn("exact current state", self.call(*self.proposal, error=True))
        for wrong in [(target, source), (source, source), (source, "0" * 64)]:
            self.assertIn("state", self.call(*self.proposal, "--migrate-state", *wrong, error=True))
        upgrade = (*self.proposal, "--migrate-state", source, target)
        preview = json.loads(self.call(*upgrade))
        self.assertEqual((preview["state"], preview["target_state"]), (source, target))
        self.assertEqual(before, self.store.read_bytes())
        self.call(*self.proposal, "--approve", preview["approval"], error=True)
        self.call(*self.proposal, "--migrate-state", target, source, "--migrate-state", source, target,
                  "--approve", preview["approval"], error=True)
        self.assertEqual(self.store.read_bytes(), before)
        applied = json.loads(self.call(*upgrade, "--approve", preview["approval"]))
        self.assertEqual(applied, dict(preview, applied=True))
        self.assertEqual(self.saved(), (2, [dict(self.first, seats=1)], old[2]))
        self.assertEqual(self.call("submit", "first", data=raw), reply)
        self.call("submit", "first", data=host.encode(dict(self.first, seats=1)), error=True)
        self.sources = self.old
        self.call("rollback", error=True)
        self.call("rollback", "--migrate-state", source, target, error=True)
        back = ("rollback", "--migrate-state", target, source)
        self.call(*back, "--approve", preview["approval"], error=True)
        rollback = self.preview(*back)
        before = self.store.read_bytes()
        self.call("rollback", "--migrate-state", source, target, *back[1:], "--approve", rollback, error=True)
        self.assertEqual(self.store.read_bytes(), before)
        restored = self.call(*back, "--approve", rollback)
        self.assertEqual(self.saved(), (3, *old[1:]))
        self.assertEqual(self.call("change-receipt", rollback), restored)
        self.assertEqual(json.loads(self.call("change-receipt", preview["approval"])), applied)
        self.assertEqual(self.call("submit", "first", data=raw), reply)
        self.request("next", dict(self.second, start=15, end=30), "booked", 4)
        self.check_ticket_conversion(reply)

    def check_ticket_conversion(self, first_reply):
        # The restored list now contains two adjacent bookings and no ticket numbers.
        old = self.saved()
        expected = [{"issued": 2, "live": [
            {"ticket": 1, "booking": self.first},
            {"ticket": 2, "booking": dict(self.second, start=15, end=30)},
        ]}]

        def fingerprint(state):
            return sha256(json.dumps(state, sort_keys=True, separators=(",", ":")).encode()).hexdigest()

        source, target = fingerprint(old[1]), fingerprint(expected)
        tickets = self.old[0].parent / "tickets"
        shared = [tickets / "calendar.mica", self.old[1]]
        self.sources = [tickets / "checked/main.mica", *shared]
        program = self.folder / "main.mica"
        shutil.copyfile(tickets / "number/main.mica", program)
        converter = ("--convert-with", program, *shared)
        review = ("--context", "--check", '{"action":{"op":"verify","id":"all"}}')
        limits = ("--config", '{"gap":0,"recovery_id":"first-numbering"}')
        pins = ("--migrate-state", source, target)
        change = ("upgrade", *converter, *review, *limits, *pins)
        before = self.store.read_bytes()
        self.assertIn("E_INPUT", self.call("upgrade", *review, *limits, *pins, error=True))
        self.assertIn("migration", self.call("upgrade", *converter, *review, *limits, error=True))
        self.assertIn("migration", self.call(*change[:-1], "unreviewed", error=True))
        self.assertIn("only once", self.call("upgrade", *converter, *converter, *review, *limits, *pins,
                                             error=True))
        self.assertIn("target", self.call(*change[:-1], "0" * 64, error=True))
        self.assertIn("conflict", self.call("upgrade", *converter, *review, "--config", '{"gap":1}',
                                            *pins, error=True))
        preview = json.loads(self.call(*change))
        with host.application([program, *shared]) as (_, identity):
            self.assertEqual(preview["converter"], sha256(identity).hexdigest())
        self.assertEqual(preview["target_state"], target)
        original = program.read_bytes()
        program.write_bytes(original.replace(b"issued = issued + 1", b"issued = issued + 2"))
        self.assertIn("target", self.call(*change, "--approve", preview["approval"], error=True))
        program.write_bytes(original + b"\n// another build\n")
        self.assertIn("approval", self.call(*change, "--approve", preview["approval"], error=True))
        program.write_bytes(original)
        self.assertEqual(self.store.read_bytes(), before)
        applied = self.call(*change, "--approve", preview["approval"])
        self.assertEqual(json.loads(applied), dict(preview, applied=True))
        self.assertEqual(self.saved(), (old[0] + 1, expected, old[2]))
        self.assertEqual(self.call("receipt", "first", "--match-retry", data=host.encode(self.first)), first_reply)
        self.sources = self.old
        back = ("rollback", "--migrate-state", target, source)
        self.call(*back, "--approve", self.preview(*back))
        self.assertEqual(self.saved(), (old[0] + 2, *old[1:]))
        self.assertEqual(self.call("change-receipt", preview["approval"]), applied)

    def test_migration_cannot_cross_a_new_receipt(self):
        self.request("first", self.first, "booked", 1)
        source, target = self.seat_change()
        upgrade = (*self.proposal, "--migrate-state", source, target)
        stale = self.preview(*upgrade)
        candidate = self.sources
        self.sources = self.old
        self.request("old-read", {"op": "get", "id": "first"}, "present", 1)
        self.sources = candidate
        self.assertIn("approval", self.call(*upgrade, "--approve", stale, error=True))
        self.call(*upgrade, "--approve", self.preview(*upgrade))
        self.sources = self.old
        back = ("rollback", "--migrate-state", target, source)
        stale = self.preview(*back)
        self.sources = candidate
        self.request("new-read", {"op": "get", "id": "first"}, "present", 2)
        self.sources = self.old
        before = self.store.read_bytes()
        self.call(*back, "--approve", stale, error=True)
        self.assertEqual(self.store.read_bytes(), before)
        self.sources = candidate
        self.request("bad", dict(self.second, seats=0), "invalid", 2)
        self.request("two", dict(self.second, start=30, end=45, seats=2), "booked", 3)
        self.assertEqual([row["seats"] for row in self.saved()[1]], [1, 2])

    def test_migration_uses_one_snapshot_through_both_checks(self):
        self.request("first", self.first, "booked", 1)
        source, target = self.seat_change()
        key = self.preview(*self.proposal, "--migrate-state", source, target)
        opts = dict(check=self.proposal[2].encode(), config=self.proposal[4].encode())
        original = host.evaluate
        reads = []

        def between_checks(entry, state, *args):
            reads.append(sha256(state).hexdigest())
            result = original(entry, state, *args)
            if len(reads) == 1:
                self.sources = self.old
                self.request("cancel", {"op": "cancel", "id": "first"}, "cancelled", 2)
            return result

        with host.application(self.sources) as app, closing(host.connect(self.store)) as db:
            with patch.object(host, "evaluate", between_checks):
                with self.assertRaisesRegex(ValueError, "changed during review"):
                    host.change(db, app, key, state_change=(source, target), **opts)
                with self.assertRaisesRegex(ValueError, "source state"):
                    host.change(db, app, key, state_change=(source, target), **opts)
            self.assertEqual(reads, [source, target])
            self.assertEqual(db.total_changes, 0)
            self.assertEqual(host.snapshot(db)[2:], (2, b"[]", 2))

    def test_migrated_state_must_survive_a_second_check(self):
        entry = self.folder / "main.mica"
        entry.write_text("""needs stdin;
record Policy {}
record Input { state: [int], config: Policy, request: int }
record Commit { state: [int], result: text }
fn main(x: Input) -> Commit {
    return Commit { state: append(x.state, x.request), result: "compatible" };
}
""")
        self.sources = [entry]
        before = self.store.read_bytes()
        amount = "9007199254740993"
        empty = sha256(b"[]").hexdigest()
        expected = sha256(b"[9007199254740993]").hexdigest()
        error = self.call("upgrade", "--check", amount, "--migrate-state", empty, expected, error=True)
        self.assertIn("stable", error)
        self.assertEqual(self.store.read_bytes(), before)

        # The same diagnostic can come from either main.mica. Only the host
        # knows which deployment was running and which state it received.
        converter = self.folder / "convert" / "main.mica"
        converter.parent.mkdir()
        convert = f"fn main(rows: [int]) -> [int] {{ return append(rows, checked({amount})); }}"
        review = """record Policy {}
record Input { state: [int], config: Policy, request: int }
record Commit { state: [int], result: text }
fn main(x: Input) -> Commit {
    for n in x.state {
        if checked(n) != x.request { fail "wrong amount"; }
    }
    return Commit { state: x.state, result: "compatible" };
}
"""
        change = ("upgrade", "--convert-with", converter, "--check", amount,
                  "--migrate-state", empty, expected)
        messages = []
        for stage, program, state in [("converter", converter, empty), ("target", entry, expected)]:
            for path, body in [(converter, convert), (entry, review)]:
                limit = int(amount) - (path == program)
                path.write_text(f"""needs stdin;
fn checked(n: int) -> int {{
    if n > {limit} {{ fail "outside quota"; }}
    return n;
}}
{body}
""")
            problem = self.call(*change, full_error=True)
            messages.append(problem["message"])
            self.assertEqual(json.loads(problem["message"])["code"], "E_REJECT")
            with host.application([program]) as (_, identity):
                self.assertEqual(problem.get("migration"), {
                    "stage": stage, "deployment": sha256(identity).hexdigest(), "state": state,
                })
            self.assertEqual(self.store.read_bytes(), before)
        self.assertEqual(messages[0], messages[1])

    def test_approval_binds_store_and_actual_rule_module(self):
        booking = dict(self.first, start=750, end=780)
        self.request("booking", booking, "booked", 1)
        self.sources = self.target
        approval = self.preview(*self.proposal)
        original = self.store
        self.store = self.folder / "other.sqlite"
        shutil.copyfile(original, self.store)
        self.assertIn("approval", self.call(*self.proposal, "--approve", approval, error=True))
        self.store = original
        raw = self.store.read_bytes()
        rules = self.folder / "rules.mica"
        self.sources = [self.target[0], rules, self.target[2]]
        code = self.target[1].read_text()
        rules.write_text(code.replace("entry.end > 1440", "entry.end > 900"))
        self.assertIn("approval", self.call(*self.proposal, "--approve", approval, error=True))
        rules.write_text(code.replace("entry.end > 1440", "entry.end > 720"))
        self.assertIn("invalid", self.call(*self.proposal, error=True))
        self.assertEqual(self.store.read_bytes(), raw)

        for legacy in (False, True):
            with self.subTest(legacy=legacy):
                self.store = self.folder / ("legacy.sqlite" if legacy else "plain.sqlite")
                self.check_recreated_store(booking, legacy)

    def check_recreated_store(self, booking, legacy):
        def create(key):
            self.sources = self.old
            if legacy:
                # Original two-table layout, before plain stores had an instance ID.
                self.store.touch(exist_ok=False)
                with host.application(self.old) as (_, identity), closing(host.connect(self.store)) as db:
                    db.execute("CREATE TABLE snapshot (id INTEGER PRIMARY KEY, deployment BLOB, "
                               "config BLOB, revision INTEGER, state BLOB)")
                    db.execute("CREATE TABLE receipts (id TEXT PRIMARY KEY, request BLOB, response BLOB)")
                    db.execute("INSERT INTO snapshot VALUES(1,?,?,0,?)", (identity, b"{}", b"[]"))
                self.assertIn("no persistent store ID", self.call("store-id", error=True))
            else:
                self.prepare_store()
            first = self.request(key, booking, "booked", 1)
            self.sources = self.target
            return first

        # Same path, state, revision and receipt count, but a different history.
        create("first")
        approval = self.preview(*self.proposal)
        self.activate(approval)
        self.sources = self.old
        undo = self.preview("rollback")
        self.store.rename(self.store.with_suffix(".retired"))
        first = create("different")
        before = self.store.read_bytes()
        self.assertIn("approval", self.call(*self.proposal, "--approve", approval, error=True))
        self.assertEqual(self.store.read_bytes(), before)
        self.activate(self.preview(*self.proposal))
        with closing(host.connect(self.store, readonly=True)) as db:
            identity = host.store_id(db, required=True)
        self.sources = self.old
        before = self.store.read_bytes()
        self.assertIn("approval", self.call("rollback", "--approve", undo, error=True))
        self.assertEqual(self.store.read_bytes(), before)
        self.call("rollback", "--approve", self.preview("rollback"))
        self.assertEqual(self.request("different", booking, "booked", 1), first)
        with closing(host.connect(self.store, readonly=True)) as db:
            self.assertEqual(host.store_id(db, required=True), identity)

    def test_policy_guard_outlives_other_rooms_but_follows_the_original_receipt(self):
        self.request("first", self.first, "booked", 1)
        self.sources = self.target
        report = json.loads(self.call(*self.proposal))
        self.assertEqual(self.activate(report["approval"]), 2)
        policy = ("--if-policy", report["target"], report["target_config"])
        self.check_policy_at_another_store(report["store"], policy)
        self.request("elsewhere", dict(self.first, id="other", room="B"), "booked", 3)
        near = host.encode(dict(self.second, start=20, end=30))
        original = self.call("submit", "near", *policy, data=near)
        self.assertEqual(json.loads(original), {
            "revision": 3, "result": "conflict",
            "if_policy": {"deployment": policy[1], "config": policy[2]},
        })
        change = (*self.proposal[:-1], '{"gap":5}')
        next_rule = json.loads(self.call(*change))
        self.call(*change, "--approve", next_rule["approval"])
        current = ("--if-policy", next_rule["target"], next_rule["target_config"])
        before = self.store.read_bytes()
        self.assertEqual(self.call("submit", "near", *policy, data=near), original)
        self.assertEqual(self.call("receipt", "near", *policy, data=near), original)
        self.assertEqual(self.call("receipt", "near", *policy, "--unguarded", data=near), original)
        self.assertEqual(self.call("receipt", "near", data=near), original)
        self.assertEqual(self.call("receipt", "near", "--match-retry", *policy, data=near), original)
        self.assertIn("policy", self.call("receipt", "near", "--match-retry", data=near, error=True))
        for args in [("submit", "late", *policy), ("submit", "near", *current),
                     ("submit", "near"), ("receipt", "near", *current),
                     ("receipt", "first", *policy), ("submit", "late", *policy, *current)]:
            raw = host.encode(self.first) if args[1] == "first" else near
            self.assertIn("policy", self.call(*args, data=raw, error=True))
        self.assertEqual(self.store.read_bytes(), before)
        self.preview("rollback")
        accepted = self.call("submit", "late", *current, "--if-revision", "4", data=near)
        self.assertEqual(json.loads(accepted)["result"], "booked")
        self.assertEqual(self.call("receipt", "late", *current, "--if-revision", "4", data=near), accepted)
        self.assertEqual(self.call("receipt", "late", *current, data=near), accepted)
        self.assertEqual(self.call("receipt", "late", "--if-revision", "4", data=near), accepted)
        self.assertIn("revision", self.call("receipt", "late", *current, "--unguarded", data=near, error=True))
        before = self.store.read_bytes()
        exact = ("receipt", "late", "--match-retry")
        self.assertIn("revision", self.call(*exact, *current, data=near, error=True))
        self.assertIn("policy", self.call(*exact, "--if-revision", "4", data=near, error=True))
        self.assertEqual(self.call(*exact, *current, "--if-revision", "4", data=near), accepted)
        self.assertEqual(self.store.read_bytes(), before)

    def check_policy_at_another_store(self, selected, policy):
        # Same deployment, policy and revision. Only the intended room is busy.
        original, self.store = self.store, self.folder / "other.sqlite"
        self.sources = self.old
        self.prepare_store()
        self.request("first", dict(self.first, room="B"), "booked", 1)
        self.sources = self.target
        self.assertEqual(self.activate(self.preview(*self.proposal)), 2)
        pin = ("--expect-store", selected)
        request = ("submit", "queued", *policy, "--if-revision", "2")
        raw = host.encode(self.second)
        before = self.store.read_bytes()
        self.assertIn("store", self.call(*request, *pin, data=raw, error=True))
        self.assertEqual(self.store.read_bytes(), before)
        other = self.call(*request, data=raw)
        self.assertEqual(json.loads(other)["result"], "booked")
        for args in (request, ("receipt", "queued", *policy)):
            self.assertIn("store", self.call(*args, *pin, data=raw, error=True))
        self.store = original
        answer = self.call(*request, *pin, data=raw)
        self.assertEqual(json.loads(answer)["result"], "conflict")
        self.assertEqual(self.call("receipt", "queued", *pin, data=raw), answer)
        self.assertEqual(self.call(*request, data=raw), answer)

    def test_policy_guard_pins_both_digests_before_evaluation(self):
        self.sources = self.target
        report = json.loads(self.call(*self.proposal))
        self.activate(report["approval"])
        pair = [report["target"], report["target_config"]]
        raw = host.encode(self.first)
        original = host.evaluate

        def reuse(*args):
            pair[:] = ["0" * 64, "1" * 64]
            return original(*args)

        with host.application(self.sources) as app, closing(host.connect(self.store)) as db:
            with patch.object(host, "evaluate") as execute:
                for value in [[], "bad", [1, pair[1]], ["f" * 63, pair[1]], pair[::-1],
                              ["0" * 64, pair[1]], [pair[0], "1" * 64]]:
                    with self.assertRaisesRegex(ValueError, "policy"):
                        host.submit(db, app, "new", raw, if_policy=value)
                execute.assert_not_called()
                self.assertEqual(db.total_changes, 0)
            expected = tuple(pair)
            with patch.object(host, "evaluate", reuse):
                saved = host.submit(db, app, "new", raw, if_policy=pair)
            self.assertEqual(host.replay(db, "new", raw, None, if_policy=expected), saved)
            with self.assertRaisesRegex(ValueError, "policy"):
                host.receipt(db, "new", raw, if_policy=pair)

    def test_same_program_policy_change_invalidates_an_in_flight_request(self):
        self.sources = self.target
        initial = (*self.proposal[:-1], '{"gap":0}')
        key = self.preview(*initial)
        self.call(*initial, "--approve", key)
        self.request("first", self.first, "booked", 2)
        key = self.preview(*self.proposal)
        original = host.evaluate

        def after_compute(*args):
            pending = original(*args)
            self.assertEqual(pending[1], "booked")
            self.activate(key)
            return pending

        close = dict(self.second, start=15, end=30)
        with host.application(self.sources) as app, closing(host.connect(self.store)) as db:
            with patch.object(host, "evaluate", after_compute):
                with self.assertRaisesRegex(ValueError, "deployment"):
                    host.submit(db, app, "second", host.encode(close))
            self.assertEqual(db.total_changes, 0)
        self.request("second", close, "conflict", 3)

    def test_new_receipt_between_check_and_activation(self):
        self.request("first", self.first, "booked", 1)
        self.sources = self.target
        key = self.preview(*self.proposal)
        original = host.evaluate

        def after_review(*args):
            verified = original(*args)
            self.sources = self.old
            self.request("lookup", {"op": "get", "id": "first"}, "present", 1)
            return verified

        with host.application(self.target) as app, closing(host.connect(self.store)) as db:
            with patch.object(host, "evaluate", after_review):
                with self.assertRaisesRegex(ValueError, "changed during review"):
                    host.change(db, app, key, check=self.proposal[2].encode(),
                                config=self.proposal[4].encode())
            self.assertEqual(db.total_changes, 0)
        self.request("late", dict(self.second, start=15, end=30), "booked", 2)

    def test_new_deployment_receipt_cannot_approve_an_old_proposal(self):
        self.request("first", self.first, "booked", 1)
        self.sources = self.target
        approval = self.preview(*self.proposal)
        original = host.evaluate
        close = dict(self.second, start=15, end=30)

        def after_compute(*args):
            pending = original(*args)
            self.activate(approval)
            self.request("second", close, "conflict", 2)
            return pending

        with host.application(self.old) as app, closing(host.connect(self.store)) as db:
            with patch.object(host, "evaluate", after_compute):
                with self.assertRaisesRegex(ValueError, "deployment"):
                    host.submit(db, app, "second", host.encode(close))
            self.assertEqual(db.total_changes, 0)

    def test_old_proposal_cannot_commit_across_upgrade(self):
        self.request("first", self.first, "booked", 1)
        self.sources = self.target
        approval = self.preview(*self.proposal)
        original = host.evaluate

        def before_commit(*args):
            pending = original(*args)
            self.assertEqual(pending[1], "booked")
            self.activate(approval)
            return pending

        raw = host.encode(dict(self.second, start=15, end=30))
        with host.application(self.old) as app, closing(host.connect(self.store)) as db:
            with patch.object(host, "evaluate", before_commit):
                with self.assertRaisesRegex(ValueError, "deployment"):
                    host.submit(db, app, "second", raw)
        self.assertEqual(len(self.saved()[2]), 1)
        self.assertEqual(json.loads(self.call("submit", "second", data=raw)),
                         {"revision": 2, "result": "conflict"})


def parallel():
    # Each case owns its temporary directory. Keep the host patches and all
    # steps of each transaction test together in one interpreter.
    suite = unittest.defaultTestLoader.loadTestsFromModule(sys.modules[__name__])
    names = [test.id().removeprefix("__main__.") for group in suite for test in group]
    if not names or len(names) != len(set(names)):
        raise SystemExit("expected a nonempty list of distinct application tests")
    # The three longest upgrade checks landed on the same worker. Start one
    # per worker, then distribute all other cases in discovery order.
    long_cases = {
        Upgrades.test_approval_binds_store_and_actual_rule_module.__qualname__,
        Upgrades.test_policy_guard_outlives_other_rooms_but_follows_the_original_receipt.__qualname__,
        Upgrades.test_state_change_requires_independent_bytes_in_both_directions.__qualname__,
    }
    names.sort(key=lambda name: name not in long_cases)
    with ExitStack() as stack:
        children = []
        for i in range(min(3, len(names))):
            out = stack.enter_context(tempfile.TemporaryFile())
            command = [sys.executable, __file__, *names[i::3]]
            proc = stack.enter_context(subprocess.Popen(command, stdout=out, stderr=subprocess.STDOUT))
            children.append((proc, out))
        # Drain every group in order, including failures after the first one.
        failed = False
        for proc, out in children:
            if proc.wait():
                failed = True
            out.seek(0)
            shutil.copyfileobj(out, sys.stderr.buffer)
        return int(failed)


if __name__ == "__main__":
    if sys.argv[1:] == ["--parallel"]:
        sys.exit(parallel())
    unittest.main(verbosity=2)

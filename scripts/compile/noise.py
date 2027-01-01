"""Measure repeatability of one Mica compiler build. Only the temporary copy has timers."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import shutil
from statistics import median
import subprocess
import tempfile

ROOT = Path(__file__).resolve().parents[2]
SAMPLE = Path("examples/apps/decision/main.mica")
INPUT = "3712a3030e921f47a123ddb84aaba2f89648682dba000dff3d25ae55cebf1163"
ORDERS = ("AABBA", "ABBAA", "BBAAB", "BAABB")
COLUMNS = ("first", "second", "later", "five", "sixteen", "total")


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def insert(path, anchor, before, after=""):
    text = path.read_text()
    if text.count(anchor) != 1:
        raise ValueError(f"review the compiler probe in {path.name}")
    path.write_text(text.replace(anchor, before + anchor + after))


def prepare(root, mode):
    files = [".cargo/config.toml", "Cargo.toml", "Cargo.lock", "engine/Cargo.toml",
             "examples/control/Cargo.toml", "examples/control/control.rs", "examples/triage.mica", SAMPLE]
    files.extend(f.relative_to(ROOT) for f in (ROOT / "src").rglob("*.rs"))
    for file in files:
        (root / file).parent.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(ROOT / file, root / file)
    if digest(root / SAMPLE) != INPUT:
        raise ValueError("review the single-module fixture before collecting samples")

    module = root / "src/app/mod.rs"
    start = "let start = std::time::Instant::now();"
    finish = "start.elapsed().as_nanos() as u64"
    if mode == "plan":
        # The fixture has exactly one embedded query. Catch a missing or second compilation.
        with module.open("a") as f:
            f.write("\nthread_local! { static PLAN: std::cell::Cell<Option<u64>> = const { std::cell::Cell::new(None) }; }\n")
        insert(root / "src/app/check.rs",
               'let template = mica_runtime::Template::compile(query)\n'
               '                        .map_err(|e| src.0.error("E_SCAN", e.to_string()))?;',
               start + "\n", f"\nlet ns = {finish}; assert!(super::PLAN.replace(Some(ns)).is_none());")
        start, finish = "", 'PLAN.take().expect("expected one plan")'

    insert(module, "        let project = self.load()?;", f"""
        if self.action == Mode::Check {{
            let src = fs::read_to_string(&self.entry).unwrap();
            let mut rows = Vec::with_capacity(48);
            for _ in 0..48 {{
                let mut project = Project::default();
                project.bytes = src.len();
                let text = std::hint::black_box(src.as_str());
                {start}
                project.parse("main.mica", text)?;
                project.check()?;
                let ns = {finish};
                rows.push(ns);
                std::hint::black_box(&project);
            }}
            return Ok(json!(rows));
        }}
""")


def measure(exe, root):
    output = subprocess.check_output(
        ["mica", "app", "check", SAMPLE, "--allow", "stdin"], executable=exe, cwd=root)
    ns = json.loads(output)
    if not isinstance(ns, list) or len(ns) != 48 or any(type(t) is not int or t <= 0 for t in ns):
        raise ValueError("expected 48 positive compiler times in nanoseconds")
    return ns


def metrics(ns):
    return ns[0], ns[1], median(ns[1:]), sum(ns[:5]), sum(ns[:16]), sum(ns)


def summarize(groups):
    # Each group has one observation for every (preceding file, current file) pair.
    same, switched, builds, order_effect = [], [], [], []
    for group in groups:
        order = group["order"]
        cells = {order[j-1:j+1]: metrics(group["ns"][j]) for j in range(1, 5)}
        aa, ab, ba, bb = (cells[k] for k in ("AA", "AB", "BA", "BB"))
        same.extend((aa, bb))
        switched.extend((ab, ba))
        cols = list(zip(aa, ab, ba, bb, strict=True))
        builds.append([(ab + bb - aa - ba) / 2 for aa, ab, ba, bb in cols])
        order_effect.append([(ab + ba - aa - bb) / 2 for aa, ab, ba, bb in cols])

    def medians(values):
        return dict(zip(COLUMNS, map(median, zip(*values, strict=True)), strict=True))

    return dict(same_ns=medians(same), switch_ns=medians(switched),
                median_b_minus_a_ns=medians(builds), median_switch_minus_same_ns=medians(order_effect))


def collect(root, mode):
    prepare(root, mode)
    tools = {}
    for name in "AB":
        target = root.parent / name
        subprocess.run(["cargo", "build", "--offline", "--locked", "--release",
                        "--bin", "mica", "--jobs", "4", "--target-dir", target], cwd=root, check=True)
        tools[name] = target / "release/mica"
    hashes = {k: digest(f) for k, f in tools.items()}
    if hashes["A"] != hashes["B"] or os.path.samefile(*tools.values()):
        raise ValueError(f"expected independent byte-identical builds, got {hashes}")

    first_use = {k: measure(f, root) for k, f in tools.items()}
    groups = []
    for i in range(4):
        for order in ORDERS[i:] + ORDERS[:i]:
            samples = [measure(tools[k], root) for k in order]
            groups.append(dict(order=order, ns=samples))
    if hashes != {k: digest(f) for k, f in tools.items()}:
        raise ValueError("compiler changed during measurement")
    return dict(mode=mode, source_sha256=INPUT, builds=hashes, first_use_ns=first_use,
                groups=groups, **summarize(groups))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("mode", choices=["whole", "plan"])
    parser.add_argument("--scratch", type=Path, required=True, help="existing directory for both clean builds")
    args = parser.parse_args()
    with tempfile.TemporaryDirectory(dir=args.scratch.resolve(strict=True)) as tmp:
        report = collect(Path(tmp) / "source", args.mode)
    print(json.dumps(report))


if __name__ == "__main__":
    main()

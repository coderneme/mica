"""Measure Mica compiler repeatability or compare two local source trees. Only the temporary copy has timers."""
import argparse
from contextlib import contextmanager
import hashlib
import json
import os
from pathlib import Path
import platform
import shutil
from statistics import mean, median
import subprocess
import tempfile

ROOT = Path(__file__).resolve().parents[2]
SAMPLE = Path("examples/apps/decision/main.mica")
INPUT = "3712a3030e921f47a123ddb84aaba2f89648682dba000dff3d25ae55cebf1163"
ORDERS = ("AABBA", "ABBAA", "BBAAB", "BAABB")
MODES = ("whole", "plan", "prepared")
COLUMNS = ("first", "second", "later", "five", "sixteen", "total")
WINDOWS = ((2, 5), (6, 16), (17, 24), (25, 48), (17, 48), (2, 16), (2, 48))


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def add_workspace_args(parser):
    parser.add_argument("--scratch", type=Path, required=True, help="existing directory for temporary builds")
    parser.add_argument("--fixed-path", action="store_true",
                        help="create and remove SCRATCH/mica-compile, which must not already exist")
    parser.add_argument("--remap-source", action="store_true",
                        help="remap the temporary source root and report the code digest on arm64 macOS")


def build_env(root, remap):
    if not remap:
        return None
    if platform.system() != "Darwin" or platform.machine() != "arm64":
        raise ValueError("source remapping requires macOS on arm64")
    if "RUSTFLAGS" in os.environ or "CARGO_ENCODED_RUSTFLAGS" in os.environ:
        raise ValueError("source remapping requires a build without custom Rust flags")
    if "\x1f" in str(root):
        raise ValueError("source path contains the Cargo flag separator")
    # Apply to the engine dependency as well. Pass one flag even for paths with spaces.
    return dict(os.environ, CARGO_ENCODED_RUSTFLAGS=f"--remap-path-prefix={root}=.")


def sections(path):
    listing = subprocess.check_output(["otool", "-l", path], text=True)
    for section in listing.split("\nSection\n")[1:]:
        fields = dict(line.split()[:2] for line in section.splitlines()[:5])
        yield (fields["segname"], fields["sectname"], int(fields["addr"], 0),
               int(fields["offset"], 0), int(fields["size"], 0))


def code_digest(path):
    # Diagnostic only. Always keep the full executable digest for pairing.
    for segment, name, _, offset, length in sections(path):
        if (segment, name) == ("__TEXT", "__text"):
            data = path.read_bytes()[offset:offset + length]
            if length > 0 and len(data) == length:
                return hashlib.sha256(data).hexdigest()
    raise ValueError("missing or incomplete Mach-O code section")


def target_difference(left, right):
    # Changing Cargo's output path can change the file outside its sections.
    layout = list(sections(left))
    a, b = left.read_bytes(), right.read_bytes()
    if len(a) != len(b) or layout != list(sections(right)):
        raise ValueError("target directories produced different sizes or section layouts")
    if not any((s, n) == ("__TEXT", "__text") and pos and size for s, n, _, pos, size in layout):
        raise ValueError("missing Mach-O code section")
    for segment, name, _, pos, size in layout:
        if pos and (pos + size > len(a) or a[pos:pos + size] != b[pos:pos + size]):
            raise ValueError(f"target directories changed {segment},{name}")
    return sum(x != y for x, y in zip(a, b, strict=True))


@contextmanager
def workspace(scratch, fixed_path):
    parent = scratch.resolve(strict=True)
    if not fixed_path:
        with tempfile.TemporaryDirectory(dir=parent) as tmp:
            yield Path(tmp)
        return

    # Source paths can survive in the binary. Repeat the path with fresh files each time.
    root = parent / "mica-compile"
    root.mkdir(mode=0o700)
    try:
        yield root
    finally:
        shutil.rmtree(root)


def insert(path, anchor, before, after=""):
    text = path.read_text()
    if text.count(anchor) != 1:
        raise ValueError(f"review the compiler probe in {path.name}")
    path.write_text(text.replace(anchor, before + anchor + after))


def prepare(root, mode, source=ROOT, *, inputs=None):
    files = [".cargo/config.toml", "Cargo.toml", "Cargo.lock", "engine/Cargo.toml",
             "examples/control/Cargo.toml", "examples/control/control.rs", "examples/triage.mica", SAMPLE]
    files.extend(f.relative_to(source) for f in (source / "src").rglob("*.rs"))
    for file in files:
        (root / file).parent.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(source / file, root / file)
    if digest(root / SAMPLE) != INPUT:
        raise ValueError("review the single-module fixture before collecting samples")

    if inputs is not None:
        inputs.update((str(f), digest(root / f)) for f in files)
    module = root / "src/app/mod.rs"
    start = "let start = std::time::Instant::now();"
    finish = "start.elapsed().as_nanos() as u64"
    if mode in ("plan", "prepared", "stages"):
        # The fixture has exactly one embedded query. Catch a missing or second compilation.
        with module.open("a") as f:
            f.write("\nthread_local! { static PLAN: std::cell::Cell<Option<u64>> = const { std::cell::Cell::new(None) }; }\n")
        check = root / "src/app/check.rs"
        stop = f"\nlet ns = {finish}; assert!(super::PLAN.replace(Some(ns)).is_none());"
        if "prepared.get_or_init(|| template);" in check.read_text():
            if mode == "prepared":
                insert(check, "let template = self\n                        .queries\n"
                       "                        .prepare(query)", start + "\n")
                insert(check, "prepared.get_or_init(|| template);", "", stop)
            else:
                # The CLI owns a fresh template. Stop before boxing it, just
                # as in the previous compiler where the check compiled it.
                insert(module, "let template = mica_runtime::Template::compile(query)?;",
                       start + "\n", stop.replace("super::PLAN", "PLAN"))
        else:
            insert(check,
                   'let template = mica_runtime::Template::compile(query)\n'
                   '                        .map_err(|e| src.0.error("E_SCAN", e.to_string()))?;',
                   start + "\n", "" if mode == "prepared" else stop)
            if mode == "prepared":
                insert(check, "prepared.get_or_init(|| Box::new(template));", "", stop)
        plan = 'PLAN.take().expect("expected one plan")'
        if mode == "stages":
            # Stop the outer clock before retrieving the nested measurement.
            finish = f"({finish}, parsed, {plan})"
        else:
            start, finish = "", plan

    # The CLI now owns the entry source for later signature lookup.
    # Include the transfer in the timed parse. Reuse only the input string.
    spans = "project.sources.insert(file, src);" in module.read_text()
    retain = 'project.sources.insert("main.mica".to_owned(), src);' if spans else ""
    recover = 'src = project.sources.remove("main.mica").unwrap();' if spans else ""
    parse = 'project.parse("main.mica", text)?;'
    if spans:
        parse += "\n                " + retain
    insert(module, "        let project = self.load()?;", f"""
        if self.action == Mode::Check {{
            let {"mut " if spans else ""}src = fs::read_to_string(&self.entry).unwrap();
            let mut rows = Vec::with_capacity(48);
            for _ in 0..48 {{
                let mut project = Project::default();
                project.bytes = src.len();
                let text = std::hint::black_box(src.as_str());
                {start}
                {parse}
                project.check()?;
                let ns = {finish};
                rows.push(ns);
                std::hint::black_box(&project);
                {recover}
            }}
            return Ok(json!(rows));
        }}
""")
    if mode == "stages":
        insert(module, parse, "",
               "\nlet parsed = start.elapsed().as_nanos() as u64;")


def measure(exe, root, *, stages=False):
    output = subprocess.check_output(
        ["mica", "app", "check", SAMPLE, "--allow", "stdin"], executable=exe, cwd=root)
    rows = json.loads(output)
    if not stages:
        return checked_times(rows)
    whole, parse, plan = [checked_times(list(col)) for col in zip(*rows, strict=True)]
    other = checked_times([t - p - q for t, p, q in zip(whole, parse, plan, strict=True)])
    return dict(whole=whole, parse=parse, plan=plan, other_check=other)


def checked_times(ns):
    if not isinstance(ns, list) or len(ns) != 48 or any(type(t) is not int or t <= 0 for t in ns):
        raise ValueError("expected 48 positive compiler times in nanoseconds")
    return ns


def metrics(ns):
    return ns[0], ns[1], median(ns[1:]), sum(ns[:5]), sum(ns[:16]), sum(ns)


def summarize(groups):
    # Each group has one observation for every (preceding file, current file) pair.
    same, switched, builds, order_effect = [], [], [], []
    same_delta, switch_delta = [], []
    first_excess = {"A": [], "B": []}
    windows = {bounds: [] for bounds in WINDOWS}
    for group in groups:
        order, samples = group["order"], group["ns"]
        if order not in ORDERS or len(samples) != len(order):
            raise ValueError("expected five processes covering AA, AB, BA and BB")
        for ns in samples:
            checked_times(ns)
        cells = {order[j-1:j+1]: samples[j] for j in range(1, 5)}
        ordered = [cells[k] for k in ("AA", "AB", "BA", "BB")]
        # Sum within a process before pairing. Subtracting two medians can reverse the sign.
        for (start, end), differences in windows.items():
            aa, ab, ba, bb = (sum(ns[start - 1:end]) for ns in ordered)
            differences.append((ab + bb - aa - ba) / 2)
        aa, ab, ba, bb = map(metrics, ordered)
        # Subtract each process's own later median. Keep the target file
        # fixed when comparing the two predecessors, even for different builds.
        for target, repeat, change in (("A", aa, ba), ("B", bb, ab)):
            repeat_gap = repeat[0] - repeat[2]
            switch_gap = change[0] - change[2]
            first_excess[target].append((repeat_gap, switch_gap, switch_gap - repeat_gap))
        same.extend((aa, bb))
        switched.extend((ab, ba))
        cols = list(zip(aa, ab, ba, bb, strict=True))
        # Compare B with A separately after repeats and after switches.
        # A single balanced average can hide opposite effects.
        same_delta.append([bb - aa for aa, _, _, bb in cols])
        switch_delta.append([ab - ba for _, ab, ba, _ in cols])
        builds.append([(ab + bb - aa - ba) / 2 for aa, ab, ba, bb in cols])
        order_effect.append([(ab + ba - aa - bb) / 2 for aa, ab, ba, bb in cols])

    def medians(values, columns=COLUMNS):
        return dict(zip(columns, map(median, zip(*values, strict=True)), strict=True))

    center = medians(builds)
    deviations = [[abs(x - center[key]) for key, x in zip(COLUMNS, row, strict=True)]
                  for row in builds]
    paired = {f"{start}-{end}": dict(median_b_minus_a_ns=median(ds),
                                     faster=sum(d < 0 for d in ds), slower=sum(d > 0 for d in ds),
                                     tied=ds.count(0))
              for (start, end), ds in windows.items()}
    gaps = {key: medians(rows, ("same", "switch", "switch_minus_same"))
            for key, rows in first_excess.items()}
    return dict(same_ns=medians(same), switch_ns=medians(switched), paired_windows=paired,
                first_minus_later_ns=gaps,
                median_b_minus_a_ns=center, mad_b_minus_a_ns=medians(deviations),
                median_b_minus_a_same_ns=medians(same_delta),
                median_b_minus_a_switch_ns=medians(switch_delta),
                median_switch_minus_same_ns=medians(order_effect))


def summarize_stages(groups):
    parts = ("whole", "parse", "plan", "other_check")
    summaries = {}
    for part in parts:
        summaries[part] = summarize([dict(order=g["order"], ns=[s[part] for s in g["ns"]])
                                     for g in groups])

    # Compare each first compilation with one real later compilation. Picking a
    # different median for each phase would break the sum of the differences.
    gaps = {"same": [], "switch": []}
    for group in groups:
        order = group["order"]
        for prev, cur, sample in zip(order[:-1], order[1:], group["ns"][1:], strict=True):
            mid = sorted(range(1, 48), key=sample["whole"].__getitem__)[23]
            row = [sample[k][0] - sample[k][mid] for k in parts]
            if row[0] != sum(row[1:]):
                raise ValueError("inconsistent compiler phase times")
            gaps["same" if prev == cur else "switch"].append(row)
    excess = {key: dict(zip(parts, map(mean, zip(*rows, strict=True)), strict=True))
              for key, rows in gaps.items()}
    return dict(by_stage=summaries, mean_excess_ns=excess)


def file_use(root, tools, expected):
    # In each block every observation has the same preceding executable.
    # Change just the path, switch to a used file, or try a fresh copy twice.
    aliases = {}
    for name, exe in tools.items():
        alias = exe.with_name("twin")
        alias.hardlink_to(exe)
        aliases[name] = alias

    # S = same, L = hard link, N = other build, F/R = first/repeat of one new file.
    blocks = []
    for i, order in enumerate(("SLNF", "LFSN", "FNLS", "NSFL")):
        anchors = ("AB", "BA") if i % 2 == 0 else ("BA", "AB")
        for a, b in anchors:
            anchor = tools[a]
            fresh = root.parent / f"new{len(blocks)}"
            shutil.copy2(anchor, fresh)
            if digest(fresh) != expected or any(fresh.samefile(f) for f in tools.values()):
                raise ValueError("expected a distinct byte-identical copy")
            files = dict(S=anchor, L=aliases[a], N=tools[b], F=fresh, R=fresh)
            runs = []
            for key in order + "R":
                runs.append(dict(case=key, before_ns=measure(anchor, root),
                                 ns=measure(files[key], root)))
            if digest(fresh) != expected:
                raise ValueError("copy changed during measurement")
            blocks.append(dict(anchor=a, runs=runs))

    def contrasts(left, right):
        rows = []
        for block in blocks:
            samples = {r["case"]: metrics(r["ns"]) for r in block["runs"]}
            rows.append([x - y for x, y in zip(samples[left], samples[right], strict=True)])
        return dict(zip(COLUMNS, map(median, zip(*rows, strict=True)), strict=True))

    return dict(blocks=blocks, alias_minus_same_ns=contrasts("L", "S"),
                switch_minus_same_ns=contrasts("N", "S"),
                fresh_minus_repeat_ns=contrasts("F", "R"),
                repeat_minus_switch_ns=contrasts("R", "N"))


def crossed_summary(groups, part=None):
    # A/B share one target path, C/D the other. Hold the predecessor mix
    # fixed for each file. Compute contrasts before taking any medians.
    rows = {"B-A": [], "D-C": [], "average": [], "difference": []}
    for group in groups:
        order, samples = group["order"], group["ns"]
        cells = {}
        for prev, cur, sample in zip(order[:-1], order[1:], samples[1:], strict=True):
            ns = checked_times(sample if part is None else sample[part])
            cells[prev, cur] = (*metrics(ns), sum(ns[5:16]), sum(ns[16:]))
        if len(order) != 17 or set(cells) != {(p, t) for p in "ABCD" for t in "ABCD"}:
            raise ValueError("expected all sixteen predecessor pairs")

        for a, b in ("AB", "CD"):
            deltas = [[y - x for x, y in zip(cells[p, a], cells[p, b], strict=True)] for p in "ABCD"]
            rows[f"{b}-{a}"].append(list(map(mean, zip(*deltas, strict=True))))
        pairs = list(zip(rows["B-A"][-1], rows["D-C"][-1], strict=True))
        rows["average"].append([(x + y) / 2 for x, y in pairs])
        rows["difference"].append([y - x for x, y in pairs])
    keys = (*COLUMNS, "6-16", "17-48")
    return {k: dict(zip(keys, map(median, zip(*v, strict=True)), strict=True)) for k, v in rows.items()}


def collect(root, mode, *, compare_files=False, remap_source=False, target_control=False, baseline=None):
    stages = mode == "stages"
    if stages and compare_files:
        raise ValueError("stages requires balanced groups, omit --file-use")
    if target_control and (compare_files or platform.system() != "Darwin" or platform.machine() != "arm64"):
        raise ValueError("target control requires arm64 macOS and balanced groups")
    if baseline is not None and compare_files:
        raise ValueError("source comparison requires balanced groups")
    crossed = baseline is not None and target_control
    sources = {}
    if baseline is None:
        prepare(root, mode)
    env = build_env(root, remap_source)
    tools = {}
    # Reverse the build order for the second target path.
    build_order = "ABDC" if crossed else "AB"
    for name in build_order:
        if baseline is None:
            target = root.parent / ("alternate-build-target" if target_control and name == "B" else name)
        else:
            # Start each compiler from scratch at the same source and target paths.
            root.mkdir()
            revision = "A" if name in "AC" else "B"
            inputs = {}
            prepare(root, mode, baseline if revision == "A" else ROOT, inputs=inputs)
            if sources.setdefault(revision, inputs) != inputs:
                raise ValueError("compiler inputs changed between target paths")
            target = root / ("alternate-build-target" if name in "CD" else "target")
        subprocess.run(["cargo", "build", "--offline", "--locked", "--release",
                        "--bin", "mica", "--jobs", "4", "--target-dir", target], cwd=root, env=env, check=True)
        tools[name] = target / "release/mica"
        if target_control or baseline is not None:
            # Keep the launch paths the same length and copy both files alike.
            tools[name] = root.parent / f"run-{name}"
            shutil.copy2(target / "release/mica", tools[name])
        if baseline is not None and name != build_order[-1]:
            shutil.rmtree(root)
    hashes = {k: digest(f) for k, f in tools.items()}
    if len({(s.st_dev, s.st_ino) for s in map(os.stat, tools.values())}) != len(tools):
        raise ValueError("expected independent compiler files")
    same_source = not sources or sources["A"] == sources["B"]
    if same_source and (not target_control or crossed):
        if hashes["A"] != hashes["B"] or (crossed and hashes["C"] != hashes["D"]):
            raise ValueError(f"expected independent byte-identical builds, got {hashes}")
    if crossed:
        different = {a: target_difference(tools[a], tools[b]) for a, b in ("AC", "BD")}
    elif target_control:
        different = target_difference(tools["A"], tools["B"])

    first_use = {k: measure(f, root, stages=stages) for k, f in tools.items()}
    if crossed:
        groups = []
        # Same rotation as layout.py. Each file occupies each position once.
        for i in range(4):
            order = "".join("ABCD"[(int(j) + i) % 4] for j in "00102031121322330")
            groups.append(dict(order=order, ns=[measure(tools[k], root, stages=stages) for k in order]))
        if stages:
            results = dict(by_stage={part: dict(crossed_ns=crossed_summary(groups, part))
                                     for part in first_use["A"]})
        else:
            results = dict(crossed_ns=crossed_summary(groups))
        results["groups"] = groups
    elif compare_files:
        results = file_use(root, tools, hashes["A"])
    else:
        groups = []
        for i in range(4):
            for order in ORDERS[i:] + ORDERS[:i]:
                samples = [measure(tools[k], root, stages=stages) for k in order]
                groups.append(dict(order=order, ns=samples))
        summary = summarize_stages(groups) if stages else summarize(groups)
        results = dict(groups=groups, **summary)
    if hashes != {k: digest(f) for k, f in tools.items()}:
        raise ValueError("compiler changed during measurement")
    if sources:
        results["compiler_inputs"] = sources
    if remap_source:
        results["remap_source"] = True
    # Crossed builds already require Mach-O. Inspect their instructions
    # without changing the compiler flags to remap source locations.
    if remap_source or crossed:
        if sources:
            results["code_sha256"] = {k: code_digest(f) for k, f in tools.items()}
        else:
            results["code_sha256"] = code_digest(tools["A"])
    if target_control:
        results.update(target_control=True, differing_bytes_outside_sections=different)
    return dict(mode=mode, source_sha256=INPUT, builds=hashes, first_use_ns=first_use,
                **results)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("mode", choices=(*MODES, "stages"))
    add_workspace_args(parser)
    parser.add_argument("--file-use", action="store_true",
                        help="compare file identity and first use with a fixed predecessor per block")
    parser.add_argument("--target-control", action="store_true",
                        help="vary the Cargo target path on arm64 macOS, for both revisions with --baseline")
    parser.add_argument("--baseline", type=Path, metavar="DIR",
                        help="build a trusted local Mica tree as A and this tree as B at the same paths")
    args = parser.parse_args()
    if args.file_use and (args.target_control or args.baseline is not None):
        parser.error("--file-use cannot be combined with --target-control or --baseline")
    with workspace(args.scratch, args.fixed_path) as tmp:
        report = collect(tmp / "source", args.mode, compare_files=args.file_use,
                         remap_source=args.remap_source, target_control=args.target_control,
                         baseline=args.baseline)
    if args.fixed_path:
        report["fixed_path"] = True
    print(json.dumps(report))


if __name__ == "__main__":
    main()

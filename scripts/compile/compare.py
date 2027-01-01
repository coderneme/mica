"""Offline, process-level compiler observations for one existing Mica function."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import time

ROOT = Path(__file__).resolve().parents[2]
LANGUAGES = ("mica", "tj", "grace", "ichor", "blood")
CASES = [(0, 1), (1, 1), (2, 1), (2, 2)]
EXPECTED = ["clear", "review", "split", "review"]


def sources():
    # Keep the Mica function verbatim. The surrounding entry points only
    # supply the same four tiny examples and collect their results.
    app = (ROOT / "examples/apps/decision/main.mica").read_text()
    start = app.index("fn classify(")
    function = app[start:app.index("\n}", start) + 2]
    calls = [f"classify({hits}, {limit})" for hits, limit in CASES]
    yield "mica", "main.mica", (
        "needs stdin;\n\n" + function + "\n\n"
        "fn main(input: int) -> [text] {\n    return [" + ", ".join(calls) + "];\n}\n"
    )
    yield "tj", "main.tj", (
        'fn classify(hits, limit) {\n'
        '    if (hits == 0) { return "clear"; }\n'
        '    if (hits <= limit) { return "review"; }\n'
        '    return "split";\n}\n\n' +
        "".join(f"print({call});\n" for call in calls)
    )
    typed = (
        'fn classify(hits: i64, limit: i64) -> str {\n'
        '    if hits == 0 { return "clear" }\n'
        '    if hits <= limit { return "review" }\n'
        '    "split"\n}\n\n'
    )
    prints = "".join(f"    println({call})\n" for call in calls)
    yield "grace", "main.grace", typed + "fn main() {\n" + prints + "}\n"
    yield "ichor", "main.ichor", typed + "pub fn main() -> i64 {\n" + prints + "    0\n}\n"
    yield "blood", "package.blood", (
        'Package { name: "decision", entry: "decision.main", caps: [.Stdio] }\n'
    )
    yield "blood", "main.blood", (
        "namespace decision\n\n" + typed +
        "pub fn main() -> u8 needs { std.sys.Stdio } {\n    try {\n" +
        "".join(f'        std.sys.Stdio.write_out("${{{call}}}\\n")?\n' for call in calls) +
        "        0\n    } catch { _ => 1 }\n}\n"
    )


def actions(language):
    return {
        "mica": (["app", "check", "main.mica", "--allow", "stdin"], None),
        "tj": (["--no-module-cache", "--check", "main.tj"],
               ["--no-module-cache", "--compile-artifact", "product", "main.tj"]),
        "grace": (["check", "main.grace"], ["build", "main.grace", "--release", "-o", "product"]),
        "ichor": (["check", "main.ichor"], ["build", "main.ichor", "-o", "product"]),
        "blood": (["check", "--offline"], ["build", "--offline", "--release", "-o", "product"]),
    }[language]


def orders(names):
    """Rotate 0, 1, last, 2, ... and reverse to balance adjacent programs."""
    n = len(names)
    indices = [0] + [(i + 1) // 2 if i % 2 else -(i // 2) for i in range(1, n)]
    for reverse in (False, True):
        for shift in range(n):
            row = [names[(shift + i) % n] for i in indices]
            yield row[::-1] if reverse else row


def environment(folder):
    home = folder.with_name(folder.name + "-home")
    cache = home / "cache"
    cache.mkdir(parents=True, exist_ok=True)
    return dict(
        PATH=os.environ["PATH"], HOME=str(home), TMPDIR=str(home),
        LANG="en_US.UTF-8", XDG_CACHE_HOME=str(cache),
        GRACE_THREADS="4", GRACE_CACHE_DIR=str(cache / "grace"), GRACE_CACHE_TRACE="1",
        BLOOD_CACHE_DIR=str(cache / "blood"), BLOOD_JOBS="4", BLOOD_THREADS="4",
        BLOOD_WORKERS="4", BLOOD_TOOLCHAIN="local", BLOOD_TOOLCHAIN_AUTO="0",
    )


def observe(argv, cwd, env):
    # Only the child lifetime (including process creation), never validation.
    with tempfile.TemporaryFile(dir=cwd) as out, tempfile.TemporaryFile(dir=cwd) as err:
        start = time.perf_counter_ns()
        with subprocess.Popen(argv, cwd=cwd, env=env, stdin=subprocess.DEVNULL,
                              stdout=out, stderr=err) as child:
            _, status, usage = os.wait4(child.pid, 0)
            elapsed = time.perf_counter_ns() - start
            child.returncode = os.waitstatus_to_exitcode(status)
        out.seek(0)
        err.seek(0)
        stdout, stderr = out.read(), err.read()
    if child.returncode:
        sys.stderr.buffer.write(stdout + stderr)
        raise subprocess.CalledProcessError(child.returncode, argv, stdout, stderr)
    return {
        "wall_ns": elapsed,
        "cpu_us": round((usage.ru_utime + usage.ru_stime) * 1e6),
        "peak_bytes": usage.ru_maxrss * (1 if sys.platform == "darwin" else 1024),
        "exit_code": child.returncode,
        "stdout_sha256": hashlib.sha256(stdout).hexdigest(),
        "stderr_sha256": hashlib.sha256(stderr).hexdigest(),
    }, stdout, stderr


def verify(key, compiler, cwd):
    if key == "mica":
        command = [compiler, "app", "run", "main.mica", "--allow", "stdin"]
    elif key == "tj":
        command = [compiler, "--no-module-cache", "--artifact", "product"]
    else:
        command = [cwd / "product"]
    proc = subprocess.run(command, cwd=cwd, input=b"0\n", capture_output=True,
                          env=environment(cwd), check=True)
    values = json.loads(proc.stdout) if key == "mica" else proc.stdout.decode().splitlines()
    if proc.stderr or values != EXPECTED:
        raise ValueError(f"unexpected {key} result {proc.stdout!r} {proc.stderr!r}")
    return values


def prepare(folder):
    for key, filename, source in sources():
        subdir = folder / key
        subdir.mkdir(parents=True, exist_ok=True)
        (subdir / filename).write_text(source, encoding="utf-8")


def benchmark(args, folder):
    phase = args.phase
    names = LANGUAGES[1:] if phase == "build" else LANGUAGES
    tools = {k: getattr(args, k).resolve(strict=True) for k in LANGUAGES}
    hashes = {k: hashlib.sha256(t.read_bytes()).hexdigest() for k, t in tools.items()}
    fixtures = {n: hashlib.sha256(s.encode()).hexdigest() for _, n, s in sources()}
    runtime_path = args.ichor_runtime.resolve(strict=True)
    runtime = hashlib.sha256(runtime_path.read_bytes()).hexdigest()
    schedule = list(orders(names))
    observations = []
    for i in range(len(schedule)):
        prepare(folder / str(i))

    for i, order in enumerate(schedule):
        for attempt in range(2 if phase == "check" else 1):
            previous = None
            for key in order:
                cwd = folder / str(i) / key
                check, build = actions(key)
                flags = {"version": ["--version"], "check": check, "build": build}[phase]
                if key == "ichor" and phase == "build":
                    flags += ["--rt", runtime_path]
                stats, stdout, stderr = observe([tools[key], *flags], cwd, environment(cwd))
                if phase == "version":
                    stats["version"] = (stdout + stderr).decode().strip().splitlines()[0]
                if phase == "check" and key == "mica":
                    if json.loads(stdout).get("checked") is not True:
                        raise ValueError("expected a checked Mica application")
                if key == "grace":
                    stats["hit_reported"] = b"cache hit" in stderr
                stats["previous_process"] = observations[-1]["name"] if observations else None
                observations.append(dict(seq=len(observations), round=i, previous=previous,
                                         name=key, repeat=bool(attempt), **stats))
                previous = key

    # Keep all result checks outside the timed sequence. Mica has no native build.
    if phase == "build":
        for row in observations:
            key = row["name"]
            cwd = folder / str(row["round"]) / key
            output = cwd / "product"
            row["artifact_bytes"] = output.stat().st_size
            row["artifact_sha256"] = hashlib.sha256(output.read_bytes()).hexdigest()
            verify(key, tools[key], cwd)
        verify("mica", tools["mica"], folder / "0/mica")
    for key, tool in tools.items():
        if hashes[key] != hashlib.sha256(tool.read_bytes()).hexdigest():
            raise ValueError(f"compiler changed during benchmark ({key})")
    if hashlib.sha256(runtime_path.read_bytes()).hexdigest() != runtime:
        raise ValueError("Ichor runtime changed during benchmark")
    return dict(phase=phase, compilers=hashes, sources=fixtures, ichor_runtime=runtime,
                results=EXPECTED if phase == "build" else None, samples=observations)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("phase", choices=("version", "check", "build"))
    for key in (*LANGUAGES, "ichor-runtime"):
        parser.add_argument("--" + key, type=Path, required=True)
    args = parser.parse_args()
    with tempfile.TemporaryDirectory(prefix="compile-") as directory:
        doc = benchmark(args, Path(directory))
    print(json.dumps(doc, indent=2))


if __name__ == "__main__":
    main()

"""Read a pre-upgrade synthetic job after a process restart. Needs local Git history."""
import argparse
import io
import json
import os
from pathlib import Path
import shutil
import subprocess
import tarfile
import tempfile

ROOT = Path(__file__).resolve().parents[2]
BASE = "f57a14c668ac51e825480ddacd7264ba86f6a7c8"
CURRENT = ROOT / "target/release/mica"


def baseline(tmp, build_dir):
    root = tmp
    if build_dir is not None:
        root = build_dir.resolve(strict=True) / ("mica-compat-" + BASE)
        if root.is_symlink():
            raise ValueError("expected a dedicated baseline directory")
        root.mkdir(exist_ok=True)
    before = root / "source"
    target = before / "target" if build_dir is None else root / "target"
    if before.is_symlink() or target.is_symlink():
        raise ValueError("expected separate source and build directories")

    raw = subprocess.check_output(["git", "archive", BASE, ".cargo", "Cargo.lock", "Cargo.toml",
                                   "src", "engine", "examples"], cwd=ROOT)
    expected = {}
    with tarfile.open(fileobj=io.BytesIO(raw)) as files:
        for item in files:
            if item.isfile():
                path = before / item.name
                if not path.resolve().is_relative_to(before):
                    raise ValueError("unexpected archive member")
                expected[path] = files.extractfile(item).read()

    if before.exists():
        # Cargo can reuse an unchanged checkout. Never repair a different tree in place.
        present = set()
        for path in before.rglob("*"):
            if path.is_symlink():
                raise ValueError("unexpected baseline entry")
            if not path.is_dir():
                present.add(path)
        if present != expected.keys() or any(
            not path.is_file() or path.read_bytes() != data for path, data in expected.items()
        ):
            raise ValueError("baseline differs from Git, choose a fresh build directory")
    else:
        for path, data in expected.items():
            path.parent.mkdir(exist_ok=True, parents=True)
            path.write_bytes(data)
    subprocess.run(["cargo", "build", "--offline", "--release", "--locked", "--bin", "mica"],
                   cwd=before, env=dict(os.environ, CARGO_BUILD_JOBS="4",
                                        CARGO_TARGET_DIR=str(target)), check=True)
    return target / "release/mica", before / "examples/ci.jsonl"


def cross_version(tmp, build_dir=None):
    if not __debug__:
        raise RuntimeError("compatibility checks require Python assertions")
    old, sample = baseline(tmp, build_dir)
    home = tmp / "home"

    def cli(binary, *args, error=False):
        p = subprocess.run([binary, "--home", home, *args], capture_output=True, check=False)
        if error:
            assert p.returncode == 1 and not p.stdout and "conflicting" in json.loads(p.stderr)["error"]
            return
        assert p.returncode == 0, p.stderr
        return json.loads(p.stdout)

    cli(old, "init")
    fixture = home / "inputs/ci.jsonl"
    shutil.copy(sample, fixture)
    ticket = cli(old, "submit", "sample", fixture.name)
    assert ticket["state"] == "waiting"
    fixture.unlink()
    pending = cli(CURRENT, "show", "sample")
    assert pending["summary"] == ticket["summary"] and pending["request"] == ticket["request"]
    args = ["resolve", "sample", ticket["request"]]
    for first in (True, False):
        assert cli(CURRENT, *args, "approved")["committed"] is first
    cli(CURRENT, *args, "changed", error=True)
    result = cli(CURRENT, "show", "sample")
    assert result["state"] == "done" and result["answer"] == "approved"
    assert cli(old, "show", "sample") == result
    print(json.dumps(dict(base=BASE, original_input_removed=True, summary_and_request_preserved=True,
                          committed=[True, False], conflict_rejected=True, rollback_read=True)))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--build-dir", type=Path, help="existing trusted directory for the baseline Cargo build")
    args = parser.parse_args()
    with tempfile.TemporaryDirectory() as folder:
        cross_version(Path(folder).resolve(), args.build_dir)

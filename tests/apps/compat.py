"""Read a pre-upgrade synthetic job after a process restart. Needs local Git history."""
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


def cross_version(tmp):
    before = tmp / "source"
    before.mkdir()
    raw = subprocess.check_output(["git", "archive", BASE, ".cargo", "Cargo.lock", "Cargo.toml",
                                   "src", "engine", "examples"], cwd=ROOT)
    with tarfile.open(fileobj=io.BytesIO(raw)) as files:
        for item in files:
            if item.isfile():
                path = before / item.name
                if not path.resolve().is_relative_to(before):
                    raise ValueError("unexpected archive member")
                path.parent.mkdir(exist_ok=True, parents=True)
                path.write_bytes(files.extractfile(item).read())
    subprocess.run(["cargo", "build", "--offline", "--release", "--locked", "--bin", "mica"],
                   cwd=before, env=dict(os.environ, CARGO_BUILD_JOBS="4",
                                        CARGO_TARGET_DIR=str(before / "target")), check=True)
    old = before / "target/release/mica"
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
    shutil.copy(before / "examples/ci.jsonl", fixture)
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
    with tempfile.TemporaryDirectory() as folder:
        cross_version(Path(folder).resolve())

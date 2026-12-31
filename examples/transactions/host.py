"""Explicit local transaction host for a pure Mica application. Python 3.10+."""
import argparse
from contextlib import closing, contextmanager
from hashlib import sha256
import json
import os
from pathlib import Path
import re
import sqlite3
import subprocess
import sys
import tempfile

CLI = Path(__file__).resolve().parents[2] / "target/release/mica"
INPUT_LIMIT = 1 << 20
SOURCE_LIMIT = 65536


def encode(value):
    return json.dumps(value, separators=(",", ":"), ensure_ascii=False, allow_nan=False).encode()


def read_file(path, limit):
    if path.is_symlink() or not path.is_file():
        raise ValueError("expected a regular module")
    with path.open("rb") as stream:
        data = stream.read(limit + 1)
    if len(data) > limit:
        raise ValueError("source byte limit exceeded")
    return data


@contextmanager
def application(paths):
    """Stage precisely the host-selected modules, including imports, once per request."""
    if len(paths) > 32:
        raise ValueError("too many modules")
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp)
        entry = root / "main.mica"
        left = SOURCE_LIMIT
        files = {}
        for path in paths:
            name = path.name
            if not re.fullmatch(r"[A-Za-z_][A-Za-z_0-9]{0,79}\.mica", name):
                raise ValueError("invalid module name")
            data = read_file(path, left)
            with (root / name).open("xb") as out:
                out.write(data)
            files[name] = sha256(data).hexdigest()
            left -= len(data)
        if not entry.is_file():
            raise ValueError("missing main.mica")
        # Keep the host, executable and store in trusted locations.
        identity = encode(["v1", sha256(CLI.read_bytes()).hexdigest(), sorted(files.items())])
        yield entry, identity


def invoke(entry, mode, data=b""):
    proc = subprocess.run([CLI, "app", mode, entry, "--allow", "stdin"],
                          input=data, capture_output=True)
    if proc.returncode:
        raise ValueError(proc.stderr.decode().strip())
    return json.loads(proc.stdout)


def connect(path, *, readonly=False):
    if path.is_symlink() or not path.is_file():
        raise ValueError("expected an existing local store")
    mode = "ro" if readonly else "rw"
    return sqlite3.connect(path.absolute().as_uri() + "?mode=" + mode, uri=True,
                           isolation_level=None, timeout=1)


def initialize(path, app, config):
    entry, identity = app
    if len(config) > 65536:
        raise ValueError("configuration too large")
    json.loads(config.decode())
    invoke(entry, "check")
    # Reserve a fresh path. Missing stores are never initialized on submit.
    os.close(os.open(path, os.O_CREAT | os.O_EXCL | os.O_WRONLY, 0o600))
    with closing(connect(path)) as db, db:
        db.execute("BEGIN IMMEDIATE")
        db.execute("CREATE TABLE snapshot (id INTEGER PRIMARY KEY CHECK(id=1), "
                   "deployment BLOB NOT NULL, config BLOB NOT NULL, "
                   "revision INTEGER NOT NULL, state BLOB NOT NULL)")
        db.execute("CREATE TABLE receipts (id TEXT PRIMARY KEY NOT NULL, "
                   "request BLOB NOT NULL, response BLOB NOT NULL)")
        db.execute("INSERT INTO snapshot VALUES(1,?,?,0,?)", (identity, config, b"[]"))


def receipt(db, key, raw):
    found = db.execute("SELECT request,response FROM receipts WHERE id=?", (key,)).fetchone()
    if found is None:
        return None
    if found[0] != raw:
        raise ValueError("request ID already used with different bytes")
    return found[1]


def evaluate(entry, state, config, raw):
    # Embed the original JSON without normalizing duplicate keys or wide integers.
    data = b'{"state":' + state + b',"config":' + config + b',"request":' + raw + b'}'
    if len(data) > INPUT_LIMIT:
        raise ValueError("combined input exceeds app budget")
    value = invoke(entry, "run", data)
    if (not isinstance(value, dict) or set(value) != {"state", "result"}
            or not isinstance(value["state"], list)):
        raise ValueError("expected a state list and a result")
    return encode(value["state"]), value["result"]


def validate(key, raw):
    if not re.fullmatch(r"[A-Za-z0-9_-]{1,80}", key) or len(raw) > INPUT_LIMIT:
        raise ValueError("invalid request ID or size")


def submit(db, app, key, raw):
    entry, identity = app
    validate(key, raw)
    # Require a single JSON value before inserting the unchanged bytes in the envelope.
    json.loads(raw.decode())
    for _ in range(3):
        row = db.execute("SELECT deployment,config,revision,state FROM snapshot WHERE id=1").fetchone()
        if row is None or row[0] != identity:
            raise ValueError("store or deployment mismatch")
        saved = receipt(db, key, raw)
        if saved is not None:
            return saved
        _, config, revision, state = row
        updated, result = evaluate(entry, state, config, raw)
        with db:
            db.execute("BEGIN IMMEDIATE")
            # Another process may have committed after our read, even a no-op.
            saved = receipt(db, key, raw)
            if saved is not None:
                return saved
            if db.execute("SELECT revision FROM snapshot WHERE id=1").fetchone() != (revision,):
                continue
            if updated != state:
                revision += 1
                db.execute("UPDATE snapshot SET revision=?,state=? WHERE id=1", (revision, updated))
            response = encode({"revision": revision, "result": result}) + b"\n"
            if len(response) > 65536:
                raise ValueError("response exceeds host budget")
            db.execute("INSERT INTO receipts VALUES(?,?,?)", (key, raw, response))
            return response
    raise ValueError("state changed repeatedly, retry the same request ID and bytes")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    sub = parser.add_subparsers(dest="action", required=True)
    for action in ("init", "submit"):
        cmd = sub.add_parser(action)
        cmd.add_argument("store", type=Path)
        if action == "init":
            cmd.add_argument("--config", default="{}")
        else:
            cmd.add_argument("request_id")
        cmd.add_argument("sources", nargs="+", type=Path)
    history = sub.add_parser("receipt", help="read a past response from the selected store only")
    history.add_argument("store", type=Path)
    history.add_argument("request_id")
    args = parser.parse_args()
    if args.action == "receipt":
        raw = sys.stdin.buffer.read(INPUT_LIMIT + 1)
        validate(args.request_id, raw)
        with closing(connect(args.store, readonly=True)) as db:
            saved = receipt(db, args.request_id, raw)
        if saved is None:
            raise ValueError("no committed receipt for this request ID")
        sys.stdout.buffer.write(saved)
        return
    with application(args.sources) as app:
        if args.action == "init":
            initialize(args.store, app, args.config.encode())
        else:
            raw = sys.stdin.buffer.read(INPUT_LIMIT + 1)
            with closing(connect(args.store)) as db:
                response = submit(db, app, args.request_id, raw)
            sys.stdout.buffer.write(response)


if __name__ == "__main__":
    try:
        main()
    except (OSError, ValueError, sqlite3.Error, RecursionError) as error:
        print(json.dumps({"code": "E_TRANSACTION", "message": str(error)}), file=sys.stderr)
        sys.exit(1)

"""Review, run or transact with a local Mica application. Python 3.10+."""
import argparse
from contextlib import closing, contextmanager
from gettext import gettext as _
from hashlib import sha256
import json
import os
from pathlib import Path
import re
import sqlite3
import sys

CLI = Path(__file__).resolve().parents[2] / "target/release/mica"
INPUT_LIMIT = 1 << 20
RESPONSE_LIMIT = 65536
SOURCE_LIMIT = 65536
CONTEXT_VERSION = "v3"
FIELD = re.compile(r"[A-Za-z_][A-Za-z_0-9]{0,79}")


def _quoted_integer(token):
    value = int(token)
    return token if abs(value) >= 2**53 else value


class ApplicationError(ValueError):
    """A failure from the selected Mica executable. Keep the original stderr."""
    def __init__(self, message, *, quote_wide_ints=False):
        self.stderr = message
        try:
            issue = json.loads(message, parse_int=_quoted_integer if quote_wide_ints else int)
        except (ValueError, RecursionError):
            issue = None
        if (quote_wide_ints and isinstance(issue, dict) and issue.get("code") == "E_REJECT"
                and "details" in issue):
            message = encode(issue).decode()
        super().__init__(message)
        self.input_path = None
        self.output_path = None
        self.suite_sha256 = None
        self.migration = None
        if not isinstance(issue, dict) or issue.get("phase") != "runtime":
            return
        code = issue.get("code")
        if code not in ("E_INPUT", "E_OUTPUT"):
            return
        key = "input_path" if code == "E_INPUT" else "output_path"
        path = issue.get(key)
        if isinstance(path, list) and all(
            (isinstance(p, str) and FIELD.fullmatch(p)) or (type(p) is int and p >= 0)
            for p in path
        ):
            setattr(self, key, path)


class ReviewError(ValueError):
    """The diagnostic refers to this read snapshot, which may already be stale."""
    def __init__(self, error, revision, state):
        super().__init__(str(error))
        self.input_path = error.input_path if isinstance(error, ApplicationError) else None
        self.output_path = error.output_path if isinstance(error, ApplicationError) else None
        self.review = {"revision": revision, "state": sha256(state).hexdigest()}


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


def executable_digest():
    digest = sha256()
    with CLI.open("rb") as exe:
        while block := exe.read(128 * 1024):
            digest.update(block)
    return digest.hexdigest()


@contextmanager
def application(paths, *, context=False):
    """Stage precisely the host-selected modules, including imports, once per request."""
    import tempfile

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
        identity = encode([CONTEXT_VERSION if context else "v1", executable_digest(), sorted(files.items())])
        yield entry, identity


def invoke(entry, mode, data=b"", reuse_field=None, *, suite=None, expand=False, quote_errors=False):
    import subprocess

    options = [] if reuse_field is None else ["--reuse-field", reuse_field]
    if expand:
        options.append("--expand")
    if suite is not None:
        options.extend(["--suite", suite])
    grant = [] if mode == "test" else ["--allow", "stdin"]
    proc = subprocess.run([CLI, "app", mode, entry, *grant, *options],
                          input=data, capture_output=True)
    if proc.returncode:
        raise ApplicationError(proc.stderr.decode().strip(), quote_wide_ints=quote_errors)
    return json.loads(proc.stdout)


def connect(path, *, readonly=False, expected_store=None):
    """Check the selected store on the connection that will actually be used."""
    if path.is_symlink() or not path.is_file():
        raise ValueError("expected an existing local store")
    mode = "ro" if readonly else "rw"
    absolute = path.absolute()
    if os.name == "posix":
        # Escape the filesystem bytes directly. Path.as_uri can load urllib.request
        # on every fresh process, even for a local receipt lookup.
        from urllib.parse import quote_from_bytes

        uri = "file://" + quote_from_bytes(os.fsencode(absolute))
    else:
        uri = absolute.as_uri()
    db = sqlite3.connect(uri + "?mode=" + mode, uri=True, isolation_level=None, timeout=1)
    if expected_store is not None:
        try:
            if type(expected_store) is not str or store_id(db, required=True) != expected_store:
                raise ValueError("store does not match the selected ID")
        except BaseException:
            db.close()
            raise
    return db


def input_bytes(value, name, limit):
    # The caller may reuse a buffer as soon as evaluation starts. Take one snapshot
    # for validation, evaluation, approval and storage. Preserve the exact JSON bytes.
    if not isinstance(value, (bytes, bytearray)):
        raise ValueError(f"{name} must be bytes")
    if len(value) > limit:
        raise ValueError(f"{name} too large")
    return bytes(value)


def json_input(value, name, limit):
    raw = input_bytes(value, name, limit)
    json.loads(raw.decode())
    return raw


def reply_fields(context):
    if context:
        return {"state": "list", "result": "list", "review": "text"}
    return {"state": "list", "result": None}


def check_entry(entry, context):
    """Check only the fields fixed by the host. The application owns their contents."""
    report = invoke(entry, "check", reuse_field="state", expand=True)
    request = {"state": "list", "config": None, "request": None}
    if context:
        request.update(contract="text", reviewing="bool")
    mode = "with --context" if context else "without --context"
    for side, expected in (("input", request), ("output", reply_fields(context))):
        record = report[side]
        fields = record["required"] | record["defaulted"]
        name = record["type"]
        for key, kind in expected.items():
            if key not in fields:
                raise ValueError(f"{side} {name} needs {key} {mode}")
            actual = fields[key]
            if actual.startswith("["):
                actual = "list"
            if kind and actual != kind:
                raise ValueError(f"{side} {name}.{key} must be {kind} {mode}")
        # Omitted inputs can take defaults. Outputs always include every field.
        extra = (record["required"] if side == "input" else fields).keys() - expected.keys()
        if extra:
            raise ValueError(f"unexpected {side} {name}.{min(extra)} {mode}")


def initialize(path, app, config, *, check=None):
    entry, identity = app
    config = json_input(config, "configuration", 65536)
    if check is not None:
        check = json_input(check, "check", INPUT_LIMIT)
    context = uses_context(identity)
    check_entry(entry, context)
    if check is not None:
        # Use the upgrade review protocol before issuing a contract or reserving a file.
        contract = "" if context else None
        if evaluate(entry, b"[]", config, check, contract, True) != (b"[]", "compatible"):
            raise ValueError("initial review must return compatible and preserve the empty state")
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
        identify_store(db)


def _delivery(response, quote_wide_ints):
    """Render the stored answer without changing the receipt or typed state."""
    if not quote_wide_ints:
        return response

    rendered = encode(json.loads(response, parse_int=_quoted_integer)) + b"\n"
    if len(rendered) > RESPONSE_LIMIT:
        raise ValueError("quoted response exceeds host budget")
    return rendered


# A history lookup may omit a filter. A retry must match even an absent condition.
_ANY = object()


def _policy(pair):
    if pair is None:
        return None
    if isinstance(pair, list):
        pair = tuple(pair)
    if (not isinstance(pair, tuple) or len(pair) != 2
            or not all(type(v) is str and re.fullmatch(r"[0-9a-f]{64}", v) for v in pair)):
        raise ValueError("policy requires complete deployment and configuration digests")
    return {"deployment": pair[0], "config": pair[1]}


def _receipt(db, key, raw, revision, policy, quote_wide_ints):
    raw = input_bytes(raw, "request", INPUT_LIMIT)
    # SQLite can match a numeric or boolean parameter to a different text ID.
    validate(key, raw)
    found = db.execute("SELECT request,response FROM receipts WHERE id=?", (key,)).fetchone()
    if found is None:
        return None
    if found[0] != raw:
        raise ValueError("request ID already used with different bytes")
    if revision is not _ANY or policy is not _ANY:
        saved = json.loads(found[1])
        if revision is not _ANY and saved.get("if_revision") != revision:
            raise ValueError("request ID already used with a different revision condition")
        if policy is not _ANY and saved.get("if_policy") != policy:
            raise ValueError("request ID already used with a different policy condition")
    return _delivery(found[1], quote_wide_ints)


def receipt(db, key, raw, *, if_revision=_ANY, if_policy=None, quote_wide_ints=False):
    if if_revision is not _ANY:
        validate_revision(if_revision)
    policy = _ANY if if_policy is None else _policy(if_policy)
    return _receipt(db, key, raw, if_revision, policy, quote_wide_ints)


def change_receipt(db, approval):
    """Look up a committed transition. Older hosts left no such evidence."""
    if not re.fullmatch(r"[0-9a-f]{64}", approval):
        raise ValueError("expected a complete approval digest")
    if not db.execute("SELECT 1 FROM sqlite_master WHERE type='table' AND name='mica_changes'").fetchone():
        return None
    row = db.execute("SELECT response FROM mica_changes WHERE approval=?", (approval,)).fetchone()
    return row[0] if row else None


def change_response(report):
    return json.dumps(report).encode() + b"\n"


def uses_context(identity):
    version = json.loads(identity)[0]
    if version not in ("v1", CONTEXT_VERSION):
        raise ValueError("unsupported transaction context")
    return version == CONTEXT_VERSION


def identify_store(db):
    # Allocate once at creation or on the first approved transition of a
    # legacy store. Rollback and copies of the file keep the same identity.
    db.execute("CREATE TABLE IF NOT EXISTS mica_store (id INTEGER PRIMARY KEY CHECK(id=1), "
               "instance BLOB NOT NULL)")
    db.execute("INSERT OR IGNORE INTO mica_store VALUES(1,randomblob(16))")


def store_id(db, *, required=False):
    path = db.execute("PRAGMA database_list").fetchone()[2]
    if not path:
        raise ValueError("expected a file-backed store")
    encoded = os.fsencode(path)
    if not db.execute(
            "SELECT 1 FROM sqlite_master WHERE type='table' AND name='mica_store'").fetchone():
        if required:
            raise ValueError("no persistent store ID yet, review a legacy transition first")
        # A preview must stay read-only even on a store without an ID.
        # Bind its first transition to this local file, never just the path.
        info = os.stat(path)
        stamp = encode([info.st_dev, info.st_ino, info.st_ctime_ns])
        return digest(encoded + b"\0legacy\0" + stamp)
    row = db.execute("SELECT instance FROM mica_store WHERE id=1").fetchone()
    if not row or not isinstance(row[0], bytes) or len(row[0]) != 16:
        raise ValueError("missing store identity")
    return digest(encoded + b"\0" + row[0])


def contract_id(db, identity, config):
    if not uses_context(identity):
        return None
    return digest(encode([store_id(db, required=True), digest(identity), digest(config)]))


def evaluate(entry, state, config, raw, contract=None, reviewing=False, quote_errors=False):
    # Embed the original JSON without normalizing duplicate keys or wide integers.
    extra = b""
    if contract is not None:
        extra = b',"contract":' + encode(contract) + b',"reviewing":' + encode(reviewing)
    data = b'{"state":' + state + b',"config":' + config + b',"request":' + raw + extra + b'}'
    if len(data) > INPUT_LIMIT:
        raise ValueError("combined input exceeds app budget")
    # The successful result includes typed state. Only diagnostics can be
    # formatted here, before the host separates the reply from the state.
    value = invoke(entry, "run", data, "state", quote_errors=quote_errors)
    fields = reply_fields(contract is not None)
    if not isinstance(value, dict) or value.keys() != fields.keys() or not isinstance(value["state"], list):
        raise ValueError("expected a state list and a result")
    result = value["result"]
    if contract is None:
        return encode(value["state"]), result
    # A typed application answers a request or attests compatibility, never both.
    if reviewing:
        if value["review"] != "compatible" or result != []:
            raise ValueError("review must return compatible without a reply")
        return encode(value["state"]), "compatible"
    if value["review"] != "" or not isinstance(result, list) or len(result) != 1:
        raise ValueError("expected one reply without a review")
    return encode(value["state"]), result[0]


def validate(key, raw):
    if not isinstance(key, str) or not re.fullmatch(r"[A-Za-z0-9_-]{1,80}", key) or len(raw) > INPUT_LIMIT:
        raise ValueError("invalid request ID or size")


def validate_revision(if_revision):
    if if_revision is not None and (type(if_revision) is not int or not 0 <= if_revision < 2**63):
        raise ValueError("invalid state revision")


def replay(db, key, raw, if_revision, *, if_policy=None, quote_wide_ints=False):
    """A retry must repeat the complete conditions of the original request."""
    validate_revision(if_revision)
    return _receipt(db, key, raw, if_revision, _policy(if_policy), quote_wide_ints)


def _active(db, identity, previous=None):
    row = db.execute("SELECT deployment,config,revision,state FROM snapshot WHERE id=1").fetchone()
    if row is None or row[0] != identity or (previous is not None and row[1] != previous):
        raise ValueError("store or deployment mismatch")
    return row[1:]


def _guard(identity, config, revision, policy, if_revision):
    if policy is not None and policy != {"deployment": digest(identity), "config": digest(config)}:
        raise ValueError("deployment or configuration differs from the reviewed policy")
    if if_revision is not None and if_revision != revision:
        raise ValueError("state revision changed, review the current state")


def _response(reply, quote_wide_ints):
    response = encode(reply) + b"\n"
    if len(response) > RESPONSE_LIMIT:
        raise ValueError("response exceeds host budget")
    return response, _delivery(response, quote_wide_ints)


def observe(db, app, raw, *, if_revision=None, if_policy=None, quote_wide_ints=False):
    """Evaluate one snapshot without recording a receipt or authorizing a later write."""
    entry, identity = app
    validate_revision(if_revision)
    policy = _policy(if_policy)
    raw = json_input(raw, "request", INPUT_LIMIT)
    db.execute("BEGIN")
    try:
        config, revision, state = _active(db, identity)
        _guard(identity, config, revision, policy, if_revision)
        contract = contract_id(db, identity, config)
    finally:
        db.rollback()
    # Release the read snapshot before running Mica. The revision can already be stale.
    updated, result = evaluate(entry, state, config, raw, contract, False, quote_wide_ints)
    if updated != state:
        raise ValueError("observation would change state")
    reply = {"revision": revision, "observation": result}
    if contract is not None:
        reply["contract"] = contract
    return _response(reply, quote_wide_ints)[1]


def submit(db, app, key, raw, *, if_revision=None, if_policy=None, quote_wide_ints=False):
    entry, identity = app
    validate(key, raw)
    validate_revision(if_revision)
    policy = _policy(if_policy)
    raw = json_input(raw, "request", INPUT_LIMIT)

    config = None
    for _ in range(3):
        # Observe the deployment and its receipt in one read snapshot.
        with db:
            db.execute("BEGIN")
            config, revision, state = _active(db, identity, config)
            # A completed request may itself have advanced the revision.
            saved = _receipt(db, key, raw, if_revision, policy, quote_wide_ints)
            if saved is not None:
                return saved
            # Compare the active policy only for a new request. A retry
            # must match the original receipt even after a policy change.
            _guard(identity, config, revision, policy, if_revision)
        contract = contract_id(db, identity, config)
        updated, result = evaluate(entry, state, config, raw, contract, False, quote_wide_ints)
        with db:
            db.execute("BEGIN IMMEDIATE")
            # A receipt from a different deployment cannot authorize this submission.
            current = db.execute("SELECT revision FROM snapshot "
                                 "WHERE id=1 AND deployment=? AND config=?", (identity, config))
            if current.fetchone() != (revision,):
                continue
            saved = _receipt(db, key, raw, if_revision, policy, quote_wide_ints)
            if saved is not None:
                return saved
            changed = updated != state
            if changed:
                revision += 1
            reply = {"revision": revision, "result": result}
            if contract is not None:
                reply["contract"] = contract
            if if_revision is not None:
                reply["if_revision"] = if_revision
            if policy is not None:
                reply["if_policy"] = policy
            # Both representations must fit before we write anything.
            response, delivered = _response(reply, quote_wide_ints)
            if changed:
                db.execute("UPDATE snapshot SET revision=?,state=? WHERE id=1", (revision, updated))
            db.execute("INSERT INTO receipts VALUES(?,?,?)", (key, raw, response))
            return delivered
    raise ValueError("state changed repeatedly, retry the same request ID and bytes")


def snapshot(db):
    row = db.execute(
        "SELECT deployment,config,revision,state,"
        "(SELECT coalesce(max(rowid),0) FROM receipts) FROM snapshot WHERE id=1"
    ).fetchone()
    if row is None:
        raise ValueError("missing snapshot")
    return row


def digest(data):
    return sha256(data).hexdigest()


def check_state(source, target, expected):
    if expected is None:
        if source != target:
            raise ValueError("review must return compatible and the exact current state")
    elif source == target or expected != (digest(source), digest(target)):
        raise ValueError("state change does not match the expected source and target")


def previous(db, current, state_change=None):
    if db.execute("SELECT 1 FROM sqlite_master WHERE type='table' AND name='mica_previous'").fetchone():
        old = db.execute("SELECT deployment,config,revision,state,last_receipt FROM mica_previous WHERE id=1").fetchone()
        if old and old[2] + 1 == current[2] and old[4] == current[4]:
            check_state(current[3], old[3], state_change)
            return old
    raise ValueError("no unused deployment to roll back")


def _update_field(policy, name, raw):
    """Replace one JSON value, leaving every other token for Mica to check."""
    def unique(pairs):
        record = dict(pairs)
        if len(record) != len(pairs):
            raise ValueError("duplicate configuration field")
        return record

    text = policy.decode()
    record = json.loads(text, object_pairs_hook=unique)
    decoder = json.JSONDecoder()
    start, end = 0, len(text)
    path = name.split(".")
    for index, part in enumerate(path):
        if not isinstance(record, dict):
            raise ValueError("a field update needs a configuration record")
        if part not in record:
            if index + 1 != len(path):
                raise ValueError("missing parent configuration record")
            start = end = text.rindex("}", start, end)
            raw = (b"," if record else b"") + encode(part) + b":" + raw
            break
        # Keep offsets into the original text, even for escaped field names.
        cursor = start
        for field in record:
            _, cursor = decoder.raw_decode(text, text.index('"', cursor))
            start = text.index(":", cursor) + 1
            while text[start] in " \n\t\r":
                start += 1
            _, cursor = decoder.raw_decode(text, start)
            if field == part:
                end = cursor
                record = record[field]
                break
    changed = text[:start].encode() + raw + text[end:].encode()
    return input_bytes(changed, "configuration", 65536)


def _removed_fields(old, new):
    """Compare corresponding records. Array positions cannot identify the same item."""
    removed = {}
    if isinstance(old, dict) and isinstance(new, dict):
        for key in sorted(old):
            if not FIELD.fullmatch(key):
                continue
            if key not in new:
                removed[key] = True
            elif isinstance(old[key], dict):
                nested = _removed_fields(old[key], new[key])
                if nested:
                    removed[key] = nested
    return removed


def _test_upgrade(entry, suite):
    """Keep test sources outside the deployment and ordinary imports."""
    import tempfile

    with tempfile.TemporaryDirectory() as tmp:
        path = Path(tmp) / "suite.mica"
        path.write_bytes(suite)
        try:
            return invoke(entry, "test", suite=path)["suite_passed"]
        except ApplicationError as error:
            # A fixture can hit the same rejection as the stored data.
            error.suite_sha256 = digest(suite)
            raise


def change(db, app, approval, *, check=None, config=None, state_change=None, set_config=None, suite=None,
           convert_with=None):
    """Preserve state unless the host independently pins both sides of a migration."""
    if suite is not None:
        if check is None:
            raise ValueError("a test suite requires an upgrade")
        suite = input_bytes(suite, "test source", SOURCE_LIMIT)
    if check is None and config is not None:
        raise ValueError("rollback restores its saved configuration")
    if set_config is not None:
        if check is None or config is not None:
            raise ValueError("set_config requires an upgrade without a replacement configuration")
        name, raw = set_config
        if (not isinstance(name, str) or name.count(".") >= 32
                or not all(FIELD.fullmatch(part) for part in name.split("."))):
            raise ValueError("expected one configuration field name or path")
        # Whitespace around a token belongs to the existing record. Repeating
        # the same edit must not keep changing the contract by adding spaces.
        raw = json_input(raw, "field value", 65536).strip(b" \n\t\r")
    if state_change is not None:
        state_change = tuple(state_change)
    if convert_with is not None and (
        check is None or state_change is None or len(state_change) != 2
        or not all(isinstance(v, str) and re.fullmatch(r"[0-9a-f]{64}", v) for v in state_change)
    ):
        raise ValueError("a converter requires an upgrade with both migration digests")
    if check is not None:
        check = json_input(check, "check", INPUT_LIMIT)
        if config is not None:
            config = json_input(config, "configuration", 65536)
    entry, target = app
    before = snapshot(db)
    active, policy, rev, state, last = before
    if state_change is not None and (len(state_change) != 2 or state_change[0] != digest(state)):
        raise ValueError("source state changed before migration")
    if check is None:
        action = "rollback"
        old = previous(db, before, state_change)
        if old[0] != target:
            raise ValueError("provide the previous deployment")
        config, next_state = old[1], old[3]
    else:
        action = "upgrade"
        if set_config is not None:
            config = _update_field(policy, name, raw)
        elif config is None:
            config = json_input(policy, "configuration", 65536)
        if (active, policy) == (target, config):
            raise ValueError("deployment and configuration already active")
        # No active contract is issued during a read-only preview.
        contract = "" if uses_context(target) else None
        if convert_with is None:
            try:
                next_state, result = evaluate(entry, state, config, check, contract, True)
            except ValueError as error:
                raise ReviewError(error, rev, state) from error
            if result != "compatible":
                raise ValueError("review must return compatible")
        else:
            # A separate Mica program can read a layout the target no longer accepts.
            # Give it only the pinned state, never the receipts or a live contract.
            with application(convert_with) as (program, converter):
                try:
                    converted = invoke(program, "run", state)
                except ApplicationError as error:
                    error.migration = dict(stage="converter", deployment=digest(converter), state=digest(state))
                    raise
            if not isinstance(converted, list):
                raise ValueError("migration must produce a state list")
            next_state = encode(converted)
        check_state(state, next_state, state_change)
        if state_change is not None:
            # A successful conversion does not prove the new application can read its own state.
            try:
                reviewed = evaluate(entry, next_state, config, check, contract, True)
            except ApplicationError as error:
                if convert_with is not None:
                    error.migration = dict(stage="target", deployment=digest(target), state=digest(next_state))
                raise
            if reviewed != (next_state, "compatible"):
                raise ValueError("migration must be stable when checking the target state")

    # Receipts are append-only. Even a business refusal can advance their high-water mark.
    report = dict(action=action, store=store_id(db), revision=rev + 1,
                  deployment=digest(active), config=digest(policy), state=digest(state),
                  last_receipt=last, target=digest(target), target_config=digest(config),
                  check=digest(check) if check is not None else None)
    if suite is not None:
        report["suite_passed"] = _test_upgrade(entry, suite)
        report["suite_sha256"] = digest(suite)
    if set_config is not None:
        report["set_config"] = name
    if config != policy:
        removed = _removed_fields(json.loads(policy), json.loads(config))
        fields = [key for key, value in removed.items() if value is True]
        if fields:
            report["removed_config_fields"] = fields
        nested = {key: value for key, value in removed.items() if value is not True}
        if nested:
            report["removed_config_members"] = nested
    if state_change is not None:
        report["target_state"] = digest(next_state)
    if convert_with is not None:
        report["converter"] = digest(converter)
    expected = digest(encode(report))
    report.update(approval=expected, applied=approval is not None)
    if approval is None:
        return report
    if approval != expected:
        raise ValueError("approval does not match this transition")
    with db:
        db.execute("BEGIN IMMEDIATE")
        if snapshot(db) != before or store_id(db) != report["store"]:
            raise ValueError("store changed during review, obtain a new approval")
        identify_store(db)
        if action == "upgrade":
            db.execute("CREATE TABLE IF NOT EXISTS mica_previous "
                       "(id INTEGER PRIMARY KEY CHECK(id=1), deployment BLOB, config BLOB, "
                       "revision INTEGER, state BLOB, last_receipt INTEGER)")
            db.execute("INSERT OR REPLACE INTO mica_previous VALUES(1,?,?,?,?,?)", before)
        else:
            if previous(db, before, state_change) != old:
                raise ValueError("previous deployment changed")
            db.execute("DELETE FROM mica_previous WHERE id=1")
        # Advancing the revision also invalidates in-flight proposals from older hosts.
        db.execute("UPDATE snapshot SET deployment=?,config=?,revision=?,state=? WHERE id=1",
                   (target, config, rev + 1, next_state))
        # Store this decision atomically. A change must not count as the first
        # application request after an upgrade and close the rollback window.
        db.execute("CREATE TABLE IF NOT EXISTS mica_changes "
                   "(approval TEXT PRIMARY KEY, response BLOB NOT NULL) WITHOUT ROWID")
        db.execute("INSERT INTO mica_changes VALUES(?,?)", (expected, change_response(report)))
    return report


class Once(argparse.Action):
    """Reject a second instruction instead of letting argument order decide."""
    def __call__(self, parser, namespace, values, option_string=None):
        if getattr(namespace, self.dest) is not None:
            raise ValueError(f"specify {self.option_strings[0]} only once")
        setattr(namespace, self.dest, values)


class _Command(argparse.ArgumentParser):
    """Keep help formatting out of ordinary requests using public argument groups."""

    def __init__(self, **kwargs):
        super().__init__(add_help=False, **kwargs)
        self.inputs = self.add_argument_group(_("positional arguments"))
        self.options = self.add_argument_group(_("options"))
        self.options.add_argument("-h", "--help", action="help", default=argparse.SUPPRESS,
                                  help=_("show this help message and exit"))


def main():
    parser = _Command(description=__doc__)
    sub = parser.add_subparsers(dest="action", required=True, prog=parser.prog)

    def add_command(name, description):
        # Only root options can display the list of command descriptions.
        # Supplying these on every call can load a formatter for every parser.
        if len(sys.argv) > 1 and sys.argv[1].startswith("-"):
            return sub.add_parser(name, help=description)
        return sub.add_parser(name)

    review = add_command("check", "check a snapshot and show its deployment digest")
    review.inputs.add_argument("sources", nargs="+", type=Path)
    run = add_command("run", "send stdin to a reviewed stateless application")
    run.inputs.add_argument("sources", nargs="+", type=Path)
    run.set_defaults(context=False)
    for action in ("init", "submit", "observe"):
        cmd = sub.add_parser(action)
        cmd.inputs.add_argument("store", type=Path)
        if action == "init":
            cmd.options.add_argument("--config", action=Once)
            cmd.options.add_argument("--check", action=Once,
                                     help="JSON request to review the initial configuration on empty state")
        else:
            if action == "submit":
                cmd.inputs.add_argument("request_id")
            cmd.options.add_argument("--if-revision", type=int, action="append",
                                     help="require this revision for a new evaluation")
        cmd.inputs.add_argument("sources", nargs="+", type=Path)
    for action in ("upgrade", "rollback"):
        cmd = add_command(action, "preview a transition or apply a reviewed approval")
        cmd.inputs.add_argument("store", type=Path)
        cmd.inputs.add_argument("sources", nargs="+", type=Path)
        cmd.options.add_argument("--approve", action=Once, help="exact digest from the read-only preview")
        cmd.options.add_argument("--migrate-state", action=Once, nargs=2,
                                 metavar=("FROM_SHA256", "TO_SHA256"),
                                 help="require independently reviewed source and target state digests")
        if action == "upgrade":
            cmd.options.add_argument("--suite", type=Path, action=Once, metavar="FILE",
                                     help="require an independent Mica test suite for this upgrade")
            cmd.options.add_argument("--convert-with", type=Path, nargs="+", action=Once, metavar="FILE",
                                     help="Mica entry and modules converting the pinned source state to the pinned target")
            cmd.options.add_argument("--config", action=Once, help="replace the entire configuration")
            cmd.options.add_argument("--set-config", nargs=2, action=Once, metavar=("FIELD", "JSON"),
                                     help="set one field, such as gap or policy.gap, and keep other settings")
            cmd.options.add_argument("--check", action=Once, required=True,
                                     help="JSON request to validate existing state")
    history = add_command("receipt", "read a past response from the selected store only")
    history.inputs.add_argument("store", type=Path)
    history.inputs.add_argument("request_id")
    history.options.add_argument("--match-retry", action="store_true",
                                 help="match both original conditions, including any omitted revision or policy")
    history.options.add_argument("--if-revision", type=int, action="append",
                                 help="require this condition on the original request")
    history.options.add_argument("--unguarded", dest="if_revision", action="append_const", const=None,
                                 help="require an original request without a revision condition")
    changes = add_command("change-receipt", "read a committed upgrade or rollback by approval")
    changes.inputs.add_argument("store", type=Path)
    changes.inputs.add_argument("approval")
    identify = add_command("store-id", "print the ID of a trusted local store")
    identify.inputs.add_argument("store", type=Path)
    for command in ("submit", "observe", "receipt", "upgrade", "rollback", "change-receipt"):
        sub.choices[command].options.add_argument("--expect-store", action=Once, metavar="ID",
                                                  help="only use the store previously selected with store-id")
    for command in ("submit", "observe", "receipt"):
        sub.choices[command].options.add_argument("--if-policy", nargs=2, action=Once,
                                                  metavar=("DEPLOYMENT", "CONFIG"),
                                                  help="require the reviewed deployment and configuration digests")
    for command in ("run", "submit", "observe", "receipt"):
        sub.choices[command].options.add_argument("--quote-wide-ints", action="store_true",
                                                  help="deliver integers outside the safe range as decimal strings")
    for command in ("run", "init"):
        sub.choices[command].options.add_argument("--deployment", action=Once, required=command == "run",
                                                  help="require the exact deployment digest reviewed with check")
    for command in ("check", "init", "submit", "observe", "upgrade", "rollback"):
        sub.choices[command].options.add_argument("--context", action="store_true",
                                                  help="supply the contract digest and separate review from replies")
    args = parser.parse_args()

    def selected_store(*, readonly=False):
        return closing(connect(args.store, readonly=readonly, expected_store=args.expect_store))

    if args.action in ("submit", "observe", "receipt"):
        if args.if_revision and len(args.if_revision) != 1:
            raise ValueError("expected only one revision condition")
        revision = args.if_revision[0] if args.if_revision else None
    if args.action == "store-id":
        with closing(connect(args.store, readonly=True)) as db:
            print(store_id(db, required=True))
        return
    if args.action == "change-receipt":
        with selected_store(readonly=True) as db:
            saved = change_receipt(db, args.approval)
        if saved is None:
            raise ValueError("no committed change receipt for this approval")
        sys.stdout.buffer.write(saved)
        return
    if args.action == "receipt":
        raw = sys.stdin.buffer.read(INPUT_LIMIT + 1)
        validate(args.request_id, raw)
        with selected_store(readonly=True) as db:
            options = dict(if_policy=args.if_policy, quote_wide_ints=args.quote_wide_ints)
            if args.match_retry:
                saved = replay(db, args.request_id, raw, revision, **options)
            else:
                condition = revision if args.if_revision else _ANY
                saved = receipt(db, args.request_id, raw, if_revision=condition, **options)
        if saved is None:
            raise ValueError("no committed receipt for this request ID")
        sys.stdout.buffer.write(saved)
        return
    with application(args.sources, context=args.context) as app:
        entry, identity = app
        if args.action == "check":
            _, executable, files = json.loads(identity)
            report = dict(check=invoke(entry, "check"), deployment=digest(identity),
                          executable=executable, sources=dict(files), context=args.context)
            sys.stdout.buffer.write(encode(report) + b"\n")
            return
        if args.action in ("init", "run") and args.deployment is not None:
            if args.deployment != digest(identity):
                raise ValueError("expected one matching deployment digest")
        if args.action == "run":
            # Only the reviewed snapshot gets the request. Preserve the CLI's
            # input limits, output bytes, diagnostics and exit status.
            import subprocess
            flags = ["--quote-wide-ints"] if args.quote_wide_ints else []
            cmd = [CLI, "app", "run", entry, "--allow", "stdin", *flags]
            raise SystemExit(subprocess.run(cmd).returncode)
        if args.action == "init":
            check = args.check.encode() if args.check is not None else None
            config = args.config.encode() if args.config is not None else b"{}"
            initialize(args.store, app, config, check=check)
        elif args.action in ("upgrade", "rollback"):
            options = {"state_change": args.migrate_state}
            if args.action == "upgrade":
                options["check"] = args.check.encode()
                options["convert_with"] = args.convert_with
                if args.suite is not None:
                    options["suite"] = read_file(args.suite, SOURCE_LIMIT)
                if args.config is not None:
                    options["config"] = args.config.encode()
                if args.set_config is not None:
                    field, value = args.set_config
                    options["set_config"] = (field, value.encode())
            with selected_store(readonly=args.approve is None) as db:
                report = change(db, app, args.approve, **options)
            sys.stdout.buffer.write(change_response(report))
        else:
            raw = sys.stdin.buffer.read(INPUT_LIMIT + 1)
            options = dict(if_revision=revision, if_policy=args.if_policy, quote_wide_ints=args.quote_wide_ints)
            with selected_store(readonly=args.action == "observe") as db:
                if args.action == "observe":
                    response = observe(db, app, raw, **options)
                else:
                    response = submit(db, app, args.request_id, raw, **options)
            sys.stdout.buffer.write(response)


if __name__ == "__main__":
    try:
        main()
    except (OSError, ValueError, sqlite3.Error, RecursionError) as error:
        problem = {"code": "E_TRANSACTION", "message": str(error)}
        if isinstance(error, (ApplicationError, ReviewError)):
            if error.input_path is not None:
                problem["input_path"] = error.input_path
            if error.output_path is not None:
                problem["output_path"] = error.output_path
        if isinstance(error, ApplicationError):
            if error.suite_sha256 is not None:
                problem["suite_sha256"] = error.suite_sha256
            if error.migration is not None:
                problem["migration"] = error.migration
        if isinstance(error, ReviewError):
            problem["review"] = error.review
        print(json.dumps(problem), file=sys.stderr)
        sys.exit(1)

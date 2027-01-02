# Maintain an application in Mica

[简体中文](README.zh-CN.md) · [Verification](report.md) · [Design and baseline](design.md)

Application mode is available in the source tree and has no published release yet. Start in a checkout with Rust 1.89+, cached Cargo dependencies, a C compiler and Python 3.10+. For a first installation, prepare dependencies in a network-enabled environment. The two `run` commands below produce the review and booking results shown.

```sh
export CARGO_BUILD_JOBS=4 RUST_TEST_THREADS=4 CARGO_NET_OFFLINE=true
cargo build --locked --release --bin mica
m=./target/release/mica
d=examples/apps/decision/main.mica
b=examples/apps/booking/main.mica
$m app check "$d" --allow stdin
printf '%s\n' '{"minimum":8192,"jsonl":"{\"extension\":\"js\",\"bytes\":8192}\n"}' | $m app run "$d" --allow stdin
$m app check "$b" --allow stdin
printf '%s\n' '{"gap":15,"ops":[{"op":"book","room":"A","id":"a","start":60,"end":90},{"op":"book","room":"A","id":"b","start":104,"end":120},{"op":"get","id":"b"}]}' | $m app run "$b" --allow stdin
$m app context "$b" conflicts
$m app context "$b" conflicts --expand
$m app impact "$b" conflicts
$m app test "$b"
$m app test "$d"
```

```json
{"decision":"review"}
```

```json
{"active":["a"],"events":["booked","conflict","missing"]}
```

## Two starting points

[Build review](../../examples/apps/decision/main.mica) takes a JSON object with a nonnegative `minimum` and a `jsonl` string holding the original lines. The application accepts an empty stream. The synchronous engine scans nonempty streams once and requires nonnegative byte counts. Only JS files with extension `js` meeting the minimum qualify. `review_limit` defaults to 1 and must be positive. Zero hits clear the review. Hits through the inclusive limit require review. More hits require splitting. A malformed last row stops delivery.

[Booking](../../examples/apps/booking/main.mica) starts empty for each request and processes `ops` in order. Edit [rules](../../examples/apps/booking/rules.mica) for conflict policy and [state](../../examples/apps/booking/state.mica) for booking, lookup and cancellation. Use `book` with nonempty ASCII room and ID, and integer minutes satisfying `0 ≤ start < end ≤ 1440`. Intervals include the start and exclude the end. Validate the interval before checking a globally active ID, then check the room. A nonnegative `gap` applies within one room, defaults to 0 and permits exact equality. `get` and `cancel` need just the operation and ID. Cancellation frees both the slot and the ID. Each event appears in request order and active IDs are sorted. An invalid interval produces an event. A malformed input type, empty ID or unknown operation rejects the request.

## Editing a rule

- The host selects `main.mica`. By default, direct imports like `import rules;` load sibling modules. Symbol names are unique across loaded modules. Capitalize record names. A `record` has named fields and optional scalar defaults. Use checked signed 64-bit `int`, `text`, `bool` and `[T]`. Wrap nested collections in records. JSON records reject duplicate, unknown and missing required fields.
- Each `fn` has typed parameters and an explicit result. Declare typed locals with `let` and update them with assignment. Passing a list twice gives each parameter its own value. Assigning to one leaves the other and the caller’s list unchanged. Branches use `if` and `else`. Each `for x in xs` traverses a snapshot of the list with block-local bindings. Expressions include integer addition, subtraction, multiplication, comparisons, equality, short-circuit logic and negation. `append` returns a new list, `sorted` orders text, and `ascii` checks text. `matched` takes raw text, a literal JSONL query and a record of integer or text parameters. Checking parses the template. Execution binds arguments and validates rows. `recover(expr, fallback)` catches explicit `fail` rejections only. Limits, overflow, permission and scan errors stop delivery.
- `app check` checks declarations and all bodies including an optional sibling `tests.mica`, without reading the request or running business code. `app run` loads just the entry and imports. `app test` runs every boolean `test` against a shared budget without stdin. Application failures exit nonzero with empty stdout and JSON on stderr containing code, phase, file, line, column, reason and repair hint. Invalid CLI syntax uses the existing CLI diagnostics.
- `context` shows the signature, direct definitions, callers and transitively affected tests. Add `--expand` for the selected body. `impact` uses the same graph. A type failure includes a conservative impact report. For incomplete or truncated analysis check the entire project. Always run the full tests after repair.

Signatures end at the last token of the declaration. With `--expand`, the selected source ends at its closing brace. Comments inside that span stay intact. Comments after it, including notes for the next definition, stay out of the report. The source budget and deployment digest still cover the entire file.

### Find references after a rename

In a copy of the booking example, change only `fn conflicts(` to `fn overlaps(` in `rules.mica`. Ask for the old name with `app impact main.mica conflicts` or `app context main.mica conflicts`. Both commands still fail with `E_NAME`. The diagnostic points to the same reference as `app check`. Its `impact.callers` lists `adjacent` and `admit`, so edit both the test and the booking rule.

This works when the first static error identifies the queried function or record type as missing. The caller names come from direct references in loaded files. There is no definition to expand. With `incomplete` and `check_all` set, rerun the full checks and tests after editing. A different missing name or an earlier error can still prevent this lookup.

## Match text IDs and integer thresholds

The account codes `007` and `7` identify different accounts. Pass the code as text and the minimum amount as an integer.

```sh
dir=$(mktemp -d)
cat > "$dir/main.mica" <<'MICA'
needs stdin;
record Filter { account: text, minimum: int }
record Request { rows: text, filter: Filter }

fn main(input: Request) -> int {
    return matched(input.rows,
        "jsonl.at_least(.amount,$minimum:int)\njsonl.count_value(.account,$account:text)",
        input.filter);
}
MICA
./target/release/mica app check "$dir/main.mica" --allow stdin
printf '%s' '{"rows":"{\"account\":\"007\",\"amount\":25}\n{\"account\":\"7\",\"amount\":50}\n","filter":{"account":"007","minimum":20}}' |
  ./target/release/mica app run "$dir/main.mica" --allow stdin
```

The run returns `1`. Raising the minimum to 30 returns `0` even though account `7` has a larger amount.

- Use a literal local report query. With three arguments, `matched` returns the matching row count before group filters and ranking. It cannot return selected rows, wait for a reply or bind a report parameter.
- `app check` checks every call, even in branches skipped by an empty request. Supply exactly one `int` or `text` field per distinct parameter name. The query operand determines its type even without an annotation. Missing, extra or mismatched fields give a static `E_SCAN`. If you previously passed an integer to a text operand, change the record field to `text` and supply the original string. Digits lost during numeric conversion cannot be recovered.
- A call in a loop reuses its checked template. Each iteration binds fresh values and scans its own input. Text is data, including quotes and equals signs. Value restrictions, the 4,096-byte total for `name=value` arguments and row validation still apply at runtime.

## Count qualifying groups

To alert on repeated errors in one service, pass the literal `"groups"` as the fourth argument. This returns the report's `groups` after checking group totals and before limiting the ranking.

```sh
dir=$(mktemp -d)
cat > "$dir/main.mica" <<'MICA'
needs stdin;
record Params { minimum: int }
fn main(rows: text) -> int {
    return matched(rows,
        "jsonl.count_by(.service,1)\njsonl.at_least(.count,$minimum)",
        Params { minimum: 2 }, "groups");
}
MICA
printf '%s' '"{\"service\":\"a\"}\n{\"service\":\"b\"}\n"' |
  ./target/release/mica app run "$dir/main.mica" --allow stdin
```

The two services each failed once, so the result is `0`. Change `b` to `a` and the result is `1`. With two failures per service, the result is `2` even though the ranking shows only one service. The three-argument call counts matching rows and would return `2`, `2` and `4` respectively.

For a billing review, use `jsonl.sum_by(.account,.amount,1)\njsonl.at_least(.sum,1)` and an empty parameter record. A charge of 25 and a refund of 25 on the same account give zero qualifying groups. Include both rows in the sum.

The unit must be literal so that request data cannot change what a threshold compares. Each call scans once and validates the full report. A broken final row, a forbidden split tie or an unhandled empty input still fails. Calling both forms scans twice.

## Share modules across applications

The [ticket entry](../../examples/transactions/tickets/checked/main.mica) uses a calendar from its parent directory and the [same booking rules](../../examples/apps/booking/rules.mica) as the batch application. Select the files once in the shell to check the entry, inspect a shared function and run the full test suite for this entry in place.

```sh
m=./target/release/mica
dir=examples/transactions/tickets
entry="$dir/checked/main.mica"
set -- --module "$dir/calendar.mica" --module examples/apps/booking/rules.mica
"$m" app check "$entry" "$@" --allow stdin
"$m" app context "$entry" conflicts "$@"
"$m" app impact "$entry" conflicts "$@"
"$m" app test "$entry" "$@"
```

The `modules` list should contain `main.mica`, `calendar.mica`, `rules.mica` and `tests.mica`. The location for `conflicts` names `rules.mica`. Edit the selected file with that basename.

- One `--module FILE` switches the command to explicit imports. Repeat it for every direct and indirect dependency, even a sibling. Use absolute paths or paths relative to the working directory. An old copy in either directory cannot fill in a missing selection.
- Each module using a symbol from `rules.mica` must still declare `import rules;`. A missing selection reports `E_MODULE` at the import. Duplicate basenames and unused selections fail. Each module counts once toward the source and module limits.
- Keep optional `tests.mica` beside the entry for `check`, `test`, `context` and `impact`. With explicit imports, `main.mica` and `tests.mica` are reserved and code cannot import `tests`. For `run` and `profile`, omit files used only by tests and supply `--allow stdin`.

These commands work on the selected sources without opening a store. Keep the files immutable during review. The [transaction host](#one-booking-across-processes) continues to stage and identify its own approved files. Changing the binary or a deployed module still requires a reviewed upgrade.

`impact` follows imports from one entry. For a shared rule, check every entry that uses it. For example, changing `< gap` to `<= gap` on one side of `conflicts` can reject a valid booking only when the later slot was booked first. The [batch](../../examples/apps/booking/tests.mica), [ticket](../../examples/transactions/tickets/tests.mica) and [review](../../examples/transactions/tickets/checked/tests.mica) tests now cover both orders. Use the [host checks](../../tests/apps/e2e.py) to verify state and receipts across requests.

### Check the transaction examples after editing

Run `python3 tests/apps/e2e.py --parallel` for all 100 host cases, or omit `--parallel` for a serial run. These cases now also run the allocation tests. The six reviewed transaction suites cover booking with and without an upgrade check, both ticket variants, the integer quota and the allocation ledger.

Add a test to a selected `tests.mica` without registering it in Python. The checks compare the tests that ran with the declarations in the selected source files. They keep the original required names and dependencies, so renaming a required case needs review. A test unrelated to an inspected symbol still runs, even if `app impact` leaves it out. Adding a new directory does not enroll it.

### Repeat the cross-version check

With local Git history and the current release CLI, run `python3 tests/apps/compat.py`. It builds the pinned older CLI offline in a fresh temporary directory. To repeat this check during development, select an existing private directory for Cargo to reuse.

```sh
build_dir=$(mktemp -d)
python3 tests/apps/compat.py --build-dir "$build_dir"
python3 tests/apps/compat.py --build-dir "$build_dir"
```

Use a trusted local build directory, with one check at a time. Each run compares the saved sources with Git before reusing them, invokes Cargo with the locked dependencies and creates a fresh job store. If any file differs, select a new directory. The comparison covers the extracted sources. Protect the compiler, Cargo artifacts and their parent directories separately. The build directory remains until you remove it. Omit the option for an independent clean build. Run Python with assertions enabled.

## Test the candidate before upgrading

A policy can accept every saved booking and still mishandle the next one. The [original tests](../../examples/transactions/tests.mica) exercise a rejection, cancellation and retry. Run them alongside the [candidate's tests](../../examples/transactions/checked/tests.mica) with the same bookings five minutes apart. They should fit a five-minute policy and conflict under six minutes, in either order.

```sh
m=./target/release/mica
dir=examples/transactions
set -- --module examples/apps/booking/rules.mica --module examples/apps/booking/state.mica
"$m" app impact "$dir/checked/main.mica" conflicts "$@" --suite "$dir/tests.mica"
"$m" app test "$dir/checked/main.mica" "$@" --suite "$dir/tests.mica"
```

All three tests should appear in the impact report and pass. `suite_passed` is 1 because one came from the extra file. `--suite FILE` works with `check`, `context`, `impact` and `test`. Only `test` executes tests. The extra file appears as `@suite.mica` in diagnostics, must declare a test of its own and shares the source, module and execution budgets. Use unique names. It can import modules already loaded or explicitly selected with `--module`. It cannot discover additional files in either directory. Omit the option for `run` and `profile`.

For an upgrade, choose a trusted suite separately. The host checks the saved state, runs the tests against the staged candidate and binds the exact suite bytes to the approval. A dry run creates no business receipt. Even a refused booking with a new receipt would close the [rollback window](#change-a-policy-without-losing-bookings).

```sh
dir=examples/transactions
host="$dir/host.py"
store=$(mktemp -d)/book.sqlite
set -- examples/apps/booking/rules.mica examples/apps/booking/state.mica
python3 "$host" init "$store" "$dir/main.mica" "$@"
printf '%s' '{"op":"book","id":"a","room":"A","start":0,"end":15}' |
  python3 "$host" submit "$store" first "$dir/main.mica" "$@"
set -- "$dir/checked/main.mica" "$@" --check '{"op":"verify","id":"all"}' \
  --config '{"gap":5}' --suite "$dir/checked/tests.mica"
python3 "$host" upgrade "$store" "$@"
```

Review the store, candidate, configuration and state. Compare `suite_sha256` with the independently reviewed file digest and expect `suite_passed` to be 2. Set `approval` to the reviewed value and keep the same arguments.

```sh
python3 "$host" upgrade "$store" "$@" --approve "${approval:?}"
```

Approval reruns the suite. Changing or omitting it invalidates this approval. The suite stays outside the deployment and is unnecessary on subsequent requests. The examples in the tests set their own policy and receive no live store data. They cannot establish the correctness of every configuration. Without `--suite` the original review still applies. Listing a test file as deployment source alone provides no test evidence.

When a test returns `false`, `E_TEST` still points to the test declaration. Look in `condition` for the file, line and column of the expression that produced this result. For `a && b`, Mica follows the first false operand, including a direct return from a helper or the branch taken by `recover`. A comparison, negation, `||` or a read of a saved boolean has its own location. This identifies one check to inspect. Other checks may have been skipped. Explicit rejection and budget errors keep their own diagnostics.

If the deciding expression is `==` between records or lists, look for `difference_path` next to `condition`. For example, `["state",0,"active",0,"ticket"]` points to the ticket on the first allocation in the first ledger. Follow the path from each operand, even if the test compares only a subrecord. Record fields are visited in name order. Lists use zero-based indexes. When one list is a prefix of the other, the path ends at the first missing index.

The path contains no compared values. It identifies one difference in a test fixture. Check both operands before editing the program or the test. Scalar comparisons, an equal pair that failed `!=`, and a saved boolean do not supply a path.

If Mica reports an error while checking or running the selected suite, the host adds `suite_sha256` to `E_TRANSACTION` (also available as `ApplicationError.suite_sha256` in Python). It identifies the file supplied for this test run. A conflict inside a test can have the same message and positions as a conflict in stored bookings. Only use positions to look up stored records when the error includes `review` and the revision and state digest still match. If neither field is present, the message alone cannot identify a snapshot.

### Submit under the reviewed policy

A queued booking can outlive a change from a 15-minute gap to five minutes. To allow changes in other rooms while keeping the reviewed rules, bind the request to the deployment and the exact configuration bytes.

Continue with the test store above after approval. Check the committed change against the reviewed preview. Copy its `target` and `target_config` into shell variables of the same names. Keep those values with the request. Never refresh them automatically on retry.

```sh
python3 "$host" change-receipt "$store" "${approval:?}"
```

This example records a conflict and closes the immediate rollback window.

```sh
near='{"op":"book","id":"near","room":"A","start":19,"end":30}'
set -- "$dir/checked/main.mica" examples/apps/booking/rules.mica examples/apps/booking/state.mica
printf '%s' "$near" | python3 "$host" submit "$store" queued "$@" --if-policy "${target:?}" "${target_config:?}"
printf '%s' "$near" | python3 "$host" receipt "$store" queued --if-policy "$target" "$target_config"
```

Both replies show `conflict` at revision 2 with the two digests in `if_policy`. A new request with a stale policy stops before evaluation and creates no receipt. On retry, keep the original ID, request bytes and all conditions. Use the active application for submission. Read-only `receipt` needs no application. Each supplied filter checks the original receipt. Older receipts without policy evidence remain readable without that filter and cannot satisfy it.

A restored policy can match again. Also use `--if-revision` when intermediate state changes must invalidate the decision. Keep using the same trusted store. These digests identify rules across stores and grant no authority.

Pass `if_policy=(target, target_config)` to Python’s `host.submit`, `host.replay` or `host.receipt`. The optional evidence counts toward the reply limit. Existing applications need no source or database changes.

## Run the files you reviewed

Use `python3 examples/transactions/host.py --help` to list commands or `python3 examples/transactions/host.py upgrade -h` to see the options for one command. Both work without a store or an application.

Changing `a.room == b.room` to `a.room != b.room` leaves the module names, byte count and static check output unchanged. The edited rule can accept two overlapping bookings. If the source directory can change, use the [example host](../../examples/transactions/host.py) to identify a specific deployment.

```sh
host=examples/transactions/host.py
set -- examples/apps/booking/main.mica examples/apps/booking/rules.mica examples/apps/booking/state.mica
python3 "$host" check "$@"
```

Check the executable and every named file against trusted originals. The report includes their SHA-256 digests, the context mode and the static check. Save the **independently approved** `deployment` value as `approved`. Do not automatically accept the current candidate's digest.

```sh
printf '%s\n' '{"ops":[{"op":"book","room":"A","id":"a","start":60,"end":90}]}' |
  python3 "$host" run "$@" --deployment "${approved:?}"
```

This grants stdin to the stateless application and returns `{"active":["a"],"events":["booked"]}`. The host stages the files once, checks the deployment before forwarding stdin and uses the same copy for execution. Missing, conflicting or stale approvals stop the run. Keep the host, executable and temporary directory protected. The deployment covers all selected files by name and content, the executable and context mode. Review the request, configuration, destination and output options such as `--quote-wide-ints` separately.

For [a new store](#one-booking-across-processes), check the **transaction** entry and its sources separately. Pass its reviewed digest with `init --deployment "$approved"` and use the same `--context` choice on both commands. A mismatch leaves the store uncreated. Omitting this option retains the original trusted initialization. Existing stores already verify deployment on submission.

An existing Python process can avoid starting Python for every request. Pass the filenames, approved digest and JSON bytes to this function from the checkout root.

```python
from pathlib import Path
from examples.transactions import host

def run_reviewed(paths, approved, request):
    with host.application([Path(p) for p in paths]) as (entry, identity):
        if host.digest(identity) != approved:
            raise ValueError("deployment changed")
        return host.invoke(entry, "run", request)
```

## Locate invalid input

This example intentionally fails before evaluating the booking operations.

```sh
printf '%s\n' '{"ops":[{"op":"get","id":"a"},{"op":"book","id":"b","room":"A","start":false,"end":30}]}' |
  ./target/release/mica app run examples/apps/booking/main.mica --allow stdin
```

Read the JSON diagnostic on stderr. `E_INPUT` includes `"input_path":["ops",1,"start"]`. Follow declared field names and zero-based array indexes to find the second operation's start time. The source file, line and column still locate Mica code. Standard output stays empty.

A missing required field includes its name. An unknown or duplicate key stops the path at the containing record. An empty path identifies the root, including input that could not be parsed. Check the original request before correcting it. A path describes a location, not the intended replacement value.

The [transaction host](../../examples/transactions/host.py) also puts the path on `E_TRANSACTION` when Mica reports a runtime input error. Read `input_path` directly from stderr after decoding the outer JSON. For example, a string in place of the initial gap yields `["config","gap"]`. A bad start time on a ticket submission yields `["request","action","start"]`. The path is relative to the input Mica evaluated, which can include state under review. Check the reviewed snapshot before acting. Keep an empty path distinct from a missing path. The original `message` and any `review` metadata remain available. In Python, `ApplicationError` and `ReviewError` are `ValueError` subclasses with `input_path` set to a list or `None`.

## Locate a rejected record

Existing statements such as `fail "conflict";` still work. When several records can cause the same error, select the integers the caller may see. For example, declare `record Pair { prior: int, current: int }` in a module and use `fail "conflict", Pair { prior: 2, current: 3 };` in a function. The code remains `E_REJECT`. The following excerpt shows the extra diagnostic field.

```json
{"details":{"prior":2,"current":3}}
```

Write a nonempty record literal at the rejection site. Specify every field, even those with defaults. Only `int` fields are allowed. Passing a record variable directly fails static checking. The application defines what the fields mean. Keep sensitive numbers out of diagnostics. `--quote-wide-ints` also applies to these integers. Evaluation consumes the usual budget. Overflow or a limit error while computing details stops execution.

## Authority, budgets and replay

`needs stdin;` declares a requirement. The host supplies `--allow stdin` separately for check and execution. Use trusted, immutable source directories. Imports must be regular files. The loader rejects symbolic links to modules. Application expressions have no ambient file, network, process, model or stored-job API. Legacy entry points, the embedding library and MCP keep their previous scope. Pass `--quote-wide-ints` to encode wide output integers as decimal strings.

| Option | Default | Maximum |
| --- | ---: | ---: |
| `--source-bytes` | 65,536 | 131,072 |
| `--input-bytes` | 1,048,576 | 4,194,304 |
| `--output-bytes` | 65,536 | 1,048,576 |
| `--depth` | 24 | 32 |
| `--steps` | 200,000 | 1,000,000 |

All limits are inclusive. Count loaded source bytes, input including whitespace and successful stdout including its trailing newline. Diagnostics use stderr. Depth includes the entry. Statements, expressions and each iteration consume steps. `app profile` runs the request and reports steps, peak call depth and source and input sizes alongside its result. A maximum of 32 modules, syntax nesting, evaluation stack, value depth and a 64 MiB cumulative value/scan work meter also bound execution. These logical limits give no fixed process RSS or wall time guarantee. The JSONL engine keeps its own limits.

Replay with the same executable, source tree, input bytes, grants, output encoding and limits. This mode makes no external calls and discards state after each run. Supply independently approved external replies as input if needed. The host owns transactions, deduplication and suppression of repeated writes. The booking example scans active entries for each booking and targets small, single-request workloads.

## One booking across processes

Two fresh calls to [the batch application](../../examples/apps/booking/main.mica) both start empty. To keep one schedule, opt into the [local SQLite host](../../examples/transactions/host.py). The [transaction entry](../../examples/transactions/main.mica) calls the same `apply` and `conflicts` functions. Only the host opens the store. Use Python 3.10+ with sqlite3, a private directory, trusted files and the build settings above. Run this in a fresh shell from the repository root.

```sh
cargo build --offline --locked --release --bin mica
store=$(mktemp -d)/book.sqlite
host=examples/transactions/host.py
set -- examples/transactions/main.mica examples/apps/booking/rules.mica examples/apps/booking/state.mica
python3 "$host" init "$store" "$@" --config '{"gap":15}'
a='{"op":"book","id":"a","room":"A","start":60,"end":90}'
b='{"op":"book","id":"b","room":"A","start":104,"end":120}'
printf '%s' "$a" | python3 "$host" submit "$store" r1 "$@"
printf '%s' "$b" | python3 "$host" submit "$store" r2 "$@"
printf '%s' '{"op":"cancel","id":"a"}' | python3 "$host" submit "$store" r3 "$@"
printf '%s' "$b" | python3 "$host" submit "$store" r4 "$@"
printf '%s' "$b" | python3 "$host" submit "$store" r2 "$@"
```

```jsonl
{"revision":1,"result":"booked"}
{"revision":1,"result":"conflict"}
{"revision":2,"result":"cancelled"}
{"revision":3,"result":"booked"}
{"revision":1,"result":"conflict"}
```

Booking `b` is one minute too close. After cancellation it succeeds under a fresh request ID. Retrying `r2` returns its historical conflict at revision 1. The live schedule still contains `b` at revision 3. Use a new request ID with `{"op":"get","id":"b"}` for a fresh lookup.

To retrieve a lost response after a rebuild, use the standard-library host alone. Select the original trusted database and supply the exact request bytes. This command opens it read-only and needs no executable, application modules or deployment change.

```sh
printf '%s' "$b" | python3 "$host" receipt "$store" r2
```

This returns the original conflict at revision 1. An unknown ID or different bytes leave stdout empty and return an error. The answer describes that past decision only. It gives no evidence of current availability or permission to repeat an external write. New submissions still require the pinned deployment.

- The store pins the CLI digest, module names and contents, and the host supplies fixed configuration at creation. Keep the files and executable immutable. Even a rebuild can change the digest. Use the reviewed switch below for compatible state. Opening a missing store for submission fails. Initialization checks the program, transaction fields and JSON syntax. Mica checks typed configuration and business rules when it evaluates a request.
- One request ID identifies exact input bytes in this store. Changing whitespace counts as different input. IDs use 1–80 ASCII letters, digits, underscores or hyphens. Preserve the bytes and ID after a lost reply. Each successful evaluation stores a receipt, including a business refusal. Invalid requests and evaluation errors commit nothing. A retry returns the original result without evaluating again. Ordinary requests advance the revision only on a change of state.
- The host passes `{state, config, request}` to the pure program and accepts `{state, result}`. State starts as an empty list. The host evaluates outside the write transaction, then checks the receipt and revision under a SQLite write lock. By default a stale proposal is evaluated again. At most three proposals are tried, with a one-second SQLite lock timeout per wait. State and receipt commit together before stdout. A busy store or repeated changes can require another submission.
- Use for small synthetic data. The envelope fits the normal app input limit, and the complete app result including state must fit the output limit. The store retains request and response bytes with no automatic expiry. Read integer output with an exact parser. The transaction covers this local database only. It grants no HTTP access, model calls or writes to other systems. External effects require separate authorization and deduplication.

Run `python3 tests/apps/e2e.py` for process restarts, deterministic interleavings, receipt replay, refusals and an independent integer accumulator. See the [verification record](report.md).

### Pin the store before queuing a request

Pass the local database path as a single quoted argument such as `"$store"`. The host handles URI escaping. On POSIX, `%2F`, `#` and `?mode=ro` in a filename are literal characters. The command selects the access mode.

Two accounts can share a quota and revision but have different balances. Once you have independently selected the trusted store, record its ID with the queued work. In the booking example above, capture it while the original file is known.

```sh
reviewed_store=$(python3 "$host" store-id "$store")
```

At delivery, use the saved value. Reading a replacement ID from the destination at this point could confirm the wrong store. Both commands below return the original conflict at revision 1.

```sh
printf '%s' "$b" | python3 "$host" submit "$store" r2 "$@" --expect-store "${reviewed_store:?}"
printf '%s' "$b" | python3 "$host" receipt "$store" r2 --expect-store "${reviewed_store:?}"
```

- `store-id` reads the store without running Mica. It prints a digest of the path and persistent ID. A legacy file without an ID needs a reviewed transition before you can pin it. Existing history remains readable.
- `submit`, `observe`, `receipt`, `upgrade`, `rollback` and `change-receipt` accept `--expect-store` once. A mismatch stops the operation before reading a receipt or changing state. In Python, capture `host.store_id(db, required=True)` on the trusted connection and later use `host.connect(path, expected_store=reviewed_store)`. Use that same connection for the operation.
- This selects the database for this access. It grants no permissions and adds no condition to the stored receipt. Keep the original request, policy and revision conditions for retries. A new store at the old path has a different ID. A backup can carry the original ID, so restore at a fresh path.

### Observe without closing rollback

To check the booking above, run this in the same shell.

```sh
printf '%s' '{"op":"get","id":"b"}' | python3 "$host" observe "$store" "$@" --expect-store "${reviewed_store:?}"
```

Expect `{"revision":3,"observation":"present"}`. The earlier conflict receipt still describes revision 1. Use the operation that fits the decision.

| Operation | What the host returns | Effect on immediate rollback |
| --- | --- | --- |
| `observe` | A fresh evaluation of one snapshot, without a request ID | Keeps the option open |
| `receipt` | A stored decision for the exact ID and bytes | Keeps the option open |
| `submit` | A committed decision or a replay | The first new receipt closes the option, even for a lookup or refusal |

The CLI opens a read-only connection. It checks the deployment and any store, policy and revision conditions, then releases the snapshot before evaluating Mica. If the returned state differs by even one byte, the host refuses delivery. An unchanged state can still yield a business refusal. An observation creates no receipt, reserves nothing and cannot authorize an external action.

Another request may already have changed the store. If your next write depends on the whole snapshot, use the same pinned store and pass the observed revision to `submit --if-revision`. Use `--context` for an application that needs it and `--quote-wide-ints` for clients with limited precision. In Python, call `host.observe(db, app, raw)` on a dedicated connection from `host.connect(path, readonly=True, expected_store=selected)`.

## Deliver exact totals

A client that reads JSON numbers as binary64 can round a total down to a spending limit. Try this [running total](../../examples/transactions/total/main.mica) with two individually safe amounts.

```sh
host=examples/transactions/host.py
entry=examples/transactions/total/main.mica
totals=$(mktemp -d)/totals.sqlite
python3 "$host" init "$totals" "$entry"
printf '%s' 4503599627370496 | python3 "$host" submit "$totals" part1 "$entry" --quote-wide-ints
printf '%s' 4503599627370497 | python3 "$host" submit "$totals" part2 "$entry" --quote-wide-ints
printf '%s' 4503599627370497 | python3 "$host" receipt "$totals" part2 --quote-wide-ints
```

The first result is the number `4503599627370496`. The second submission and the read-only lookup both return `{"revision":2,"result":"9007199254740993"}`. Reading the unquoted sum as binary64 would lose one unit.

Use `--quote-wide-ints` on both `submit` and `receipt`, or pass `quote_wide_ints=True` to the corresponding Python functions. Integers outside ±9,007,199,254,740,991 anywhere in the response become decimal strings. Use the field type to parse them as exact integers. Text, booleans and smaller integers keep their types. Supply exact input numbers in the original request bytes.

The option changes delivery only. Omitting it returns the original numeric response. Switching formats on retry preserves the stored receipt and typed state. Both the original and the requested response must fit 65,536 bytes including the newline before a new submission can commit. If an old receipt exceeds the limit after quoting, retrieve the original with an exact parser.

### Read exact amounts in a rejection

Use `--quote-wide-ints` on `submit` and `observe` when the receiving JSON parser uses binary64. If Mica rejects the call, decode the host error on stderr, then decode its `message` as JSON for the Mica diagnostic. In an `E_REJECT` with `details`, a total of `"9007199254740993"` exceeds a limit of `"9007199254740992"` by one. Parse both as exact integers before comparing. A row number of `1` remains a number. A host error can also have a plain text message.

In Python, pass `quote_wide_ints=True` and read `str(error)` on `ApplicationError`. Its `stderr` attribute retains the original numeric diagnostic for exact parsers. A failed call writes no receipt. To preserve a business denial across retries, return a decision as below.

## Keep a quota denial on retry

A full quota is a business decision. Using `fail` here would leave no receipt. The same request could succeed later after someone released capacity. The [quota application](../../examples/transactions/total/quota/main.mica) returns a decision and the unchanged state on denial. It uses `fail` for an incompatible stored total or an invalid review.

Start with a fresh copy of the integer total example. An empty list represents zero. To switch, the list may contain at most one total and usage must be between zero and the proposed limit, inclusive. Positive integers consume capacity and negative integers release it. The application checks the remaining capacity before adding.

```sh
host=examples/transactions/host.py
totals=examples/transactions/total
ledger=$(mktemp -d)/usage.sqlite
python3 "$host" init "$ledger" "$totals/main.mica"
printf '%s' 10 | python3 "$host" submit "$ledger" start "$totals/main.mica"
./target/release/mica app test "$totals/quota/main.mica"
set -- "$totals/quota/main.mica" --context --check 0 --config '{"limit":10}' --suite "$totals/quota/tests.mica"
python3 "$host" upgrade "$ledger" "$@"
```

Expect three passing tests. Review the preview and the [test file](../../examples/transactions/total/quota/tests.mica). Set `approval`, `target` and `target_config` to their reviewed values. This example uses the new deployment and closes immediate rollback with its first new receipt.

```sh
python3 "$host" upgrade "$ledger" "$@" --approve "${approval:?}"
set -- "$totals/quota/main.mica" --context --if-policy "${target:?}" "${target_config:?}"
printf '%s' 1  | python3 "$host" submit "$ledger" queued "$@"
printf '%s' -1 | python3 "$host" submit "$ledger" release "$@"
printf '%s' 1  | python3 "$host" submit "$ledger" queued "$@"
printf '%s' 1  | python3 "$host" submit "$ledger" fresh "$@"
```

Read `result.accepted` and `result.total` together. The first request returns `false, 10` at revision 2. Releasing one unit returns `true, 9` at revision 3. Retrying `queued` gives the original denial at revision 2. Only `fresh` consumes the available unit, returning `true, 10` at revision 4. The original `start` receipt still has a numeric result. Use the reviewed response type for each request. Add `--quote-wide-ints` for consumers that cannot represent wide integers.

### Match a retry without submitting it

Keep the request ID as text from its source. In Python, `host.submit`, `host.receipt` and `host.replay` require a string of 1–80 ASCII letters, digits, underscores or hyphens. `"01"` and `"1"` can carry opposite decisions for the same bytes at the same revision. Passing `1` or `True` raises `ValueError`. If another program already converted the ID to a number, recover the original text before looking it up.

To check the earlier `queued` request, use the original request ID, input bytes and conditions in the same trusted store. Continue the example above with the reviewed policy.

```sh
printf '%s' 1 | python3 "$host" receipt "$ledger" queued --match-retry --if-policy "${target:?}" "${target_config:?}"
```

This returns the denial at revision 2. Omitting `--if-policy` here fails with empty stdout. With `--match-retry`, leaving out `--if-policy` or `--if-revision` requires that the original request also omitted that condition. Without `--match-retry`, `receipt` filters history only by the conditions you specify. `--unguarded` checks only the absence of a revision condition.

Use `--expect-store` if the destination can change. This read-only lookup runs no application and says nothing about current availability. A missing receipt in a backup does not prove the request was never committed.

## Release one allocation

Use the [allocation ledger](../../examples/transactions/total/allocations/main.mica) when capacity belongs to a job. With a limit of 8 and two jobs using 4 each, a second release of A must leave B's 4 untouched. Two integer adjustments of `-4` cannot tell us which job to release. Keep the integer example for callers that already track ownership.

Run the [seven tests](../../examples/transactions/total/allocations/tests.mica) and try a fresh store. The first reply supplies the ticket and the store and policy contract for A. The caller checks the decision before using either value.

```sh
(
set -e
host=examples/transactions/host.py
rule=examples/transactions/total/allocations/main.mica
./target/release/mica app test "$rule"
store=$(mktemp -d)/units.sqlite
python3 "$host" init "$store" "$rule" --context --config '{"limit":8}' --check '{"op":"verify"}'
selected=$(python3 "$host" store-id "$store")
submit_allocation() {
    printf '%s' "$2" | python3 "$host" submit "$store" "$1" "$rule" --context --expect-store "${selected:?}"
}
first=$(submit_allocation a '{"op":"take","job":"A","units":4}')
printf '%s\n' "$first"
submit_allocation b '{"op":"take","job":"B","units":4}'
release=$(printf '%s' "$first" | python3 -c '
import json, sys
reply = json.load(sys.stdin)
if reply["result"]["event"] != "allocated":
    sys.exit("A was not allocated")
print(json.dumps(dict(op="release", job="A", ticket=reply["result"]["ticket"], contract=reply["contract"])))')
submit_allocation free "$release"
submit_allocation free "$release"
submit_allocation again "$release"
submit_allocation c '{"op":"take","job":"C","units":5}'
submit_allocation check '{"op":"get","job":"B"}'
)
```

Read `result.event` and `result.total`. The first two grants use 4 and 8 in total. Both calls with ID `free` return the same `released` receipt at revision 3. ID `again` records `stale`, C gets `denied` and B is still `present` with 4 units on ticket 2. Those last three decisions each save a receipt without changing revision 3.

* `take` requires a nonempty ASCII job ID and positive integer units. Each job can hold one allocation. A second take returns `duplicate`. `release` frees the entire recorded amount only for the matching job, ticket and contract. An old ticket cannot free a later grant. Use `--quote-wide-ints` for clients that lose integer precision. Tickets stop at 9,007,199,254,740,991.
* Reuse the same ID and request bytes for a retry. A new `submit` needs a fresh ID, even for `get`. After a policy change, review a fresh `present` reply before releasing. Missing or mismatched contracts on release fail without a receipt. The host still controls access. For queued requests, pin the store and policy before dispatch.
* Start with a new ledger. An upgrade can preserve a verified empty list. A saved total, even `[0]`, cannot establish ownership or the last ticket. Check an authoritative ledger before moving any live usage. Preserve receipts and use a new path for a restored backup. Immediate rollback closes on the first new receipt.

### Recover a quota ledger

An earlier backup might lack the receipt that denied a request. Sending the same ID and bytes to that copy could then allocate units. Even identical policies can have different decisions. Check the trusted original or an independently saved receipt. A missing receipt leaves the outcome unknown.

Before enabling writes, review the restored copy at a new path. Set `restored` to that path and `selected` to its independently verified store ID. Use a fresh recovery ID for each restore and record it outside the backup. The sample value below is for a disposable copy.

```sh
host=examples/transactions/host.py
folder=examples/transactions/total/allocations
set -- "$folder/main.mica" --context --expect-store "${selected:?}"
python3 "$host" upgrade "${restored:?}" "$@" --check '{"op":"verify"}' \
    --set-config recovery_id '"copy-1"' --suite "$folder/tests.mica"
```

Check the store, current state, deployment, configuration and seven passing tests. To accept this transition, save the reviewed digest in `approval` and keep the same arguments.

```sh
python3 "$host" upgrade "${restored:?}" "$@" --check '{"op":"verify"}' \
    --set-config recovery_id '"copy-1"' --suite "$folder/tests.mica" --approve "${approval:?}"
```

With a nonempty `recovery_id`, new `take` requests require the current `contract`. Missing or stale contracts stop before a receipt is written. Existing receipts still replay. Keep the recovery ID when changing the limit. Omitting it or setting it to an empty string allows unbound takes again.

Reconcile the original decision first. To check A without closing immediate rollback, keep the arguments from the approved upgrade.

```sh
printf '%s' '{"op":"get","job":"A"}' | python3 "$host" observe "${restored:?}" "$@"
```

Review the job, total and current `contract` before a new decision. Use a new request ID for the write. Never attach a new contract to an old retry. This guard cannot reconstruct lost receipts.

## Replace a booking or allocation in one request

When reviewing a rule change, check the replacement and the other live tickets together. A correct new total can hide a reassigned ticket. The [upgrade tests](report.md#同时核对替换结果与归属--check-ownership-after-a-replacement) check the full saved state. If you change the suite supplied to `--suite`, preview again and review the new approval.

If a new booking conflicts, the caller should keep the old slot. A cancellation followed by another request leaves a gap during which someone else can take the resource. A revision check on the second request cannot undo the first one.

Use the current `contract` and ticket from a reviewed grant or observation. Each example evaluates the change in Mica and hands the host one proposed state and one decision.

* In the [allocation ledger](../../examples/transactions/total/allocations/main.mica), `resize` takes the desired **total** units for this job. Use a positive amount. A denial leaves the original grant intact. A mismatched job or ticket returns `stale`.
* In the [checked ticket calendar](../../examples/transactions/tickets/checked/main.mica), `move` takes the full destination room and interval for the same ID. It checks the minimum gap against the other bookings. A conflict or invalid destination keeps the original. A stale booking ticket fails without a receipt.

Run this from the repository root on two temporary stores. Each final request repeats the earlier rejection with its original ID and bytes.

```sh
python3 - <<'PY'
from contextlib import closing
from pathlib import Path
from tempfile import TemporaryDirectory
from examples.transactions import host
import json

root = Path("examples/transactions")
tickets = root / "tickets"

def change(files, policy, probe, start, other, proposals):
    with TemporaryDirectory() as tmp, host.application(files, context=True) as app:
        store = Path(tmp) / "demo.sqlite"
        host.initialize(store, app, host.encode(policy), check=host.encode(probe))
        with closing(host.connect(store)) as db:
            def submit(key, data):
                return json.loads(host.submit(db, app, key, host.encode(data)))
            first = submit("start", start)
            second = submit("other", other)
            for reply in (first, second):
                if reply["result"]["event"] not in ("booked", "allocated"):
                    raise ValueError(reply)
            for key, data in proposals:
                request = dict(data, ticket=first["result"]["ticket"], contract=first["contract"])
                reply = submit(key, request)
                print(key, reply["result"]["event"], reply["revision"])

change(
    [root / "total/allocations/main.mica"], {"limit": 8}, {"op": "verify"},
    dict(op="take", job="A", units=4),
    dict(op="take", job="B", units=4),
    [
        ("grow", dict(op="resize", job="A", units=5)),
        ("shrink", dict(op="resize", job="A", units=3)),
        ("grow", dict(op="resize", job="A", units=5)),
    ],
)

def slot(op, name, start):
    return dict(action=dict(op=op, id=name, room="R", start=start, end=start + 15))

change(
    [tickets / "checked/main.mica", tickets / "calendar.mica", root.parent / "apps/booking/rules.mica"],
    {"gap": 5}, {"action": {"op": "verify", "id": "all"}},
    slot("book", "A", 0),
    slot("book", "B", 30),
    [
        ("near", slot("move", "A", 11)),
        ("exact", slot("move", "A", 10)),
        ("near", slot("move", "A", 11)),
    ],
)
PY
```

Expect `grow denied 2`, `shrink resized 3`, then `grow denied 2` again. For bookings, expect `near conflict 2`, `exact moved 3`, then `near conflict 2` again. The last reply in each sequence is historical. Both stores remain at revision 3.

A successful replacement issues a fresh ticket even for identical terms. Keep the new ticket. Use a new request ID only for a new decision. For existing stores, review the changed deployment before switching. The two examples each operate within one store. They do not coordinate separate stores or external writes.

## Check a field before saving it

An application may read orders with an ID and a quantity but return only the ID. A successful first request would then prevent the next one from opening its saved orders. Ask Mica to check a field you plan to send back.

```sh
printf '%s' '{"state":[4503599627370496],"config":{},"request":4503599627370497}' |
  ./target/release/mica app run examples/transactions/total/main.mica --allow stdin --reuse-field state
```

This returns `{"result":9007199254740993,"state":[9007199254740993]}` with numeric JSON. Add `--quote-wide-ints` to this command and it fails with `E_OUTPUT` at `["state",0]`. The encoded string would fail the next integer read. The [transaction host](../../examples/transactions/host.py) checks numeric state first and can [quote the separate receipt](#deliver-exact-totals) for the client.

- Supply one top-level field to `--reuse-field`. With `app check`, both entry records must declare it. No values are tested. With `app run` and `app profile`, Mica also checks whether the returned field fits the corresponding input type under the selected encoding. Use the same option at execution.
- Equal types with numeric JSON need no second decode. Otherwise the input reader checks that field, including nested records, defaults and list items. The application runs once. The check leaves the output unchanged and counts toward the work limit.
- A mismatch returns no result. Read `output_path` on the runtime `E_OUTPUT` diagnostic. For example, `["state",0,"units"]` points to a missing quantity in the first saved order. Fix the returned record. Errors in the original request still use `E_INPUT` and `input_path`.

The local host selects `state` at initialization and on each evaluation, including upgrade review. It forwards `output_path` on `E_TRANSACTION` and stores neither a state change nor a receipt on failure. Use the host with its matching build. For an older database follow the reviewed deployment change process. Existing receipts remain readable without running the application.

This checks one field against the current program. Budget the entire next request, review application rules and verify migrations separately. It cannot repair a previously stored bad value.

## Review the initial configuration

The host checks the selected mode on every `init`, even without a review request. To inspect the quota example without running it, use

```sh
./target/release/mica app check examples/transactions/total/quota/main.mica --allow stdin --expand
```

The report adds `input` and `output`, each with its declared `type`. For records, `required` and `defaulted` map top-level field names to types. Nested records stay named. The report omits default values and must fit the output limit.

Here `input.required.contract` is `text` and `output.defaulted.review` is `text`. Use `--context` for this entry. The host then supplies `contract` and `reviewing` alongside `state`, `config` and `request`, and expects a list of results and a review string. Both modes exchange a state list. Extra input fields can take defaults. Every output field reaches the host, even one with a default.

The host's `check` can identify a deployment for stateless use too. A matching digest alone does not establish transaction compatibility. On a mismatch, `init` stops before creating a file. Review the entry and mode together before approving a new digest. Keep the host and CLI together and review any switch of an existing store. Actual values still need checking.

A deployment digest alone cannot tell whether a five-minute interval is valid. If the entry supports upgrade reviews, pass its review request to `init --check`. In a trusted checkout the [checked booking entry](../../examples/transactions/checked/main.mica) can validate the proposed policy before the store exists.

```sh
host=examples/transactions/host.py
set -- examples/transactions/checked/main.mica examples/apps/booking/rules.mica examples/apps/booking/state.mica
new_store=$(mktemp -d)/book.sqlite
probe='{"op":"verify","id":"all"}'
python3 "$host" init "$new_store" "$@" --config '{"gap":5}' --check "$probe"
```

A negative gap or a text value here fails without creating the database. Mica must return `compatible` and the same empty state. No reservation, application receipt or active contract is issued by the review. Successful creation starts at revision zero. The application decides which conditions it verifies. This does not exercise future requests or authorize a policy on the caller's behalf.

Use the same request as for upgrades. With the checked ticket entry pass `--context` and `--check '{"action":{"op":"verify","id":"all"}}'`. To pin the program too, add the independently approved `--deployment` for that entry and mode. In Python pass JSON bytes to `host.initialize(path, app, config, check=probe)`. Omit `check` for applications without a review operation.

## Act on the revision you reviewed

A delayed cancellation could delete a newer booking that reused the same ID. When a decision depends on what you saw, query the same trusted store with a fresh request ID, review the result, then pass its `revision` to `submit --if-revision`. In Python use `host.submit(db, app, key, raw, if_revision=revision)`.

At revision 3 above, try cancelling `b` with a stale condition of 1. Expect a nonzero exit, empty stdout and no receipt. The next example still starts from revision 3.

```sh
printf '%s' '{"op":"cancel","id":"b"}' | python3 "$host" submit "$store" late --if-revision 1 "$@"
```

The condition covers the entire store, starting at revision 0. A different room changing or a deployment switch can also invalidate it. Review the new state before making a new decision with a fresh ID. Never automatically substitute the latest revision. Omitting the condition retains automatic reevaluation.

A guarded response includes `if_revision`. Retry with the original request ID, bytes and condition. The host checks for a committed receipt first, so even an operation that advanced the revision can replay its original response. Read-only `receipt` still retrieves history using the request ID and original bytes.

To verify a particular request, add `--if-revision N` to `receipt` for the **original condition** or `--unguarded` to require that the original submission had no revision condition. A cancellation reviewed at revision 1 can return revision 2. Use `--if-revision 1` to confirm that decision even if the store has since reached revision 3. A mismatch leaves stdout empty. Both `submit` and `receipt` reject repeated conditions, even when the numbers agree.

In Python use `host.replay(db, key, raw, if_revision)` on a read-only connection, passing `None` for a request without a revision condition. Include `if_policy` if originally supplied. It returns the receipt bytes or `None` for an unknown ID and raises `ValueError` on mismatch. Use `host.receipt(db, key, raw)` for history regardless of condition. Neither operation establishes the current booking status.

## Cancel the booking you reviewed

If a change in another room should leave a cancellation valid, start a **fresh store** with the [ticket entry](../../examples/transactions/tickets/main.mica). It uses the existing host and [admission rules](../../examples/apps/booking/rules.mica). Run this independent example from the repository root after building the CLI.

```sh
(
  store=$(mktemp -d)/tickets.sqlite
  host=examples/transactions/host.py
  set -- examples/transactions/tickets/main.mica examples/transactions/tickets/calendar.mica examples/apps/booking/rules.mica
  python3 "$host" init "$store" "$@"
  printf '%s' '{"action":{"op":"book","id":"a","room":"A","start":0,"end":15}}' | python3 "$host" submit "$store" r1 "$@"
  printf '%s' '{"action":{"op":"get","id":"a"}}' | python3 "$host" submit "$store" r2 "$@"
  printf '%s' '{"action":{"op":"book","id":"b","room":"B","start":0,"end":15}}' | python3 "$host" submit "$store" r3 "$@"
  printf '%s' '{"action":{"op":"cancel","id":"a"},"ticket":1}' | python3 "$host" submit "$store" r4 "$@"
)
```

The lookup returns `present`, ticket 1, room A and minutes 0–15 at revision 1. After room B gets ticket 2, cancelling A still succeeds at revision 3. Only a successful booking issues a ticket. Even if the calendar becomes empty, a replacement gets a different ticket. A missing, expired or mismatched ticket fails cancellation without a receipt. Retrying a committed request with its original ID and bytes returns its original result.

Use a fresh lookup ID and send the ticket you actually reviewed. Never guess it or refresh it automatically. The ticket identifies one booking within an uninterrupted store history. The host still controls access. Do not carry tickets across stores, restored copies or changes of rules. This entry has its own state format and no upgrade check. Use [the revision condition](#act-on-the-revision-you-reviewed) when the decision depends on the whole store. Run `python3 tests/apps/e2e.py BookingTickets` to include the [Mica tests](../../examples/transactions/tickets/tests.mica).

### Test a cancellation against two live tickets

Keep bookings A and B active together. Try to cancel A using B's ticket. Require a failure before the host can save a receipt. Then cancel A with its own ticket and check the full reply and the remaining calendar, including the last issued number. A test with only an unused number would miss an implementation that selects B by ticket alone.

Both [plain](../../examples/transactions/tickets/tests.mica) and [checked](../../examples/transactions/tickets/checked/tests.mica) tests use `!recover(returned(call), false)` for this distinction. `returned` evaluates its argument and yields true for any normal return, even a reply labelled `stale`. Only a Mica rejection takes the fallback. Pair this check with a successful cancellation so that rejecting every request also fails the test. A preview with the revised `--suite` needs a new approval.

## Review tickets under a new policy

Use the [checked ticket entry](../../examples/transactions/tickets/checked/main.mica) when a cancellation must match both the booking and the rules you reviewed. Both ticket entries import [the same calendar](../../examples/transactions/tickets/calendar.mica). Keep the exact files of any running deployment. A store created with the earlier two-file example needs a reviewed upgrade. Keep those two files for rollback.

From a fresh shell, book A under the original policy and preview a five-minute gap. The candidate checks the issued numbers and admits each live booking again.

```sh
store=$(mktemp -d)/tickets.sqlite
host=examples/transactions/host.py
dir=examples/transactions/tickets
set -- "$dir/main.mica" "$dir/calendar.mica" examples/apps/booking/rules.mica
python3 "$host" init "$store" "$@"
printf '%s' '{"action":{"op":"book","id":"a","room":"A","start":0,"end":15}}' | python3 "$host" submit "$store" r1 "$@"
set -- "$dir/checked/main.mica" "$dir/calendar.mica" examples/apps/booking/rules.mica
probe='{"action":{"op":"verify","id":"all"}}'
policy='{"gap":5}'
python3 "$host" upgrade "$store" "$@" --context --config "$policy" --check "$probe"
```

Check the selected store, current and proposed files, configuration, state digest and revision. Set `approval` to the reviewed digest. After activation, the following `submit` lookup saves a receipt and closes immediate rollback. To keep rollback open, use `observe` with the same input and omit the request ID.

```sh
python3 "$host" upgrade "$store" "$@" --context --config "$policy" --check "$probe" --approve "$approval"
printf '%s' '{"action":{"op":"get","id":"a"}}' | python3 "$host" submit "$store" lookup --context "$@"
```

Confirm that you still want to cancel ticket 1 for A at minutes 0–15. Set `contract` to the digest in that lookup. Keep the original request ID, bytes and any revision condition for retries.

```sh
printf '{"action":{"op":"cancel","id":"a"},"ticket":1,"contract":"%s"}' "$contract" | python3 "$host" submit "$store" cancel --context "$@"
```

- Pass `--context` when selecting this deployment, including on `init` for a fresh checked store. In Python use `host.application(paths, context=True)`. The choice is part of deployment identity. A rollback selects the **previous** entry and its original mode. The read-only `receipt` command needs neither.
- The host adds `reviewing` and `contract` alongside `state`, `config` and `request`. The application returns state plus a `result` list and a `review` string. An ordinary run must supply one reply and an empty review. An upgrade check must supply no replies and exactly `"compatible"`. Existing state and approval checks still apply.
- New receipts include the active contract. It covers the open database path, a stored instance ID, the executable, selected modules, mode and exact configuration bytes. The application requires it on cancellation. During an upgrade check `contract` is empty. A preview issues no active contract.
- The digest grants no authority. An old lookup ID can replay an old answer or one without a contract. Use a new request ID and review the current booking. Never attach a new digest automatically. Within the same store, restoring the original program and configuration restores their digest. Use `--if-revision` as well if any intervening change should invalidate the decision.

### Identify conflicting tickets during review

When increasing the gap, the checked entry reviews active bookings in stored order. If ticket 4 is the first rejected booking and ticket 3 is its first conflicting predecessor, decode the JSON in the error's `message` to see these details.

```json
{"details":{"prior_ticket":3,"current_ticket":4}}
```

Tickets can have gaps after cancellations. Check `review.revision` and `review.state` in the same trusted store, then find the records by ticket number. List positions may have changed. Previewing leaves immediate rollback available. Submitting a fresh `get` creates an application receipt and closes that window. A diagnostic never authorizes cancellation. Changing the checked source also requires a reviewed deployment.

### Move or restore a ticket store

The host creates a random 16-byte ID in `mica_store` in the transaction that initializes any new store, with or without `--context`. A policy rollback retains it. To upgrade from the earlier context protocol at `ea24e8d`, use the preview and approval steps above with the current checked sources and your intended configuration. Keep the prior host and files for immediate rollback. Old receipts remain readable.

**Restore a backup at a fresh path.** A backup can contain the same instance ID and reuse an earlier ticket number at the same revision. Returning it to the original path can make a delayed cancellation valid again. Select one authoritative file, reconcile missing receipts and outstanding writes, and review the restored bookings with fresh lookup IDs. Moving a store changes the contract for new decisions. A matching historical receipt still returns its original bytes.

### When the backup has no receipt

**A missing receipt leaves the outcome unknown.** The original store may have accepted or refused the booking. Check the trusted original or a separately retained receipt with the exact request ID and bytes. Check any original `if_revision` on the reply as well. Never use `submit` to find out whether a write happened.

Try this in a fresh shell. The synthetic example copies a closed, idle database before the first booking. Keep the original as evidence and simulate recovery on the copy.

```sh
dir=examples/transactions/tickets
host=examples/transactions/host.py
set -- "$dir/checked/main.mica" "$dir/calendar.mica" examples/apps/booking/rules.mica
demo=$(mktemp -d)
source_db="$demo/original.sqlite"
restored="$demo/restored.sqlite"
python3 "$host" init "$source_db" --context --config '{"gap":5}' "$@"
cp "$source_db" "$restored"
request='{"action":{"op":"book","id":"a","room":"A","start":0,"end":15}}'
printf '%s' "$request" | python3 "$host" submit "$source_db" r1 --context "$@"
printf '%s' "$request" | python3 "$host" receipt "$source_db" r1
```

The original returns the same answer twice. The following read on the older copy exits nonzero with empty stdout.

```sh
printf '%s' "$request" | python3 "$host" receipt "$restored" r1
```

Before accepting traffic on a restored store, preview the [checked application](../../examples/transactions/tickets/checked/main.mica) with a new, nonempty `recovery_id`. Keep the intended gap. Use an identifier you have never used for this history and record it outside the backup. The value below is for this example only.

```sh
probe='{"action":{"op":"verify","id":"all"}}'
policy='{"gap":5,"recovery_id":"restore-1"}'
python3 "$host" upgrade "$restored" "$@" --context --config "$policy" --check "$probe"
```

Review the selected file, both deployments, configuration and state. Set `recovery_approval` to the reviewed digest.

```sh
python3 "$host" upgrade "$restored" "$@" --context --config "$policy" --check "$probe" --approve "$recovery_approval"
```

This negative test sends the old booking to the isolated copy. Expect `missing reviewed contract`, no state change and no new receipt.

```sh
printf '%s' "$request" | python3 "$host" submit "$restored" r1 --context "$@"
```

- A nonempty `recovery_id` requires the current contract for both bookings and cancellations. Empty or omitted keeps the original booking policy. When replacing configuration, keep the identifier until the outstanding requests are reconciled. Use a fresh one on each restore.
- Existing matching receipts still replay. The policy cannot reconstruct missing history. Reconcile the original decisions before authorizing any new writes. For a new decision, send `get` through `observe` or submit it with a fresh ID. Only the latter saves a receipt and closes immediate rollback. Review the answer and include the returned `contract` in a new request with a new ID. Never attach a fresh contract to a retry.

Run `python3 tests/apps/e2e.py BookingTickets` to exercise these cases and the [application tests](../../examples/transactions/tickets/checked/tests.mica).

### Change just the gap

On the restored copy, raising the gap to 10 minutes must keep the recovery ID. Preview one field with a JSON value.

```sh
python3 "$host" upgrade "$restored" "$@" --context --check "$probe" --set-config gap 10
```

Check `set_config` is `gap` and verify `target_config` against the SHA-256 of the expected bytes `{"gap":10,"recovery_id":"restore-1"}` without a newline. After reviewing the whole transition, save the approval in `setting_approval`.

```sh
python3 "$host" upgrade "$restored" "$@" --context --check "$probe" --set-config gap 10 --approve "$setting_approval"
```

Here the host sets one top-level field, leaving other bytes intact. Selecting a record replaces the whole record. For text, pass a JSON string such as `--set-config recovery_id '"restore-2"'`. In Python use `set_config=("gap", b"10")` with `host.change`. The candidate application still checks the result. The changed contract requires a fresh review before a new booking.

`--config` replaces the entire configuration. In this example `--config '{"gap":10}'` would remove the recovery ID. When switching between records, a replacement or rollback lists omitted top-level field names in `removed_config_fields` if any. Review such transitions again before applying them. Use only one `--set-config` per upgrade and never combine it with `--config`.

### Update one setting inside a record

For an application with `{"policy":{"gap":5,"recovery_id":"restore-1"}}`, use `--set-config policy.gap 10` to change just the gap. In Python pass `set_config=("policy.gap", b"10")`. Check the full `set_config` path and compare `target_config` with the digest of the expected bytes. The original booking example keeps `gap` at the top level.

Use up to 32 field names separated by dots. Each parent must already be a record. The final field may be new. The host leaves all other bytes intact. The candidate still has to accept the resulting configuration.

Replacing the entire `policy` with `{"gap":10}` would drop the recovery ID. In a preview or change receipt, `"removed_config_members":{"policy":{"recovery_id":true}}` identifies the omission without including the old value. This comparison covers matching nested records during an upgrade or rollback. It skips arrays and changes of type. A changed value, including an empty string, still counts as present. Review the full configuration and any relevant defaults. New omission warnings change the approval digest. Obtain a fresh preview before applying the change.

## Change a policy without losing bookings

Each command accepts at most one value for each of `--config`, `--check`, `--approve`, `--migrate-state`, `--set-config` and `--deployment` where supported. The two state digests form one pair. Repeating an option, even with the same value, stops the command before it opens the store. If two previews propose different gaps, choose one policy and use only its approval. A Python rollback restores the saved configuration. Passing a replacement `config` to `host.change` without an upgrade `check` raises `ValueError`.

Continue from the example above, with only `b` active at revision 3. A lookup can say two adjacent bookings are present even when a new 20-minute gap would forbid them. The [checked entry](../../examples/transactions/checked/main.mica) replays every active booking through the proposed `apply` function in one Mica run. If a booking becomes invalid, duplicated or conflicting, the old rules and data stay in effect.

```sh
set -- examples/transactions/checked/main.mica examples/apps/booking/rules.mica examples/apps/booking/state.mica
probe='{"op":"verify","id":"all"}'
policy='{"gap":20}'
python3 "$host" upgrade "$store" "$@" --check "$probe" --config "$policy"
```

This preview opens the store read-only. Review the trusted sources, configuration, check request and the reported digests. `revision` is the proposed next revision. If accepted, set the shell variable `approval` to the exact value of the preview's `approval` field. The host reruns the check before switching.

On conflict the command exits nonzero with empty stdout and no approval. Read the JSON on stderr and decode its `message` as JSON to get the Mica diagnostic. Only on conflict does the booking entry look up a pair. `details.current` identifies the first rejected booking and `details.prior` its first conflicting predecessor. Positions start at 1 in stored active order across all rooms. This reports one pair.

The outer error gives the reviewed revision in `review.revision` and the SHA-256 of the exact state bytes in `review.state`. Check both against the same trusted store before looking up either position. A cancellation can move later entries. Preview again if the snapshot changed. A diagnostic grants no write permission. Other errors can omit positions.

```sh
python3 "$host" upgrade "$store" "$@" --check "$probe" --config "$policy" --approve "$approval"
printf '%s' "$b" | python3 "$host" submit "$store" r4 "$@"
```

The switch commits at revision 4. Retrying `r4` still returns the original response at revision 3. For new submissions use the checked entry and its modules. To return to the immediately preceding deployment before creating **any** new application receipt, supply the original files and executable.

```sh
set -- examples/transactions/main.mica examples/apps/booking/rules.mica examples/apps/booking/state.mica
python3 "$host" rollback "$store" "$@"
```

Review this new preview and put its approval value in `return_approval`.

```sh
python3 "$host" rollback "$store" "$@" --approve "$return_approval"
```

Rollback restores the previous rules and configuration at revision 5. Replaying a recorded answer does not prevent rollback. A new lookup or a business refusal creates a receipt and closes that window. A later switch replaces the one saved return point. Keep an independent original backup and use one authoritative store.

- `upgrade` takes an explicit JSON check request. Omitting `--config` retains the exact configuration bytes. By default the trusted application must return `"compatible"` and the unchanged list of records. The host checks the encoded state byte for byte. A program that simply echoes the state cannot establish business compatibility. Review its validation logic independently.
- Approval binds the store path and identity, current and target deployments, both configurations, the state, the next revision, the last receipt number and the exact check bytes. An approval identifies a reviewed transition. Access to the host and store controls who may authorize it. Keep the store and its append-only receipt history intact. A new store at the same path needs its own approval. Restoring a backup can also restore the same ID. Use a fresh path for recovery.
- For a legacy store without an ID, discard pending approvals based only on its path. Preview again on the authoritative local file. Until the first approved upgrade or rollback, the host includes the device, file number and metadata change time in the store digest. A metadata change can require another preview. Keep the file in place while open. A preview stays read-only. The first approved change assigns a persistent ID in the same transaction. You can still look up past decisions with their original approval values.
- A write transaction checks the snapshot again. A changed store requires a fresh review. The revision advances on deployment changes too, invalidating pending proposals. Receipts keep their original IDs and bytes. The commands above preserve state. They cannot discard conflicting records or migrate external effects.

### Recover a lost upgrade or rollback response

Two approvals can reach the same configuration. Keep the preview and its full `approval` before submitting it. If the response is lost, look up that approval in the authoritative store. After the walkthrough above, these commands return the original responses at revisions 4 and 5 respectively.

```sh
python3 "$host" change-receipt "$store" "$approval"
python3 "$host" change-receipt "$store" "$return_approval"
```

The host records a change receipt in the same transaction as the switch. It keeps this history separate from application requests. Reading either receipt runs no application, writes nothing and leaves any immediate rollback available. In Python, `host.change_receipt(db, approval)` returns the response bytes or `None` for a missing receipt.

A receipt proves a past decision in this history. Check current state separately before acting. Missing receipts give a nonzero exit and empty stdout. Older hosts did not record switches and a backup may predate them. Reconcile missing evidence before authorizing another change. The example keeps receipts indefinitely.

## Add a seat count to existing bookings

Continue after the rollback, with only booking `b` at revision 5. Keep the old executable, original files and a separate backup. Copy the rules.

```sh
candidate=$(mktemp -d)
cp examples/apps/booking/rules.mica "$candidate/rules.mica"
```

Edit the copy at `$candidate/rules.mica`. Add `, seats: int = 1` at the end of the fields in `Op`. Start the body of `admit` with `if entry.seats < 1 { fail "invalid seats"; }`. Mica assigns one seat to an old booking. The host needs no booking rules.

An ordinary upgrade still requires unchanged state bytes. For a migration, derive the complete original and expected states independently from a trusted source. This example uses exact JSON for the sample store in stored key order with no trailing newline. Never use the candidate's output as the expectation.

```sh
set -- examples/transactions/checked/main.mica "$candidate/rules.mica" examples/apps/booking/state.mica
booking_state_digest() {
    python3 -c 'import hashlib, sys
print(hashlib.sha256(sys.argv[1].encode()).hexdigest())' "$1"
}
old_state=$(booking_state_digest '[{"end":120,"id":"b","op":"book","room":"A","start":104}]')
new_state=$(booking_state_digest '[{"end":120,"id":"b","op":"book","room":"A","seats":1,"start":104}]')
python3 "$host" upgrade "$store" "$@" --check "$probe" --migrate-state "$old_state" "$new_state"
```

Check `state`, `target_state`, both deployments and configurations. After review set `migration_approval` to this preview's `approval`. The candidate must also accept the target under the same check, returning it unchanged with `"compatible"`. After revision 6 takes effect, retrying `r4` still gives the response from revision 3. Before any new application receipt, reverse the digests to preview rollback.

```sh
python3 "$host" upgrade "$store" "$@" --check "$probe" --migrate-state "$old_state" "$new_state" --approve "$migration_approval"
printf '%s' "$b" | python3 "$host" submit "$store" r4 "$@"
set -- examples/transactions/main.mica examples/apps/booking/rules.mica examples/apps/booking/state.mica
python3 "$host" rollback "$store" "$@" --migrate-state "$new_state" "$old_state"
```

After reviewing the rollback preview, set `restore_approval` to its `approval`. Revision 7 restores the exact state, program and configuration of revision 5. In this example the candidate reads the old state directly. Digests and a second pass still require independent review of the conversion.

```sh
python3 "$host" rollback "$store" "$@" --migrate-state "$new_state" "$old_state" --approve "$restore_approval"
```

## Number existing bookings

The checked booking example stores a list of operations. The [ticket application](../../examples/transactions/tickets/checked/main.mica) needs a calendar instead. For this first numbering only, the [converter](../../examples/transactions/tickets/number/main.mica) issues tickets in saved order. It never recovers missing history. Keep the original files, executable and an independent backup. Start in a fresh shell with the two synthetic bookings below.

```sh
host=examples/transactions/host.py
d=examples/transactions
t=$d/tickets
rules=examples/apps/booking/rules.mica
store=$(mktemp -d)/number.sqlite
set -- "$d/checked/main.mica" "$rules" examples/apps/booking/state.mica
python3 "$host" init "$store" "$@" --config '{"gap":5}'
printf '%s' '{"op":"book","id":"A","room":"A","start":30,"end":60}' | python3 "$host" submit "$store" a "$@"
printf '%s' '{"op":"book","id":"B","room":"A","start":70,"end":120}' | python3 "$host" submit "$store" b "$@"
python3 "$host" check "$t/number/main.mica" "$t/calendar.mica" "$rules"
python3 "$host" check "$t/checked/main.mica" "$t/calendar.mica" "$rules" --context
```

Review both programs and the original store. For these exact inputs the independent target is a list with one calendar, `issued` equal to 2 and `live` containing A with ticket 1 and B with ticket 2. Keep both bookings unchanged. The digests below use UTF-8 JSON with sorted keys, no extra spaces and no trailing newline. Never take the expected result from the converter. For a live change, independently verify every assignment. A total alone cannot establish which job owns each unit.

```sh
old_state=cefc03596bf24f3352b6f3b0c59d119622b7fd97ea84d21d79c68efd1bf4dfb9
new_state=ffbac62bf019b87292538935db39169f8dec3f69492eca0537462b1cfb654dde
set -- "$t/checked/main.mica" "$t/calendar.mica" "$rules" --context \
  --config '{"gap":5,"recovery_id":"numbered-1"}' --check '{"action":{"op":"verify","id":"all"}}' \
  --migrate-state "$old_state" "$new_state" --convert-with "$t/number/main.mica" "$t/calendar.mica" "$rules"
python3 "$host" upgrade "$store" "$@"
```

Check `converter` and `target` against the two reviewed deployment digests in order. Review the store, configuration, both state digests and the check. Use a fresh recovery ID so old actions cannot authorize new tickets. If everything matches, set `number_approval` to this preview's `approval`.

```sh
python3 "$host" upgrade "$store" "$@" --approve "${number_approval:?}"
printf '%s' '{"action":{"op":"get","id":"B"}}' | python3 "$host" observe "$store" \
  "$t/checked/main.mica" "$t/calendar.mica" "$rules" --context
set -- "$d/checked/main.mica" "$rules" examples/apps/booking/state.mica --migrate-state "$new_state" "$old_state"
python3 "$host" rollback "$store" "$@"
```

The observation at revision 3 should show ticket 2. It writes no receipt. Review the rollback to the previous application, then set `undo_numbering` to its separate approval.

```sh
python3 "$host" rollback "$store" "$@" --approve "${undo_numbering:?}"
```

Revision 4 restores the original list. Rollback uses the saved bytes and reversed digests. It cannot cross a new request receipt. Previous receipts still describe their original requests.

Only `upgrade` accepts `--convert-with`. List the converter's own `main.mica` and every imported file. In Python pass these paths as `convert_with` to `host.change`. Both migration digests are mandatory. Preview and application each run the converter on the original state alone, check its output list against the independent target digest, then require the target application to verify that list unchanged. Each invocation has its own existing application limits. The approval binds the converter deployment. A different converter, a changed snapshot or a new receipt requires a new review. If the bytes do not change, use an ordinary upgrade without migration.

### Locate a migration failure

With `--convert-with`, both programs can report the same line in a file called `main.mica`. When Mica fails during either call, read `migration` on the host's `E_TRANSACTION` error or `ApplicationError.migration` in Python. The original `message` and any input or output path stay available.

| `migration.stage` | Match `migration.deployment` to the reviewed program | Match `migration.state` to the digest of |
| --- | --- | --- |
| `converter` | Converter and its imports | Original list supplied as the whole input |
| `target` | Target and its imports, with the selected context mode | Converted list under `state` in the review input |

Compare the deployment with the corresponding `check` result before editing. For example, `input_path` of `[0]` in the converter points to the first old item. In the target, `["state",0]` points to the first converted item. The stage identifies the call that failed. Check the source data, configuration and rules before deciding what to fix. Host digest mismatches and test suite failures carry no `migration` field. A diagnostic grants no approval.

## Use an existing Python process

For several independent requests, keep the Python interpreter running. The following example rechecks the executable and selected modules, opens the store and closes it for **each** request. Mica still makes every new business decision. Replaying `first` returns its original receipt. Each completed request remains committed if a later one fails.

```sh
python3 - <<'PY'
from contextlib import closing
from pathlib import Path
from tempfile import TemporaryDirectory
from examples.transactions import host

sources = [Path("examples/transactions/checked/main.mica"),
           Path("examples/apps/booking/rules.mica"), Path("examples/apps/booking/state.mica")]
a = b'{"op":"book","id":"a","room":"A","start":60,"end":90}'
b = b'{"op":"book","id":"b","room":"A","start":104,"end":120}'
requests = [("first", a), ("second", b), ("first", a),
            ("release", b'{"op":"cancel","id":"a"}'), ("next", b),
            ("lookup", b'{"op":"get","id":"b"}')]

with TemporaryDirectory() as tmp:
    store = Path(tmp) / "book.sqlite"
    with host.application(sources) as app:
        host.initialize(store, app, b'{"gap":15}')
    for key, raw in requests:
        with host.application(sources) as app, closing(host.connect(store)) as db:
            response = host.submit(db, app, key, raw)
        print(response.decode(), end="")
PY
```

Expect `booked, conflict, booked, cancelled, booked, present` with revisions `1, 1, 1, 2, 3, 3`. The temporary store disappears after the example. Use your existing trusted store for persistent work and initialize a new one only once. Keep the executable and sources immutable while processing a request.

Pass the original JSON as `bytes` or `bytearray`. The host snapshots mutable input before checking it. This also applies to configuration, upgrade checks and receipt lookups. Keep the same bytes for retries. No listener, shared write transaction or additional application permission is needed.

## Evaluation and next steps

`python3 tests/apps/replay.py` runs both versions with their Mica tests and Python controls. Run `python3 tests/apps/e2e.py` for negative checks and `python3 tests/apps/score.py` for the current unmeasured Agent metrics. The [evaluation protocol](evaluation.md) separates application regression from complete change cost.

To run the full end-to-end suite with up to three independent workers, use `python3 tests/apps/e2e.py --parallel`. Each worker reports its group in turn. Any failed group fails the command. Leave off the flag for a serial run or to select individual tests.

Open questions include longer migration histories, receipt retention, local services, capability-scoped versioned packages, ten blind multi-module changes and autonomous language selection.

## Recheck application sources in a Rust process

The optional `app-check` feature works with default features disabled. A host can
keep one `mica_runtime::app_check::Checker` per project. Pass the complete set of
in-memory sources keyed by logical filename, including `main.mica`, optional
`tests.mica` and exactly the imported modules. The limits are 32 files and 65,536
UTF-8 bytes of source in total. The checker never reads files, runs tests or grants
capabilities. CLI invocations each start fresh. The paths below are relative to a Rust example in `examples/`.

```rust
use mica_runtime::app_check::Checker;
use std::collections::BTreeMap;

fn main() {
    let files = |tests: &str| BTreeMap::from([
        ("main.mica".into(), include_str!("apps/decision/main.mica").to_owned()),
        ("tests.mica".into(), tests.to_owned()),
    ]);
    let tests = include_str!("apps/decision/tests.mica");
    let mut checker = Checker::default();
    assert_eq!(checker.check(files(tests)), Ok(0));
    assert_eq!(checker.check(files(tests)), Ok(2));
    assert_eq!(checker.check(files(&format!("{tests}\n"))), Ok(1));
    let report = checker.impact("main.mica", "classify").unwrap();
    assert_eq!(report["incomplete"], false);
}
```

`Ok(n)` counts modules whose parsing was skipped. Identical input reuses the last
successful check. Within an edited module, `check` can skip tokenizing and
parsing a declaration that still occupies the same whole lines. It requires
identical bytes starting in column one on the same line and ending just
before a newline. If the file size changes, the checker locates the new
byte offset by line. A declaration still shared with another entry is
reparsed if it moves. For equal file sizes, only the original offsets
are tried. The intervening text must parse as
complete top-level items. If that fails, a full check determines which
diagnostic comes first. Partial reuse does not count as skipping a module.
The checker verifies the entry and capabilities, then rechecks changed
bodies in declaration name order. In edited modules this includes checking
the current parameter fields of retained `matched()` calls.

Each checker remembers at most one unbound `matched()` template for reuse
in a newly parsed body. The decoded query text must match exactly. Even
when the checker rebuilds the whole application, it can reuse this
template. It still checks the current call's argument fields and reports
errors at the current location. Different text replaces the remembered
template. The checker drops that reference if no current call uses it.
Start a fresh checker to force independent query compilation. The CLI
keeps no templates between invocations.

A change to the file set, imports, or any non-test declaration's name, defining
module or signature (including record fields) triggers a full check. Moving a
function can invalidate an unchanged caller's imports. Tests cannot be called,
so renaming one does not invalidate other tests. Parse errors during reuse
retry in ordinary import order to preserve the first diagnostic. `Err` carries
the static diagnostic as JSON and clears the session.

Use one checker per entry and module binding. `impact(file, symbol)` reports only that entry's static dependencies. `None` means the symbol is unavailable at this origin or checking failed. The host must query every entry bound to a shared file. See the [six-entry regression](../../tests/app_check.rs) for the exact file and test sets.

When two entries bind the same module, the host can share **parsed declarations**
from the other entry's last successful check. Both file maps still contain
the complete source for their entry. For example, given two checkers and the
file maps for the first two entries in the regression above, use

```rust
booking.check(booking_files)?;
let reused = transactions.check_with(
    transaction_files,
    &[("rules.mica", &booking), ("state.mica", &booking)],
)?;
assert_eq!(reused, 2); // Both checkers started empty.
```

The module name and every source byte must match. To reuse a successful
type check, the receiver also compares the full source at each direct and
indirect import name. This matters when a field's type comes from another
module. If any dependency differs, the receiver checks the shared syntax
against its own definitions. A changed signature still invalidates
callers. Each receiver computes its own impact. It parses normally on
a mismatch, a missing dependency or a collision. Entry and test files
(`main.mica`, `tests.mica`) and modules containing `matched()` never share
syntax across entries. Each entry checks queries against its own
parameter records. The first binding for a filename wins. More than 32 bindings disable
sharing. All original module and byte limits apply before reuse.

The returned count includes shared parses. No references to the other
checker survive the call. Each checker can be updated or dropped independently.
The declarations live until their last owner releases them. For an independent
full check, call `check` on a new checker. See the
[measurements](../../scripts/compile/README.md#checking-edits-in-memory).

```sh
cargo test --offline --locked -p mica-runtime --no-default-features --features app-check --lib --test app_check -- app_check::tests shared_symbol_across_explicit_entries shared_modules_keep_entry_local_diagnostics
```

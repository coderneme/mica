# Maintain an application in Mica

[简体中文](README.zh-CN.md) · [Verification](report.md) · [Design and baseline](design.md)

This local development branch builds on 0.23.0. Application mode is unreleased. Start in a checkout of this branch with Rust 1.89+, cached Cargo dependencies, a C compiler and Python 3.10+. For a first installation, prepare dependencies in a network-enabled environment. The two `run` commands below produce the review and booking results shown.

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

- The host selects `main.mica`. Direct imports like `import rules;` load sibling modules. Symbol names are unique across loaded modules. Capitalize record names. A `record` has named fields and optional scalar defaults. Use checked signed 64-bit `int`, `text`, `bool` and `[T]`. Wrap nested collections in records. JSON records reject duplicate, unknown and missing required fields.
- Each `fn` has typed parameters and an explicit result. Declare typed locals with `let` and update them with assignment. Branches use `if` and `else`. Each `for x in xs` traverses a snapshot of the list with block-local bindings. Expressions include integer addition, subtraction, multiplication, comparisons, equality, short-circuit logic and negation. `append` returns a new list, `sorted` orders text, and `ascii` checks text. `matched` takes raw text, a literal JSONL query and a record of integer parameters. Checking parses the template. Execution binds arguments and validates rows. `recover(expr, fallback)` catches explicit `fail` rejections only. Limits, overflow, permission and scan errors stop delivery.
- `app check` checks declarations and all bodies including an optional sibling `tests.mica`, without reading the request or running business code. `app run` loads just the entry and imports. `app test` runs every boolean `test` against a shared budget without stdin. Application failures exit nonzero with empty stdout and JSON on stderr containing code, phase, file, line, column, reason and repair hint. Invalid CLI syntax uses the existing CLI diagnostics.
- `context` shows the signature, direct definitions, callers and transitively affected tests. Add `--expand` for the selected body. `impact` uses the same graph. A type failure includes a conservative impact report. For incomplete or truncated analysis check the entire project. Always run the full tests after repair.

## Authority, budgets and replay

`needs stdin;` declares a requirement. The host supplies `--allow stdin` separately for check and execution. Use a trusted, immutable source directory. Imports must be regular sibling files. Application expressions have no ambient file, network, process, model or stored-job API. Legacy entry points, the embedding library and MCP keep their previous scope. Pass `--quote-wide-ints` to encode wide output integers as decimal strings.

| Option | Default | Maximum |
| --- | ---: | ---: |
| `--source-bytes` | 65,536 | 131,072 |
| `--input-bytes` | 1,048,576 | 4,194,304 |
| `--output-bytes` | 65,536 | 1,048,576 |
| `--depth` | 24 | 32 |
| `--steps` | 200,000 | 1,000,000 |

All limits are inclusive. Count loaded source bytes, input including whitespace and successful stdout including its trailing newline. Diagnostics use stderr. Depth includes the entry. Statements, expressions and each iteration consume steps. `app profile` runs the request and reports steps, peak call depth and source and input sizes alongside its result. A maximum of 32 modules, syntax nesting, evaluation stack, value depth and a 64 MiB cumulative value/scan work meter also bound execution. These logical limits give no fixed process RSS or wall time guarantee. The JSONL engine keeps its own limits.

Replay with the same executable, source tree, input bytes, grants, output encoding and limits. This mode makes no external calls and discards state after each run. Supply independently approved external replies as input if needed. The host owns transactions, deduplication and suppression of repeated writes. The booking example scans active entries for each booking and targets small, single-request workloads.

## Evaluation and next steps

`python3 tests/apps/replay.py` runs both versions with their Mica tests and Python controls. Run `python3 tests/apps/e2e.py` for negative checks and `python3 tests/apps/score.py` for the current unmeasured Agent metrics. The [evaluation protocol](evaluation.md) separates application regression from complete change cost.

First reproduce two independent requests for the same room and time. A future transactional host must serialize the decisions and replay without a duplicate write. Subsequent milestones include local services, capability-scoped versioned packages, ten blind multi-module changes and autonomous language selection.

[Project home](README.md) · **English guide** · [简体中文](GUIDE.zh-CN.md)　 / 　[Quickstart](#quickstart) · [How it works](#how-it-works) · [MCP](#connect-an-agent) · [Benchmarks](#benchmarks) · [Storage](#storage-budgets) · [Roadmap](#roadmap)

# Mica

Mica is a small scripting language for agents. Give it a stream of JSON objects and a few lines of typed code. It checks the script, reads the input once and prints a compact answer. A job that needs a later decision can save its progress and release its worker.

**v0.23.0** · Experimental · [Rust library](#run-inside-a-rust-process) · Local CLI and MCP over stdio · No API key required

**Which file type takes up the most space?** JavaScript has the most files in this [build inventory](examples/files.jsonl). These [two lines](examples/size-short.mica) keep files of at least 1 KiB, add the bytes by extension and return the top three.

```text
jsonl.at_least(.bytes, 1024)
jsonl.sum_by(.extension, .bytes, 3)
```

| Input | Most files | Most bytes |
| --- | --- | --- |
| [Original build](examples/files.jsonl) | js × 2 | **map · 8,192** |
| [One JS file grows by 4 KiB](examples/files-grown.jsonl) | js × 2 | **js · 10,240** |

Both inputs give the same 196-byte [count report](examples/files.mica). The size report catches the change. Swap the fields to total [tool usage](examples/usage.jsonl) or [test time](examples/ci.jsonl) with the same two lines.

**Experimental applications**　Start with [build review](examples/apps/decision/main.mica) or [room booking](examples/apps/booking/main.mica). Build from source to use the separate `mica app` entry. Released builds and ordinary scripts keep their existing interfaces. [Run, check and modify the applications](docs/apps/README.md). Select each shared file with `--module FILE` to [work across directories](docs/apps/README.md#share-modules-across-applications). [Keep bookings across requests](docs/apps/README.md#one-booking-across-processes) and [locate conflicts under a new policy](docs/apps/README.md#change-a-policy-without-losing-bookings). Applications can [identify rejected records](docs/apps/README.md#locate-a-rejected-record) with integer details on `fail`.

After building from this checkout, run `./target/release/mica app check examples/apps/booking/main.mica --allow stdin`. Checking reads no business input. Add `--expand` to see the entry types and which fields have defaults. The compiler checks [text and integer query parameters](docs/apps/README.md#match-text-ids-and-integer-thresholds) even in a skipped branch. To decide whether any service crossed a threshold, [count qualifying groups](docs/apps/README.md#count-qualifying-groups). At runtime, [input paths](docs/apps/README.md#locate-invalid-input) identify invalid fields and list items. Use [--reuse-field](docs/apps/README.md#check-a-field-before-saving-it) to check a returned field before saving it for another request. The host grants access again when running. Applications have no file, network, process, model or waiting-job API.

Use `app context` for contracts and related tests, then `app test` for the full suite. After renaming a function or record, [find stale references](docs/apps/README.md#find-references-after-a-rename) with its old name. If a test returns false, inspect `condition`. For a failed `==` on records or lists, `difference_path` locates the first difference inside the operands. [Test a candidate before upgrading](docs/apps/README.md#test-the-candidate-before-upgrading) with `--suite FILE`. On failure, check `review` before treating a conflict as a stored booking.

The local host checks the selected mode before creating a store. [Pin the store before queuing a request](docs/apps/README.md#pin-the-store-before-queuing-a-request) if two stores might share the same policy and revision. Review each upgrade or rollback for the exact store, even if a new store uses the same path. [Pin the policy](docs/apps/README.md#submit-under-the-reviewed-policy), [check the whole revision](docs/apps/README.md#act-on-the-revision-you-reviewed) or [cancel one reviewed booking](docs/apps/README.md#cancel-the-booking-you-reviewed). [Recheck tickets after a policy change](docs/apps/README.md#review-tickets-under-a-new-policy) or [reconcile missing receipts](docs/apps/README.md#when-the-backup-has-no-receipt). [Review and reverse a change to stored bookings](docs/apps/README.md#add-a-seat-count-to-existing-bookings) or use a separate Mica program to [number existing bookings](docs/apps/README.md#number-existing-bookings). [Check a retry without submitting it](docs/apps/README.md#match-a-retry-without-submitting-it). [Keep a quota denial on retry](docs/apps/README.md#keep-a-quota-denial-on-retry) or [release one allocation](docs/apps/README.md#release-one-allocation). [Review a restored quota ledger](docs/apps/README.md#recover-a-quota-ledger) before accepting writes. [Observe the current state without closing rollback](docs/apps/README.md#observe-without-closing-rollback).

[Replace a booking or allocation in one request](docs/apps/README.md#replace-a-booking-or-allocation-in-one-request) to keep the original when a change fails. [Changes and offline verification](docs/apps/report.md).

## Quickstart

Clone with `git clone https://github.com/coderneme/mica.git` and open the `mica` directory. Use a Unix shell, Rust 1.89+ with Cargo and a C compiler for bundled SQLite. Cargo needs a populated cache or access to its dependencies. The default CLI includes SQLite. Hosts that already provide it can [use system SQLite](#use-system-sqlite). The replay examples use Python 3.10+ and its standard library.

```sh
cargo build --release --locked --bin mica
FILES_HOME=$(mktemp -d)
./target/release/mica --home "$FILES_HOME" run examples/size-short.mica < examples/files.jsonl
./target/release/mica --home "$FILES_HOME" run examples/size-short.mica < examples/files-grown.jsonl
./target/release/mica --home "$FILES_HOME" run examples/files.mica < examples/files.jsonl
```

The first two commands report the leading extension by bytes in `top[0]`. The last counts files on the original input with the following [script](examples/files.mica).

```text
rows = jsonl.read(run)
large = jsonl.at_least(rows, .bytes, 1024)
counts = jsonl.count_by(large, .extension, 3)
return report(run, counts)
```

Four files qualify. The counts are **js × 2, css × 1, map × 1**. Each command prints one JSON object with `rows: 6`, `matched: 4` and three entries in `top`. Use **`mica run SCRIPT < input.jsonl`** for a local answer. Errors go to stderr. A bad row yields no partial summary.

**Passing the ranking to another step?** Add `--top-only` to print the value of `top` directly. The size query above goes from 213 to 76 bytes including the newline.

```sh
./target/release/mica --home "$FILES_HOME" run --top-only examples/size-short.mica < examples/files.jsonl
```

```json
[{"key":"map","sum":8192},{"key":"js","sum":6144},{"key":"css","sum":1024}]
```

Across [91 comparisons](tests/readme.py), output fell from **16,311** to **4,677** bytes with identical arrays. In **30 cases**, the ranking omitted at least one key. For example, four tools in the [tool log](examples/usage.jsonl) have positive usage. The top three leave out `format, lint`. To check coverage, keep the full report or use [`--session --rankings`](#keep-the-group-count-with-a-short-ranking) and compare `groups` with the length of `top`.

Use this option with `run` reading from stdin or [several files](#one-report-across-files), with a script file or `-e`. A single empty list is `[]`. [Separate rankings](#rank-count-and-sum-separately) and [changes](#rank-increases-and-decreases-together) return an object with two arrays. Mica validates the full summary and checks its size before printing `top`. `--manifest`, `--inputs`, `--session` and `--scripts` keep job IDs and cannot be combined with `--top-only`.

The caller supplies a finite stream. Input limits match a stored scan. Reports also share its group and summary limits. The home (default `.mica`) coordinates four scan slots. Mica checks a lock file only when trying its slot. A single `run` on stdin in a fresh home leaves one empty file, `.scan-0.lock`. Existing locks for other slots stay in place. When reading stdin, `run` saves no input or job and creates no database. It opens an existing job store read-only if you [bind a saved reference with `@report`](#bind-a-saved-reference-by-receipt). A producer that stalls can hold a slot because the deadline is checked between reads. Finish the input before calling when the producer might wait.

**One stream, one final answer.** Start each `jsonl.` call on a new line. You can [wrap long calls](#wrap-long-calls). Before grouping, apply `at_least`, `above` and `equals` in any order. Each input field can appear on the left of at most one row filter. Use `count_by`, `sum_by` or [`max_by`](#rank-by-the-largest-observation) to rank groups on one measure. Use [`group_by`](#count-and-sum-for-the-same-group) for count and sum together, and `count_value` or `sum_value` for one known key. Each accepts a subsequent [filter on group totals](#which-groups-qualify-for-review). A single call counts the tool whose name includes a comma.

```sh
./target/release/mica --home "$FILES_HOME" run -e 'jsonl.count_value(.tool, "format, lint")' < examples/usage.jsonl
```

There is one match in the [log](examples/usage.jsonl). The comma inside quotes is part of the name. Short queries read the supplied input implicitly. For individual rows, finish with [`select`](#when-the-next-step-needs-individual-rows). After grouping, you can [request a review from a short query](#request-a-review-from-a-short-query). Use the full form for `ci.*`. Keep one form per script. Compare the two-line sum with this [full script](examples/size.mica) using `mica check`. The plans match.

```text
rows = jsonl.read(run)
large = jsonl.at_least(rows, .bytes, 1024)
sizes = jsonl.sum_by(large, .extension, .bytes, 3)
return report(run, sizes)
```

**Want to keep the result?** Continue in the same shell. `submit` gives the job an ID and saves its summary in SQLite. Use it for any script with `await`. The CLI rejects `await` in `run` before reading stdin, even if the filter would match nothing.

```sh
mica_files() { ./target/release/mica --home "$FILES_HOME" "$@"; }
mica_files init
cp examples/files.jsonl "$FILES_HOME/inputs/"
mica_files check examples/files.mica
mica_files submit sizes files.jsonl --script examples/files.mica
```

Look for `"state":"done"` and `summary.top`. The [reader](src/stream/records.rs) skips unselected values. A group owns one string and either a 32-bit count or a 128-bit accumulator for signed sums. The summary reports the chosen fields, the filter, and the number of matching rows and distinct groups **before** the top K cut.

For up to four grouping fields, the reader keeps the current row's key components on the stack. Wider keys use a temporary vector. Escaped text and the group table can still allocate memory. In either case, [ties follow the declared field order](#group-by-integer-keys) and integer components sort numerically before any wide values are quoted.

* `jsonl.read(run)` reads one UTF-8 object per line from the input supplied by the host. Mica checks the entire line for valid UTF-8 before filtering, including strings in unused fields. A malformed byte stops the scan before it can return a ranking or selected rows. A selector is a dot followed by an ASCII identifier of up to 40 characters, starting with a letter or underscore.
* Row filters are optional. `jsonl.at_least` includes the lower bound and `jsonl.above` requires a strictly greater signed 64-bit integer. `jsonl.equals` compares text or [exact integers](#match-an-exact-integer). All three can [compare two integer columns in one row](#compare-each-call-with-its-own-budget). A row must satisfy every condition. For each operation, the plan and report omit unused filters, keep one condition as an object and list multiple conditions in field-name order. The original 30 exercises still use the smaller subset.
* `jsonl.count_by` groups by a nonblank text field (up to 128 UTF-8 bytes, no control characters) or an [integer key](#group-by-integer-keys). Pick 1–20 groups, [keep ties at the cutoff](#keep-ties-at-the-cutoff), [stop on a split tie](#stop-if-a-tie-crosses-the-cutoff) or [use `all` for a complete list](#return-every-qualifying-group). Tied groups sort by ascending key.
* `jsonl.sum_by(stream, .key, .value, k)` adds a signed 64-bit integer per matching row. Rank by descending sum, then ascending key, with the same key and K limits as `count_by`. The output records `sum_by` and `value`. Each entry in `top` has a key and a sum. All final group sums must fit a signed 64-bit integer, including groups outside the ranking. A large intermediate sum may cancel out.
* A filter can read the same integer that you sum. A row contributes to `matched` even if the addend is zero. By default a group whose values cancel to zero stays in the report. A script with `await` waits if at least one group remains.
* The [checker](src/plan.rs) rejects incompatible field uses before scanning. Each selected field must occur exactly once with the right type on **every** row, including filtered rows. The scanner reports the first invalid row.
* For a second example, use `.duration_ms`, `7` and `.status` on [ci.jsonl](examples/ci.jsonl). The [same three operations](tests/acceptance.py) count four failures and one pass.

### Wrap long calls

Rank the [usage log](examples/usage.jsonl) by net units and break ties by the number of charges. Put the counting condition on its own line to make it easy to see that refunds still contribute to the sum.

```sh
./target/release/mica --home "$FILES_HOME" run --top-only -e 'jsonl.group_by(.tool, .units, [.sum, .count], 1,
    count_if(.units >= 1))' < examples/usage.jsonl
```

The result is `[{"key":"lint","count":1,"sum":9}]`. The two charges for `build` add up to 10, but a refund of 2 brings the total down to 8, below `lint`.

* Keep the opening parenthesis on the same line as the call name. Inside the call you can wrap arguments, field lists, `count_if` and `indicator` conditions. Omit the trailing comma. Start the next statement on a new line.
* Write `#` comments on their own lines. Inside a JSON string, `#`, commas and parentheses are ordinary text. Use `\n` for a newline in the string.
* `mica check` locates fields and arguments by source line, counting blank lines and comments. Both LF and CRLF advance the line number by one. In the full form, the stream counts as the first argument. Whitespace and comments count toward the 4,096-byte UTF-8 limit. Retry a stored job with the original script, including its line breaks, and the original argument values.

### Reject duplicate identities

In the [inventory](examples/files.jsonl), `map` leads at 8,192 bytes. Importing `app.js` twice raises `js` from 6,144 to 10,240 bytes. Adding a different file, `dev.js`, of the same size would give the same ranking. If the inventory allows one record per path, check that condition before summing.

```sh
./target/release/mica run -e 'jsonl.require_unique(.path: text)
jsonl.sum_by(.extension, .bytes, 1)' < examples/files.jsonl
```

The original inventory still returns `map`. Append the first line to the end and the command reports `duplicate identity at rows 1 and 7` with empty stdout. It also stops if the sizes disagree. The host can investigate before deciding which row to keep.

For event IDs that are unique within each project, use this rule. Events with the same ID in different projects both contribute to usage.

```text
jsonl.require_unique(.project: text, .event_id: int)
jsonl.sum_by([.project, .tool], .units, all)
jsonl.at_least(.sum, 11)
```

**Which extensions occur twice?** After `jsonl.require_unique(.path: text)`, group by `.extension` and require `jsonl.at_least(.count, 2)`. Including `.path` in the group key would split every pair. The checker rejects that rule before reading the files. A composite identity can still vary when the group fixes only part of it.

Suppose attempt numbers are unique within each job and can only be 1 or 2. Requiring three attempts would silently exclude every job. With `jsonl.require_unique(.job:text,.attempt:int)` and `jsonl.require_range(.attempt,1,2)`, Mica rejects `jsonl.at_least(.count,3)` on groups by job before reading input. If numbering restarts in each environment, include the environment in the identity. Two environments with two attempts each can supply four rows per job.

This check covers constant and bound minimum counts, including `count_if`, hit totals from `indicator`, and counts for a prior period in the same input. A group key or an equality can fix an identity field. An equality inside a measure only fixes that field for its hits. Paired identities are unique within each period, and a `complete` interval allows each integer once. A row carrying `totals` can represent many observations. Ordinary sums can exceed one even on a single row.

* Declare the identity once, after the optional `jsonl.read` and before any row filters. The named form is `checked = jsonl.require_unique(rows, .event_id: int)`. The check covers every input row, including rows that subsequent filters discard. Multiple fields form a single identity. Text compares by decoded UTF-8 bytes and cannot be blank. Signed 64-bit integers follow the [input convention](#reading-integers-forwarded-by-a-host).
* `check`, `mica_check` and summary reports list the identity fields and types in `require_unique`, sorted by field name. Rust hosts can inspect `MatchConditions.require_unique`. Fields used only for validation stay out of `select` output. A duplicate fails the entire scan. In a stored batch, no job depending on that scan is created. Other inputs proceed independently.
* The index retains identities and row numbers for one scan. Memory grows with the number and length of identities. Omit the instruction if repeated identities are valid. Existing scripts still keep repeated rows. [One scan of multiple files](#one-report-across-files) also detects duplicates across files. Separate calls have independent indexes. Uniqueness alone cannot detect missing rows. To detect changes in transit, also [check the approved input](#check-the-input-approved-by-the-host).

Forwarding the event IDs 2⁵³ and 2⁵³ + 1 through JavaScript can round both to the same number, producing a duplicate error. If only the second event is present, its rounded ID remains unique. Send with `--quote-wide-ints` and put `jsonl.read("quote_wide")` before `require_unique` in the receiver to preserve both IDs.

### Check an approved inventory

If both builds replace `app.js` with `aux.js`, the paths remain unique and every file still has a partner. A host can approve paths before it knows the sizes. Take the expected names from an independent build plan. Hashing the data under review would miss the substitution.

```sh
expected=$(python3 - <<'PY'
import hashlib, json

paths = ["app.js", "app.css", "mark.svg", "vendor.js", "app.js.map", "theme.css"]
lines = [(json.dumps({"path": p}, sort_keys=True, ensure_ascii=False,
                     separators=(",", ":")) + "\n").encode("utf-8") for p in paths]
print(hashlib.sha256(b"".join(sorted(lines))).hexdigest())
PY
)
./target/release/mica run --arg "expected=$expected" -e '
jsonl.require_unique(.path:text, inventory($expected))
jsonl.at_least(.bytes,8192)
jsonl.sum_by(.extension,.bytes,1)' < examples/files-grown.jsonl
```

In [this build](examples/files-grown.jsonl), `js` leads with 8,192 bytes. Reordering rows still works. Removing or renaming `theme.css` stops delivery with `inventory SHA-256 mismatch` even though the file falls below the size cutoff.

* End `require_unique` with `inventory($expected)` or supply a quoted 64-digit hexadecimal digest inside `inventory(...)`. Each identity must occur exactly once across all input parts. Count trailers contribute no keys. For two builds, use `jsonl.require_unique(.build:int,.path:text,inventory($expected))` and approve every path in each build. Add [`require_pairs`](#pair-inputs-before-filtering) to catch objects moving between groups.
* Encode each identity as one compact UTF-8 JSON object with names in lexical order and a final LF. Escape strings as above. Write integers as decimal numbers even for `quote_wide` input. Sort whole lines by bytes, concatenate and take SHA-256. The empty inventory hashes zero bytes. The host must retain every digit of wide integers.
* `check`, `mica_check` and full summaries include `inventory_sha256` only when enabled. Rust hosts can inspect `MatchConditions.inventory_sha256`. Add `inventory_sha256: None` to existing struct literals. This option stores canonical keys and sorts their index. Other fields can change. To check all original bytes including the sizes, also [check the input digest](#check-the-input-approved-by-the-host).

### Require a matching input row

In the [inventory](examples/files.jsonl), `mark.svg` is only 380 bytes. When summing files of at least 1,024 bytes, the host needs to know whether an empty result means the file was small or the inventory omitted it.

```sh
./target/release/mica run --top-only -e 'jsonl.require_row(.path == "mark.svg")
jsonl.at_least(.bytes, 1024)
jsonl.sum_value(.path, .bytes, "mark.svg")' < examples/files.jsonl
```

The original input returns `[]`. The file was present and below the threshold. Change only the name in the input to `mask.svg` and the command fails with `require_row 1: no input row matched all conditions` and empty stdout. Omit the first line of the script and even the full reports are identical.

* Declare requirements after the optional `jsonl.read` and before row filters. With `jsonl.require_row(.stage == "check", .tool == $tool)`, **one row** must meet both conditions. The named form is `seen = jsonl.require_row(rows, .stage == "check", .tool == $tool)`. The check passes all rows through. Every declaration must be satisfied. Separate declarations can match rows in [different files](#one-report-across-files) or share a single row.
* Each field can appear on the left once per declaration. `==` compares decoded JSON text or exact integers. Integers also support `>` and `>=`. For example, `jsonl.require_row(.id == .expected, .units > 1)` requires a row where the two integer IDs agree and usage exceeds 1. Every row must contain each field exactly once with the expected type, even after a match. Follow the [integer convention at both ends](#reading-integers-forwarded-by-a-host) when forwarding wide integers. For an [exact ID](#match-an-exact-integer) use `==`.
* `check`, `mica_check` and summary reports list `require_rows` in declaration order, starting at 1 in error messages. Within each entry, `equals`, `equals_int`, `at_least`, `above` and `compare_int` are each sorted by field name. Rust hosts inspect `MatchConditions.require_rows`. A missing match withholds the report, counts or selection and prevents creation of any wait that depends on this scan. Fields used only for validation stay out of `select` output.

For a single unfiltered key, `sum_value` already distinguishes a zero total from an absent key. A required row can be present while other rows are missing. To allow only one entry per path, also [declare a unique identity](#reject-duplicate-identities). To verify the entire input byte for byte, [check the approved input](#check-the-input-approved-by-the-host).

### Check integer ranges before delivery

A host stores milliseconds in an unsigned 32-bit field. Two durations of 2,147,483,648 ms each fit, but their sum becomes zero in a JavaScript `Uint32Array`. When the host can only accept that width, stop delivery on an out-of-range value.

```sh
./target/release/mica run --top-only -e 'jsonl.require_range(.duration_ms, 0, 4294967295)
jsonl.equals(.status, "failed")
jsonl.sum_by(.signature, .duration_ms, 1)
jsonl.require_range(.sum, 0, 4294967295)' < examples/ci.jsonl
```

The [sample](examples/ci.jsonl) returns `[{"key":"db-unavailable","sum":2100}]`. The two checks protect individual inputs and the totals the host receives.

* **Before grouping**, declare checks before row filters. Even a passing test must have exactly one valid `duration_ms`. Fields used only for validation stay out of `select` output. A filter like `jsonl.at_least` would silently drop smaller values.
* **To check every group**, use `.sum` from `sum_by`, `sum_value` or `group_by`. Declare the check before group filters. Mica finishes all files and applies refunds before testing each final sum, even for groups excluded by filters or the ranking limit. A named sum covers only that key. No groups means no sums to check. Use [`require_row`](#require-a-matching-input-row) to require a record.
* **Both bounds are inclusive.** For row values and group sums, use signed 64-bit integers or parameters. Before grouping, you can also [use bounds from the same row](#use-bounds-from-the-same-row). The minimum cannot exceed the maximum. Declare at most one range per field at each stage. The named forms include `valid = jsonl.require_range(rows, .duration_ms, 0, $max)` and `checked = jsonl.require_range(totals, .sum, 0, $max)`. A violation withholds all output and prevents creation of a wait that depends on this scan.
* **Host approval.** Plans and reports list `field`, `min` and `max` in `require_ranges` in declaration order. The separate `require_sum` holds bounds on group sums. Rust exposes `MatchConditions.require_ranges` and `ReportSpec.require_sum`. To check [the entire ranked list](#check-totals-for-the-final-list), use `top` after group filters and verify `require_top`. Unused checks are absent from JSON.

For a host that accepts only JavaScript safe integers, use bounds of `-9007199254740991` and `9007199254740991`. If the host supports larger values, [`--quote-wide-ints` and `BigInt`](#passing-large-integers-between-languages) preserve the full result. A range check cannot restore digits lost in an earlier conversion.

### Check consecutive IDs

Suppose a ledger assigns one ID to each entry in a known interval. In the [usage log](examples/usage.jsonl), `build` has a net charge of `6 + 4 - 2 = 8`. Repeating the `+4` and losing the `-2` preserves the eight rows but raises the total to 14, enough to trigger review at 9. If the source supplies consecutive IDs and independent endpoints, require each ID exactly once.

```sh
./target/release/mica run --top-only --arg lo=9007199254740992 --arg hi=9007199254740994 \
  -e 'jsonl.read("quote_wide")
jsonl.require_range(.offset, $lo, $hi, "complete")
jsonl.sum_by(.tool, .units, all)
jsonl.at_least(.sum, 9)' <<'DATA'
{"offset":"9007199254740994","tool":"build","units":-2}
{"offset":"9007199254740992","tool":"build","units":6}
{"offset":"9007199254740993","tool":"build","units":4}
DATA
```

The result is `[]`. Delete the first record or replace it with a copy of the last one and the check fails before delivery.

* Declare the check before row filters. Both endpoints must be integers or integer parameters. The inclusive interval can contain up to 500,000 values in any order. With [`--parts`](#one-report-across-files), coverage spans the whole list. Individual files can have gaps. The full form is `checked = jsonl.require_range(rows, .offset, $lo, $hi, "complete")`.
* Plans and reports add `"complete":true` to the relevant `require_ranges` entry. Check `InputRange.complete` in Rust. Ordinary ranges use `false` and omit the flag in JSON. If a producer filters rows, [`--preserve-matches`](#keep-the-rows-the-consumer-needs) requires the completeness check to run before those filters in the producer.
* Obtain IDs and endpoints from the original source. Renumbering received rows or deriving endpoints from them can hide omissions. For sparse IDs, use [`require_unique`](#reject-duplicate-identities) to detect repeats. When only reports are available, [check the intervals across parts](#check-intervals-across-parts).

### Use bounds from the same row

Each build has its own release window. The host requires every event to fall within its window, including the endpoints. JavaScript `Number` treats the start below and the instant one nanosecond earlier as equal. Preserve the integers with [`"quote_wide"`](#reading-integers-forwarded-by-a-host), check every record, then send only the requested columns.

```sh
printf '%s\n' '{"build":42,"at":"1700000000000000001","start":"1700000000000000001","end":"1700000000000000010"}' |
  ./target/release/mica run -e 'jsonl.read("quote_wide")
jsonl.require_range(.at, .start, .end)
jsonl.select(.build:int, .at:int, "quote_wide")'
```

The result is `{"build":42,"at":"1700000000000000001"}`. Subtract one from `at` alone and the command fails with `.start exceeds .at` on row 1. It delivers no rows. Use this check only when a single violation should stop delivery.

* Every row must satisfy `start ≤ at ≤ end`. Each bound can be a constant, an integer parameter or another column. Column names are fixed at compile time. A field cannot bound itself. Using the same other column for both bounds requires equality. Every referenced field must appear exactly once as an integer, even on filtered rows. Bounds on a finished `.sum` still require constants or parameters.
* `check`, `mica_check` and full reports include `{"field":"at","min":{"field":"start"},"max":{"field":"end"}}` in `require_ranges`. Literal bounds retain their JSON format. When upgrading a Rust host, match each of `InputRange.bounds.min` and `max` against `InputBound::Integer` or `InputBound::Field`. Approve the name and direction of each bound.
* With [`--preserve-matches`](#keep-the-rows-the-consumer-needs), a producer that can drop rows must enforce each required column bound before filtering. Another column with the same values on a sample cannot substitute for the specified one.

### Match an exact integer

Which tool used the most units in November? A lower bound of `202611` also admits a December refund. That brings `build` down to 4 and leaves `lint` ahead with 9. Match the billing cycle exactly to keep November's 12 units for `build`.

```sh
printf '%s\n' '{"cycle":202611,"tool":"build","units":12}' \
  '{"cycle":202612,"tool":"build","units":-8}' \
  '{"cycle":202611,"tool":"lint","units":9}' |
  ./target/release/mica run --top-only --arg period=202611 \
  -e 'jsonl.equals(.cycle, $period: int)
jsonl.sum_by(.tool, .units, 1)'
```

This returns `[{"key":"build","sum":12}]`. With a fixed cycle, write `jsonl.equals(.cycle, 202611)`. For a text code like `"007"`, keep the quotes. Integer 7 and text `"7"` require different column types. Mica checks the type on every row.

* In `jsonl.equals` and `==`, a bare `$name` still expects text. Write `$name: int` at each integer equality. The host passes the value once as decimal text. The compiler fixes the type before binding. Changing `--fields` or passing digits by themselves cannot switch the comparison. Other scalar positions keep their expected types. An explicit `: int` or `: text` must agree.
* To require a specific build before counting its failures, use the same ID in the [input requirement](#require-a-matching-input-row) and the row filter. The following receiver expects a producer using [`--quote-wide-ints`](#reading-integers-forwarded-by-a-host). Pass `--arg id=9007199254740992`. If only build `9007199254740993` reported, the scan fails. Converting that later ID to a JavaScript `Number` first would lose the distinction. A record establishes presence. The host must separately decide which statuses qualify for release.

```text
jsonl.read("quote_wide")
jsonl.require_row(.signature == "publish", .build_id == $id: int)
jsonl.equals(.build_id, $id: int)
jsonl.equals(.status, "failed")
jsonl.count_value(.signature, "publish")
```

* `count_if(.attempt == 1)` counts first attempts while the sum includes every matching attempt. Use `jsonl.equals(.attempt, 1)` before grouping to restrict both measures.
* Plans and full reports distinguish `equals_int` from `equals` even when a wide integer travels as a string. Rust hosts check `MatchConditions.equals_int`, `RowRequirement.equals_int` and `CountIf::EqualsInt` for the respective comparisons.

### Which groups qualify for review?

Every file type totaling at least 5 KiB needs review, but there is only one slot in the first round. Group by extension and apply the minimum to the sum.

```text
jsonl.sum_by(.extension, .bytes, 1)
jsonl.at_least(.sum, 5120)
```

In the [inventory](examples/files.jsonl), `map` takes 8,192 bytes and the two `js` files total 6,144 bytes. Filtering individual files by size would miss `js`. The full report tells the host that it needs one more slot.

```json
{"rows":6,"matched":6,"groups":2,"top":[{"key":"map","sum":8192}],"sum_by":"extension","value":"bytes","min_total":5120,"input_bytes":303}
```

Reduce `app.js` from 4,096 to 2,048 bytes. First place stays the same, but `groups` drops to 1. One slot now suffices.

* After grouping, you can [apply a common minimum and a group reference to the same measure](#apply-a-common-minimum-and-a-group-reference-to-the-same-measure). `at_least` includes equality and [`above` requires a strictly greater result](#review-only-groups-above-a-threshold). Use `.sum` after `sum_by`, `.count` after `count_by` and `.max` after [`max_by`](#rank-by-the-largest-observation). For counts and sums you can also [compare each group with the overall total](#compare-each-group-with-the-overall-total). The preceding step supplies these fields, so omit them from `--fields`. Count, sum and maximum thresholds are signed 64-bit integers. The [mean can also use a fraction](#use-a-previous-mean-as-a-threshold). When counting individual rows, the condition must allow a match within 500,000 rows. [Partial reports](#combine-partial-reports) supply their own observation counts.
* `matched` counts rows passing the row filters and any named key. `groups` counts all groups meeting all group conditions before limiting `top`. Rust's `Program::counts` returns both counts in one scan. Both this method and `matched` check the full 8 KiB report budget, including escapes and quotes on wide integers, without keeping an output buffer. The `--top-only` array cannot tell you how many qualifying groups remain.
* All groups must pass the group limit and any final sum checks. For a count or sum alone, plans and reports store the group minimum in `min_total` and row minima in `at_least`. A maximum uses `min_peak`. Omitted minima have no field.

In the [tool log](examples/usage.jsonl), three entries for `test` have amounts 0, 5 and −5. The [net usage review](examples/net-review.mica) applies `paid = jsonl.at_least(totals, .sum, 1)` after summing and before waiting. A net of zero gives `matched` 3 and `groups` 0, so the job finishes locally. Change −5 to −4 and the net reaches 1, triggering the wait.

### Set an upper bound on groups

An 8 KiB cache has room for one entire file type. To fill as much space as possible, total the bytes per extension, exclude groups over budget and take first place.

```sh
./target/release/mica run --top-only -e '
jsonl.sum_by(.extension, .bytes, 1)
jsonl.at_most(.sum, 8192)' < examples/files-grown.jsonl
```

The result is `[{"key":"map","sum":8192}]`. Increase `map` by one byte or change `at_most` (≤) to `below` (<) and you get `css` at 1,984 bytes. Taking the largest group first would give you `js` both times. If any oversized group should stop delivery, use `jsonl.require_range(.sum, 0, 8192)` before all group filters.

To pick the busiest route within a failure rate limit, bound the exact mean and rank by calls. Even when both operands arrive intact, dividing them in binary64 makes these rates look equal.

```sh
./target/release/mica run --top-only -e '
jsonl.require_range(.failed, 0, .calls)
jsonl.group_by(.route, totals(.failed, .calls), .count, 1)
jsonl.at_most(.mean, ratio($loss, $calls))' --arg loss=20000000 --arg calls=2000000001 <<'DATA'
{"route":"a","failed":20000001,"calls":2000000101}
{"route":"z","failed":20000000,"calls":2000000001}
DATA
```

Route `z` meets the limit exactly. Route `a` handles more calls but exceeds the limit by one in the cross products. With `below` neither qualifies, so `groups` is zero, `top` is empty and a job with a wait finishes locally. To select the [lowest rate](#rank-by-the-lowest-value), rank by `asc(.mean)`.

* Each computed `.count`, `.sum`, `.max` or `.mean` accepts one common upper bound alongside lower bounds. Use a signed 64-bit integer or parameter. Means also accept `ratio`. A `count_if` cannot supply a mean's denominator. You can [cap each group’s share of the total](#pick-a-canary-with-a-traffic-cap). For the original measures you can also [set a different cap for each group](#set-a-different-cap-for-each-group). When [combining partial reports](#combine-partial-reports), set the bound only after the merge so a later refund counts.
* Check `max_count`, `max_sum` and `max_mean` in `check`, `mica_check` or the full report. For example, `"max_sum":8192` includes equality and `"max_sum":{"below":8192}` excludes it. The script automatically uses [`quote_wide`](#passing-large-integers-between-languages). Rust callers read `GroupUpperBound::AtMost` or `Below` through the three fields of the same names on `ReportSpec`. Add three `None` values to older struct literals.

### Group by multiple fields

Which tools appear at least twice in the same stage? In the [tool log](examples/usage.jsonl), `build` and `test` each have a separate adjustment. Grouping by stage and tool keeps those adjustments in their own groups.

```sh
./target/release/mica run --top-only -e 'jsonl.count_by([.stage, .tool], all)
jsonl.at_least(.count, 2)' < examples/usage.jsonl
```

```json
[{"key":["check","test"],"count":2},{"key":["compile","build"],"count":2}]
```

For net usage across stages, group by `.tool` alone so that adjustments offset the original charges. For a separate allowance per project and tool, use `jsonl.sum_by([.project, .tool], .units, all)`. Two ledgers can agree on every project total and every tool total yet disagree on which pairs exceed their allowances.

* `count_by`, `sum_by`, `max_by` and `group_by` accept a list of two or more distinct fields. Each component can be text or an [integer](#group-by-integer-keys). Ties sort by the first component, then the second and so on, by ascending UTF-8 bytes for text and numeric value for integers.
* Plans and reports list the grouping fields in script order. Each `key` is a JSON array in that same order. Compare the components individually. Joining with commas would confuse `["a,b","c"]` with `["a","b,c"]`. See [JavaScript lookups](#looking-up-pairs-in-javascript). A single text field still uses `.tool` and keeps the JSON string format.
* For one known combination, filter each field with `jsonl.equals` before grouping. `count_value` and `sum_value` still take a single text key.

### Group by integer keys

Two accounts used 6 and 4 units. Does either account reach the 9-unit review threshold for a tool? Passing the raw JSON through JavaScript's `JSON.parse` and converting the account IDs to strings can merge these adjacent integers. The combined total of 10 triggers an unnecessary review.

```sh
printf '%s\n' '{"account":9007199254740992,"tool":"build","units":6}' \
  '{"account":9007199254740993,"tool":"build","units":4}' |
  ./target/release/mica --quote-wide-ints run -e 'jsonl.sum_by([.account: int, .tool], .units, all)
jsonl.at_least(.sum, 9)'
```

The report has 2 matching rows, 0 qualifying groups and an empty `top`. Omit the last line to see both accounts. Mica reads signed 64-bit integers from the original data. If a host parses the rows before forwarding them, agree on [how to transfer wide integers](#reading-integers-forwarded-by-a-host) first. Rounding before transfer loses information.

* **Choose the type.** With `jsonl.count_by(.build: int, 1)`, build 2 wins a tie against build 10. For text labels, use `.build` or `.build: text`. Then `"10"` sorts before `"2"`, and `"02"` and `"2"` remain distinct. A host schema checks the script without changing its types.
* **Check the plan.** If any key component is an integer, the plan and report describe every position. Here `sum_by` is `[{"field":"account","kind":"int"},{"field":"tool","kind":"text"}]`. A single integer key uses one object. Rust hosts check both `ReportSpec.group_by` and `group_types`. Use [`check --from-select`](#check-two-scripts-that-exchange-rows) for a handoff.
* **Read by position.** `--quote-wide-ints` also protects wide integers in keys. With the threshold removed, use [`micaInt(key[0])`](#passing-large-integers-between-languages) for the account and keep `key[1]` as text. Use `--top-only` only when you know the key schema, since it omits the types. For a specific integer, use `jsonl.equals(.build, 2)` followed by `jsonl.count_by(.build: int, 1)`.

### Keep ties at the cutoff

Which extensions appear most often in the [build inventory](examples/files.jsonl)? Both `css` and `js` have two files. With one slot, use `1` to pick `css` by key. To review every extension tied for first place, use `with_ties(1)`.

```sh
./target/release/mica run --top-only -e 'jsonl.count_by(.extension, with_ties(1))' < examples/files.jsonl
```

```json
[{"key":"css","count":2},{"key":"js","count":2}]
```

Use `with_ties(k)` with `count_by`, `sum_by`, `max_by` or `group_by`. After filtering groups, Mica takes the first K positions and includes every group tied with the Kth group. If two groups share first place and every other score is lower, `with_ties(2)` returns just those two. If fewer than K qualify, Mica returns them all.

* When ranking by sum alone, equal sums tie. With [`[.sum, .count]`](#rank-by-two-measures), both measures must match. With [`separate`](#rank-count-and-sum-separately) or [`changes`](#rank-increases-and-decreases-together), each list has its own cutoff. Tied groups appear in ascending key order.
* K is an integer from 1 to 20. You can also write `with_ties($k)`. The host must allow more than K results. For the example above, verify `"limit":{"with_ties":1}` using `check` or `mica_check` before submission. The full report includes this field too. Binding `$k` changes only the number. For a hard limit, use a plain number to break ties by key or [stop if a tie crosses the cutoff](#stop-if-a-tie-crosses-the-cutoff).
* `groups` still counts all qualifying groups before truncation. If the entire summary exceeds 8 KiB, Mica withholds the result even with `--top-only`. Use `all` to request every qualifying group.

### Stop if a tie crosses the cutoff

A reviewer has one slot and requires a sole leader in net usage. Use `reject_split_ties(1)` to check the scores before returning a report or waiting for a reply.

```sh
./target/release/mica run --top-only -e 'jsonl.sum_by(.tool, .units, reject_split_ties(1))' < examples/usage.jsonl
```

In the [log](examples/usage.jsonl), `lint` leads 9 to 8. The command returns `[{"key":"lint","sum":9}]`. Change the zero for `test` to 9 and both tools score 9. A plain limit of `1` still produces the same full report byte for byte. The guarded query reports `reject_split_ties(1): limit splits a tie on .sum` and withholds the list.

| Host policy | Limit | Result when the two tools tie |
| --- | --- | --- |
| Break ties by key | `1` | `lint` |
| Review everyone tied for first | `with_ties(1)` | `lint` and `test` |
| Keep the hard limit and never split a tie | `reject_split_ties(1)` | Stop for a host decision |

* `count_by`, `sum_by`, `max_by` and `group_by` accept `reject_split_ties($k)` with K from 1 to 20. After combining all inputs and applying group filters, only a tie between positions K and K+1 causes this error. Ties inside the list are fine. If fewer than K groups qualify, all are returned. Zero qualifying groups still complete normally.
* A two-measure order requires equality on both measures. Mica compares [means](#rank-by-mean) and [shares](#rank-by-share) as exact fractions. With `separate` or `changes` each list gets K slots. If either list splits a tie, the entire report fails. The two lists together can contain more than K distinct groups.
* Check `"limit":{"reject_split_ties":1}` in `check` or `mica_check`. Rust hosts check `GroupLimit::RejectSplitTies(1)`. A split tie fails `run`, `counts` and `matched`. Read the limit and ranking fields through `err.downcast_ref::<mica::SplitTie>()`.
* On failure a single `run` without `--session` writes nothing to stdout, `submit` creates no new job and `batch` reports each affected item as an error. Leave the decision open. Treating failure as zero qualifiers would clear the review incorrectly. Obtain host approval for any change to the limit or ranking criteria.

### Check the number of qualifying groups

A reviewer has three slots and must see every qualifying tool. Drop the last row from [usage.jsonl](examples/usage.jsonl) and the top three still read `build` 10, `lint` 9 and `test` 5. With the last row present, `format, lint` qualifies too. The same three results would hide a fourth decision.

```sh
./target/release/mica run --top-only --arg slots=4 -e 'jsonl.at_least(.units, 1)
jsonl.sum_by(.tool, .units, $slots)
jsonl.require_range(.groups, 1, $slots)' < examples/usage.jsonl
```

With four slots the list includes all four tools. Set `slots=3` and the command reports four qualifying groups and prints no ranking. Using the same bound twice ties capacity to the cutoff. To inspect only the three largest observations while checking that 51 distinct tests are present, use `jsonl.max_by(.test, .elapsed_us, 3)` followed by `jsonl.require_range(.groups, 51, 51)`.

* Place this check **after the last group filter**. It checks `groups` once across all parts before truncation and tie handling. Both endpoints are inclusive integers or parameters from 0 to 2,048. A lower bound of 1 rejects an empty result. Before grouping, `.groups` refers to an input column as usual.
* This counts qualifying keys. A two-list `separate` report counts each eligible key once. For `changes`, it counts keys with a nonzero change across both directions, including with `"union"`. For full coverage of two lists, consider [`all`](#return-every-qualifying-group). To check **which** records arrived, use an [approved inventory](#check-an-approved-inventory). Two different key sets can have the same size.
* `check`, `mica_check` and full reports carry `require_groups` with `min` and `max`. The program uses `quote_wide`. A violation stops delivery even with `--top-only`, before saving a job or requesting a reply. In Rust inspect `ReportSpec.require_groups`. Add `require_groups: None` to existing struct literals when no such check is expected.

### Check which groups qualify

A reviewer has approved exactly `build`, `lint` and `test` for follow-up and wants to see the two largest totals. Count positive charges and keep tools with at least four units. In [usage.jsonl](examples/usage.jsonl), swap the 5 units on `test` with the 2 units on `format, lint`. Even the full report for a two-place ranking stays byte-for-byte identical. The third qualifying tool has changed.

```sh
keys=$(python3 - <<'PY'
import hashlib, json

approved = ["build", "lint", "test"]
rows = [(json.dumps({"tool": k}, sort_keys=True, ensure_ascii=False,
                    separators=(",", ":")) + "\n").encode("utf-8") for k in approved]
print(hashlib.sha256(b"".join(sorted(rows))).hexdigest())
PY
)
./target/release/mica run --top-only --arg "keys=$keys" -e '
jsonl.at_least(.units, 1)
jsonl.sum_by(.tool, .units, 2)
jsonl.at_least(.sum, 4)
jsonl.require_group_keys($keys)' < examples/usage.jsonl
```

The original prints `[{"key":"build","sum":10},{"key":"lint","sum":9}]`. The swap now stops delivery before a waiting job can be created. Use this check when you know the **exact set** independently. An extra key or a missing key fails the check. If any subset is acceptable, [request all groups](#return-every-qualifying-group) and check membership in the host.

* Put `jsonl.require_group_keys` after the last group filter. It checks the distinct keys counted by [`groups`](#check-the-number-of-qualifying-groups) across all input parts before the cutoff. `separate` counts each key once. `changes` includes only keys with a nonzero change, in either direction. The digest binds membership. To verify scores, ranking order or the bytes of the input, check those separately.
* Use the [inventory encoding](#check-an-approved-inventory) with one object per approved key, including all grouping fields sorted by name. For `[.team,.id:int]` use e.g. `{"id":9007199254740993,"team":"a,b"}` and a newline. Use exact decimal integers even on `quote_wide` inputs. Sort lines as UTF-8 bytes. The empty set hashes zero bytes. For partials use each script's own field names and check each segment separately from the merged result.
* Supply a quoted SHA-256 or a text parameter. `check`, `mica_check` and full summaries include `group_keys_sha256`. This check uses `quote_wide`. Rust hosts can inspect `ReportSpec.group_keys_sha256` and add `group_keys_sha256: None` to older literals. Mica encodes and sorts the qualifying keys only when asked. With [short session replies](#keep-the-group-count-with-a-short-ranking), keep the approved program digest in the host.

### Return every qualifying group

To review every tool with positive net usage, replace the numeric limit with `all`. Sum charges and refunds first, then apply the minimum.

```sh
./target/release/mica run --top-only -e 'jsonl.sum_by(.tool, .units, all)
jsonl.at_least(.sum, 1)' < examples/usage.jsonl
```

```json
[{"key":"lint","sum":9},{"key":"build","sum":8},{"key":"format, lint","sum":2}]
```

The top two omit the tool named `format, lint`. Even a top 20 can miss a 21st group. Use the unquoted literal `all` in the limit position of `count_by`, `sum_by`, `max_by` or `group_by`. Ordering and tie breaks stay the same. A numeric parameter `$k` still takes only integers from 1 to 20. The host must approve a complete list separately.

* Look for `"limit":"all"` in `check` or `mica_check`. The summary includes this field. A single list has length `groups`. For [`changes`](#rank-increases-and-decreases-together), the two lengths add up to `groups`. An empty ranking skips the wait unless [the pooled mean changed](#compare-all-eligible-groups) or [union](#compare-groups-entering-and-leaving-a-set) membership changed. Empty input still fails.
* The scan still allows at most 2,048 distinct matching keys. A summary over 8 KiB makes `run` fail without printing any part of the list, even with `--top-only`. Stored jobs measure this budget using the [declared output format](#keep-large-integers-exact-after-a-restart), with JSON numbers by default. An oversized summary creates no job or pending request. Quoting wide integers only when reading a saved job can add bytes on the wire. Check each batch receipt separately.
* The list covers groups passing both row and group filters on the input received. Check separately that the upstream source sent every expected row. For one known key use `count_value` or `sum_value`. For just the number of qualifying groups, take one and read `groups`.

### Rank by the largest observation

Which tool had the largest single charge? In the [tool log](examples/usage.jsonl), `test` has entries of 0, 5 and −5. Change the last two to 11 and −11. Its count, net usage and mean stay the same, but it now beats `lint` at 9.

```sh
./target/release/mica run --top-only -e 'jsonl.max_by(.tool, .units, 2)' < examples/usage.jsonl
```

The original log gives `[{"key":"lint","max":9},{"key":"build","max":6}]`. To consider charges only, put `jsonl.above(.units, 0)` first. For the slowest individual run of each test, use `jsonl.max_by(.test, .elapsed_us, 3)` to see the three largest peaks. Measure the full run separately to decide whether an optimization saved time.

* `jsonl.max_by(stream, .key, .value, k)` keeps the largest signed 64-bit observation for each matching key across all parts. A group containing only −8 and −3 gives −3. An absent key produces no result. Each item identifies the group and its maximum, without identifying the source row. Higher values come first, then keys in ascending order. The key, tie and limit options are the same as for `sum_by`.
* Apply `at_least`, `above`, `at_most` or `below` to `.max` after grouping and before the cutoff. For example, `jsonl.above(.max, per_group(.cap))` checks each peak against a cap that must agree within the group. `jsonl.above(.max, same_metric($prior))` requires a complete `all`, `quote_wide` `max_by` report with matching keys, value column and row filters. A sum cannot stand in for a maximum.
* Use `jsonl.report("quote_wide")` across binary64 hosts. Compare wide values as exact integers. Check `max_by`, `value`, optional `min_peak` and `max_peak`, and the limit before delivery. Rust hosts matching exhaustively on `Metric` or `GroupField` need arms for `Metric::Max { value, min_peak, max_peak }` and `GroupField::Max`.

### Count and sum for the same group

Review tools with at least two entries and net usage of at least 8. Send the one with the highest net usage first. In the [tool log](examples/usage.jsonl), `lint` has one entry of 9 and `build` has three entries of 6, 4 and −2. Intersecting the two first-place lists would miss `build`.

```text
jsonl.group_by(.tool, .units, .sum, 1)
jsonl.at_least(.count, 2)
jsonl.at_least(.sum, 8)
```

```json
{"rows":8,"matched":8,"groups":1,"top":[{"key":"build","count":3,"sum":8}],"group_by":"tool","value":"units","rank_by":"sum","min_count":2,"min_sum":8,"input_bytes":490}
```

* `jsonl.group_by(stream, .key, .value, .sum, k)` reads the input once and keeps the matching row count and integer sum for each key. Zero and negative entries count as rows too. To include only positive usage, put `jsonl.at_least(.units, 1)` before grouping. This also excludes refunds from the sum.
* Minima and [upper bounds](#set-an-upper-bound-on-groups) are optional and can appear in any order. Mica checks the range of every final sum before keeping groups that meet all conditions. A single `.sum`, `.count` or [`.mean`](#rank-by-mean) ranks descending by default, then by ascending key. You can also [rank by the lowest value](#rank-by-the-lowest-value). Other options let you [rank by the amount over a threshold](#rank-by-the-amount-over-a-threshold) or [rank by growth rate](#rank-by-growth-rate). Pick 1–20 groups, keep ties with `with_ties(k)`, stop on a split tie with `reject_split_ties(k)` or use `all`. `groups` includes all qualifying groups beyond the cutoff.
* Check the [waiting script](examples/repeat-review.mica) with `--arg records=2 --arg floor=8`. Change the adjustment for `build` from −2 to −3 and `groups` drops to 0. The job finishes locally. For JavaScript callers, `--quote-wide-ints` covers large values in `min_sum` and the sums in `top`.

### Rank by mean

In the [tool log](examples/usage.jsonl), `check` takes the most time overall at 282 ms across four calls. To investigate slow individual calls, consider stages with at least two calls averaging 80 ms or more. Pick the highest mean.

```sh
./target/release/mica run --top-only -e 'jsonl.group_by(.stage, .duration_ms, .mean, 1)
jsonl.at_least(.count, 2)
jsonl.at_least(.mean, 80)' < examples/usage.jsonl
```

```json
[{"key":"compile","count":2,"sum":200}]
```

`compile` averages 100 ms and `check` averages 70.5 ms. In the [updated inventory](examples/files-grown.jsonl), `jsonl.group_by(.extension, .bytes, .mean, 1)` finds the largest average file size for `map`. The largest total belongs to `js`.

* For individual observations, `.mean` uses the sum and count of all matching rows in the group, combining both across files first. Filter rows before grouping to restrict both measures. Since `count_if` changes only the denominator and can make it zero, the compiler rejects it with a mean ranking or a mean minimum. If records already contain sums and counts, [combine the partial reports](#combine-partial-reports).
* Mica compares fractions by integer cross multiplication without division. Use `with_ties(1)` to keep every group tied for the highest mean. Use `[.mean, .count]` to prefer more observations when means tie. A pair accepts any two distinct measures. `separate` still ranks by count and sum independently.
* `jsonl.at_least(.mean, 80)` requires `sum >= 80 × count`. The minimum can be a signed 64-bit integer parameter. Verify `"rank_by":"mean"` and `"min_mean":80` in `check`, `mica_check` or the full report. In Rust, inspect `rank_by` and `min_mean` on `Metric::CountAndSum`. Ranking by mean alone uses `GroupOrder::One(GroupField::Mean)`.
* Each entry keeps `sum` and `count`. Even when JavaScript receives both integers exactly, division can turn distinct means into a tie. Use the approved ranking directly. To verify it independently, preserve large integers with `--quote-wide-ints` and cross multiply with `BigInt`. Round only for display.

### Use a previous mean as a threshold

The last review used a baseline of 282 ms over four calls. Find stages averaging at least that much, then pick the one with the most calls. Pass the original sum and count directly.

```sh
./target/release/mica run --top-only -e 'jsonl.group_by(.stage, .duration_ms, .count, 1)
jsonl.at_least(.mean, ratio($old_sum, $old_count))' \
  --arg old_sum=282 --arg old_count=4 < examples/usage.jsonl
```

In the [log](examples/usage.jsonl), `check` meets the threshold exactly and wins with four calls. Set `old_sum=283` and `check` drops out. Mica returns `compile` with two calls totaling 200 ms. Filtering a single winner in the host would miss it.

* `ratio(282, 4)` represents the exact fraction 282/4. Mica tests `sum × 4 >= 282 × count` after reading all parts. The numerator is a signed 64-bit integer. The denominator is an integer from 1 to 4,294,967,295. Bind each operand separately. In this example all groups share the threshold. Write 1.5 as `ratio(3, 2)`.
* When taking a baseline from an earlier report, check the units, filters and grouping key. Use the `sum` and `count` from **the same group**. A count restricted by `count_if` cannot serve as the denominator for a whole-group mean. Investigate a missing group before proceeding. Use [`--quote-wide-ints`](#passing-large-integers-between-languages) and pass exact decimal text. Floating-point division or multiplication can lose precision.
* `check`, `mica_check` and full reports preserve `"min_mean":{"numerator":282,"denominator":4}` for approval. An integer threshold with `at_least` still appears as a single number such as `"min_mean":80`.

### Review only groups above a threshold

A stage matching the previous mean of 282/4 ms needs no review. Give the one available slot to the most frequently called stage whose mean exceeds that threshold.

```sh
./target/release/mica run --top-only -e 'jsonl.group_by(.stage, .duration_ms, .count, 1)
jsonl.above(.mean, ratio($sum, $count))' \
  --arg sum=282 --arg count=4 < examples/usage.jsonl
```

The result is `[{"key":"compile","count":2,"sum":200}]`. The four `check` calls total exactly 282. Taking one winner with `at_least` and then discarding the equal result in the host would miss `compile`. After reading all parts, `above` compares `sum × 4 > 282 × count` before ranking. If no group qualifies, a report with a wait finishes locally.

* Before grouping, `jsonl.above` can [compare integers within a row](#compare-each-call-with-its-own-budget). After grouping it applies to `.count`, `.sum` or `.mean`. The full form can read `over = jsonl.above(totals, .sum, $quota)`. Mix `at_least` and `above` on different measures. A mean still requires a count without `count_if`.
* On the [inventory](examples/files.jsonl), follow `jsonl.group_by(.extension, indicator(.bytes >= 4096), .count, 1)` with `jsonl.above(.mean, ratio(1, 2))`. Only `map` has more than half its files at or above 4 KiB. Exactly half of `js` qualifies. A share cannot exceed 1, so asking for a share strictly above 1 fails before reading.
* Verify both the comparison and the original operand in the plan and report. The latency rule uses `"min_mean":{"above":{"numerator":282,"denominator":4}}`. A strict count or sum threshold of 8 appears as `{"above":8}` in `min_count`, `min_sum` or `min_total`. [Preserve wide integers](#passing-large-integers-between-languages) and pass the original threshold. Floating-point division or adding one in the host can lose precision.
* In Rust, `ReportSpec.min_total` and the `min_count` and `min_sum` fields on `Metric` now use `Option<GroupBound<i64>>`. The `min_mean` type is `Option<GroupBound<MeanBound>>`. Check `GroupBound::AtLeast` or `GroupBound::Above`, then use `MeanBound::parts()` for the numerator and denominator.

### Compare each group with its own threshold

One review slot goes to the highest net usage among tools over their own budgets. `lint` used exactly its allowance of 9. Two charges and a refund leave `build` at 8 against a budget of 7. Taking the overall leader first would miss `build`. So would checking individual charges, since each is below 7.

```sh
./target/release/mica run --top-only -e 'jsonl.sum_by(.tool, .units, 1)
jsonl.above(.sum, per_group(.budget))' <<'DATA'
{"tool":"build","units":6,"budget":7}
{"tool":"lint","units":9,"budget":9}
{"tool":"build","units":4,"budget":7}
{"tool":"build","units":-2,"budget":7}
DATA
```

The result is `[{"key":"build","sum":8,"thresholds":{"sum":7}}]`. Mica includes refunds, checks each final sum and ranks the qualifying groups by net usage. The full report has `matched` of 4 and `groups` of 1. Switching to `at_least` selects `lint`.

* **Input.** Attach an independently approved budget by full group key and billing period. Each row must supply the integer field exactly once, even when filtered out. All matching rows in a group must agree across files, even if the group fails another bound or falls outside the ranking. Changing the last budget to 8 stops delivery of the entire report. Adding the budget to the key would split the tool into two groups.
* **Means and shares.** For a different prior sum and count per group use `jsonl.above(.mean, per_group(ratio(.old_sum, .old_count)))`. Mica compares exact fractions. Both reference operands must agree separately within the group. The denominator can be another column, a literal or a parameter from 1 to 4,294,967,295. An `indicator` share ranges from 0 to 1. For targets given as percentages use `per_group(ratio(.target, 100))`.
* **Approval and delivery.** Each of `.count`, `.sum`, `.max` and `.mean` accepts one common minimum, one common maximum and one group reference. In `check`, `mica_check` and full reports, `per_group` lists each measure, comparison, column and optional denominator. In Rust inspect `ReportSpec.per_group` and use `&[]` when absent. Each ranked item includes the actual `thresholds` within the 8 KiB summary budget. An `await` runs only if a group qualifies.
* **Forwarding.** [Keep wide integers exact](#keep-large-integers-exact-after-a-restart), including incoming budgets and prior sums. Agreement cannot verify their source or restore precision lost upstream. Prefer `--parts` for original rows. With saved complete reports, [compare by original key after merging](#compare-by-original-key-after-merging). For forwarded JSONL the host can check and attach bounds to each row before combining with `totals`. If a host function already compares all candidates exactly, use it directly.

### Set a different cap for each group

To choose the highest net usage within budget, replace the last statement of the [previous example](#compare-each-group-with-its-own-threshold) with `jsonl.at_most(.sum, per_group(.budget))`. Set `build` to 8 on all three rows and `lint` to 7. The 9 units used by `lint` exceed its cap, while `build` fits exactly after the refund. Switch to `below` to require room to spare and neither qualifies.

The same comparison picks the **busiest route this period** among routes whose mean duration did not increase. Each row carries a route's total nanoseconds and call count for both periods.

```sh
./target/release/mica run --top-only -e '
jsonl.group_by(.route, totals(.ns, .calls), .count, 1)
jsonl.at_most(.mean, per_group(ratio(.old_ns, .old_calls)))' <<'DATA'
{"route":"a","ns":109951162777601,"calls":100,"old_ns":111050674405377,"old_calls":101}
{"route":"z","ns":98956046544841,"calls":90,"old_ns":98956046544841,"old_calls":90}
{"route":"g","ns":87960930222080,"calls":80,"old_ns":142936511611010,"old_calls":130}
DATA
```

Route `z` holds steady and wins with 90 calls against 80 for `g`. Route `a` has 100 calls but its mean increased by one unit in the cross products. Binary64 division would incorrectly show equality. With `below` only `g` improved. For individual observations, [compare two periods in one scan](#compare-two-periods-in-one-scan) using `jsonl.at_most(.mean, same_metric(.period == "old"))`. Swapping the periods and using `at_least` ranks by the previous call counts and picks `g`.

With a complete previous build report, [check the metric and row filters](#check-the-same-metric-across-reports), then select the largest file type whose total size did not grow.

```sh
prior=$(./target/release/mica run -e '
jsonl.sum_by(.extension, .bytes, all)
jsonl.report("quote_wide")' < examples/files.jsonl)
./target/release/mica run --top-only --arg "prior=$prior" -e '
jsonl.sum_by(.extension, .bytes, 1)
jsonl.at_most(.sum, same_metric($prior))' < examples/files-grown.jsonl
```

The result is `[{"key":"map","sum":8192,"thresholds":{"sum":8192}}]`. A missing prior group stops delivery. With partial reports, compare [after merging](#compare-by-original-key-after-merging).

* Use at most one `per_group` or `same_metric` reference per measure. Common upper and lower bounds can also apply. A measure ranked by excess or growth rate needs a lower reference. Paired periods have equal row counts, but conditional counts from `count_if` can decrease.
* Check `bound` under `per_group` in `check`, `mica_check` and full reports. The scripts use `{"at_most":"old_ns"}` and `{"at_most":"$prior"}` respectively. Strict caps use `below`. Also verify the denominator or approved report. Upper bounds automatically use `quote_wide`. In Rust, `GroupThreshold.bound` now uses `ReferenceBound` with `AtMost`, `Below`, `AtLeast` and `Above`. For older group references, replace `GroupBound` with `ReferenceBound` on that field.

### Rank by remaining capacity

A new job needs 5 units. Pick the tool with the most room among those that can take it. The lowest net usage belongs to `test`, which has only 1 unit left. The busiest by usage, `lint`, has 4 left. First include refunds in [net usage](examples/usage.jsonl), then rank by each tool's budget minus that total.

```sh
budget=$(./target/release/mica run -e '
jsonl.require_unique(.tool: text)
jsonl.sum_by(.tool, .budget, all)
jsonl.report("quote_wide")' <<'DATA'
{"tool":"build","budget":14}
{"tool":"lint","budget":13}
{"tool":"format, lint","budget":5}
{"tool":"test","budget":1}
DATA
)
./target/release/mica run --top-only --arg "caps=$budget" --arg need=5 -e '
jsonl.group_by(.tool, .units, headroom(.sum), 1)
jsonl.at_most(.sum, per_group($caps))
jsonl.at_least(.headroom, $need)' < examples/usage.jsonl
```

The result is `[{"key":"build","count":3,"sum":8,"thresholds":{"sum":14}}]`. That leaves 6 units on `build`. Reduce its budget to 11 and no tool has room, so the result becomes `[]`. Change `need` to 4 and `lint` wins. With a wait, an empty list finishes locally. The result reflects the supplied data. The host still checks availability and authorizes the allocation.

The same difference measures a drop in mean duration. Both routes below improved by more than 1 millisecond. Every integer arrives intact in JavaScript, but subtracting two means computed with `Number` would give `z` exactly 1 millisecond of improvement.

```sh
./target/release/mica run --top-only -e '
jsonl.group_by(.route, totals(.ns, .calls), headroom(.mean), reject_split_ties(1))
jsonl.below(.mean, per_group(ratio(.old_ns, .old_calls)))
jsonl.above(.headroom, 1000000)' <<'DATA'
{"route":"a","ns":112150186033153,"calls":102,"old_ns":111050775405377,"old_calls":101}
{"route":"z","ns":111050674405377,"calls":101,"old_ns":109951262777601,"old_calls":100}
DATA
```

Both improvements exceed 1,000,000 nanoseconds. Route `z` wins with an extra 1/10,100 nanoseconds against 1/10,302 for `a`. Equal improvements trigger `reject_split_ties(1)` before delivery.

* `headroom` ranks by each upper bound minus the current measure, largest first. Supply a [`per_group` or `same_metric` reference](#set-a-different-cap-for-each-group) with `at_most` or `below` on the same `.count`, `.sum` or `.mean`. With one common limit, [rank by the lowest value](#rank-by-the-lowest-value). For the largest overrun, use [`excess`](#rank-by-the-amount-over-a-threshold).
* Optionally set a nonnegative minimum on `.headroom` with `at_least` or `above`. Use integers in the original units for counts and sums. Means also accept `ratio`. Mica finishes each group and tests its limit and remaining capacity before checking ties and limiting the list. A `count_if` cannot supply a mean's denominator.
* Verify `rank_by`, `per_group` and `min_headroom` in `check`, `mica_check` or the full report. The original reference appears in `thresholds`. Wide integers automatically use `quote_wide`. Rust exposes `GroupOrder::Headroom`, `ReportSpec.min_headroom` and `SplitTie.by_headroom`. Add `None` and `false` respectively to older struct literals.

### Match a prior report by full key

The budget report starts with `lint`. The [current ledger](examples/usage.jsonl) starts with `build`. Pairing them by position would send the wrong tool for review. Pass the small report once so Mica can look up each budget by key.

```sh
budget=$(./target/release/mica run -e 'jsonl.require_unique(.tool:text)
jsonl.sum_by(.tool, .budget, all)
jsonl.report("quote_wide")' <<'DATA'
{"tool":"build","budget":7}
{"tool":"lint","budget":9}
{"tool":"test","budget":0}
{"tool":"format, lint","budget":2}
DATA
)
./target/release/mica run --top-only --arg "budget=$budget" -e '
jsonl.sum_by(.tool, .units, 1)
jsonl.above(.sum, per_group($budget))' < examples/usage.jsonl
```

The result is `[{"key":"build","sum":8,"thresholds":{"sum":7}}]`. Use `require_unique` when each tool should have exactly one budget row. For account IDs, use `.id:int` in both scripts. Preserve the original bytes or forward the `quote_wide` values. JavaScript’s `Number(key)` collapses `9007199254740992` and `9007199254740993` into one key.

* **Reference.** Pass the complete `summary` via `--arg` or MCP `args`. You can spell `per_group($budget)` as `per_group($budget: report)`. All argument strings together must fit in 4,096 UTF-8 bytes. You can [bind a saved reference by receipt](#bind-a-saved-reference-by-receipt). Use one `all` ranking from `count_by`, `sum_by`, `max_by` or `group_by` with `quote_wide` and the required measure. Row filters are allowed. Omit group filters, single-key selection and `totals`. A reference with [`count_if`](#compare-conditional-counts) requires the same test in the current script. Keep conditional counts separate from plain counts. For larger references use [columns on each row](#compare-each-group-with-its-own-threshold) or an existing exact host function.
* **Checks.** Names, order, types and the entire set of matched keys must agree. A missing, extra or duplicate key or an incomplete report stops delivery before group filters and ranking. The host decides how to handle new or retired accounts and approves the source, periods, filters and units.
* **Comparison.** `jsonl.above(.mean, per_group($previous))` compares exact fractions using the previous sum and count for the same key. An `indicator` must use the same test. A previous share of 100% cannot grow. Other groups can still qualify. Several measures can share one reference.
* **Delivery.** A report reference keeps output in `quote_wide` automatically. In `check --pin`, `mica_check` or Rust’s `ReportSpec.per_group` inspect `reference.groups` and `reference.sha256`. For an inline reference compare the digest of the exact argument bytes after the equals sign, including whitespace, with an independently approved copy. The summary carries the digest, group count, optional source receipt and actual thresholds for ranked items. In Rust set `reference: None` and `prior: None` when constructing a column threshold.

#### Forward the original fields and values

Keep each `top` item as an object with named fields. Both `[key, sum, count]` and `[key, count, sum]` can pass a count check while giving different means. A composite key itself can still be an array. Keep zeroes in row filters too. In the [usage log](examples/usage.jsonl), `.units > 0` keeps 5 of 8 rows and changes the `build` total from 8 to 10. Losing that filter can hide an increase to 9. At binding time, `same_metric` and `per_group` reject positional items and references with `matched != rows` but no row filters. Leave the decision pending on error.

If two payments each meet a minimum of 100, a forwarded total of 100 would make this period’s 150 look like an increase. Both forms of reference check sums and maxima against the **prior report’s own** integer `at_least`, `above` and `equals` filters on the value column. For `sum_by` and `count_if`, Mica checks whether the possible group sizes can add up to `matched`. A hit count can be zero. A different but plausible total can still pass. Verify the approved original before forwarding.

Suppose the prior report requires a row with both `tool == "build"` and `units == 100`. If build and test each had one payment, swapping their totals of 100 and 300 preserves the keys and overall cost. It could hide a rise to 200 for build. Even if `jsonl.above(.units, 0)` excluded free calls, the payment of 100 had to pass. Mica rejects the reference if no reported group can contain that payment.

Mica checks each `require_row` separately. Several requirements can share a row. If all prior rows matched, or the requirement together with the prior input ranges implies **every prior row filter**, some group must be possible given the visible keys, amounts and hit counts. If the prior report also filtered by stage and the requirement leaves the stage open, a discarded row could satisfy it. That alone does not rule out the report. Passing does not establish that the amounts are authentic.

For example, if every payment satisfies `jsonl.require_range(.units, 0, .bill)`, the required 100 units imply a bill of at least 100. A filter of `jsonl.above(.bill, 0)` must keep that row. With `jsonl.above(.bill, 100)` the bill could be exactly 100 and the row could be absent. Check the ranges in the approved original.

A range can also decide **which group** can contain that row. Suppose batch 8 includes a required charge of 100, and `jsonl.require_range(.batch, 1, .day)` rules out billing before the batch day. With one charge each on days 7 and 8, only day 8 can hold the 100. Mica checks this even when `batch` is absent from the ranking. With several charges per day, the total can differ from any individual charge.

Several requirements may force different rows in **one** group. If `build` must include both `stage == "test"` and `stage == "release"`, its count cannot be one. With a total of 100 over two rows, a new mean of 75 deserves review. Changing the count to one would hide that increase. Mica checks distinct required values of the same field when only one group can supply them. A `count_if` hit count alone does not tell you the group size.

When several groups share **three matched rows**, each row belongs to just one group. Suppose each charge is 40 to 80. A subtotal of 140 for `lint` takes at least two rows. The remaining row cannot cover both required `build` stages, even if its subtotal of 80 could otherwise be two charges of 40. Swapping the two subtotals could turn today's 100 into a false alert. Mica uses the row limits implied by the subtotals and checks that all groups fit together. Requirements on different fields can still share a row.

The count can be right while the **sum** is wrong. Suppose two required build charges are 60 and 80. With exactly two charges the total must be 140. Substituting another group's 160 would hide today's increase to 75. Mica counts each distinct required amount once and checks whether the remaining rows can supply the difference within their bounds. With one more charge between 0 and 100, totals from 140 through 240 are possible. Keep the approved original or receipt to distinguish those possibilities.

Even when the report omits **group sizes**, required charges constrain the total. If `build` must include 6 and 8 and all charges are nonnegative, its total cannot be 10. Swapping its 14 with another group's 10 would flag the wrong group when both now total 12. Mica checks whether the remaining rows can cover the difference. When the amount alone decides a `count_if` hit, it also accounts for hits used by the required amounts. Refunds can make a lower total possible.

**Conditional counts.** If both the test and release stages must include a positive charge for `build`, then `count_if(.units > 0)` needs at least two hits there, even if the group size is unknown. One test charge can satisfy several requirements about the same stage. A release that might be a refund need not consume a hit.

A known group size or an upper bound also limits the number of misses. Subtract the hits from the available rows. If two distinct stages must have succeeded in three attempts, `indicator(.status == "failed")` can total at most one. Moving another service's two failures into this group would hide a rise to two failures today. These checks only count distinct exact values of the same field forced into one group with the same outcome. Keep the approved report to resolve ambiguous assignments.

A service had a 50 ms ceiling last period. Its `indicator(.ms > 50)` must have zero hits. A forwarded hit could hide today's first late call. Mica rejects a hit count that contradicts the prior filters, ranges or group key, including comparisons through other columns. For `count_if` on the summand, hits and misses must also fit the sum. Two nonzero adjustments in `[-1, 1]` can cancel but cannot total one. These checks catch some inconsistencies. Keep the approved original or [bind its receipt](#bind-a-saved-reference-by-receipt).

**A different limit on each row.** Suppose each charge is nonnegative and its cap is between 50 and 60. With `count_if(.amount > .cap)`, two overages cost at least 102 in total. A subtotal of 80 cannot contain them. A charge of 55 can be over one cap and within another. Mica uses the prior ranges and keys, including when the summed field is on the right of the comparison. It checks the minimum rows needed across groups. For example, a zero subtotal without any zero amounts takes at least two rows. If each adjustment is −1, 0 or 1, four adjustments with no zeros must have an even total. Mica also checks that the remaining rows can be split among the groups when their sizes must grow in pairs.

When the maximum group sizes add up to one more than the number of matched rows, at least one group must be able to use one fewer row. Suppose five charges range from 1 to 4. Team B reports two charges of 3 and a subtotal of 6, leaving exactly three charges for A. A subtotal of 4 for A requires 1, 1 and 2. Mica rejects a prior report that also claims A had no charge of 2.

The reference may also record `require_range` checks. A ceiling of `9007199254740995` on the prior observations rules out a forwarded peak of `9007199254740996`, even if that would hide an increase of one. Mica applies each known endpoint to the value column. A `complete` interval must cover `rows` before filtering. A range on `.sum` applies to each finished group, including groups that would miss the current cutoff. The current period can have different limits.

Both forms check every **prior group key** against the prior report’s filters and input ranges, even when the current selection differs. If `.account > 9007199254740992`, rounding account `9007199254740993` down by one would credit a different account. Mica rejects the rounded key. It also checks comparisons between key columns.

A key column can bound the value of every row in its group. With `jsonl.require_range(.paid, 0, .budget)` and `jsonl.max_by([.team, .budget:int], .paid, all)`, a budget of 100 rules out a forwarded maximum of 101. Otherwise a rise from 99 to 100 could disappear. Mica uses direct comparisons in either direction and keeps strict inequalities strict. Other columns can still vary within a group. Checking them may require the original rows.

A rounded account number can attach a correct sum to the wrong customer, even without a filter on the account. If the reference key includes every field of `require_unique`, each group must represent exactly one matched row. Two branches cannot reuse the same account if the account alone must be unique. A `"complete"` range field in the key has the same uniqueness requirement. A conditional count can still be zero.

When all rows matched and all identity fields are visible, Mica checks `inventory_sha256` against the identities in the report, in canonical field order and with exact integers. If a filter removed rows, the input inventory also covers the missing rows. A report that omits part of an identity can merge distinct rows. In either case the keys alone cannot reconstruct the full inventory. Keep verifying the independently approved report bytes.

When the reference groups by its own value column, the key fixes the value of every contributing row. Three rows at price `3002399751580331` have a sum of `9007199254740993`. Rounding just this sum down by one can make unchanged sales look like growth. Mica rejects that reference when binding `same_metric` or `per_group`. It also checks the maximum against the key. If the key determines every operand of an `indicator` or `count_if`, the whole group must hit or miss. A test on a non-key column can still match some rows. Keep checking the approved digest even when the figures agree.

Applying JavaScript `String(Number(sum))` to the budgets alone changes which account needs review. Here the rule is strictly greater than the budget.

| Account | Usage | Budget | Converted budget | Review with original | Review after conversion |
| --- | ---: | ---: | ---: | --- | --- |
| `9007199254740992` | 9007199254741001 | 9007199254741001 | 9007199254741000 | No | Yes |
| `9007199254740993` | 9007199254741000 | 9007199254740999 | 9007199254741000 | Yes | No |

Both reports are well formed. Before forwarding, save the digest of the independently approved argument bytes. At the receiving end check `reference.sha256` for the corresponding measure in `per_group` and verify the entire plan before [running the approved program](#run-the-exact-program-the-host-checked). Approval after conversion alone cannot recover the original budgets.

#### Verify argument bytes before binding

A host can approve a budget before choosing whether to rank by usage or by excess. Record the SHA-256 of the approved value before forwarding it. This digest covers the 288 UTF-8 bytes of `budget` in the [example above](#match-a-prior-report-by-full-key), after shell command substitution removed the final newline. At the receiving end pass the forwarded `budget` and the saved digest.

```sh
approved=7c9fac2f5028f8ca0215d7c2f45856b9cfba913ecd9b76064b1816a98b3d49a9
./target/release/mica run --top-only --arg "budget@$approved=$budget" -e '
jsonl.sum_by(.tool, .units, 1)
jsonl.above(.sum, per_group($budget))' < examples/usage.jsonl
```

The original selects `build` with usage 8 and budget 7. Changing the budget to 8 fails before reading usage and leaves stdout empty. Reformatting, reordering fields or adding a newline also fails. Keep the original bytes. Computing the digest from the received copy cannot detect changes in transit.

* **Syntax.** Pass `name@sha256=value` in `--arg`, `--from-arg`, MCP `args` or Rust `bind`. Replace `sha256` with 64 hexadecimal digits in either case. Mica checks all UTF-8 bytes after the first equals sign. Each checked argument adds 65 bytes toward the existing 4,096-byte limit.
* **Scope.** The host chooses which values to check and supplies the trusted names and digests. This works for reports, integers and text. One mismatch rejects the whole binding, so `batch` creates no jobs. The same names and original values produce the same program digest and request IDs. The job does not record the optional check. A receipt alone cannot prove that it ran. Approve the operations, units, period and current input separately. If the host already holds the trusted value, pass it directly.

#### Bind a saved reference by receipt

If a budget or prior report is already in the same home, pass `name@report=ID:REQUEST`. This avoids a round trip through the host’s JSON encoder. Converting budgets to floating point can collapse distinct limits. Reordering fields can break a byte check even when all values survive. If you already have the trusted bytes of a small report, passing them directly is fine.

Save the budget above in a temporary home and use the [request ID approved before submission](#record-request-ids-before-submission). This example uses jq to extract two strings. The manifest digest covers all four budget lines including the final newline.

```sh
REF_HOME=$(mktemp -d)
MICA=./target/release/mica
"$MICA" --home "$REF_HOME" init >/dev/null
cat >"$REF_HOME/inputs/budget.jsonl" <<'DATA'
{"tool":"build","budget":7}
{"tool":"lint","budget":9}
{"tool":"test","budget":0}
{"tool":"format, lint","budget":2}
DATA
cat >"$REF_HOME/budget.mica" <<'MICA'
jsonl.require_unique(.tool:text)
jsonl.sum_by(.tool, .budget, all)
jsonl.report("quote_wide")
MICA
cat >"$REF_HOME/jobs.json" <<'DATA'
[{"id":"caps","input":"budget.jsonl","input_sha256":"d6113b2ddca6c20a6f26209b9e6ac37443b852be5ff315905cb5a03eb8b5f215"}]
DATA
pin=$("$MICA" --home "$REF_HOME" check --pin "$REF_HOME/budget.mica" \
  --requests "$REF_HOME/jobs.json")
request=$(printf '%s' "$pin" | jq -er '.requests[0].request')
program=$(printf '%s' "$pin" | jq -er '.program_sha256')
"$MICA" --home "$REF_HOME" submit caps budget.jsonl --script "$REF_HOME/budget.mica" \
  --program-sha256 "$program" --request "$request" >/dev/null
"$MICA" --home "$REF_HOME" run --top-only --arg "budget@report=caps:$request" -e '
jsonl.sum_by(.tool, .units, 1)
jsonl.above(.sum, per_group($budget))' < examples/usage.jsonl
```

Expect `build` with 8 units against a budget of 7. Omit `--top-only` to inspect `receipt`, `groups` and `sha256` under `per_group[0].reference`. The digest covers the stored `summary` bytes without a trailing CLI newline. Choosing a different source job changes the consumer’s program digest and request ID even for identical numbers. The host still approves the producer rule, period, units and input independently.

* Use `@report` only for report parameters in `per_group($budget)` or `same_metric($prior)`. At check time Mica looks up the [complete reference](#match-a-prior-report-by-full-key) by job and request ID. The job must be done without a reply. Each parameter loads once per binding, without reopening the original input. Argument strings share the 4,096-byte limit. The 8 KiB limit applies separately to each saved summary and the final report.
* Pass the same string in the top-level `args` of `mica_check` with `pin: true`. Review the plan and reference receipt, then submit with `program_sha256` in the same session. Omit the arguments on submission. For [merged segments](#compare-by-original-key-after-merging) pass the reference to the consumer.
* In Rust use `Template::bind_with_reports` or `ReportTemplate::bind_with_reports`. To predict requests for a job that waits use `RequestPlan::compile_with_reports`. The host provides a loader that checks both fields of `ExpectedRequest`, verifies completion without a reply and returns the exact summary JSON. The program retains no callback.

### Check the same metric across reports

Summing `units` and `duration_ms` by tool in the [usage log](examples/usage.jsonl) gives the same four keys. Choosing the wrong report compares 200 milliseconds for `build` with 8 usage units, incorrectly flagging a slowdown. Use `same_metric($prior)` for a like-for-like comparison. It keeps the [complete report checks](#match-a-prior-report-by-full-key) and checks the sum column and row filters before reading the current input.

This example compares two file lists and picks the fastest growing group above 50%.

```sh
prior=$(./target/release/mica run -e '
jsonl.sum_by(.extension, .bytes, all)
jsonl.report("quote_wide")' < examples/files.jsonl)
./target/release/mica run --top-only --arg "prior=$prior" -e '
jsonl.group_by(.extension, .bytes, growth_rate(.sum), 1)
jsonl.above(.sum, same_metric($prior))
jsonl.above(.growth_rate, ratio(1, 2))' < examples/files-grown.jsonl
```

The result is `[{"key":"js","count":2,"sum":10240,"thresholds":{"sum":6144}}]`.

* **Measures.** For `.sum` and `.mean` the sum column must match. For `.max` both reports must take the maximum of the same column. An `indicator` must have the same test. A plain `.count` can reuse a report with another sum column when the row filters agree. Plain `totals` inputs lack the original row conditions. For `same_metric($prior)` on merged results, supply [the approved producer and its receipts](#compare-by-original-key-after-merging).
* **Filters.** Columns, operators, types and bound values must agree. Independent filters can appear in a different order in the scripts. Mica treats `> 12` and `>= 13` as distinct rules. To compare usage with a budget, or to use different date filters for two periods, use `per_group($prior)` and approve the differences explicitly. With both sets of original rows, [compare two periods in one scan](#compare-two-periods-in-one-scan).
* **Delivery.** Check for `reference.same_metric` set to `true` on the relevant `per_group` entry in `check --pin`, `mica_check` or the full report. Rust exposes `GroupReference.same_metric`. Preserve exact `quote_wide` IDs. Both sides can still select the same wrong project. Independently approve the project, sources, periods, units, input requirements and [expected request](#record-request-ids-before-submission).

### Compare conditional counts

Among tools with more charges than last time, which has the highest net usage? Count positive entries and include refunds in the sum. Start from the [usage sample](examples/usage.jsonl) and add two charges.

```sh
previous=$(./target/release/mica run -e 'jsonl.group_by(.tool,.units,.sum,all,count_if(.units > 0))
jsonl.report("quote_wide")' < examples/usage.jsonl)
{
  cat examples/usage.jsonl
  printf '%s\n' '{"tool":"build","units":1}' '{"tool":"test","units":7}'
} | ./target/release/mica run --top-only --arg "previous=$previous" -e '
jsonl.group_by(.tool,.units,.sum,1,count_if(.units > 0))
jsonl.above(.count,same_metric($previous))
jsonl.at_least(.prior_count,0)'
```

`build` wins with three charges, up from two, and a net of 9. `test` has two charges, up from one, and a net of 7. Filtering out refunds would put `test` first, 12 to 11.

* Match the `count_if` column, operator, type and bound value exactly, even with `per_group`. A zero-hit group can grow from zero. A missing key still stops delivery. Growth rates require a positive base and conditional counts cannot supply a mean.
* Keep each key, count and sum together when forwarding the report. Sorting the counts separately can give a tool a positive net with no positive charges. Mica rejects that combination when binding the reference.
* Every group needs at least one matching row and at least as many rows as hits. When `count_if` compares the summed field with a fixed or bound integer using `>` or `>=`, Mica also checks whether the sums and counts can fit in `matched`. For example, zero hits at `.duration_ms >= 1000` and a total of 2,100 ms require at least three rows. Negative amounts can offset hits.
* Counts on a different column give no such bound on the sum. Some misplaced counts still fit the totals. Approve the original report or its receipt independently.

### Compare two periods in one scan

When both builds appear in a log or [a set of files](#one-report-across-files), use `jsonl.equals` for the current build and `same_metric(.build == $old: int)` for the reference. The IDs below differ by one, yet JavaScript's `Number` maps them to the same value. Keep the decimal strings. Compare total size by extension and review only the fastest growing group above 50%.

```sh
./target/release/mica run --top-only \
  --arg now=9007199254740993 --arg old=9007199254740992 -e '
jsonl.read("quote_wide")
jsonl.equals(.build, $now: int)
jsonl.group_by(.extension, .bytes, growth_rate(.sum), 1)
jsonl.above(.sum, same_metric(.build == $old: int))
jsonl.above(.growth_rate, ratio(1, 2))' <<'DATA'
{"build":"9007199254740992","extension":"js","bytes":4096}
{"build":"9007199254740993","extension":"js","bytes":8192}
{"build":"9007199254740992","extension":"map","bytes":8192}
{"build":"9007199254740992","extension":"js","bytes":2048}
{"build":"9007199254740993","extension":"map","bytes":8192}
{"build":"9007199254740993","extension":"js","bytes":2048}
DATA
```

The result is `[{"key":"js","count":2,"sum":10240,"thresholds":{"sum":6144}}]`. In the full report, `matched` counts the three current rows, `prior_matched` counts the three comparison rows and `rows` includes every input row. The host can skip transferring an entire prior ranking.

* **Scope.** Use two distinct values of the same type on one equality field. Annotate both integer parameters with `: int`. For text, pair `jsonl.equals(.cycle, "dec")` with `same_metric(.cycle == "nov")`. The host picks the periods and verifies their order. Keep that field out of the grouping key. The other row filters, keys, sum column and counting rule apply to both periods. Checking a selection with [`--preserve-matches`](#keep-the-rows-the-consumer-needs) covers both periods.
* **Decision.** By default both periods need matching rows. The limit is 2,048 distinct keys in total. Missing groups stop delivery by default. Only [an explicit union](#compare-groups-entering-and-leaving-a-set) permits different key sets. Invalid sums on either side always stop delivery. A zero sum still counts as present. For `growth_rate` the reference must be positive. The `.sum`, `.count` and `.mean` bounds can share a comparison period. `.count` applies to the current period. Add [`.prior_count`](#require-enough-observations-in-both-periods) to require a minimum sample in both. `require_range(.sum, ...)` checks both periods. `require_unique` checks all rows before filtering. Include the period field for IDs unique only within a period.
* **Approval.** Output automatically uses `quote_wide`. Check the current `equals_int` or `equals` and the corresponding `per_group` entry's `bound` and `prior` in `check`, `mica_check` or the full report. Here `prior` is `{"int":"9007199254740992"}`. In Rust inspect `ReportSpec.conditions` and `GroupThreshold.prior` with `PriorValue::Int` or `PriorValue::Text`. Supply `prior: None` for other thresholds. Independently verify both periods and the completeness of the inputs. If only the earlier report is available, use [`same_metric($prior)`](#check-the-same-metric-across-reports).

### Require enough observations in both periods

Review the largest increase in total duration among tools called at least twice in each period. The increase for `build` is 190 ms, but it had just one call in the prior period. Dropping it after taking the first result would miss the 62 ms increase for `test`. Set separate bounds on the current `.count` and the earlier `.prior_count` before ranking.

```sh
./target/release/mica run --top-only -e '
jsonl.equals(.period, "b")
jsonl.group_by(.tool, .ms, excess(.sum), 1)
jsonl.at_least(.count, 2)
jsonl.at_least(.prior_count, 2)
jsonl.above(.sum, same_metric(.period == "a"))' <<'DATA'
{"period":"a","tool":"build","ms":10}
{"period":"a","tool":"test","ms":20}
{"period":"a","tool":"test","ms":20}
{"period":"b","tool":"build","ms":130}
{"period":"b","tool":"build","ms":70}
{"period":"b","tool":"test","ms":62}
{"period":"b","tool":"test","ms":40}
DATA
```

The result is `[{"key":"test","count":2,"sum":102,"thresholds":{"sum":40},"prior_count":2}]`. Replacing the two earlier 20 ms calls with one 40 ms call preserves the total but returns `[]`. With `await` only the first case waits.

A JavaScript host can use the approved ranking directly. To verify an increase, convert both totals with [`micaInt`](#passing-large-integers-between-languages) and compute `micaInt(item.sum) - micaInt(item.thresholds.sum)`. In the [handoff test](tests/acceptance.py), every row holds a safe integer but the totals exceed that range. The two groups gained 2 and 3. Converting each total to `Number` before subtraction gives 4 and 2, reversing the ranking.

Suppose each order needs two receipts in each period. With `jsonl.require_unique(.order:int,.receipt:int)` and `jsonl.require_range(.receipt,1,3)`, both samples must share three receipt numbers. Mica rejects the request for four before reading the ledger. If numbers restart every period, include the period in the identity. A complete range still allows each number only once across the entire input.

* **Source.** `.prior_count` uses the comparison group's `.count` for the same key. For a combined scan use `group_by` or `count_by`. For a [separate report](#match-a-prior-report-by-full-key) use `same_metric($prior)` or `per_group($prior)` and retain counts. Several measures can share the report. A sum alone, a threshold column, a ratio denominator or multiple distinct sources cannot establish a single prior count.
* **What counts.** With `indicator`, counts include misses, which is useful for comparing timeout rates. With `count_if` in a combined scan or a saved report, only qualifying rows count in each period, possibly zero. A conditional count cannot use a separate report's plain count. Both periods share the 500,000-row limit in a single scan. Separate reports have independent limits. Missing groups, overflow and invalid growth rate bases still stop delivery even for small samples.
* **Approval.** `at_least` includes equality and `above` is strict. The prior count bound takes a nonnegative integer or a parameter. Check `min_prior_count` in the plan and report, and `prior_count` and `count` on each ranked item. In a combined scan `prior_matched` covers all matched rows in the prior period. In Rust inspect `ReportSpec.min_prior_count` and use `None` when absent. Equal counts alone cannot establish object identity.

### Check that both periods cover the same objects

A stage can have the same number of tests in two runs even after one test replaces another. To compare the same tests, pair on the case ID and rank by stage. For a fixed set of files, use `jsonl.require_pairs(.path: text)` and rank by extension. Omit this check to measure total delivery size including new files.

```sh
./target/release/mica run --top-only -e '
jsonl.read("quote_wide")
jsonl.require_pairs(.case_id: int)
jsonl.equals(.cycle, "dec")
jsonl.group_by(.stage, .ms, excess(.mean), 1)
jsonl.above(.mean, same_metric(.cycle == "nov"))' <<'DATA'
{"cycle":"nov","case_id":"9007199254740992","stage":"compile","ms":10}
{"cycle":"nov","case_id":"9007199254740993","stage":"verify","ms":40}
{"cycle":"dec","case_id":"9007199254740992","stage":"compile","ms":40}
{"cycle":"dec","case_id":"9007199254740993","stage":"verify","ms":44}
DATA
```

The mean for `compile` rose by 30 ms, ahead of `verify` at 4 ms. Swap just the December IDs. The groups, counts and sums stay the same, but the check reports a group change at rows 2 and 3 before delivery. JavaScript's `Number` maps both IDs to one value. Pass the original bytes or use the [`quote_wide` convention](#reading-integers-forwarded-by-a-host). Quoting an already rounded ID can make two different objects look like a pair. For byte-preserving transfers, record the digest before forwarding and check it with [`--input-sha256`](#check-the-input-approved-by-the-host) on receipt.

* **Declaration.** Place this once before row filters. The full form is `checked = jsonl.require_pairs(rows, .suite: text, .case_id: int)`. The columns together identify one object. Every row must meet the [identity field rules](#reject-duplicate-identities). This check requires `same_metric(.field == value)` over the same input. Exclude the period field from the identity.
* **Scope.** By default, pair only rows passing the row filters in the two periods. Each identity must occur exactly once per period across all groups, with the same full group key both times. Order and input parts can differ. Missing, repeated or moved objects stop delivery even outside the qualifying groups or top list. `count_if` only changes the conditional count. Observations that miss the condition still need partners. To check per-period uniqueness for all input rows as well, add `jsonl.require_unique(.cycle: text, .case_id: int)`.
* **Approval.** Inspect `require_pairs` in `check`, `mica_check` or the full report for the fields and types sorted by name. In Rust check `ReportSpec.require_pairs` and supply `BTreeMap::new()` when disabled. Set `pair_before_filter: false` for this default scope. The index grows with distinct identities during the scan. Only the report survives a wait. Values used solely for this check stay out of the report. Use an independent inventory to detect objects missing from both periods.

Keep the quantity being compared out of the identity. If you pair by both `.path` and `.bytes`, each matched file must have the same size in both builds. A change in total bytes per extension is then impossible. Pair by `.path` when the path alone identifies the file.

Mica rejects a required difference if pairing and shared equalities force the measure to stay the same. This includes conditional counts and shares when both sides must give the same test result. A valid comparison may still return an empty list on unchanged input.

Check indirect equalities as well. Pairing by object and rate and requiring `jsonl.equals(.units,.rate)` fixes the units for each pair. So does `jsonl.require_range(.units,.rate,.rate)`. If both endpoints bind to the same integer, Mica checks the resulting restriction again before reading input. A one-sided limit alone still allows change. When pairing before filtering, a row filter can remove just one side. Only use equalities that hold on both sides to infer a fixed value.

### Pair inputs before filtering

If a test took 120 ms yesterday and 90 ms today, it drops out of a list of tests taking at least 100 ms. Check for the new observation before treating the empty list as a recovery.

```sh
./target/release/mica run -e '
jsonl.require_pairs(.case_id:int,"before_filter")
jsonl.at_least(.ms,100)
jsonl.equals(.period,"new")
jsonl.group_by(.stage,.ms,changes(.count,same_metric(.period == "old"),"union"),1)' <<'DATA'
{"period":"old","case_id":1,"stage":"test","ms":120}
{"period":"new","case_id":1,"stage":"test","ms":90}
{"period":"old","case_id":2,"stage":"test","ms":30}
{"period":"new","case_id":2,"stage":"test","ms":40}
DATA
```

The full report shows `input_pairs: 2`, `prior_matched: 1` and `matched: 0`. One test left the slow set. The change in its stage's slow count is −1. Remove either new row and the comparison fails, even for the fast test. A test missing from both periods still needs an independent checklist.

* **Pairing.** The last argument `"before_filter"` checks every identity in the two selected periods against its counterpart and the complete group key. The 2,048-key limit applies before filtering. Other periods do not supply partners. The two periods must have at least one complete pair. Check `input_pairs` against the expected number of objects.
* **Counting.** Apply the other predicates separately to each observation. With [`"union"`](#compare-groups-entering-and-leaving-a-set), either or both periods can now have zero matches. Groups with no matches in either period stay out of the totals. Other comparisons retain their existing matching-row and key requirements.
* **Approval.** Check `pair_before_filter: true` as well as `require_pairs`. Rust hosts constructing `ReportSpec` literals must add `pair_before_filter`, set to `false` for existing scripts. With [`--preserve-matches`](#keep-the-rows-the-consumer-needs), the upstream selection must keep both periods before the other filters. Never let the sender discard fast tests first.

### Rank increases and decreases together

Which tools gained the most net usage, and which dropped the most? Compare the same observations in both periods. The host needs to review increases strictly above 2⁵³ units. Each input below fits exactly in a JavaScript `Number`. Subtracting in JavaScript rounds the first increase down by one and skips a review.

```sh
./target/release/mica run --top-only -e '
jsonl.require_pairs(.seq: int)
jsonl.equals(.period, "new")
jsonl.group_by(.tool, .units, changes(.sum, same_metric(.period == "old")), 2)' <<'DATA'
{"seq":1,"period":"old","tool":"build","units":-4503599627370496}
{"seq":1,"period":"new","tool":"build","units":4503599627370497}
{"seq":2,"period":"old","tool":"test","units":-4503599627370496}
{"seq":2,"period":"new","tool":"test","units":4503599627370496}
{"seq":3,"period":"old","tool":"review","units":9}
{"seq":3,"period":"new","tool":"review","units":4}
DATA
```

`increases` contains `build` with `delta: "9007199254740993"`, then `test` with `delta: "9007199254740992"`. `decreases` contains `review` with `delta: -5`. Given this top object as `top`, `top.increases.filter(r => BigInt(r.delta) > 2n ** 53n)` selects only `build`. Both lists use the same orientation. `sum` is current, `thresholds.sum` holds the reference and `delta` is current minus reference.

* **Measure.** Use `changes(.count, reference)`, `changes(.sum, reference)` or `changes(.mean, reference)` in `group_by`. For a mean, `delta` gives the exact signed `numerator` and positive `denominator` before reduction. This also works for a change in hit share with `indicator`. Compare fractions by cross multiplication using exact integers. Wide integers are [quoted](#passing-large-integers-between-languages) automatically, including differences outside signed 64-bit range. Use a host type such as `BigInt` for those values. A Mica `int` input still requires signed 64-bit range.
* **Reference.** Use [two periods](#compare-two-periods-in-one-scan), a [complete prior report](#check-the-same-metric-across-reports) with `same_metric($prior)` or a [group reference](#compare-each-group-with-its-own-threshold) such as `per_group(.budget)`. A missing group stops a two-period comparison unless you request the [union](#compare-groups-entering-and-leaving-a-set). [`require_pairs`](#check-that-both-periods-cover-the-same-objects) additionally checks identities. By default the matched row counts must be equal. To compare counts use `count_if` or try [pairing before filters](#pair-inputs-before-filtering) when observations can cross a threshold.
* **Cutoff.** Fixed group bounds apply to current values. Equal results drop out. `groups` counts changed groups before truncation. Use the full report to check `limit` and the counts on each side. If `change_counts.increases` exceeds `top.increases.length`, the list omits some increases. Check `decreases` independently. Each direction gets its own limit. Rank by largest magnitude, then key. A [split tie](#stop-if-a-tie-crosses-the-cutoff) under `reject_split_ties` in either direction or a combined report over 8 KiB stops both lists. For a single list or a minimum change use [`excess`](#rank-by-the-amount-over-a-threshold) or [`headroom`](#rank-by-remaining-capacity).
* **Approval.** The example's full report and checked plan include `rank_by: {"changes":"sum"}` and `per_group` with `bound: {"different":"period"}` and `prior: {"text":"old"}`. Rust exposes `GroupOrder::Changes` and `ReferenceBound::Different`. A text review can wait on both lists. Positions and whole-list bounds need one list.

### Check which groups increased or decreased

The host approved extra units for `build` and `test`. It expects `lint` and `format` to come in under budget. Swapping 33 and 27 below leaves the leaders, counts, totals and the set of changed tools intact. It gives the extra units to the wrong tool.

```sh
up=$(printf '%s\n' '{"tool":"build"}' '{"tool":"test"}' | shasum -a 256 | cut -c1-64)
down=$(printf '%s\n' '{"tool":"format"}' '{"tool":"lint"}' | shasum -a 256 | cut -c1-64)
./target/release/mica run --top-only --arg "up=$up" --arg "down=$down" -e '
jsonl.group_by(.tool, .amount, changes(.sum, per_group(.budget)), 1)
jsonl.require_group_keys(.increases, $up)
jsonl.require_group_keys(.decreases, $down)' <<'DATA'
{"tool":"build","amount":45,"budget":30}
{"tool":"lint","amount":15,"budget":30}
{"tool":"test","amount":33,"budget":30}
{"tool":"format","amount":27,"budget":30}
DATA
```

The ranking shows `build` (+15) and `lint` (−15). Swap the two smaller amounts and Mica stops before delivery or review. Supply either direction or both after the last group filter. Each check requires the **exact set** for that direction before truncation, using the same [key encoding](#check-which-groups-qualify). Hash zero bytes for an empty set. The host must know the expected keys independently.

* Only `changes` accepts these two selectors. Mica uses the exact signed difference from ranking, including for means. An unchanged group belongs to neither set. With `"union"`, a negative balance that disappears increases to zero.
* `check`, `mica_check` and full summaries show only the requested digests under `change_keys_sha256`. The single-argument check still covers both directions together. Check individual amounts separately when they matter. Rust hosts can read `ReportSpec.change_keys_sha256` and add `change_keys_sha256: None` to existing literals.

### Compare all eligible groups

Each pool still takes 10 or 100 ms per call. More calls went to the slower pool. Did the mean across all calls change?

```sh
./target/release/mica run -e '
jsonl.equals(.period, "new")
jsonl.group_by(.pool, .ms, changes(.mean, same_metric(.period == "old"), "overall"), 1)' <<'DATA'
{"period":"old","pool":"a","ms":10}
{"period":"old","pool":"a","ms":10}
{"period":"old","pool":"b","ms":100}
{"period":"new","pool":"a","ms":10}
{"period":"new","pool":"b","ms":100}
{"period":"new","pool":"b","ms":100}
DATA
```

Both lists are empty and `groups` is 0. Read `overall` in the full report. The two pools (`overall.groups`) went from 120/3 to 210/3 ms per call. The exact `delta` is `{"numerator":270,"denominator":9}`, or +30 ms. A job with `await llm.analyze()` waits for text review if **any group changes or the overall value changes**. Check the job state even with empty lists.

* Add `"overall"` to `changes` to include both periods of each key that passes the current group filters. This includes unchanged groups before either list is cut. `--top-only` omits `overall`. The complete report still has to fit in 8 KiB.
* For `.sum` and `.count`, `current` and `reference` are totals. `delta` equals `current − reference` and also equals `increases + decreases`. These signed amounts include omitted entries. For example, the largest changes +10 and −9 suggest +1. A second −9 leaves −8 overall. With no eligible groups the totals are zero.
* For `.mean`, each side divides the pooled sum by its own observation count. `current`, `reference` and `delta` are exact fractions. This also covers hit rates with `indicator`. Use `same_metric` or `per_group($prior)` with a complete report. Row thresholds and arbitrary ratios cannot establish observation counts. An empty population fails. The report omits directional sums for means.
* The checked plan above has `rank_by: {"changes_with_overall":"mean"}`. Rust exposes `GroupOrder::ChangesWithOverall`. Approve this plan separately. Preserve [wide integers](#passing-large-integers-between-languages) even in fractions.

### Compare groups entering and leaving a set

How much total test time came from cases taking at least 100 ms in each run? Case `a` was slow in both runs and got 20 ms faster. Case `b` left the set and `c` entered. Looking at `a` alone would reverse the conclusion.

```sh
./target/release/mica run -e '
jsonl.require_unique(.period:text,.name:text)
jsonl.at_least(.ms,100)
jsonl.equals(.period,"now")
jsonl.group_by(.name,.ms,changes(.sum,same_metric(.period == "old"),"union"),1)' <<'DATA'
{"period":"old","name":"a","ms":120}
{"period":"old","name":"b","ms":110}
{"period":"old","name":"c","ms":99}
{"period":"now","name":"a","ms":100}
{"period":"now","name":"b","ms":95}
{"period":"now","name":"c","ms":160}
DATA
```

Read `overall.by_presence` in the full report. The signed contributions are `both.delta` = −20, `current_only.delta` = +160 and `prior_only.delta` = −110 ms. The slow cases took 230 → 260 ms in total, so `overall.delta` is +30 ms. Each qualifying observation contributes its full duration. This sum can include concurrent work. Measure elapsed time separately.

* **Choose the population.** Use `"union"` only when the host has checked both inputs and wants to include entries and exits. A missing record could mean a partial delivery. Keep the default identical-key check when comparing a fixed set. Use [`require_pairs`](#check-that-both-periods-cover-the-same-objects) to check individual identities. It remains strict even with `"union"`.
* **Check the plan.** `check` and `mica_check` show `rank_by: {"changes_over_union":"sum"}`. Rust exposes `GroupOrder::ChangesOverUnion`. Use `.sum` or `.count` with two periods in the same input. Filter rows before grouping. Each period must retain a row unless [pairing before filters](#pair-inputs-before-filtering) has verified at least one complete pair. An absent group has no mean. Group filters and separate reference reports are unavailable in this mode.
* **Interpret the result.** Missing sides contribute zero. Each ranked item carries `presence`. A missing refund can increase the total. The direction alone cannot identify an entry or exit. The three group counts in `overall.by_presence` include observed zeros and unchanged groups before either cutoff. Only nonzero differences appear in `top`. A text review waits on membership changes even if both lists are empty. Keep the full report and original inputs for this decision.

### Rank by the amount over a threshold

One review slot can go to the tool with the highest usage or the largest overrun. `lint` used 9 against a budget of 7, an overrun of 2. After refunds, `build` used 8 against a budget of 5, an overrun of 3. Ranking by `.sum` picks `lint`. Ranking by `excess(.sum)` picks `build`.

```sh
./target/release/mica run --top-only -e '
jsonl.group_by(.tool, .units, excess(.sum), 1)
jsonl.above(.sum, per_group(.budget))' <<'DATA'
{"tool":"build","units":6,"budget":5}
{"tool":"lint","units":9,"budget":7}
{"tool":"build","units":4,"budget":5}
{"tool":"build","units":-2,"budget":5}
DATA
```

The result is `[{"key":"build","count":3,"sum":8,"thresholds":{"sum":5}}]`. The actual total stays in `sum` and the budget stays in `thresholds.sum`. Change all three `build` budgets to 6 and the overruns tie. Use `with_ties(1)` to deliver both groups or `reject_split_ties(1)` to stop before delivery or a wait.

* **Syntax.** Rank a `group_by` by `excess(.sum)`, `excess(.count)` or `excess(.mean)`. Follow it with `above` or `at_least` and a `per_group` or [`same_metric`](#check-the-same-metric-across-reports) bound on that measure. `at_least` includes zero excess. For a shared threshold use the original measure directly.
* **Growth.** To find the service with the largest increase in mean latency since the [prior report](#match-a-prior-report-by-full-key), use `jsonl.group_by(.service, .ns, excess(.mean), 1)` followed by `jsonl.above(.mean, same_metric($previous))`. The score is the current mean minus the prior mean, in nanoseconds. An `indicator` compares differences in shares. A previous share of 100% cannot grow. Other groups remain eligible, including when prior values come from columns.
* **Precision and delivery.** Mica combines all parts and applies all minima before ranking by the exact difference descending. Only equal differences tie, ordered by the full key ascending. A difference can exceed signed 64-bit range. Results retain the original operands and use `quote_wide` automatically. Use the delivered order. Floating-point subtraction can turn different increases into a tie.
* **Approval.** In `check` or `mica_check` inspect `"rank_by":{"excess":"sum"}`, `per_group`, the optional [absolute cutoff](#require-both-an-absolute-and-a-relative-increase) and the limit. In Rust check `GroupOrder::Excess(GroupField::Sum)`. When constructing `SplitTie`, set `by_excess: true` for tied differences and `false` for ties on raw measures.

### Apply a common minimum and a group reference to the same measure

Review only file types that exceed both 8 KiB and their own budgets. Give the one available slot to the type with the most bytes over budget. Ranking by excess alone returns `map`. It totals exactly 8 KiB. Dropping it at the host would leave the host with no way to see `js`.

```sh
./target/release/mica run --top-only -e '
jsonl.group_by(.extension, .bytes, excess(.sum), 1)
jsonl.above(.sum, per_group(.budget))
jsonl.above(.sum, 8192)' <<'DATA'
{"extension":"map","bytes":8192,"budget":4096}
{"extension":"js","bytes":8192,"budget":7800}
{"extension":"js","bytes":2048,"budget":7800}
DATA
```

The result is `[{"key":"js","count":2,"sum":10240,"thresholds":{"sum":7800}}]`. The excess for `js` is still 2440 bytes above its own budget. Change 2048 to 0 in the last row and the result is empty. A script with `await` then finishes without waiting.

* **Filter before ranking.** On a given `.sum`, `.count` or `.mean`, common bounds and the reference can appear in any order. Common bounds can be parameters. Use `per_group` or `same_metric` for the reference. Mica validates all group references, then ranks and checks ties among groups that pass every condition. The measure ranked by `excess` or `growth_rate` needs a group reference supplied with `above` or `at_least`.
* **Compare two periods.** To find the biggest rise in slow request share among groups now above one half, follow `jsonl.above(.mean, same_metric(.period == "old"))` with `jsonl.above(.mean, ratio(1, 2))`. Use `.prior_count` for the previous sample size. When both periods share an input, each needs at least one row within the same row limit.
* **Review the plan.** In `check`, `mica_check` or Rust’s `ReportSpec`, verify `per_group` alongside `min_sum`, `min_count` or `min_mean`. For a single sum or count look for `min_total`. The full report above includes `"min_sum":{"above":8192}` and each ranked item carries its budget in `thresholds.sum`. Keep the approved plan separately when using `--top-only`.

### Rank by growth rate

Review the fastest growing group only if its size grew by more than 100%. The `map` files added the most bytes, going from 4096 to 8192, exactly double. The two `js` files total 6144 bytes, up 104.8% from 3000. Only `js` qualifies.

```sh
./target/release/mica run --top-only -e '
jsonl.group_by(.extension, .bytes, growth_rate(.sum), 1)
jsonl.above(.sum, per_group(.previous))
jsonl.above(.growth_rate, ratio(1, 1))' <<'DATA'
{"extension":"map","bytes":8192,"previous":4096}
{"extension":"js","bytes":4096,"previous":3000}
{"extension":"js","bytes":2048,"previous":3000}
DATA
```

The result is `[{"key":"js","count":2,"sum":6144,"thresholds":{"sum":3000}}]`.

* **Reference.** Rank a `group_by` by `growth_rate(.sum)`, `growth_rate(.count)` or `growth_rate(.mean)`. Supply a `per_group` column or a [complete prior report](#match-a-prior-report-by-full-key) for the same measure. Use [`same_metric($prior)`](#check-the-same-metric-across-reports) to check the source column and filters. Growth is the difference divided by the reference. Every matched group needs a positive reference, even with a sample minimum or a limit. To compare absolute increases from a zero baseline, use [`excess`](#rank-by-the-amount-over-a-threshold).
* **Cutoff.** Use `above` for a strict comparison and `at_least` to include equality. Both the reference condition and the optional `.growth_rate` minimum must hold. This minimum requires a growth ranking. Write `ratio(1, 2)` for 50% or `ratio(1, 1)` for 100%, with a nonnegative `i64` numerator and a positive `u32` denominator. A hit rate rising from 10% to 15% grows by 50%, a change of 5 percentage points.
* **Handoff.** Mica compares exact rates before taking the top groups or deciding to wait, including tie checks with `reject_split_ties`. The report uses `quote_wide` automatically and preserves the sum, count and `thresholds`. Use the returned list for decisions and percentages for display. Even with safe integer inputs, double-precision division or multiplication can hide a small increase above 50%.
* **Approval.** In `check` or `mica_check` inspect `"rank_by":{"growth_rate":"sum"}`, `per_group`, the optional `min_growth_rate` and `min_excess` bounds, and the limit. In Rust check `GroupOrder::GrowthRate(GroupField::Sum)` and `ReportSpec.min_growth_rate`. Use `None` without a rate minimum. When constructing `SplitTie`, set `by_growth_rate: true` only for tied growth rates, with `by_excess: false`.

### Require both an absolute and a relative increase

Review the fastest growing file type only if it added more than 2 KiB and grew by more than 20%. The `svg` group rose from 380 to 1000 bytes. It grew fastest but added only 620 bytes. Taking the first group and then excluding it would miss `js`.

```sh
./target/release/mica run --top-only -e '
jsonl.group_by(.extension, .bytes, growth_rate(.sum), 1)
jsonl.above(.sum, per_group(.previous))
jsonl.above(.excess, 2048)
jsonl.above(.growth_rate, ratio(1, 5))' <<'DATA'
{"extension":"svg","bytes":1000,"previous":380}
{"extension":"js","bytes":8192,"previous":6144}
{"extension":"js","bytes":2048,"previous":6144}
DATA
```

The result is `[{"key":"js","count":2,"sum":10240,"thresholds":{"sum":6144}}]`. Change both occurrences of 6144 to 8192 and `js` adds exactly 2048 bytes. The result becomes `[]`. Use `jsonl.at_least(.excess, 2048)` to include equality.

* `.excess` is the current value minus the reference in the ranked measure's own units. Rank by `excess(measure)` or `growth_rate(measure)` and supply a `per_group` or `same_metric` reference. All bounds apply before checking ties, taking the top groups or deciding to wait. For `.count` or `.sum` supply a nonnegative `i64`. For `.mean` you can also use `ratio(numerator, denominator)` with a nonnegative `i64` numerator and a positive `u32` denominator. Parameters work too, as in `jsonl.above(.excess, $bytes)`.
* For the mean of an `indicator`, `jsonl.above(.excess, ratio(5, 100))` requires an increase of more than **5 percentage points**. Slow calls rising from 10/20 to 11/20 add exactly 5 percentage points and should be excluded. JavaScript evaluates `11/20 - 10/20 > 0.05` to `true`. The relative increase measured by `.growth_rate` is 10%.
* For counts from two periods in one input, Mica checks how many records a change requires. With at least two files last time and at most three now, growth can reach 50% but cannot exceed it. Use `jsonl.at_least(.growth_rate, ratio(1, 2))` to include that boundary. A minimum increase of two files would require at least six records across both periods. With `count_if`, growth needs at least one prior hit. Use `excess(.count)` to measure an increase from zero.
* Check `min_excess` and `min_growth_rate` separately in `check`, `mica_check` or the full report. Here `min_excess` is `{"above":2048}`. Rust hosts inspect `ReportSpec.min_excess` and use `None` when absent. With the default [`require_pairs`](#check-that-both-periods-cover-the-same-objects), matching row counts are equal across periods. Requiring a positive increase in those counts or a positive growth rate fails before reading input. The number of `count_if` hits can still change.

### Compare each group with the overall total

Review a tool only if it accounts for more than half of net usage. JavaScript `Number` can represent each of the following amounts exactly. Adding them rounds 9007199254740995 up to 9007199254740996. The host then sees an exact half for `build` and misses its one-unit lead.

```sh
./target/release/mica run --top-only -e '
jsonl.sum_by(.tool, .units, 1)
jsonl.above(share(.sum), ratio(1, 2))' <<'DATA'
{"tool":"build","units":4503599627370498}
{"tool":"lint","units":4503599627370497}
DATA
```

The result is `[{"key":"build","sum":4503599627370498}]`. The full report includes `"total_sum":"9007199254740995"`. Mica converts each share threshold to an exact integer bound using the total. Give both tools the same positive amount and the list is empty. A script with `await` then finishes without waiting.

Use `at_least` to include a signature that accounts for exactly half of all failures. Of the four failures, two have the signature `cache-timeout`. It qualifies here. Changing `at_least` to `above` gives an empty list.

```sh
./target/release/mica run --top-only -e '
jsonl.equals(.status, "failed")
jsonl.count_by(.signature, 1)
jsonl.at_least(share(.count), ratio(1, 2))' < examples/ci.jsonl
```

* **Denominator.** Apply row filters first, then total all matching groups in the current period. Group bounds, references, limits and tie rules leave the denominator unchanged. Previous rows serve only as a reference. Combine inputs before computing shares. For [partial reports](#combine-partial-reports), apply `share` in the consumer. With `count_if`, only hits contribute to `total_count`.
* **Measure.** Set up to one lower and one upper bound each on `share(.sum)` and `share(.count)` when the corresponding measure is available. With an `indicator` for slow calls, `share(.sum)` measures the group’s contribution to all slow calls. `.mean` measures the [fraction of calls that are slow within that group](#rank-by-share). To rank by contribution, order by the underlying `.sum` or `.count`.
* **Bounds.** Use `above` and `below` for strict comparisons or `at_least` and `at_most` to include equality. In `ratio(numerator, denominator)` either operand can be a parameter. Use a denominator from 1 to 4294967295 and a numerator from zero through the denominator. A share cannot exceed 1 or fall below 0. Refunds are allowed for `share(.sum)` if every group finishes with a nonnegative net amount. A required total outside the positive signed 64-bit range stops delivery. With no matching groups the result is empty and totals are omitted.
* **Approval and delivery.** Check `min_sum_share`, `min_count_share`, `max_sum_share` and `max_count_share` in `check`, `mica_check` or Rust’s `ReportSpec`. Set unused fields to `None` in struct literals. The full report includes `total_sum` or `total_count` as needed and automatically uses [`quote_wide`](#passing-large-integers-between-languages). `--top-only` omits denominators. A host that has every matching group or the full denominator can compare exact integers directly.

### Pick a canary with a traffic cap

To try a release on one edge node, pick the busiest node that accounted for at most 10% of all bytes in the previous period.

```sh
./target/release/mica run --top-only -e '
jsonl.sum_by(.edge, .bytes, 1)
jsonl.at_most(share(.sum), ratio(1, 10))' <<'DATA'
{"edge":"a","bytes":900719925474099}
{"edge":"b","bytes":900719925474098}
{"edge":"z","bytes":7205759403792792}
DATA
```

The result is `[{"key":"b","sum":900719925474098}]`. All three sums and the total of 9007199254740989 are safe JavaScript integers. Yet division rounds the share for `a` to `0.1`. Ten times its sum is one greater than the total. Use the approved ranking. For an independent check use `10n * BigInt(item.sum) <= BigInt(report.total_sum)`. The cap applies to each group individually. To deploy on several nodes, [check totals for the final list](#check-totals-for-the-final-list). Historical traffic cannot guarantee future traffic shares.

In the [tool log](examples/usage.jsonl), choose one stage for a trial. Require positive total duration and at most a third of all charge entries. Pick the stage with the longest total duration.

```sh
./target/release/mica run --top-only -e '
jsonl.group_by(.stage, .duration_ms, .sum, 1, count_if(.units > 0))
jsonl.at_least(.sum, 1)
jsonl.at_most(share(.count), ratio(1, 3))' < examples/usage.jsonl
```

Initially `compile` has 2/5 of the charges and `check` has 3/5, so neither qualifies. Change the `build` adjustment from −2 to 10. The adjustment group still has zero duration, but the total rises to six charges. Now `compile` qualifies with 2/6 and 200 ms. Change `at_most` to `below` and it drops out. A zero upper bound on `share(.count)` requires `count_if` and at least one hit in another group.

### Check totals for the final list

A 12 KiB cache needs the two largest file types, including ties for second place. First exclude groups that would fill more than the entire cache on their own. Then check the combined size of the final list.

```sh
./target/release/mica run --top-only -e '
jsonl.sum_by(.extension, .bytes, with_ties(2))
jsonl.at_most(.sum, $capacity)
jsonl.require_range(top(.sum), 0, $capacity)' --arg capacity=12288 <<'DATA'
{"extension":"js","bytes":10240}
{"extension":"css","bytes":1984}
{"extension":"map","bytes":1983}
{"extension":"svg","bytes":380}
DATA
```

`js` and `css` use 12,224 bytes together. Increase `map` to 1,984 bytes and the tie brings the total to 14,208. Each group fits individually. The list exceeds the cap, so Mica returns an error without delivering a partial list or creating a wait. It preserves the ranking and tie policy and never substitutes smaller groups.

For a rollout on two nodes at once, check their combined share of traffic.

```sh
./target/release/mica run --top-only -e '
jsonl.sum_by(.edge, .bytes, 2)
jsonl.at_most(share(.sum), ratio(1, 10))
jsonl.require_range(share(top(.sum)), 0, ratio(1, 10))' <<'DATA'
{"edge":"a","bytes":450359962737050}
{"edge":"b","bytes":450359962737049}
{"edge":"z","bytes":8106479329266891}
DATA
```

Together `a` and `b` account for 900719925474099 of 9007199254740990 bytes, exactly 10%. Reduce the unselected node `z` by one byte and the same pair exceeds the cap. JavaScript `Number` division returns `0.1` in both cases. A host with the full report can verify `10n * BigInt(report.top_sum) <= BigInt(report.total_sum)` independently.

* **Timing.** Check the list after all group filters and before waiting or returning a report. If the reviewer picks a subset, you can also [limit the selected entries](#limit-the-selected-entries). For rates or averages use the [combined mean](#check-the-combined-mean). `top(.sum)` adds the selected net amounts. `top(.count)` adds counts, or hits with `count_if`. `groups` still counts qualifying groups before truncation. `with_ties` includes all cutoff peers. [`merged`](#share-review-slots-across-two-rankings) counts each key once. A list check needs a single ranking. Use `excess` or `headroom` for one direction of `changes`.
* **Shares and empty lists.** `share(top(.sum))` and `share(top(.count))` use all matching current groups as the [denominator](#compare-each-group-with-the-overall-total). An empty list has zero sum and zero count. A requested share requires a positive denominator even when no rows match. Apply these checks after [combining partials](#combine-partial-reports).
* **Bounds.** Each check can appear once. Both endpoints are inclusive and accept parameters. Use signed 64-bit integers for sums, nonnegative integers for counts and `0`, `1` or a `ratio` in that interval for shares. Ordinary sums allow refunds to offset charges. To require nonnegative net amounts for every group, add `jsonl.require_range(.sum, 0, 9223372036854775807)` before group filters.
* **Approval.** Check the order and bounds in `require_top`. The traffic example uses `[{"sum_share":{"min":0,"max":{"numerator":1,"denominator":10}}}]`. Rust exposes `ReportSpec.require_top` as `&[TopRange]`. Add `&[]` to older struct literals. Full reports include `top_sum`, `top_count` and denominators as requested and automatically use `quote_wide`. `--top-only` applies the same checks before returning the list alone.

### Rank by share

Which stage has the highest share of slow calls? Count calls taking at least 50 ms as slow and require two or more calls per stage. Put the test in the sum position. Each hit contributes 1 and each miss contributes 0.

```sh
./target/release/mica run --top-only -e 'jsonl.group_by(.stage, indicator(.duration_ms >= 50), .mean, 1)
jsonl.at_least(.count, 2)' < examples/usage.jsonl
```

```json
[{"key":"compile","count":2,"sum":2}]
```

In the [log](examples/usage.jsonl), `compile` has 2/2 slow calls and `check` has 3/4. Ranking by the number of slow calls would pick `check`. Filtering out faster calls first would make both shares 100%. Across scripts, use [`--preserve-matches`](#keep-the-rows-the-consumer-needs) to check that the producer keeps the rows needed for the denominator.

| Question | In `group_by` | `sum` | `count` |
| --- | --- | --- | --- |
| Share of slow calls | Sum `indicator(.duration_ms >= 50)` and rank by `.mean` | Slow calls | All matching calls |
| Slow calls and total time | Sum `.duration_ms` and append [`count_if(.duration_ms >= 50)`](#count-charges-and-keep-refunds) | Time across all matching calls | Slow calls |

* `indicator` takes one comparison, such as `.status == "failed"`, `.attempt == $n: int` or `.bytes >= $size`. Row filters define the population first. Each group tests its own rows. Combining this with `count_if` is an error. A group with no hits still has a denominator. Add `jsonl.at_least(.sum, 1)` to require a hit before review. Mica combines both counts across files before ranking.
* On the [build manifest](examples/files.jsonl), `jsonl.group_by(.extension, indicator(.bytes >= 4096), .mean, 1)` picks `map` at 1/1. Add `jsonl.at_least(.count, 2)` and `js` wins at 1/2.
* Share thresholds range from 0 to 1 inclusive. Write 67% as `jsonl.at_least(.mean, ratio(67, 100))`. A share of 2/3 displays as 67% when rounded to a whole percent but falls below that threshold. Compare [the original numerator and denominator](#use-a-previous-mean-as-a-threshold) before rounding.
* Check `"indicator":{"at_least":{"field":"duration_ms","value":50}}`, `"rank_by":"mean"` and `"min_count":2` in `check`, `mica_check` or the full report. Rust hosts can inspect the condition and minima through `Metric::Indicator` in `report_spec()`.

### Compare each call with its own budget

Review services where **more than half of calls exceeded their budgets**. Give each of the [six log entries](examples/latency.jsonl) a budget. A call that uses exactly its budget is on time. Using a fixed `.duration_ms >= 80` picks `cart`. With individual budgets, 2/3 of `auth` calls ran over and only 1/3 of `cart` calls did.

```sh
printf '%s\n' \
  '{"signature":"auth","duration_ms":90,"budget_ms":90}' \
  '{"signature":"auth","duration_ms":45,"budget_ms":40}' \
  '{"signature":"auth","duration_ms":45,"budget_ms":40}' \
  '{"signature":"cart","duration_ms":90,"budget_ms":80}' \
  '{"signature":"cart","duration_ms":80,"budget_ms":80}' \
  '{"signature":"cart","duration_ms":10,"budget_ms":80}' |
  ./target/release/mica run --top-only -e 'jsonl.group_by(.signature, indicator(.duration_ms > .budget_ms), .mean, all)
jsonl.above(.mean, ratio(1, 2))'
```

```json
[{"key":"auth","count":3,"sum":2}]
```

| What the host needs | Where the test goes | Result on these six rows |
| --- | --- | --- |
| Share over budget | Use `indicator` and compare `.mean` as above | Only `auth` exceeds half |
| Overruns and total time | `jsonl.group_by(.signature, .duration_ms, .sum, all, count_if(.duration_ms > .budget_ms))` | Both total 180 ms, with 2 and 1 overruns respectively |
| Time spent on calls that ran over | Filter with `jsonl.above(.duration_ms, .budget_ms)` before `jsonl.sum_by(.signature, .duration_ms, all)` | Both total 90 ms |

Dropping on-time calls first gives shares of 2/2 and 1/1. With two scripts, use [`--preserve-matches`](#keep-the-rows-the-consumer-needs) to check that the sender keeps the denominator intact. If any overrun must stop delivery, check every row with [`jsonl.require_range(.duration_ms, 0, .budget_ms)`](#use-bounds-from-the-same-row).

The same test finds files that grew. Have the host pair the [old](examples/files.jsonl) and [new](examples/files-grown.jsonl) inventories by unique `path`, verify equal path sets and copy each old size into `previous` on the new row. Filter with `jsonl.above(.bytes, .previous)` and sum by extension to get just `js` at 8,192 bytes. To keep all current sizes, use `count_if(.bytes > .previous)` instead. Now `js` totals 10,240 bytes with one file that grew. Handle added and deleted paths separately in the host.

* Before grouping, `jsonl.above`, `jsonl.at_least` and `jsonl.equals` correspond to `>`, `>=` and `==`. Column pairs must name distinct signed 64-bit integers from the same row. The right operand can also be a constant or parameter, as in `jsonl.above(.units, $quota)`. Column names are fixed at compile time. Mica validates both columns on every row, including discarded rows.
* [Preserve both integers](#reading-integers-forwarded-by-a-host) before forwarding. JavaScript may already have read an unquoted `9007199254740993` as `9007199254740992`. Converting that value to `BigInt` still misses the overrun.
* Check `"indicator":{"compare_int":{"field":"duration_ms","op":"above","other":"budget_ms"}}` in the plan and report. For a conditional count, look inside `count_if`. For a row filter, look at the top level. Rust hosts inspect `above` and `compare_int` on `MatchConditions` and `RowRequirement` and use `CountIf::Above` or `CountIf::CompareInt` for a measure. Verify operand order, operator, units and the source of the budget.

**Check whether any row can match.** Suppose a service should go to review when a call exceeds its limit. The following rule also requires the warning threshold to be at least the elapsed time. The three tests together make a match impossible.

```mica
jsonl.above(.duration_ms, .limit_ms)
jsonl.at_least(.limit_ms, .warn_ms)
jsonl.at_least(.warn_ms, .duration_ms)
jsonl.count_by(.service, 1)
await llm.analyze()
```

`check` points to the strict comparison on line 1 and shows `.duration_ms > .limit_ms >= .warn_ms >= .duration_ms`. Submission fails before a job is created. If the last comparison was unintended, remove it and approve the revised rule. A valid rule can still return an empty ranking and finish without waiting.

* Mica follows integer column comparisons through `>=`, `>` and either direction of `==`. A loop of inclusive comparisons allows equality. A strict step makes the loop impossible.
* Column bounds in `require_range` apply to every row. For example, requiring `paid <= invoiced <= approved` rules out filtering for `paid > approved`. Each `require_row` is checked separately against the ranges. Different rows can satisfy different requirements.
* Integer bounds can also rule out a match without a loop. With `jsonl.require_range(.duration_ms,0,130)` and `jsonl.require_range(.budget_ms,130,300)`, the filter `jsonl.above(.duration_ms,.budget_ms)` needs at least 131 ms. The upper bound is 130 ms. Each strict step needs one more integer, even near the signed 64-bit limits. Mica checks bound values again when arguments are supplied. If a tie should count, `jsonl.at_least(.duration_ms,.budget_ms)` admits 130 against 130.
* A zero-hit `count_if` can still have a sum, and a zero-hit `indicator` keeps its denominator. A conflicting comparison matters when the rule requires positive hits. This check does not prove that matching input exists.

For example, an input ceiling of 100 ms from `jsonl.require_range(.ms,0,100)` and a filter `jsonl.at_least(.limit,100)` make an overrun impossible. Mica still counts the calls in the denominator. Adding `jsonl.above(.sum,0)` after `jsonl.group_by(.service,indicator(.ms > .limit),.mean,all)` would require an overrun, so the check fails. The proof uses the bound filter values for the relevant period. A threshold supplied by an input column is checked during the scan.

### Rank by two measures

Which extension has the most files in the [inventory](examples/files.jsonl)? When counts tie, review the larger total first. Both `css` and `js` have two files. With `.count` alone, `css` wins by key. With `.sum` alone, `map` wins with just one file. To put the 6,144 bytes of `js` ahead of the 1,984 bytes of `css`, list both measures in priority order.

```sh
./target/release/mica run --top-only -e 'jsonl.group_by(.extension, .bytes, [.count, .sum], 1)' < examples/files.jsonl
```

```json
[{"key":"js","count":2,"sum":6144}]
```

For the reverse priority, use `jsonl.group_by(.tool, .units, [.sum, .count], 1, count_if(.units >= 1))` to put the highest net usage first and prefer more charges on a tie. Both measures here sort descending. The key sorts ascending if both measures tie. Mica applies the comparison after filtering groups and before taking the top K. Two separate top-20 lists can both miss the winner, as the [submission and restart test](tests/acceptance.py) shows.

Plans from `check` and `mica_check` and full summaries use `"rank_by":["count","sum"]` for count first. Reverse the array for sum first. A single descending measure still uses a string. In Rust, check `Metric::CountAndSum.rank_by` against `GroupOrder::Pair([GroupField::Count, GroupField::Sum])` for this priority or `GroupOrder::One(GroupField::Count)` for count alone. Check the full order before relying on `--top-only`.

### Rank by the lowest value

Which route has the lowest failure rate? Both fractions below become `0.009999999995` in a JavaScript `Number`. Treating them as a tie and choosing by name picks `a`. Put `asc(.mean)` in the ranking position of `group_by` to compare the exact fractions before applying the limit.

```sh
./target/release/mica run --top-only -e '
jsonl.require_range(.failed, 0, .calls)
jsonl.group_by(.route, totals(.failed, .calls), asc(.mean), reject_split_ties(1))' <<'DATA'
{"route":"a","failed":20000001,"calls":2000000101}
{"route":"z","failed":20000000,"calls":2000000001}
DATA
```

The result is `[{"key":"z","count":2000000001,"sum":20000000}]`. The cross products differ by one. Route `z` has the lower failure rate. Give both routes identical counts and failure totals and `reject_split_ties(1)` will [stop at the tie](#stop-if-a-tie-crosses-the-cutoff). To include every route tied for the lowest rate, use `with_ties(1)`.

You can change just the [second measure](#rank-by-two-measures). Among the most frequently called tools, pick the one with the shortest mean duration.

```sh
./target/release/mica run --top-only -e '
jsonl.group_by(.tool, .duration_ms, [.count, asc(.mean)], 1)' < examples/usage.jsonl
```

`build` and `test` each ran three times, taking 200 and 102 ms in total. This puts `test` first. Taking the count leader before comparing means would have selected `build` by key.

* **Direction.** In a single or paired `group_by` ranking, `.count`, `.sum` and `.mean` default to descending. Wrap a measure in `asc` to put lower values first. A pair must use two distinct measures. The full key always sorts ascending on tied scores. Row filters, group bounds and denominators stay the same. For a sample minimum, add `jsonl.at_least(.count, 100)` after grouping. To exclude candidates over budget, [set an upper bound on groups](#set-an-upper-bound-on-groups). The host still authorizes the action.
* **Approval.** In `check`, `mica_check` and full reports, the examples have `rank_by` values `{"asc":"mean"}` and `["count",{"asc":"mean"}]`. Using `asc` selects [`quote_wide`](#passing-large-integers-between-languages) automatically. In Rust use `GroupOrder::sort_fields()` to read each measure in priority order with `SortField::Asc` or `SortField::Desc`. If the host already has all candidates, it can also compare cross products using exact integers.

### Rank count and sum separately

To investigate retries, start with the tool charged most often. To review a quota, start with the highest net usage. Use `separate` in the ranking position of `group_by` to get both answers in one scan of the [tool log](examples/usage.jsonl). Here refunds affect only net usage.

```sh
./target/release/mica run --top-only -e 'jsonl.group_by(.tool, .units, separate, 1, count_if(.units >= 1))' < examples/usage.jsonl
```

```json
{"count":[{"key":"build","count":2,"sum":8}],"sum":[{"key":"lint","count":1,"sum":9}]}
```

Verify `"rank_by":"separate"` and `limit` with `check` or `mica_check`. In Rust look for `GroupOrder::Separate`. Read `top.count` and `top.sum` in the full report. Both lists share the row filters, grouping key, group minima and limit. Each ranks by its own measure descending and breaks ties by ascending key. The priority order `[.count, .sum]` returns a single list and uses the sum only to break count ties.

* A group can appear on both lists. `groups` counts each qualifying group once. A numeric limit applies to each list. With `all`, both complete lists must fit the same 8 KiB summary. If no groups qualify, `top` is `{"count":[],"sum":[]}`. Both rankings pass through one `await` together or skip the wait together.
* For the [build inventory](examples/files.jsonl), use `jsonl.at_least(.bytes, 1024)` followed by `jsonl.group_by(.extension, .bytes, separate, 1)`. The most frequent extension is `js` with two files. The largest total belongs to `map` with 8,192 bytes.
* Hosts can use the order of each list directly. Even when every input and final sum fits in a JavaScript safe integer, the subtotal before a refund can exceed that range. In the [regression test](tests/acceptance.py), floating-point addition undercounts `build` by one and gives `lint` the lead in a tie. Use [`--quote-wide-ints`](#passing-large-integers-between-languages) to read larger totals exactly.

### Share review slots across two rankings

Take the most frequently charged tool and the one with the highest net usage. Review each tool once. Use `merged(2)` to allow up to two distinct tools. Verify the rule with `check` before requesting just the list.

```sh
./target/release/mica run --top-only -e 'jsonl.group_by(.tool, .units, merged(2), 1, count_if(.units >= 1))' < examples/usage.jsonl
```

```json
[{"key":"build","count":2,"sum":8,"count_position":1},{"key":"lint","count":1,"sum":9,"sum_position":1}]
```

With only one review slot, use `merged(1)`. The two tools above exceed that limit. Mica returns an error without a partial list, and submission creates no waiting job. Change the `build` refund from −2 to −1 and both tools have a net usage of 9. The numeric limit `1` breaks the tie by key. Now `build` leads both lists and appears once. If the key must never break a tie, use [`reject_split_ties(1)`](#stop-if-a-tie-crosses-the-cutoff) instead.

* Each ranking follows the same rules as [`separate`](#rank-count-and-sum-separately). Apply the numeric limit, `with_ties(k)`, `reject_split_ties(k)` or `all` to each ranking first. Combine the results by the full key, then check the shared limit. `merged($slots)` accepts an integer from 0 to 2,048. Zero permits only an empty list. The full summary must still fit in 8 KiB.
* `top` lists the count winners followed by the remaining sum winners in sum order. `count_position` and `sum_position` are one-based display positions. Tied groups have distinct positions. An absent position means the group missed that list. Sort by the corresponding position to recover either list. The array length gives the number of reviews. `groups` counts all qualifying groups before truncation. The array order carries no overall priority.
* Check both `"rank_by":{"merged":{"max_groups":2}}` and `"limit":1` in `check`, `mica_check` and full summaries. In Rust check `GroupOrder::Merged { max_groups: 2 }` and `GroupLimit::Top(1)`. `MergedLimitExceeded` reports the approved and required numbers of slots.
* Mica compares complete keys before encoding. JavaScript hosts dispatching by key still need [`--quote-wide-ints`](#passing-large-integers-between-languages) for large integers and must preserve [every component](#looking-up-pairs-in-javascript). On retries, deduplicate external actions by request ID and grouping key together.

### Count charges and keep refunds

Review tools with at least two positive charges and net usage of at least 8. Add `count_if` at the end of `group_by` so only positive entries increment the count.

```text
jsonl.group_by(.tool, .units, .sum, 1, count_if(.units >= 1))
jsonl.at_least(.count, 2)
jsonl.at_least(.sum, 8)
```

| Entries for `build` | Charges | Net usage | Review |
| --- | ---: | ---: | --- |
| 6, 4, −2 | 2 | 8 | Yes |
| 9, 0, −1 | 1 | 8 | No |
| 6, 4, −3 | 2 | 7 | No |

On the [original log](examples/usage.jsonl), `matched` stays at 8 and the only entry in `top` is `{"key":"build","count":2,"sum":8}`. Counting every row would also send the second case for review. Filtering rows with `jsonl.at_least(.units, 1)` would report 10 in the third case.

* For a proportion, [use `indicator`](#rank-by-share). `count_if` affects only `.count`. The same rows contribute to `matched` and `.sum`. Groups with a zero count still have a sum. To wait only for groups with a positive count, add `jsonl.at_least(.count, 1)`.
* Supply at most one comparison. Use `>` and `>=` for signed 64-bit integers and `==` for text or integers. The right operand may be a parameter or, for integers, [another column](#compare-each-call-with-its-own-budget). All operands that refer to input fields are subject to `--fields` and validation on every row. For example, `jsonl.group_by(.signature, .duration_ms, .sum, 3, count_if(.status == "failed"))` counts failures and includes successful attempts in total duration.
* A positive count minimum requires a possible hit. For example, `jsonl.require_range(.used,0,.quota)` and `jsonl.require_range(.quota,0,100)` rule out `count_if(.used >= 101)`. This also applies to a positive minimum on `top(.count)` or `selected(.count)`. For an `indicator`, hits contribute to `.sum` and misses still count toward the denominator. Allow zero hits to keep the ordinary sum or the denominator.
* [Input ranges](#check-integer-ranges-before-delivery) also constrain `count_if` and `indicator`. If `jsonl.require_range(.duration_ms,0,130)` is in force, `indicator(.duration_ms > 130)` always yields zero. Asking for `jsonl.above(.mean,0)` then fails before scanning. Use `>= 130` if the boundary counts. For a comparison between columns, a maximum duration of 130 and a minimum budget of 130 also rule out a strict overrun. Mica checks fixed bounds and rechecks parameter values on each binding. A feasible condition can still have no hits on the actual rows.

### Pass values to the same script

Only individual files of at least 1 KiB count toward a total. To vary the review threshold for a group, mark that value with `$floor`. Single quotes keep the shell from expanding `$` in the source.

```sh
rule='jsonl.at_least(.bytes, 1024)
jsonl.sum_by(.extension, .bytes, 3)
jsonl.at_least(.sum, $floor)'
./target/release/mica check -e "$rule" --arg floor=5120
./target/release/mica --home "$FILES_HOME" run -e "$rule" --arg floor=5120 < examples/files.jsonl
```

Four [inventory](examples/files.jsonl) rows match and two groups qualify, `map` and `js`. Run again with `--arg floor=1024` to include `css`. Replacing both occurrences of 1024 with 5120 would lose `js`. In the plan, the row minimum `at_least.value` stays at 1024 and only the group minimum `min_total` changes.

* `check`, `run`, `submit` and `batch` accept `--arg name=value`. Supply each name once, even if it occurs several times. Missing, unused, duplicate or inconsistently typed parameters fail. All jobs in one call share the arguments.
* Names follow the input field identifier rules. A parameter can supply an integer bound, ranking limit, text or integer comparison, named key or [complete reference report](#match-a-prior-report-by-full-key). Columns and operations stay fixed. Each parameter occupies a whole value position. In source, `"$tool"` is literal text. Everything after the first equals sign is data, including commas, quotes and further equals signs. For example, pass `--arg 'tool=format, lint'`.
* All argument strings together can use up to 4,096 UTF-8 bytes, separate from the source. If the value was approved before forwarding, [verify the original bytes with `name@sha256=value`](#verify-argument-bytes-before-binding). Each use retains its type and range checks. Plans and stored summaries show the actual conditions. Command arguments can also appear in shell history. Keep secrets out of arguments.

MCP tools `mica_check`, `mica_submit` and `mica_batch` take a string array called `args`. This check keeps the ranking limit at one. Form large integer arguments from exact integers or the original decimal text. For precise results see [passing large integers between languages](#passing-large-integers-between-languages).

```json
{"script":"jsonl.sum_by(.tool, .units, 1)\njsonl.at_least(.sum, $floor)","args":["floor=8"]}
```

A Rust host can compile once and bind repeatedly. Use `Template::compile_for` to check input selectors during compilation. Each `bind` produces an independent `Program`. A rejected binding leaves the earlier program intact.

```rust
let template = mica::Template::compile(
    "jsonl.sum_by(.tool, .units, 1)\njsonl.at_least(.sum, $floor)"
)?;
let first = template.bind(&["floor=8"])?;
let second = template.bind(&["floor=9"])?;
assert_eq!(first.counts(log)?.groups, 2);
assert_eq!(second.counts(log)?.groups, 1);
```

Here `log` is a byte slice of the [tool log](examples/usage.jsonl). If the host already has a function taking a threshold, pass the number directly.

### Which tools took at least 50 ms during checks?

In the [tool log](examples/usage.jsonl), four rows belong to the check stage and five lasted at least 50 ms. Only **three** meet both conditions. This [five-line script](examples/slow-checks.mica) reads the eight rows once.

**Skip the script file for a one-off query.** Pass the entire Mica program as one argument with `-e` or `--code`. Keep the line breaks. Standard input carries the JSONL data.

```sh
query='rows = jsonl.read(run)
checks = jsonl.equals(rows, .stage, "check")
slow = jsonl.at_least(checks, .duration_ms, 50)
tools = jsonl.count_by(slow, .tool, 5)
return report(run, tools)'
./target/release/mica check --code "$query"
./target/release/mica --home "$FILES_HOME" run -e "$query" < examples/usage.jsonl
```

Already have the file? `./target/release/mica --home "$FILES_HOME" run examples/slow-checks.mica < examples/usage.jsonl` prints the same JSON. Choose one source. Both forms use the same checker and the same 4,096-byte UTF-8 limit. Arguments may appear in shell history or process listings. Use a file for private scripts. The `--script` option on `submit` and `batch` still takes a path.

`format, lint`, `lint` and `test` appear once each. Change the count to `jsonl.sum_by(slow, .tool, .units, 5)` to add units. Both conditions also work with `count_value` and `sum_value`.

The [reader](src/stream/records.rs) checks every selected column, even when the first condition fails. It can use one text value for both a comparison and a group key, or one integer for both a lower bound and a sum. Reversing the filters gives the same plan and summary. A [stored retry](tests/acceptance.py) still requires the original script text.

| Rows matched | Text alone | Minimum alone | Both |
| --- | ---: | ---: | ---: |
| js files of at least 4,096 bytes | 2 | 2 | 1 |
| Check stage events of at least 50 ms | 4 | 5 | 3 |
| Failed tests of at least 100 ms | 4 | 4 | 3 |

Run `python3 examples/filters.py` to [compare both orders with Python](examples/filters.py). The test input adds one passing 9,000 ms attempt to [ci.jsonl](examples/ci.jsonl). The [three comparisons](evidence/filters.json) are separate from the 30 practice questions. For each input, one Mica process runs four scripts in a batch. Each script scans the input independently. The host checks the input digests, script IDs and order, then compares both filter orders with the Python result.

**Already inside Python?** Keep the [function](examples/count_filtered.py) in that process for these inputs. If each query starts a command, [compare the two launch costs](#one-command-or-a-function-call).

**Already using jq?** Its ranking takes 85 bytes on this input. [See what 19 more bytes tell you](#when-five-names-hide-a-sixth).

### Did the slow call cost anything?

A host wants to review a `test` call only if it happened during `check`, lasted at least 50 ms **and** cost at least one unit. The [log](examples/usage.jsonl) has a slow call and a paid call. Are they the same one?

```text
jsonl.equals(.stage, "check")
jsonl.at_least(.duration_ms, 50)
jsonl.at_least(.units, 1)
jsonl.count_value(.tool, "test")
```

| Charge assignment | 62 ms call | 40 ms call | Slow calls | Paid calls | Same call | Host decision |
| --- | ---: | ---: | ---: | ---: | ---: | --- |
| Original | 0 | 5 | 1 | 1 | 0 | Clear |
| Move the five units | 5 | 0 | 1 | 1 | 1 | Review |

The [existing helper](examples/count_filtered.py) produces identical separate reports for these two logs. Neither report preserves which call had both properties. The [script](examples/paid-check.mica) checks one row at a time. The host requests review when `Program::matched` returns a positive count. An error leaves the decision open, even if an earlier row matched.

```sh
./target/release/mica --home "$FILES_HOME" run examples/paid-check.mica < examples/usage.jsonl
python3 examples/paid_check.py
```

The [replay](examples/paid_check.py) checks both decisions against a direct Python function and two consecutive Mica scripts. A single script skips the 86 bytes of intermediate JSONL on each log. A ninth row missing `units` stops it without output.

**What would the agent need to send?** In this [handwritten example](evidence/paid-check.json) the host keeps all 490 input bytes. For the original log, count the 195-byte question, tool instructions, answer and six-byte host reply in UTF-8. Python needs 439 bytes on first use and Mica 546. With instructions already available, the totals are 356 and 323. The Python function expects valid parsed rows. Keep it when the rule is fixed. These are byte counts for two particular answers. No model ran.

### When the next step needs individual rows

A build tool needs just the path and size of every file of at least 1,024 bytes. Send it the matching rows from the [build inventory](examples/files.jsonl).

```text
jsonl.at_least(.bytes, 1024)
jsonl.select(.path: text, .bytes: int)
```

```sh
./target/release/mica --home "$FILES_HOME" run examples/paths.mica < examples/files.jsonl
./target/release/mica --home "$FILES_HOME" run examples/slow-tools.mica < examples/usage.jsonl
```

The [first script](examples/paths.mica) prints four rows. Reverse the input and the first path becomes `app.js.map`. Append the original first row again and the receiver gets five rows. A sum by path still has four groups and gives byte-identical summaries in both directions.

```jsonl
{"path":"app.js","bytes":4096}
{"path":"app.css","bytes":1024}
{"path":"vendor.js","bytes":2048}
{"path":"app.js.map","bytes":8192}
```

The [second script](examples/slow-tools.mica) keeps tool calls lasting at least 50 ms. The receiver gets two separate `build` events at 130 and 70 ms. Both scripts emit one JSON object per match in input order, keeping only the fields listed.

**When can the next step use the result?** End a short query with `jsonl.select` and at least one distinct column. Each projected or filtered field must occur exactly once on every row, even on rows that will be skipped. Use `text` for strings and `int` for signed 64-bit integers. Paths can exceed the 128-byte grouping key limit within the 16 KiB input line limit. Empty input fails. By default a valid input with no matches succeeds with zero bytes. You can also [send a final row count](#check-the-final-row-count).

The [reader](src/stream/select.rs) makes one pass and stages encoded output in memory, delivering at most 32 MiB. When the filters, identity and output use up to four distinct fields in total, the temporary list for a row fits inline. It grows on the heap for wider selections. Escaped text, the identity index and output may still allocate memory.

Even the first row waits for validation to finish. A bad row leaves stdout empty. A write can still fail, so check the exit status before consuming the result. Use local `check`, `run` with stdin or [`--parts`](#one-report-across-files), or Rust's `Program::run` or `Program::run_parts`. Selections are unavailable with `--top-only`, `--manifest`, stored jobs or MCP.

**Which tool fits?** For trusted input the short jq command suffices. In an existing Python process, call the [function](examples/project_rows.py) directly. For a new process that needs field checks, compare Mica with a jq expression that collects the selected rows first.

```sh
jq -c 'select(.bytes >= 1024) | {path,bytes}' < examples/files.jsonl
python3 -S -B examples/project_rows.py files < examples/files.jsonl
python3 examples/handoff.py --jq
python3 examples/select_rows.py
python3 examples/select_rows.py --compare
```

The last three commands use local jq. In the [original comparison](evidence/handoff.json), streaming Python and field-checking jq both wrote a line before detecting the error on row two. The [local receiver](examples/handoff.py) discarded it. Collecting matches in jq with `[inputs | …][]` before emitting any gives the same result as Mica on [all 18 fixtures](evidence/select-rows.json). Both delivered all 10 valid cases correctly and wrote zero bytes on the 8 invalid cases. The comparison uses small integers. Numeric range, type checks and handling of duplicate fields can differ.

**How long until the receiver has checked the output?** Median milliseconds over four rounds, including opening prepared files, running the script, buffering and checking every row. The first four methods start fresh processes. The last calls the same Python function in a running process.

| Input rows | Mica | jq | Staged jq | Fresh Python | Warm Python |
| --- | ---: | ---: | ---: | ---: | ---: |
| Files · 6 | 6.274 | 6.413 | 5.971 | 23.956 | 0.425 |
| Files · 1,536 | 8.386 | 11.094 | 12.370 | 29.794 | 5.477 |
| Events · 8 | 6.668 | 6.244 | 6.214 | 25.107 | 0.417 |
| Events · 2,048 | 9.398 | 13.784 | 15.605 | 34.484 | 7.370 |

The [driver](examples/select_rows.py) and [individual measurements](evidence/select-cost.json) use macOS arm64, Mica 0.22.0, jq 1.7.1 and Python 3.14.4. Larger inputs repeat each file 256 times. The largest output is just 45,056 bytes. A warm Python function won all four comparisons. On the original tiny files staged jq was also slightly faster than Mica. Four rounds cannot establish agent authoring time, correction costs, model savings or real tool performance. Peak RSS covers only the child.

### Check the final row count

The largest file in the [inventory](examples/files.jsonl) has 8,192 bytes. If the sender forwards only files of at least 8,193 bytes, how can the receiver tell zero matches from a missing delivery? Add `"counted"` to both `select` and `read`.

```sh
./target/release/mica run -e 'jsonl.at_least(.bytes, 8193)
jsonl.select(.extension: text, .bytes: int, "counted")' < examples/files.jsonl |
./target/release/mica run --top-only -e 'jsonl.read("counted")
jsonl.at_least(.bytes, 8193)
jsonl.count_by(.extension, 2)'
```

The sender emits one line, `["rows",0]`. The receiver returns `[]`. Change both thresholds to 8,192 and the sender emits one object followed by `["rows",1]`. The receiver returns `[{"key":"map","count":1}]`. The pipe illustrates the exchange. Check both exit statuses before acting.

* **Format.** Each data line is an object. The final line is `["rows",N]` where N is the actual number of objects sent as a nonnegative JSON integer. Keep that line when forwarding. Zero bytes, a missing or repeated count, an incorrect count or any further data fail the read. The receiver publishes no partial result and creates no job for this input. Zero rows still fail a [required row](#require-a-matching-input-row) check.
* **Multiple files.** [`--parts`](#one-report-across-files) checks each file's final line independently before delivering a combined result. A combined `select` output ends with one total count. The final line contributes to `input_bytes` and the 32 MiB budget. Row numbers, `rows`, `matched` and the 500,000-row limit count only data objects. Each line including its terminator must fit in 16 KiB.
* **Check both ends.** [`check --from-select`](#check-two-scripts-that-exchange-rows) and `mica_check` compare the sender's `output_counted` and receiver's `input_counted`. Rust hosts inspect `SelectionSpec.output_counted` and `MatchConditions.input_counted`. Plans omit each flag when disabled. For large integers, send with `--quote-wide-ints` and read with `jsonl.read("quote_wide", "counted")` or `rows = jsonl.read(run, "quote_wide", "counted")` in a full script.
* **Limits.** Lose a final refund and the remaining rows are still valid JSON objects. Checking the count can catch missing rows or a missing ending. It cannot detect replacements that preserve the count, reordered rows or a missing file. [Verify the bytes](#check-the-input-approved-by-the-host) or [the whole list](#check-the-whole-file-list) as needed. Use [`--preserve-matches`](#keep-the-rows-the-consumer-needs) to check for premature filtering. Keep plain JSONL for tools that accept only objects.

### Passing large integers between languages

**Will the host notice one byte over an 8 PiB quota?** JavaScript can represent both individual sizes below exactly as `Number` values. Their sum is 9,007,199,254,740,993 bytes. By default, `JSON.parse` rounds it to 9,007,199,254,740,992, exactly the quota. The same rounding can merge two adjacent large event IDs.

```sh
printf '%s\n' '{"extension":"map","bytes":4503599627370496}' \
  '{"extension":"map","bytes":4503599627370497}' |
  ./target/release/mica --quote-wide-ints run examples/size-short.mica
```

Here `top[0].sum` is `"9007199254740993"`. With `--quote-wide-ints`, integers of magnitude 2⁵³ or greater arrive as decimal strings. Smaller integers remain JSON numbers. Convert only fields declared as integers and leave text keys alone. The JavaScript below throws on a missing value or an unsafe number. Put the decision on hold if that happens.

```js
function micaInt(value) {
  if (Number.isSafeInteger(value)) return BigInt(value);
  if (typeof value === "string" && /^-?(0|[1-9][0-9]*)$/.test(value)) {
    return BigInt(value);
  }
  throw new TypeError("expected an exact Mica integer");
}
const overQuota = micaInt(report.top[0]?.sum) > 9007199254740992n;
```

**Check that totals really tie before comparing counts.** Two independent jobs each nominate one candidate for a single slot. Every charge in the [handoff test](tests/acceptance.py) fits in a safe integer. Two charges for `lint` total 9,007,199,254,740,993. Three for `build` total 9,007,199,254,740,992. With ordinary JSON numbers, `JSON.parse` turns that lead into a tie. Comparing counts now picks `build`. Converting to `BigInt` at this point cannot restore the difference.

For one input, let Mica [rank by two measures](#rank-by-two-measures) and return the winner. To compare independent candidates, request `--quote-wide-ints` on both results. Compare totals with `micaInt(a.sum) > micaInt(b.sum)` and use the counts only when `micaInt(a.sum) === micaInt(b.sum)`. Comparing strings also fails for values such as `"9999999999999999"` and `"10000000000000000"`. If one tool's charges span inputs, [combine its records before ranking](#one-report-across-files). The overall winner may lead neither input.

Use the same option for `check`, `run` and task reads. It covers strict and inclusive bounds, integer equality values, integer grouping keys, rankings, `--top-only`, manifests and integer columns in `jsonl.select`. Start MCP with `mica --quote-wide-ints serve`. Parse the tool result's `content[0].text` as JSON and use the job's `summary` as `report` above. Page sizes count actual output bytes. Follow `next_after` to the last page. For programs built with `Program::compile` or plain `Template::bind`, Rust hosts can call `program.run_with_integers(input, mica::JsonIntegers::QuoteWide)` per request.

Each quoted integer costs two extra bytes. Default output, input types, sum limits, stored summaries and request keys stay unchanged. Existing jobs can be read directly. Parsers that preserve 64-bit integers, such as Python's default `json.loads`, can keep using the default format.

Preserve input precision too. The net of 9,007,199,254,740,993 and −9,007,199,254,740,992 is 1. A host that first reads these values as binary64 and forwards them can turn the net into 0 and skip a review. Pass the original JSONL or generate the input from exact integers. Output formatting cannot recover lost digits. If a relay must re-encode the rows, [check the selected values](#check-values-after-reformatting).

### Keep large integers exact after a restart

One process may submit a report, another may list pending work and a third may dispatch by ID. `--quote-wide-ints` applies to the current invocation. If a later reader omits the flag, JavaScript can mistake adjacent IDs for the same ID. To preserve wide integers on every read, declare `"quote_wide"` on the result.

```text
rows = jsonl.read(run)
sizes = jsonl.sum_by(rows, .extension, .bytes, 3)
reply = await llm.analyze(sizes)
return report(run, sizes, reply, "quote_wide")
```

The [8 PiB example](#passing-large-integers-between-languages) exceeds its quota by one byte. Even without the flag, `show`, `pending --details` and their MCP counterparts now return `"9007199254740993"` in `summary.top[0].sum`. Use `micaInt` to compare integers. The request ID alone cannot tell you the encoding.

* **Local reports.** Use `return report(run, sizes, "quote_wide")`. In a short script put `jsonl.report("quote_wide")` last, after aggregation and any group filters.
* **Forwarded rows.** Use `jsonl.select(.id: int, .tool: text, "quote_wide", "counted")`. Omit `"counted"` if you do not need a final count. Declare the input separately with `jsonl.read("quote_wide", "counted")`. The [handoff check](#check-two-scripts-that-exchange-rows) infers the selection's output format. Output declarations leave input requirements unchanged.
* **Approval.** The format must be a literal. In `check --pin` and `mica_check` with `pin`, `plan.output_integers` gives the script's requirement. The outer `output_integers` gives the effective mode. Both read `"quote_wide"` for the script above. Adding the flag again leaves the program digest unchanged. Removing the declaration changes the digest. Rust `ReportSpec` and `SelectionSpec` literals need the new `output_integers` field. Call `program.output_integers(requested)` for the effective mode.
* **Before reading input.** Mica checks the encoded size of the criteria at compilation if the report has no parameters or uses them only for SHA-256 digests. Each digest takes 64 hexadecimal digits. Every binding still validates the supplied digests. For other templates Mica checks the size on each binding. The count includes field descriptions, repeated values, JSON escapes and quotes required by the script. For example, a compact identity list expands into a name and type for every column. The minimum includes the row, match, group and byte counts, the empty list or lists, any required output marker and the cutoff policy when the report includes it. For example, changing `with_ties(9)` to `with_ties(10)` adds one byte even with no matches. If the minimum exceeds 8 KiB, Mica rejects the script or binding before approval. The full report, including actual counts and rankings, must still fit at run time. A selection emits rows and has no report summary.
* **Storage and retrieval.** The marker `"output_integers":"quote_wide"` and the quotes count toward the 8 KiB summary limit. Scripts without a declaration still store JSON numbers. For mixed pages, read with `--quote-wide-ints` or verify each summary's declaration before use. Digits lost upstream cannot be recovered.

### Looking up pairs in JavaScript

Suppose `["a","b,c"]` is one unit over quota and `["a,b","c"]` is exactly at quota. Storing `obj[key] = sum` writes both totals to `"a,b,c"`. The second entry overwrites the first. A `Map` keyed directly by arrays also misses a lookup with a fresh array containing the same strings.

The host has approved `jsonl.sum_by([.project, .tool], .units, all)` and its input, and requested the full report with `--quote-wide-ints`. For repeated lookups, keep the field order and encode each string pair with `JSON.stringify`. This example uses `micaInt` above. The review requires a particular pair, so stop if it is missing.

```js
function usageByPair(report) {
  if (JSON.stringify(report.sum_by) !== '["project","tool"]' ||
      report.value !== "units" || report.limit !== "all" ||
      report.top.length !== report.groups) throw new Error("unexpected grouping");
  const totals = new Map();
  for (const {key, sum} of report.top) {
    if (!Array.isArray(key) || key.length !== 2 ||
        !key.every(x => typeof x === "string")) throw new Error("invalid pair");
    const id = JSON.stringify(key);
    if (totals.has(id)) throw new Error("duplicate pair");
    totals.set(id, micaInt(sum));
  }
  return totals;
}
const totals = usageByPair(report);
const units = totals.get(JSON.stringify(["a", "b,c"]));
if (units === undefined) throw new Error("missing pair");
const needsReview = units > 9007199254740992n;
```

If the quota is fixed and only overages matter, append `jsonl.above(.sum, 9007199254740992)` to the script and iterate over the result directly. Adding one to this quota in a JavaScript `Number` leaves it unchanged. Using that value with `at_least` would also admit groups exactly at quota.

### Combine two review lists

If the shared limit is known before submission, use [`merged`](#share-review-slots-across-two-rankings) to check it before delivery. Hosts can still combine existing `separate` reports.

When each group needs a single review, keep every reason it qualified. Suppose the host approved `jsonl.group_by([.team, .tool], .units, separate, with_ties(1))`. The entries for `["a","b,c"]` are 3 and 3. Those for `["a,b","c"]` are 4 and 1. Both pairs lead by count and the first also leads by sum. The three entries call for two reviews.

```js
function reviewGroups(report) {
  if (report.rank_by !== "separate" || report.limit?.with_ties !== 1 ||
      JSON.stringify(report.group_by) !== '["team","tool"]') {
    throw new Error("unexpected ranking");
  }
  const reviews = new Map();
  for (const reason of ["count", "sum"]) {
    for (const {key} of report.top[reason]) {
      if (!Array.isArray(key) || key.length !== 2 ||
          !key.every(x => typeof x === "string")) throw new Error("invalid pair");
      const id = JSON.stringify(key);
      const review = reviews.get(id) ?? {key, reasons: []};
      review.reasons.push(reason);
      reviews.set(id, review);
    }
  }
  return [...reviews.values()];
}
```

Pass the full summary to `reviewGroups`. It combines repeated keys within one report. On a retry, the host still needs to deduplicate external actions using the request ID and grouping key together.

### Reading integers forwarded by a host

If JavaScript must parse and forward each row, have the sender project the fields with `--quote-wide-ints`. Preserve numbers and strings as they arrive. Declare the input format in the first instruction of the receiving script.

```sh
printf '%s\n' '{"tool":"build","units":9007199254740993}' \
  '{"tool":"build","units":-9007199254740992}' |
  ./target/release/mica --quote-wide-ints run -e 'jsonl.select(.tool: text, .units: int)' |
  ./target/release/mica run -e 'jsonl.read("quote_wide")
jsonl.sum_by(.tool, .units, 1)
jsonl.at_least(.sum, 1)'
```

The pipe shows the two endpoints. Both amounts travel as strings. Even with `JSON.stringify(JSON.parse(line))` between the commands, the receiving program gets `{"key":"build","sum":1}`. If the host can pass the original JSONL bytes through unchanged, read them directly.

**Will the host see a tool that exceeds quota by one unit in 21st place?** In the [handoff test](tests/acceptance.py), `build` uses 9,007,199,254,740,993 units and 20 tools use more. A JavaScript round trip with ordinary JSON numbers brings `build` back within quota. Both `groups` and the list length are then 20. Preserving the integers gives 21 qualifying groups. To deliver every one of them, use [`all`](#return-every-qualifying-group) in the receiving script too.

```text
jsonl.read("quote_wide")
jsonl.sum_by(.tool, .units, all)
jsonl.at_least(.sum, 9007199254740993)
```

* Start a named script with `rows = jsonl.read(run, "quote_wide")`. The format is fixed in the source. Parameters cannot change it. Keep `.units: int` in `--fields`. The output flag alone leaves input unchanged.
* For every integer column the script uses, send a JSON integer when its magnitude is below 2⁵³ and a decimal string otherwise. The string allows digits and an optional leading minus sign. Leading zeros, plus signs and spaces are invalid. All values must fit signed 64-bit integers. Text stays text. Each forwarded row must still fit 16 KiB including the newline.
* `check`, `mica_check` and full reports include `"input_integers":"quote_wide"`. When absent, integer fields require JSON numbers. Rust hosts can inspect `Program::input_integers()` and `MatchConditions::input_integers`. Use a fresh job ID when changing the input format.

**Can a pass one nanosecond before release count?** Suppose the release window starts at `1700000000000000000` nanoseconds. The host requires at least one passing `publish` check and no failed `publish` checks in the window. The receiver can require a pass and count failures.

```text
jsonl.read("quote_wide")
jsonl.require_row(.signature == "publish", .status == "passed", .time_ns >= $since)
jsonl.at_least(.time_ns, $since)
jsonl.equals(.status, "failed")
jsonl.count_value(.signature, "publish")
```

Use `--quote-wide-ints` when sending `.signature: text, .status: text, .time_ns: int`. JavaScript rounds the ordinary number `1699999999999999999` up to the start of the window, letting an earlier pass qualify. With the original value preserved, an earlier pass alone gives an error. A pass exactly at the boundary with no failures gives a successful report with zero matches. Check the exit status before using the result.

Plan approval has the same risk. Pass `--arg since=1700000000000000000` as decimal text. Use `mica check --quote-wide-ints` and verify both lower bounds, in `require_rows` and in the row filter. Compare the original strings or use `BigInt` in JavaScript. Converting to `Number` makes plans using these two timestamps look identical.

### Bundled SQLite

Build from the repository root to pick up the [Cargo settings](.cargo/config.toml). The job store uses ordinary tables, JSON functions and millisecond timestamps. The bundled build skips full-text search (FTS3, FTS4 and FTS5) and spatial indexes (R*Tree). Existing Mica jobs and receipts use the same storage format.

An explicit `LIBSQLITE3_FLAGS` in the build environment replaces these settings. For a comparison build with the dependency's original modules, run `LIBSQLITE3_FLAGS='' cargo build --locked --release --bin mica`. A host using Mica as a dependency controls its own Cargo settings.

### Use system SQLite

If you manage the build and deployment hosts, you can skip compiling SQLite and link the installed library. The CLI, MCP tools and job format stay the same. Install the SQLite development files for the build and provide a compatible library wherever you run the binary.

```sh
cargo build --locked --release --bin mica --no-default-features --features cli-base
MICA_SYSTEM_SQLITE=1 sh scripts/verify.sh source
```

The second command runs the daily checks with the same feature selection. The default `cli` feature still bundles SQLite, including when another dependency enables it. Both builds write `target/release/mica`. Keep the default build for distribution if the target library is unknown.

An older engine can return SQL `NULL` for `unixepoch('subsec')`. That can leave an expired job waiting. The system build checks millisecond timestamps, `json_type` and `json_each` when opening a store, including read-only access. It stops before migration or reading jobs if a check fails. Use the default build in that case. Plain stdin reports open no database.

### Run inside a Rust process

A long-running Rust application can [compile a script once](src/lib.rs) and reuse it. Name the dependency `mica` in the host's Cargo.toml and point it at your checkout.

```toml
[dependencies]
mica = { package = "mica-runtime", path = "../mica", default-features = false }
```

The package name remains `mica-runtime`. Existing projects can keep their dependency and `use mica_runtime::Program;`.

The synchronous library works without the default `cli` feature. Disabling it lets a host build Mica without bringing in `clap` or bundled SQLite. If another dependency enables `cli` or `cli-base` for the same package, Cargo can still include those dependencies. The usual `cargo build --release --locked --bin mica` keeps the CLI, MCP and saved jobs. To build just the library here, run `cargo build --locked --release -p mica-runtime --lib --no-default-features`.

```rust
use mica::Program;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let program = Program::compile(
        "jsonl.at_least(.bytes, 1024)\njsonl.select(.path: text, .bytes: int)"
    )?;
    let input = br#"{"bytes":4096,"path":"app.js","extension":"js"}"#;
    let rows = program.run(&input[..])?;
    assert_eq!(rows, b"{\"path\":\"app.js\",\"bytes\":4096}\n");
    Ok(())
}
```

Each call has its own input reader, counters and output. A failed call returns an error and leaves the program reusable. A report includes its trailing newline. A selection returns JSONL. By default it emits zero bytes for no matches. Supply finite input and bound concurrency in the host. The library keeps the scanner limits and uses no CLI home, shared scan slots or job database. Scripts with `await` need a stored job. The current interface is for Rust. It has no Python binding.

**How much time goes into the work itself?** Start with JSONL bytes in memory. Stop when the encoded rows are ready. The [Rust host](examples/embedded.rs) and [Python host](examples/embedded.py) each time calls inside their own process. Median microseconds over four rounds on macOS arm64, with Python 3.14.4 and a release build.

| Rows | Compile + run | Reuse Mica | Python | Direct Rust |
| --- | ---: | ---: | ---: | ---: |
| Files · 6 | 4.94 | 4.73 | 19.75 | 1.98 |
| Files · 1,536 | 769.48 | 732.19 | 4,104.33 | 366.96 |
| Events · 8 | 6.23 | 6.42 | 20.52 | 2.40 |
| Events · 2,048 | 1,025.19 | 1,025.65 | 5,064.90 | 450.37 |

The [raw times](evidence/embedded.json) include a 120 µs first compile and run on six files. Reusing a program did not consistently win over compiling on each call. For a fixed task a typed Rust loop was quickest. Embedding lets the host change the script without rebuilding that loop. Mica also validates the stream and computes its digest. The direct functions implement only the fixture task. All methods produced the same bytes as the CLI and the expected rows on these valid inputs.

```sh
cargo build --release --locked --bin mica
cargo build --release --locked --example embedded
python3 examples/embedded.py
```

These intervals exclude process startup, file I/O, calls across languages, the caller's checks and writing the script. The larger inputs repeat the originals 256 times. For a different measurement that starts a new command and includes the receiver, see [ordered delivery](#when-the-next-step-needs-individual-rows).

### Should an agent write a new rule?

If a function already takes the size limit, pass it a number. If the host accepts scripts, it can change the whole rule without a rebuild. For example, count JavaScript files of at least 8 KiB. Clear the build when none qualify, request review for one and suggest a split for two or more.

```rust
let rule = Program::compile(
    "jsonl.at_least(.bytes, 8192)\njsonl.count_value(.extension, \"js\")"
)?;
let decision = match rule.matched(&input[..])? {
    0 => "clear",
    1 => "review",
    _ => "split",
};
```

The [Rust host](examples/decision.rs) clears the [original build](examples/files.jsonl), reuses the rule on a [larger app.js](examples/files-grown.jsonl) and requests review. Lower the limit to 2 KiB on that same build and vendor.js qualifies too. The host suggests a split. It installs a new rule only after a successful run. A bad field returns an error and leaves the last rule available.

**Can you replace a rule if both versions return zero?** On the first build, changing `.extension` to `.path` also gives zero. Both fields are text. On the second build the changed rule still gives zero, so the host would clear a file that needs review. The host checks the [whole plan](#check-a-rewrite-against-a-trusted-script) before installing a replacement. For a policy on matching rows alone, inspect `matched` conditions separately.

```rust
use std::collections::BTreeMap;
let approved = mica::MatchConditions {
    input_integers: mica::JsonIntegers::Numbers,
    input_counted: false,
    require_selection: None,
    inventory_sha256: None,
    require_unique: BTreeMap::new(),
    require_rows: &[],
    require_ranges: &[],
    equals_int: BTreeMap::new(),
    equals: BTreeMap::from([("extension", "js")]),
    at_least: BTreeMap::from([("bytes", 8192)]),
    above: BTreeMap::new(),
    compare_int: &[],
};
if rule.match_conditions() != Some(approved) {
    return Err("unexpected match conditions".into());
}
```

The host supplies the approved conditions independently. Comparing all conditions in full catches extra constraints as well as omissions. `Program::match_conditions` inspects a compiled JSONL report without reading input. Field names omit the dot. The `equals` map includes the key specified by `count_value` or `sum_value`, with JSON strings decoded. The `equals_int` map holds exact integers. The `at_least` and `above` maps hold inclusive and strict lower bounds respectively. The `compare_int` slice lists row filters comparing two columns. The `require_unique` map holds the types of the [identity fields](#reject-duplicate-identities). `inventory_sha256` holds the optional [inventory digest](#check-an-approved-inventory). The `require_rows` slice holds [row requirements](#require-a-matching-input-row) in declaration order. A ranking without these constraints yields empty maps and empty slices for `compare_int`, `require_rows` and [`require_ranges`](#check-integer-ranges-before-delivery). Selections and CI programs return `None`. Before submitting, hosts can also inspect `require_unique`, `inventory_sha256`, `require_rows`, `require_ranges`, `equals`, `equals_int`, `at_least`, `above`, `compare_int` and the grouping field for any `only_key` in the plan from [`mica check` or `mica_check`](#check-fields-before-submission).

These conditions describe which rows count on a successful run. They cannot verify the intended grouping, sum or ranking. `Program::matched` gives the host the count before ranking. Mica still validates and encodes the complete report. A top-one report may match many rows. For `jsonl.select` use `run` to get the rows.

The following measurements predate the host's condition checks.

| Starting input | Rust function | Python function | Mica + decode report | Mica matched |
| --- | ---: | ---: | ---: | ---: |
| JSONL bytes | 3.63 | 31.71 | 17.25 | 19.65 |
| Parsed records | 0.13 | 2.81 | 18.67 | 16.50 |

Median **µs for all three decisions** over four rounds on macOS arm64. Each process starts with six rows in memory and ends with the host's decisions. The functions take a number. Mica compiles twice and reuses once. On parsed records the host converts the two needed fields back to 194 bytes of JSONL on every call. The original files are 303 bytes each. The smallest Rust times approach clock resolution. The [samples](evidence/decision.json) show no consistent speedup from the count interface. No startup, agent writing time or external actions are included. [Python](examples/decision.py) runs in its own process.

```sh
cargo build --release --locked --bin mica
cargo build --release --locked --example decision
python3 examples/decision.py
```

### How can five matching calls lead to a different review list?

Keep calls with positive units, total those units by tool and review the top three. Five calls in the [log](examples/usage.jsonl) qualify across four tools. Summing `.units` picks `build`, `lint` and `test`. Summing `.duration_ms` instead passes the same filter and type checks, but `format, lint` takes the place of `test` on the list.

The [review host](examples/field_check.rs) compiles its own ranking rule once. For a fixed ranking, run it directly. For a rewrite, compare the compiled proposal with that rule before opening the log. Run the proposal that passed. Propagate compilation and comparison errors. The next log still has to pass its own input checks.

```rust
use mica::Program;

const TOOLS: &str = "jsonl.at_least(.units, 1)\njsonl.sum_by(.tool, .units, 3)";
let approved = Program::compile(TOOLS)?;
let check_rewrite = |program: Program| -> anyhow::Result<Program> {
    program.require_same_plan(&approved)?;
    Ok(program)
};
let ranking = check_rewrite(Program::compile(source)?)?;
```

For policies that allow several plans, compare against each permitted plan or inspect the individual fields with `Program::report_spec()`.

Rust's `ReportSpec.group_by` and `group_types` list field names and types in script order, even for one field. Check both lists. Reordering [grouping fields](#group-by-multiple-fields) changes both the delivered key and the tie order.

`Metric::Count` counts rows. The compiled `limit` is `GroupLimit::Top(k)` for a numeric limit and `Top(1)` for a named key. `GroupLimit::WithTies(k)` [keeps ties at the cutoff](#keep-ties-at-the-cutoff). `GroupLimit::RejectSplitTies(k)` [stops if a tie crosses it](#stop-if-a-tie-crosses-the-cutoff). `GroupLimit::All` requires [every qualifying group](#return-every-qualifying-group). Selections and CI scripts return `None`. On the [original inventory](examples/files.jsonl), ranking extensions by total bytes produces byte-for-byte identical reports for limits of three and four. Only when a fourth extension qualifies does the second rule hand off an extra item.

Before submitting through the CLI or MCP, use `mica check` or `mica_check` on the same script and verify its row filters, grouping key, value field `value` or [`indicator` test](#rank-by-share), group minima, `limit` and `wait`. For counts or sums check `count_by` or `sum_by` and `min_total`. For peaks check `max_by`, `min_peak` and `max_peak`. For both measures check `group_by`, `rank_by` and the optional `count_if`, `min_count`, `min_sum`, `min_mean`, `min_growth_rate` and `require_sum`. Rust's `Metric::CountAndSum` holds the sum field, [ranking priorities](#rank-by-two-measures), count condition and group minima, with `min_total` set to `None`. Check the sum range in `ReportSpec.require_sum` and [group-specific thresholds](#compare-each-group-with-its-own-threshold) in `ReportSpec.per_group`. Use `report_spec()` to inspect `count_if` or the test in `Metric::Indicator`. The `match_conditions()` method covers input constraints and the rows contributing to `matched`.

With a numeric limit, check whether `groups` equals the length of each list in the full report. Check `top` or, for [separate rankings](#rank-count-and-sum-separately), both `top.count` and `top.sum`. The `--top-only` option omits the group count. If the task always filters and sums the same column for a top three, the [existing function](examples/sum_three.py) already does it.

### Does a shorter script mean less text overall?

**For the file question, Mica needs 65 bytes of code and 1,091 bytes for the full exchange.** The jq answer takes 131 bytes and the full exchange takes 835. We assume the writer knows jq and Python and needs a Mica syntax guide. Try the [shorter handout](examples/brief.py) without an answer key.

```sh
python3 examples/brief.py file-size
python3 examples/brief.py --follow-up tool-units
python3 examples/brief.py --tool jq file-size
python3 examples/brief.py --tool python file-size
```

The first command prints the instructions, result format and original inventory. The second assumes the instructions are still available and sends only the new question and tool log. Drop `--follow-up` for a fresh conversation. The new guide keeps all five calls in 330 bytes, down from 620. The [original exercises](examples/question.py) and [their hashes](evidence/answer-limits.json) stay unchanged.

Both questions ask for the three largest sums, breaking ties by ascending key. Each header includes the same output contract. Add 94 bytes for the file question and framing, 303 for the inventory and 76 for the compact verified array sent back by the host. The tool question adds 84, 490 and 73 bytes respectively.

| Method | Header | File answer | Tool answer | Files alone | Two fresh | Two shared |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Mica | 553 | 65 | 57 | 1,091 | 2,348 | 1,795 |
| jq | 231 | 131 | 118 | 835 | 1,831 | 1,600 |
| Python | 266 | 240 | 232 | 979 | 2,124 | 1,858 |
| Existing function | 349 | 27 | 19 | 849 | 1,864 | 1,515 |

The [breakdown](evidence/brief-cost.json) counts UTF-8 bytes. For an existing [Python function](examples/sum_three.py), the file answer can be just `["extension","bytes",1024]` and a newline. The host must already provide that function. Reusing instructions across the two questions puts Mica 63 bytes below writing two Python scripts and 195 above jq. Only newly transmitted text counts here. A model provider may process history again or price it differently.

**One error can change the comparison.** Type `.byte` instead of `.bytes` on line two. Mica rejects the row with empty stdout. The hand-written mistake takes 64 bytes. Following the scoring rule, the host sends just the category `invalid` and a newline, another 8 bytes. The table already includes the corrected 65 bytes. The first exchange grows from 1,091 to 1,163 bytes. The host keeps the 81-byte diagnostic locally. If the next answer succeeds immediately, the shared total becomes 1,867 bytes.

Run `python3 examples/brief_cost.py` with local jq to [reproduce the comparison](examples/brief_cost.py). All four fixed hand-written methods matched the [independent answers](examples/tasks.py) on six inventory inputs and four tool inputs, including ties and empty results. Only the original inputs count toward exchange sizes. The jq `-s` option loads each small fixture in memory. These cases use valid records with small integers. No model calls, first-try accuracy, generation tokens, elapsed time or cost measurements.

### Check your own answer

**Try a question before looking at the answer.** This [exercise](examples/question.py) prints the syntax needed for the 30 exercises, one question and its original JSONL. It needs only Python 3.10+ and loads neither the answer key nor a Mica binary.

```sh
python3 examples/question.py tool-units
```

Save your script as `answer.mica`. After building Mica, check it on the original and additional inputs. Replace `tool-units` in both commands with any [question ID](examples/tasks.json).

```sh
python3 examples/check_answer.py --vary tool-units < answer.mica
```

You can also run the [offline checker](examples/check_answer.py) on the first reference script with the default samples.

```sh
python3 examples/check_answer.py file-size < examples/size.mica
```

By default the checker compares `top` with an independent [Python answer](examples/tasks.py) on two or three small inputs. Exit **0** means the ranked entries and values matched. Exit **1** means a mismatch. Look for `first_top_difference` and append `added_rows` to the named input to reproduce it. Exit **2** means invalid input, including a script that emits rows with `jsonl.select` when the question asks for a report. Exit **3** means the checker failed. Stop scoring that run. The JSON reports differences in statistics such as `matched` separately. Neither variable names nor query metadata decide the result.

The exercises expect a single ranked list. `check --pin` identifies answers that return two rankings (`separate` or `changes`) before reading any samples. These exit with **2**. A `merged` list still goes through the ordinary comparison.

For each compatible answer, one `run --inputs` handles all its samples. The checker verifies the program digest, the ordered input array, each sample and the returned IDs and scan count. A missing field in the last sample still invalidates the whole answer. A digest mismatch stops grading. To compare with one invocation per sample in Python, pass `fixed=False` to `check`.

**Read the statistics even on exit 0.** In `file-all`, dropping the small SVG changes `matched` and `groups`. The two most common extensions still have the same counts.

### When the wrong name passes

How often was `cart` skipped? In the [original log](examples/cart-passed.jsonl) it passed or failed every time. All three default inputs return an empty list for both `cart` and the typo `card`. Try this script with the optional **`--vary`** check. It exits with code 1.

```sh
python3 examples/check_answer.py --vary test-missing <<'MICA'
rows = jsonl.read(run)
selected = jsonl.equals(rows, .status, "skipped")
out = jsonl.count_value(selected, .signature, "card")
return report(run, out)
MICA
```

The checker appends one skipped `cart` row from [six.jsonl](examples/six.jsonl) to the original input. It expects `[{"key":"cart","count":1}]` and gets `[]`. Replace `card` with `cart` to pass.

**11 of 30 questions** had the same expected list on every default input. Only for those questions, `--vary` tries existing rows from the same family in question order and keeps the first one that changes the Python answer. The submitted script has no say in the choice. Each question now has at least two distinct expected lists. A script can still pass by accident. In `file-exact`, even the added `vendor.js` row has the js extension, so dropping the extension check still works.

### Can a top-four script pass a top-three question?

Yes. In the original file inventory, only three extensions reach 1,024 bytes. Changing 3 to 4 still passes the historical `--vary` check. With `--verify`, one extra 8,193-byte file named `demo.wasm` exposes the fourth entry. The following example exits with code 1.

```sh
python3 examples/check_answer.py --verify file-size <<'MICA'
jsonl.at_least(.bytes, 1024)
jsonl.sum_by(.extension, .bytes, 4)
MICA
```

Change 4 back to 3 to pass. Equivalent scripts earn the same result. Only keys, values and their order decide the grade. The original 30 questions and 91 inputs under `--vary` stay fixed. The seven extra cases bring `--verify` to 98 inputs. Each question still earns one score.

We raised the limit by one on each of the 20 questions that request a ranking. The original input distinguished 9 changes, extensions caught 2 more, and the new inputs caught 7. For `test-time` and `test-count`, top three and top four are equivalent given the three allowed statuses. Other JSONL datasets can have more statuses.

```sh
python3 examples/answer_limits.py
python3 examples/jq_tasks.py --verify
python3 examples/attempts.py
```

The first command [checks the limits](examples/answer_limits.py) and records [handout and input hashes, added rows and differences](evidence/answer-limits.json). The second needs local jq. Fixed queries using jq 1.7.1 and the Mica reference scripts matched the Python answers on all 98 inputs. The third command demonstrates [accounting with synthetic records](examples/attempts.py). It makes zero model calls.

Run `python3 tests/readme.py Walkthrough.test_graded_attempts` to follow a submission through scoring. This rehearsal uses the 30 fixed scripts and three deliberate first attempts (a missing answer, selected rows and a wrong ranking). Only `no_answer`, `invalid`, `wrong` or `pass` goes into the history. Keep the detailed diff for the evaluator. A correction preserves the first attempt. Unknown costs stay `null`. These are bookkeeping checks and provide no estimate of model accuracy.

For this rehearsal only, [fixed_grades](examples/check_answer.py) checks the nonempty scripts of each round with `check --scripts --pin`. It rejects incompatible plans before scanning, then runs the remaining fixtures with `run --scripts`. Each entry carries its program and input digests. The array digest covers the exact IDs and order. A failed batch stops the rehearsal before scoring. Only the failed exercises enter the next round. Set `MICA_TEST_SERIAL=1` to use the individual checker for each attempt.

**How to read a score.** Only the original input appears in the handout. The other fixtures are public checks. An independent holdout needs separately written questions excluded from development and reported separately. Practice results cannot establish performance on unseen work.

- Start a fresh session per question. Fix model version, sampling, system instructions, tool access, question and original input. Record any language-specific guidance and examples as part of the input cost.
- The first script must pass every input for that question. No answer, invalid scripts and wrong results all count as first-attempt failures. Allow at most one correction, sharing only the first error category. Keep the initial score. Suspend scoring on a checker failure.
- Measure from receiving the question through checking the answer. Sum input and output tokens, elapsed time and cost across both attempts. Failed attempts are already in the total. Divide all costs by the final number of correct answers. Missing telemetry or a zero denominator leaves the corresponding metric `null`.

### Compare the same 30 questions with jq

Try the [opening size question](examples/size.mica) in jq. Both scripts put `map` first at 8,192 bytes.

```sh
jq -nc 'reduce (inputs | select(.bytes >= 1024)) as $r ({}; .[$r.extension] += $r.bytes)
| to_entries
| sort_by(-.value, .key)[:3]
| map({key, sum: .value})' < examples/files.jsonl
```

The [fixed jq programs](examples/jq_tasks.py) and Mica reference scripts matched the [Python answers](examples/tasks.py) on **91 task and input pairs**. The original 80 remain unchanged. The [recorded results](evidence/jq-tasks.json) include the 11 extra rows, each standalone jq query and every ordered list. With jq 1.7.1 on PATH, run `python3 examples/jq_tasks.py` to reproduce the jq results. The daily Mica checks need no jq.

The comparison covers the keys, order and values in `top` on small, valid inputs. It includes negative totals, ties, a name containing a comma and a group whose sum is zero. The 22 ranked jq queries specify both sort directions. Mica supplies that ordering. The eight named counts need no sorting in either language. These examples do not measure validation on other inputs, model accuracy or token cost.

### Find a field typo before reading data

Run `mica check SCRIPT` to check the program without an input file. Suppose line 3 of the [size script](examples/size.mica) reads `sizes = jsonl.sum_by(large, .extension, bytes, 3)`. The CLI exits with code 1 and writes this object to stderr.

```json
{"error":"line 3, argument 3 (value to sum) needs a leading dot"}
```

Change `bytes` to `.bytes`. The stream counts as argument 1 and the group key as argument 2. Blank lines and comments count toward the line number. The same message appears in the [MCP tool error](tests/acceptance.py) before the job is created. A nested selector such as `.data.bytes` needs a top-level field instead.

### Why can a checked script still be missing a field?

`check` can spot a missing dot. Without a field declaration, a misspelling like `.byte` can pass the CLI check. Drop the last letter of the sum field in the [size query](examples/size-short.mica).

```sh
size='jsonl.at_least(.bytes, 1024)
jsonl.sum_by(.extension, .byte, 3)'
./target/release/mica check -e "$size"
./target/release/mica --home "$FILES_HOME" run -e "$size" < examples/files.jsonl
```

The last command exits with code 1 and empty stdout. The error on stderr names the input row and the selector requested by the script.

```json
{"error":"invalid record at row 1: missing sum field .byte at line 1 column 47"}
```

Check the [inventory](examples/files.jsonl) and change `.byte` to `.bytes` on the second line. Here `row 1` identifies the input row and `column 47` marks the end of that JSON object. Even rows that fail a filter need all selected fields. Both script forms share the [reader](src/stream/records.rs).

Run `python3 tests/readme.py Walkthrough.test_missing_fields` to [check](tests/readme.py) all 67 selector positions in the 30 short queries. Appending `_x` to one position at a time produced 67 errors naming the missing selector and its role. Whether an agent can use that information to correct the script remains unmeasured.

### Check fields before submission

When the host knows the input fields and types, it can check a script before providing data. If you change `.bytes` to `.byte` on the second line, this command identifies the error at line 2, argument 2.

```sh
./target/release/mica check --fields '.extension: text, .bytes: int' examples/size-short.mica
```

Declare the JSONL fields the script may use in `jsonl.select` column syntax, up to 4,096 UTF-8 bytes. Declare each field once. The input can have other columns. Omit the declaration to check the script alone. CI scripts use a fixed schema and reject field declarations.

An MCP host can pass these arguments to `mica_check` without supplying an input name or job ID.

```json
{"script":"jsonl.at_least(.bytes, 1024)\njsonl.sum_by(.extension, .bytes, 3)","fields":".extension: text, .bytes: int"}
```

The tool returns a report plan. Define the expected plan independently and compare the decoded objects. This plan sums bytes by extension, keeps the top three and runs without waiting for a reply.

```json
{"at_least":{"field":"bytes","value":1024},"limit":3,"sum_by":"extension","value":"bytes","wait":false}
```

Declare only the columns the rule may use. If you also allow `.path: text`, grouping by `.path` passes the type check. Both scripts match four rows in the [sample inventory](examples/files.jsonl), but grouping by path splits 6,144 bytes of `js` into 4,096 and 2,048. A host reviewing groups of at least 5 KiB would miss that group. Stop before submission if `sum_by` changes to `path`. Checking grants no permission and submits no job. For individual rows use the [local commands or Rust API](#when-the-next-step-needs-individual-rows).

By default, after checking a single report, send the same source with the next `mica_submit` or `mica_batch` in that session to reuse compilation. Supply the complete arguments each time. Checking does not lock their values, so submit the exact source and arguments the host approved. Changed source is compiled again. Each new check validates the declarations again. The session discards any unused template when it closes. Checking adds a round trip, so fixed rules can go straight to submission. Every submission still reads and validates its own input.

In Rust, `Program::compile_for(source, lookup)` checks each JSONL selector before input is opened. The lookup maps a name without the dot to `Some(FieldType::Int)`, `Some(FieldType::Text)` or `None`. A [FieldError](src/plan.rs) identifies the line, argument, name and types. The lookup runs only during compilation. Use `Program::compile` for unknown input layouts or CI scripts.

For example, the [review rule](examples/paid-check.mica) uses `.stage` as text on line 1. If line 3 reads `jsonl.at_least(.stage, 1)`, the host still gets a `FieldError` at line 3, argument 1, even though the script already used that field. Without a declaration, the compiler identifies `.stage` as the field used as both text and an integer.

Run `cargo run --locked --example field_check` to see how a [billing host](examples/field_check.rs) handles rewrites. The host compiles two approved plans once. One uses `count_value` and the other filters by tool before `count_by`. The host opens the log and runs the proposed program only if `program.same_plan(rule)` succeeds for one of these plans. A missing field stops the decision.

Only a rejected proposal needs a repair hint. The 50 ms sample catches a cutoff of 51. Both samples pass at 40 or when counting any tool, so the host also inspects the conditions. On the [original log](examples/usage.jsonl), those edits match one and two calls respectively. The approved rule matches zero. No hint can authorize opening the log.

### Check a rewrite against a trusted script

A build rule asks for review when a JavaScript file reaches 8 KiB. Append `jsonl.require_range(.groups,0,0)` and the [original build](examples/files.jsonl) still has zero matches. On the [next build](examples/files-grown.jsonl) the extra requirement stops the very review the host needs. A similar cap on `top(.count)` passes the zero and one-call checks in the [paid-call example](examples/field_check.rs) and fails on two calls.

If the host already has a working rule, it can run it directly. To check a rewrite, have the host supply the approved Mica source independently. Here the [long form](examples/size.mica) fixes the minimum, group, value column and cutoff. Only the candidate receives `min`.

```sh
./target/release/mica check --pin --same-plan "$(cat examples/size.mica)" \
  --fields '.extension:text,.path:text,.bytes:int' --arg min=1024 -e '
jsonl.at_least(.bytes, $min:int)
jsonl.sum_by(.extension, .bytes, 3)'
```

Changing `.extension` to `.path` passes the field check. The plan check reports `sum_by`. Changing 1024 to 1025 reports `at_least`. No pin or predicted requests are returned on failure.

This comparison runs before JSON encoding. A JavaScript host reading the default numeric plans can mistake a minimum of 9007199254740993 for 9007199254740992 and approve the wrong rule. Use [`quote_wide`](#passing-large-integers-between-languages) when inspecting such values in JavaScript.

* The compiler compares bound operations, including exact integers, key order, filters, limits, declared encodings and waits. Names of local variables, comments and equivalent short forms can differ. Different plans can agree on all your examples. Even equivalent ways to compute a result may compile to different plans.
* `--same-plan` takes source text up to 4,096 bytes. Both scripts use the same field declaration. For `check --scripts` and MCP `mica_check` use the string `same_plan`. Each `check --scripts` entry covers one stage.
* Use [`--pin`](#run-the-exact-program-the-host-checked) and check the effective `output_integers`. The digest still binds the candidate source and its arguments. Verify input identity separately. Rust's `Program::require_same_plan` also compares the two output pins, including whether a format was pinned.

In Rust, use `require_same_plan` to learn where a rewrite differs. Use `candidate.same_plan(&approved)` for the same decision when trying several approved plans or supplying your own hints. Compare again after rebinding a parameter. A new input can reuse a checked program, but needs its own input check. A different effective output format needs a new pin. When resuming, [verify the report used for the reply](#check-the-report-behind-a-reply). A matching list of accounts alone cannot tell you which amount belongs to each account.

#### Bind trusted values independently

Moving one unit of budget from `lint` to `build` can change which tool needs review while leaving the total budget and the size of the overrun unchanged. Keep the [approved budget receipt](#bind-a-saved-reference-by-receipt) in the host. This example uses that receipt for a matching proposal.

```sh
proposal_request=$request
"$MICA" --home "$REF_HOME" check --pin \
  --same-plan 'jsonl.group_by(.tool,.units,excess(.sum),1)
jsonl.above(.sum,per_group($budget))' \
  --same-arg "budget@report=caps:$request" \
  --arg "budget@report=caps:$proposal_request" --arg k=1 -e '
jsonl.group_by(.tool,.units,excess(.sum),$k)
jsonl.above(.sum,per_group($budget))'
```

* Repeat `--same-arg` for the host's values. It uses a proposed value only with an explicit digest check. Derive the trusted values independently of the proposal. Each list has a separate 4,096-byte limit and accepts `name=value` or `name@sha256=value`. MCP `mica_check` takes a string array `same_args` alongside `same_plan`.
* For `@report` both sides must agree on the parameter name, job ID and request ID before any report lookup. Even a byte-identical report from another job fails. Each matching parameter reads one saved summary (up to 8 KiB) for both sides within this check. The full bound plans must still match.
* Recheck when values change. A pin still identifies the candidate. For local execution, Rust hosts can keep two `Template` values and call `candidate.bind_checked_with_reports(values, &approved, approved_values, load)`. The loader must return the saved summary for the exact receipt.
* For a synchronous report that will cross a host boundary, compile both rules as [`ReportTemplate`](src/request.rs). Call `candidate.bind_checked_with_reports(values, &approved, approved_values, output, load)` to get `(program, requests, program_sha256)` from the same check. You can pass `&candidate` as the trusted template when the source is already approved. Keep the trusted values independent. This avoids binding the budget a second time to [predict request IDs](#record-request-ids-before-submission). The host still checks the integer format and supplies the approved input digest.

#### Check an inline value against a trusted digest

A host can keep the [approved budget digest](#verify-argument-bytes-before-binding) before forwarding the report. When checking a rewrite later, pass the [original `budget`](#match-a-prior-report-by-full-key) once. The host supplies the trusted script and digest separately.

```sh
approved=7c9fac2f5028f8ca0215d7c2f45856b9cfba913ecd9b76064b1816a98b3d49a9
./target/release/mica check --pin \
  --same-plan 'jsonl.sum_by(.tool,.units,1)
jsonl.above(.sum,per_group($budget))' \
  --same-arg "budget@digest=$approved" \
  --arg "budget=$budget" --arg k=1 -e '
jsonl.sum_by(.tool,.units,$k)
jsonl.above(.sum,per_group($budget))'
```

Changing `k` to 2 fails the plan check. Moving a unit between tools fails the byte check even when the overall budget stays the same.

* `name@digest=HEX` in `--same-arg` checks the same named inline candidate value before binding it to the trusted script. Use 64 hexadecimal SHA-256 digits for the UTF-8 bytes after the first `=`, including any final newline. The example uses shell command substitution, which strips the final newline. Keep the digest from before the transfer. Computing it from the received copy cannot detect changes in transit.
* Use `same_args` in `check --scripts` or MCP, and `approved_values` in Rust. For a handoff, `--from-same-arg` or `from_same_args` checks only the upstream arguments. Missing values, saved receipts and `@digest` in ordinary arguments are rejected. Each argument list and its resolved `name=value` pairs must separately fit in 4,096 bytes. For short trusted values, `name=value` is smaller.
* The host still approves the script, input and output mode. An equivalent full binding gives the same program digest and request IDs.

### Approve both stages of a handoff

In the [usage log](examples/usage.jsonl), the largest net charge is 9 units for `lint`. The longest total duration is 200 ms for `build`. A producer can sum either integer column and send a valid report to the same consumer. Checking only the consumer's digest cannot tell you which tool to review.

For a rewrite, supply two trusted scripts independently of the proposal. Here the host approves releasing calls of at least 50 ms and ranking tools by total duration on calls of at least 80 ms.

```sh
./target/release/mica check --pin --from-select examples/slow-tools.mica \
  --from-same-plan 'jsonl.at_least(.duration_ms,50)
jsonl.select(.tool:text,.duration_ms:int)' \
  --same-plan 'jsonl.at_least(.duration_ms,80)
jsonl.sum_by(.tool,.duration_ms,1)' \
  --preserve-matches --arg min=80 -e '
jsonl.at_least(.duration_ms,$min)
jsonl.sum_by(.tool,.duration_ms,1)'
```

* `--from-same-plan` checks the producer. `--same-plan` checks the consumer against that producer's output. Changing `min` to 81 still preserves all matches for the new threshold but fails the consumer comparison. Changing the producer's floor to 40 would release extra rows and fails the producer comparison.
* With [`--from-select`](#check-two-scripts-that-exchange-rows) or [`--from-partials`](#check-a-partial-report-handoff), provide both references or omit both. Each script can use up to 4,096 bytes. Use `--from-same-arg` for the trusted producer and `--from-arg` for the proposed producer. If both trusted scripts use `$min`, approve their thresholds separately with `--from-same-arg min=50` and `--same-arg min=80`. Only the consumer can use `@report`. MCP `mica_check` takes `from_same_plan` and `same_plan` plus optional `from_same_args` and `same_args` at the top level. A failed check clears the previous session pin.
* Keep both candidate digests and verify output modes, inputs and request IDs separately. For identical source within a stage the checker compiles once. It verifies both argument lists independently. Only identical resolved values on that template can share one binding within this check. Saved reports must share the same checked snapshot. A different reference adds compilation work. If the host already owns both scripts, run them directly. [Rust hosts](examples/field_check.rs) can keep both approved programs and call `require_same_plan` for each stage.

### Run the exact program the host checked

The [inventory rule](examples/size-short.mica) groups four files by extension. Change `.extension` to `.path` after approval and the same four files still match, but the host loses the 6,144-byte `js` group. Checking the input bytes alone would miss this edit. The following host uses jq to compare the complete plan with its own rule before saving the program digest.

```sh
exe=./target/release/mica
rule=examples/size-short.mica
approved=$("$exe" check --pin "$rule" | jq -er '
  select(.output_integers == "numbers" and .plan == {
    at_least:{field:"bytes",value:1024},
    sum_by:"extension",value:"bytes",limit:3,wait:false
  }) | .program_sha256') &&
"$exe" run "$rule" --program-sha256 "$approved" < examples/files.jsonl
```

* **CLI.** Pass the approved `program_sha256` to `run`, `submit` or `batch` with the original script, arguments and integer output setting. Mica checks them before opening the input. A mismatch gives an error with no report or new job. The digest covers the exact source (including line endings), argument names and original values, bound plan and integer output mode. Argument order can change. Use the digest returned by the checker. A different build may require a new check.
* **MCP.** Add `"pin":true` to `mica_check`. Verify `plan` and `output_integers`. For a single report, pass its `program_sha256` to `mica_submit` or `mica_batch` and omit both `script` and `args`. Repeated calls in this session use that same compiled program and bound values. Each call still takes its own jobs and reads their inputs. A new check, even a failed one, clears the previous entry. After reconnecting, check again and compare with the approved digest. An unknown digest fails. Omitting it uses ordinary submission rules, including the default script when no source is given.
* **Two scripts.** With `--from-select` and `--pin` the result has `from_select` and `consumer`, each with its own plan, output mode and digest. Use the corresponding digest at each CLI step. For the sender, match `--quote-wide-ints` to `--from-quote-wide-ints`. A selection or `--from-select` check leaves no reusable MCP report. A pinned [partial report check](#check-a-partial-report-handoff) retains the consumer by default. With `from_partials.requests` the session retains the producer. Add [`merge`](#approve-the-final-merge-with-its-sources) to retain both.
* **Rust.** `Program::compile_with_digest(source, &args, output)` returns a program and its digest. Programs from this method and `ReportTemplate::bind` retain the integer format covered by the digest. `run(input)` uses it directly. `counts` and `matched` use it to check the report size. An explicit request that would change the encoding fails before any input is read or any listed file is opened. Handoff checks also enforce the producer’s pinned format.

For example, two file sizes can each be safe JavaScript integers and still add up to one byte over `2^53`. After approval with `QuoteWide`, a plain `run` delivers `"9007199254740993"`. Before approval, check `program.output_integers(output)` against the receiver’s needs. The `output_integers` fields on `report_spec()` and `selection_spec()` describe only the script declaration. To retain quotes when other processes read a saved report, [declare the format in the script](#keep-large-integers-exact-after-a-restart).

A [release cutoff](#reading-integers-forwarded-by-a-host) can also be rounded **when resubmitting arguments**. Even if the input is byte-for-byte intact, JavaScript can convert `1700000000000000001` to a `Number` and submit a cutoff one nanosecond too early. The original program digest catches that change before reading the input.

A digest identifies a program. The host still approves its behavior, the input, job ID and any deadline separately. [Check the input bytes](#check-the-input-approved-by-the-host) when needed. Existing jobs retain their request keys. For [wide integers](#passing-large-integers-between-languages), use `--quote-wide-ints` at check and execution and inspect bounds exactly. A digest cannot repair a rounded value the host already accepted.

In an MCP request, use each field name once per JSON object, including inside lists. For example, two values for `input` can point to different files. A repeated name, even with different JSON escapes, makes the whole request ambiguous. Mica returns error `-32600` with a null ID, skips the tool and clears the session’s checked program. Check again before using a pin.

### Record request IDs before submission

Change two charges from 6 and 4 to 7 and 3. After a refund of 2, `build` still has three entries and a net usage of 8. The reports are identical. If you lose the submission receipt and the file changes, submitting again checks the current file. Predict the request ID at approval time to check the original job later without another scan.

Save this example as `approved.json`. The digest covers every byte of the original [usage log](examples/usage.jsonl). In your own workflow record the digest when you approve the original.

```json
[{"id":"cost","input":"usage.jsonl","input_sha256":"64c1bdbcdb47b2273caa18003bea98160c18210eb6f390ad02dc49f9369d4f7f","ttl_seconds":600}]
```

```sh
./target/release/mica check --pin --requests approved.json \
  examples/repeat-review.mica --arg records=2 --arg floor=8
```

This check skips current input files and creates no jobs. An explicit `@report` loads the specified reference summary. After approving the plan, retain `program_sha256` and the `requests` array of `id` and `request` pairs in manifest order. A prediction alone cannot confirm submission.

* **Submit.** Pass both `--program-sha256` and `--request` to `submit` with the original script, arguments, file name and `--ttl-seconds 600`. The first checks the program and output mode before reading. The second checks the scanned bytes, name, job ID, source, arguments and timeout before creation or replay. Reader preferences for integer display leave the request ID unchanged. For `batch` supply `request` per job. `run --manifest` has no stored requests.
* **Recover.** Set `expected` to the approved request ID and run `mica show cost --request "$expected"`. This works after the file changes. A mismatch returns no summary. If the job is missing, check submission status. Match both fields on pending pages before dispatch. `resolve` and `cancel` still check the same request ID. Use the original home. Identical submissions in two homes have the same request ID.
* **Manifest.** Supply 1–100 distinct job IDs. Omit `ttl_seconds` for no timeout. Every file needs `input_sha256`. For one job over several files, use an [ordered array](#check-the-whole-file-list) as `input` and optionally supply its whole-list digest. Selections have no request IDs. Paired checks normally predict downstream IDs. For partial reports, you can also [choose the producer](#check-a-partial-report-handoff).
* **MCP and Rust.** Pass `pin: true` and a `requests` array to `mica_check`. Explicitly supply `request` on submission to enforce a prediction. Pass one `{id, request}` pair to `mica_show` or use the list with the [existing reader](examples/selection.py). In Rust, bind the report with [`RequestPlan::compile_with_digest`](src/request.rs) and use `for_input`, `for_parts` or `requests`.

### Check two scripts that exchange rows

The [first script](examples/slow-tools.mica) keeps calls lasting at least 50 ms and sends two columns. Verify that the next script can use those columns before the host opens a log.

```sh
./target/release/mica check --from-select examples/slow-tools.mica \
  --fields '.tool: text, .duration_ms: int' \
  -e 'jsonl.sum_by(.tool, .duration_ms, 1)'
```

The response contains the upstream `from_select` plan, its `output_integers` format and the downstream `plan`. The optional `--fields` describes the original input. A field used only for filtering stays private to the first script. Changing the sum column to `.units` above fails even if `.units` exists in the original log.

* For [quoted wide integers](#reading-integers-forwarded-by-a-host), you can declare [`"quote_wide"`](#keep-large-integers-exact-after-a-restart) in `jsonl.select`. When the host chooses the format, declare `--from-quote-wide-ints` here and run the sender with `--quote-wide-ints`. The receiver must use `jsonl.read("quote_wide")` if it reads integer columns. If either stage uses quoted wide output, the combined check quotes wide integers in **both** plans, with or without `--pin`. This includes `--from-quote-wide-ints` and MCP `from_select.quote_wide_ints`. Each program digest still uses its own effective output format.
* Moving a window start from `1700000000000000000` to `1700000000000000001` can drop a refund at the boundary. In JavaScript compare each bound with the host’s original value using [`micaInt`](#passing-large-integers-between-languages). `Number` makes these two plans look alike. A successful `--preserve-matches` check only establishes coverage for the proposed window. [Check the approved window](#bind-trusted-values-independently) separately.
* Bind upstream values with `--from-arg` and downstream values with `--arg`. The names are independent. The same check with `mica_check` can use these arguments.

```json
{"from_select":{"script":"jsonl.at_least(.duration_ms, $n)\njsonl.select(.tool: text, .duration_ms: int)","args":["n=50"],"quote_wide_ints":false},"script":"jsonl.sum_by(.tool, .duration_ms, $n)","args":["n=1"]}
```

Inspect both plans. A sender that filters out refunds before sending `.tool` and `.units` passes type checking but changes the net for `build` from 8 to 10. The [Rust host example](examples/field_check.rs) uses `Program::require_same_plan` to reject extra predicates and unapproved columns. Use `selection_spec()` to inspect individual fields. Use `Program::compile_after(source, &sender, format)` or `Template::compile_after` to check the consumer against a compiled sender.

Checking leaves execution to the host. A selection or a pair of plans creates no reusable submission template. MCP can inspect a selection. Only the CLI and Rust API run it. Check the sender's exit status and handle an empty selection before passing rows on. A downstream reader rejects zero bytes. To deliver zero rows, [send a final row count](#check-the-final-row-count). If no other component needs the intermediate rows, one report can usually do the work directly.

### Keep the rows the consumer needs

The host needs calls lasting at least 80 ms in the original log. An existing [selection](examples/slow-tools.mica) forwards only calls lasting at least 50 ms. Add `--preserve-matches` to check that every possible match survives the upstream filters before opening the log.

```sh
./target/release/mica check --from-select examples/slow-tools.mica --preserve-matches \
  -e 'jsonl.at_least(.duration_ms, $ms)
jsonl.group_by(.tool, .duration_ms, .mean, 1)' --arg ms=80
```

The response includes `"preserves_matches":true`. Change `ms=80` to `ms=49` and the check flags `.duration_ms` because the selection could drop a 49 ms call, even if this log has none. Use the ordinary `--from-select` check when the host intentionally limits the question to the selected subset.

| Upstream filter | Downstream decision | Why the check rejects it |
| --- | --- | --- |
| [Usage](examples/usage.jsonl) of at least 1 | Review at least two charges with net usage of at least 9 | `count_if` only restricts the count. Dropping −2 changes the net for `build` from 8 to 10 |
| [Individual files](examples/files-grown.jsonl) of at least 4,096 bytes | Review extensions totaling at least 9,000 bytes | Dropping the 2,048-byte `js` file leaves 8,192 bytes and misses a qualifying group |

* The consumer's row filters and any key named by `count_value` or `sum_value` must imply **every** upstream condition. The consumer may be stricter. For example, a specific build number of 42 satisfies an upstream minimum of 40. A consumer filtering on `.used > .cap` satisfies an upstream `.used >= .cap`. Reversing the two could discard equality. Group minima, ranking, `indicator` and `count_if` cannot justify dropping input rows.
* Integer comparisons can form a chain on the same row. If the producer keeps only `.duration > .budget`, the consumer can filter with `jsonl.above(.duration,.warning)` and `jsonl.at_least(.warning,.budget)`. Changing the first test to `at_least` would allow all three values to tie. Equality works in either direction. To prove equality, both directions must hold.
* An integer lower bound can come from another column. If the consumer requires `.duration > .warning`, `.warning > .budget` and `.budget >= 100`, the producer can keep `.duration >= 102`. Each strict comparison adds one. A duration of exactly 102 is possible, so filtering for more than 102 could lose a row. Recheck after binding a different budget.
* A fixed budget can also prove a comparison. If the producer keeps `.used > .cap`, the consumer can use `jsonl.equals(.cap,100)` and `jsonl.above(.used,100)`. With `jsonl.at_least(.used,100)`, a row with exactly 100 units could match and be lost. A lower bound on `.cap` alone gives no upper bound for this proof.
* The producer can keep `.cap` private. If it checks `jsonl.require_range(.cap,0,100)` on **every input row** before keeping `.used > .cap`, the consumer needs only `jsonl.above(.used,100)` to prove coverage. Raising the cap limit to 101 can lose a row with both values equal to 101. A `require_row` check on one row cannot establish a limit for all rows.
* Mica checks each downstream `require_row` separately. If the consumer uses `require_unique` and upstream filters could drop rows, check the same identity fields before filtering in the producer. If the consumer also requires an [inventory](#check-an-approved-inventory), preserve every input row. [Read all parts together](#one-report-across-files) in the producer. Checking files separately can miss duplicates across files.
* If the consumer uses an ordinary [`require_range`](#check-integer-ranges-before-delivery) on an input column, a producer that can drop rows must check the same or tighter bounds on that column before filtering. Tighter bounds can reject more inputs and need host approval. The consumer checks bounds on sums after computing them.
* In `mica_check`, set `"preserve_matches":true` inside `from_select`. In Rust use `Program::compile_preserving_matches(source, &sender, format)` or `Template::compile_preserving_matches`. Each binding checks the actual values. With [`--pin`](#run-the-exact-program-the-host-checked), approve the pair of plans and keep both program digests. Recheck the pair if the scripts, bindings or producer change.
* This assumes valid original records, execution of the approved programs and an intact transfer. The check cannot enforce undeclared conditions on dropped rows or approve extra output fields. `rows` and `input_bytes` describe what the receiver actually read. Stop if the sender failed and handle an empty plain JSONL selection separately. To verify the transferred bytes, [check the input digest](#check-the-input-approved-by-the-host).

### Check the input approved by the host

Before forwarding a selection, the host can record its SHA-256 and have the receiver check the bytes it actually reads. In the [inventory](examples/files.jsonl), suppose the 4,096-byte js entry arrives twice, replacing the 2,048-byte entry. The receiver still sees 6 rows, 194 bytes, 4 groups and a winning sum of 8,192 bytes. The tie break changes the winner from `map` to `js`.

The expected value below covers the 194 bytes selected from the original inventory, including the final newline.

```sh
./target/release/mica run -e 'jsonl.select(.extension: text, .bytes: int)' < examples/files.jsonl |
  ./target/release/mica run --top-only \
    --input-sha256 ae6f7552e01a00903039dfe33623b2d41d2fb8a64deb3ac56eed64e735ac4c28 \
    -e 'jsonl.sum_by(.extension, .bytes, 1)'
```

The result is `[{"key":"map","sum":8192}]`. Supply 64 hexadecimal digits. The check covers row order, whitespace, escapes, line endings and rows that the receiver filters out. Even a formatting change causes `input SHA-256 mismatch`. Computing the expected value from the received copy misses earlier omissions. The check also cannot detect a refund that the sender dropped before approval.

* For a single input, use `--input-sha256` with `run` on stdin or with `submit`. A mismatch returns no result and creates or replays no job. The check happens during the scan, so the program still reads the input.
* For `mica_submit` with one file use `input_sha256`. For `--parts` or a list in `mica_submit`, [check the whole file list](#check-the-whole-file-list) as well as the individual files. For `run --manifest`, `batch` and `mica_batch` include it alongside `id` and `input` on each job. Omit the field to skip the check. Malformed declarations reject the entire request. Jobs sharing a file share a scan, with separate checks. A failed manifest produces no output. Stored batches commit each job independently.
* In Rust, use `InputSha256::of(&sent)` before forwarding or parse an approved hex string as `InputSha256`. Call `program.run_verified(input, &expected, JsonIntegers::Numbers)` or `program.counts_verified(input, &expected)`. Reuse a compiled program with a different expected input on each call.
* The host supplies the expected value for this invocation. Approve the script, arguments and input separately. Adding a matching digest to an otherwise identical submission reuses the original receipt.

### Check values after reformatting

A relay reads `"9007199254740993"` with JavaScript `Number` and writes it back as `"9007199254740992"`. The result is still a valid quoted wide integer. With a refund of 9,007,199,254,740,992 the net charge disappears. If the relay must rewrite JSON, approve the sender's `jsonl.select` output before the relay and check the same fields on receipt.

For this example the sender used `jsonl.select(.tool:text, .units:int, "quote_wide", "counted")`. The digest covers its 100 output bytes, including the count and final newline. The forwarded objects below use different spacing and member order.

```sh
approved=2397a3c5251f9ffbf6f3f3af8d054d08fbddd737550b248031c0b6e62b1a0db5
printf '%s\n' '{"units": "9007199254740993", "tool": "build"}' \
  '{"units": "-9007199254740992", "tool": "build"}' '["rows", 2]' |
  ./target/release/mica run --top-only --arg "approved=$approved" -e '
jsonl.read("quote_wide", "counted")
jsonl.require_selection($approved, .tool:text, .units:int)
jsonl.sum_by(.tool, .units, 1)
jsonl.at_least(.sum, 1)'
```

Expect `[{"key":"build","sum":1}]`. Change the last digit of the positive amount to 2. The check fails with `selection SHA-256 mismatch`, with no output or saved job. Comparing [exact input bytes](#check-the-input-approved-by-the-host) is cheaper when the relay can forward them unchanged.

* **Scope.** Put the check first, after any `jsonl.read`. Use a quoted 64-digit hex digest or a text argument. In a named script use `checked = jsonl.require_selection(rows, $approved, .tool:text, .units:int)`. Check the declared fields, order and types with `check --from-select` or `mica_check`. A wide integer and a text label may have identical bytes. Approve the schema too.
* **Rows.** Before filtering, Mica encodes the declared columns in order using the input integer format and hashes them during the scan. It accepts alternate JSON escapes, member order and line endings. Extra columns are ignored and cannot be used by the script. Row order matters. With `"counted"` each part must have a valid count. The digest includes one final count for the combined rows, just as a single selection across files would emit.
* **Approval.** Plans and full reports include `require_selection.fields` and `require_selection.sha256`. Rust exposes `MatchConditions.require_selection`. Use `InputSha256::of(&sent)` before forwarding. A digest computed after rounding cannot recover the original integer. A separate `--input-sha256` still checks the received bytes, including any extra fields. The check adds encoding work and report bytes. No extra copy of the whole input is needed.

### Can a negative adjustment change the leader?

Run this script on [tool usage](examples/usage.jsonl). Keep rows with at least −2 units, sum by tool and return the top two.

```text
rows = jsonl.read(run)
selected = jsonl.at_least(rows, .units, -2)
totals = jsonl.sum_by(selected, .tool, .units, 2)
return report(run, totals)
```

**lint leads 9 to 8.** The lower bound includes the −2 adjustment to `build`. Change it to `-1` and **build leads 10 to 9**. The last argument of `count_by` or `sum_by` controls how many groups to return. Put `-2` there on line 3 and the checker reports `line 3, argument 4 (limit) must be an integer from 1 to 20, with_ties(k), reject_split_ties(k) or all`.

### Which tests were skipped?

A run with no failures can still have skipped tests. This [four-line script](examples/skipped.mica) reads only the status and the name.

```text
rows = jsonl.read(run)
skipped = jsonl.equals(rows, .status, "skipped")
tests = jsonl.count_by(skipped, .signature, 5)
return report(run, tests)
```

```sh
mica_files run examples/skipped.mica < examples/ci.jsonl
```

The [sample](examples/ci.jsonl) has one skip, `e2e`. Try the same question on the build inventory. Select `.extension, "js"` and group by `.path` to get `app.js` and `vendor.js`, once each.

For text, `jsonl.equals` takes a JSON string of up to 128 UTF-8 bytes after decoding. It compares the decoded text exactly, including case and spaces. An empty string is valid. The same text field can also serve as a grouping key if every value meets the key rules. The summary keeps the field and the value in `equals` so a later reader knows what matched.

### Was `publish` skipped?

Six [test names](examples/six.jsonl) tie for five places. The list ends with `login`. Swapping the sixth name from `publish` to `preview` leaves the entire summary unchanged. A missing name in a partial ranking can mean **unknown**.

For `jsonl.count_by`, subtract the length of `top` from `groups` to count the missing qualifying groups. Subtract the sum of the counts in `top` from `matched` to count the omitted rows, including rows in groups below the minimum. The [client](examples/reuse.py) shows the coverage when the list is partial. The missing names require the input.

For a known key, [count that value](examples/publish.mica) before ranking can hide it.

```text
rows = jsonl.read(run)
skipped = jsonl.equals(rows, .status, "skipped")
hits = jsonl.count_value(skipped, .signature, "publish")
return report(run, hits)
```

```sh
mica_files run examples/skipped.mica < examples/six.jsonl
mica_files run examples/publish.mica < examples/six.jsonl
```

The second result has `only_key: "publish"`, `matched: 1` and one group. On a miss the summary keeps `only_key`, with zero matches, zero groups and an empty `top`. With `await`, only a match for that key triggers a wait. The key must be a JSON string that meets the grouping rules above. For the build inventory, `jsonl.count_value(large, .extension, "css")` counts the one CSS file that reached 1 KiB.

**One field cannot equal two different values.** Replacing `.signature` with `.status` on line 3 would require the status to be both `skipped` and `publish`. This used to return an empty array and would let a job with `await` finish immediately. The compiler now flags `.status` at line 3, argument 2 before reading input. Submission creates no job. Change the grouping field back to `.signature`.

This check applies when `equals` and either `count_value` or `sum_value` use the same field. Equal values after JSON decoding are allowed. Conditions on different fields still match independently, and a genuine miss still returns an empty array. Use `show` to read an existing job. Resubmission recompiles the script under the current rules.

### How many units did `test` use during checks?

**5 units.** The [log](examples/usage.jsonl) has two matching rows with 0 and 5 units. A later adjustment of −5 brings the overall total to 0. Keep the stage in the query to answer the original question.

```text
jsonl.equals(.stage, "check")
jsonl.sum_value(.tool, .units, "test")
```

```sh
mica_files run --top-only examples/test-units.mica < examples/usage.jsonl
```

The [full script](examples/test-units.mica) returns `[{"key":"test","sum":5}]` with this option. In `jsonl.sum_value(stream, .key, .amount, "name")`, the last argument names the one key to keep before accumulating. Use the same JSON string rules as `count_value`. Both filters are available. With no other text condition, `equals` on the key followed by `sum_by` with a limit of 1 also works.

| Synthetic question | Across all rows for that key | Within the requested scope |
| --- | ---: | ---: |
| Bytes of `map` files in package `web` | 8,212 | 8,192 |
| Units for `test` in stage `check` | 0 | 5 |
| Time spent on failed `auth` attempts | 95 ms | 80 ms |

**Zero and missing lead to different decisions.** The default summary keeps `only_key`. Three matching amounts of 0, 5 and −5 give one group with sum 0. A script with `await` waits for a reply. With no matches, `top` is empty and the job finishes locally. All selected columns still have to be valid on every row.

A complete ranking also lets the caller look up the key. In two 41-row inventories, `map` ranks 21st within `web`, and `web` ranks 21st among packages with `map` files. Changing just one file from 7 to 8 bytes leaves both top-20 reports byte-for-byte unchanged. The exact query returns 7 and 8.

Run `python3 examples/named_sum.py` to reproduce [seven examples](evidence/named-sum.json) with a [Python loop](examples/named_sum.py) as the reference. These cases are separate from the 30 exercises. Their shared syntax guide stays fixed for comparison.

### One report across files

**Will a tool reach review if its two charges land in different files?** Split the [usage log](examples/usage.jsonl) after row two. Require at least two charges per tool and keep refunds in its net total. Running this script separately on each file returns two empty lists.

```sh
PARTS_HOME=$(mktemp -d)
mkdir "$PARTS_HOME/inputs"
head -n 2 examples/usage.jsonl > "$PARTS_HOME/inputs/first.jsonl"
tail -n +3 examples/usage.jsonl > "$PARTS_HOME/inputs/next.jsonl"
printf '%s\n' '[{"input":"first.jsonl"},{"input":"next.jsonl"}]' > "$PARTS_HOME/parts.json"
./target/release/mica --home "$PARTS_HOME" run --parts "$PARTS_HOME/parts.json" --top-only -e 'jsonl.group_by(.tool, .units, [.sum, .count], 1,
    count_if(.units >= 1))
jsonl.at_least(.count, 2)'
```

The result is `[{"key":"build","count":2,"sum":8}]`. The first file charges `build` 6 units. The second charges 4 and refunds 2. Only the combined input meets the two-charge threshold. Even with exact integers, taking the leader from each file can [miss the overall winner](tests/acceptance.py).

* **The host chooses the files.** `--parts` reads a JSON array of 1–100 distinct, nonempty regular JSONL files under the home's `inputs/` directory. Mica opens one at a time in list order. Each item has an `input` name and an optional [`input_sha256`](#check-the-input-approved-by-the-host) for that file's original bytes. You can also [check the whole file list](#check-the-whole-file-list). Different files with identical contents can represent separate events.
* **One scan covers every file.** A final newline is optional on each file. A JSON value must fit on one line within one file. Row numbers continue across files. `input_bytes` counts the original bytes. All parts share one slot and the same limits of 32 MiB, 500,000 rows, 2,048 groups and 30 seconds. [Identity checks](#reject-duplicate-identities) and [row requirements](#require-a-matching-input-row) cover the full list before row filters. Sum range checks, group filters and ranking use the combined totals. An error in any part withholds the entire result. `jsonl.select` also accepts parts and preserves their order.
* **Save a single decision.** `mica submit ID --parts PARTS.json --script SCRIPT` can produce one wait. For `mica_submit` pass the same array as `input`, with file digests inside individual items and an optional list digest at the top level. `show` and `pending --details` retain the ordered file names. Retries require the original names, order and bytes. Use `run --manifest` or `batch` for separate decisions.
* **Rust hosts.** Use `program.run_parts([InputPart::new(a), InputPart::new(b)], JsonIntegers::Numbers)` or `program.counts_parts(parts)` for counts. Supply `Read` sources, optionally setting `InputPart.expected` to each source's `InputSha256`. Check the readers and their order in the host. For an existing continuous stream of records, use `program.run(reader)`.

**Storage compatibility.** `run --parts` never creates or migrates a database. The first successful `submit --parts` or `mica_submit` with a list upgrades the store to at least format 4 in the same transaction, even for a list of one. Reclamation checks every file for waiting jobs and matching digests. Older clients cannot open format 4. Use a separate home if older clients must keep running. Stop old processes and back up the home before upgrading an existing store.

### Combine partial reports

Suppose two logs can share only the total duration and call count for each tool. Review tools with at least two calls averaging at least 60 ms. Split the [usage log](examples/usage.jsonl) after row three. For `build` the first part has two calls totaling 200 ms and the second has one call taking 0 ms. Averaging the two means gives 50 ms and misses `build`. The overall mean is 200/3 ms.

```sh
printf '%s\n' '{"key":"build","sum":200,"count":2}' \
  '{"key":"build","sum":0,"count":1}' |
  ./target/release/mica run --top-only -e 'jsonl.group_by(.key, totals(.sum, .count), .mean, all)
jsonl.at_least(.count, 2)
jsonl.at_least(.mean, 60)'
```

The result is `[{"key":"build","count":3,"sum":200}]`. In the full report `rows` and `matched` are both 2 for the two input summaries. The `count` in `top` represents all three calls.

**Combining shares of slow calls.** Split the [failure log](examples/latency.jsonl) after row 4. For `cart`, the shares of calls taking at least 80 ms are 1/1 and 1/2. The combined 2/3 does not exceed 70%. If the host pairs the cumulative slow count of 2 with the first part's single call, the combined 3/3 still looks plausible. [Check each row](#use-bounds-from-the-same-row) to reject 2/1 before merging.

```text
jsonl.require_range(.slow, 0, .calls)
jsonl.group_by(.key, totals(.slow, .calls), .mean, all)
jsonl.above(.mean, ratio(7, 10))
```

Pairing that same cumulative count with the second part's two calls would still pass as 2/2. The host needs to verify the source of each part and make sure the numerator and denominator cover the same records.

* **Source.** Prefer [`--parts`](#one-report-across-files) when you have the original records. For partials, verify that the parts are disjoint, use the same units and selection rules, and include every relevant key with its full sum and count. Recover the complete data if a producer filtered groups, sent only a prefix, used `count_if` for the denominator or supplied only rounded means. `totals` cannot recover missing groups or detect overlapping source records.
* **Script.** Pass two distinct integer fields to `totals`, first the existing sum and then its observation count. Every input count must be in 1–4,294,967,295, even on skipped rows. The same range applies to each combined count. Sums may be negative and must finish within signed 64-bit range. Mica reads all inputs before validating the combined totals, filtering groups, ranking and deciding whether to wait. Adding `count_if` is an error. Check `"totals":{"sum":"sum","count":"count"}` with `check` or `mica_check`. Rust hosts can inspect both field roles, order and thresholds through `Metric::Totals`.
* **Upstream filters.** With `check --from-select` and `--preserve-matches`, an upstream filter could hide an invalid count. Check the original count column before filtering with `jsonl.require_range(.count, 1, 4294967295)` or tighter bounds. Keep both sides' [integer formats](#reading-integers-forwarded-by-a-host) consistent.

**Forwarding from Node.js.** For each part, use the same approved `jsonl.group_by(.tool, .duration_ms, .count, all)` script followed by `jsonl.report("quote_wide")` on its own line. Keep the result of [`check --pin --requests`](#record-request-ids-before-submission) as `approval`. Use the full jobs returned by `submit` as `jobs`. After a batch or restart, use `show` with each approved `id` and `request` to recover them. From the repository root, use the [example function](examples/partials.mjs).

```js
import { partialInput } from "./examples/partials.mjs";
const jsonl = partialInput(approval, jobs);
```

The function accepts synchronous reports grouped by a text, integer or [composite key](#check-a-partial-report-handoff). It requires a single ranking, `all`, no group filters, full observation counts and a declared `"quote_wide"` output. It checks receipts, criteria, group counts and matched rows. It returns JSONL in approval order with a single final row count. Forward `jsonl` unchanged to the example above and **prepend `jsonl.read("quote_wide", "counted")` to the script**. Verify source inputs and the job home independently. Different jobs can cover the same records.

### Check a partial report handoff

Split the [inventory](examples/files.jsonl) in half and run the [same script](examples/size-partials.mica) on each part. Which extension has the largest mean file size? Every size is positive, so a reader that reverses the columns as `totals(.count, .sum)` runs successfully. It picks `svg` at 380 bytes. Use `--from-partials` to catch this reversal before reading the files. Combining the totals correctly picks `map` at 8,192 bytes.

```sh
./target/release/mica check --from-partials examples/size-partials.mica \
  --from-arg min=0 --fields '.extension:text, .bytes:int' --pin \
  -e 'jsonl.read("quote_wide", "counted")
jsonl.group_by(.key, totals(.sum, .count), .mean, 1)
jsonl.report("quote_wide")'
```

* `--fields` and `--from-arg` apply to the producer. `--arg` applies to the consumer. With `--pin`, `from_partials` and `consumer` each contain a plan and digest. To [predict request IDs](#record-request-ids-before-submission), add `--from-requests parts.json` for the original jobs or `--requests merged.json` for the consumer. Supply only one list. The original jobs can also [determine the final request](#approve-the-final-merge-with-its-sources). A check skips segment inputs and creates no jobs.
* The producer uses `group_by` with `all`, one ranking, original observation counts, no group filters or wait, and an explicit `jsonl.report("quote_wide")`. Sum an integer column or an `indicator`. Read the [host's JSONL](#combine-partial-reports) with `jsonl.read("quote_wide", "counted")` and combine `totals(.sum, .count)` before filtering groups. Dropping small parts first changes the denominator. A producer using `indicator` keeps the consumer's share thresholds in the range 0 to 1.
* For positional names use `.key` or `.key:int` for a single key. Numeric IDs break ties numerically even when all are quoted. For a producer grouping on `[.team, .tool, .id:int]`, group on `[.key1, .key2, .key3:int]` in the consumer. Keep every component in order with its original type. You can also [keep the original names](#keep-the-original-grouping-fields). Separate fields distinguish `["a,b","c"]` from `["a","b,c"]`.
* In `mica_check` use `pin: true` and pass the upstream `script` and optional `args` in `from_partials`. For approved original inputs, put the job array in `from_partials.requests`. Verify both plans and keep the result as `pair`. Without `merge` the session keeps only the producer in this case. Submit with `pair.from_partials.program_sha256` and each job's `request`. Use `pair.from_partials` as `approval` below. A separate producer approval also works with a pair checked without an upstream request list.

```js
import { partialInput } from "./examples/partials.mjs";
const jsonl = partialInput(approval, jobs, pair);
const program = pair.consumer.program_sha256;
```

The third argument lets the example check that `approval` and `pair.from_partials` identify the same producer. Verify the original inputs, units, coverage and disjointness in the host. Per-part uniqueness checks can miss duplicates across parts. Prefer [`--parts`](#one-report-across-files) for checks that must cover all original rows.

Use `run --program-sha256` for each CLI step. With MCP, omitting `from_partials.requests` from the pinned pair retains only the consumer. Top-level `requests` belong to the consumer. Supplying both lists fails.

After the original jobs finish, write `jsonl` unchanged to the consumer input and approve its bytes. If you already checked the pair, you can now call `mica_check` with just the same consumer script, arguments and output setting, `pin: true` and top-level `requests`. Compare the returned `program_sha256` with the saved `program` before submitting with `program` and the new request ID. Stop and check both programs again on any mismatch. Another check or a reconnect clears the previous entry.

**Embedding in Rust.** For local computation use `Program::compile_from_partials` or `Template::compile_from_partials`. To bind and submit synchronous reports repeatedly, [`ReportTemplate`](src/request.rs) borrows the source. Compile once with `ReportTemplate::compile(writer)?` or `compile_for`. Each `template.bind(&args, output)?` returns `(producer, requests, digest)` together. Inspect `producer` and compute request IDs with `requests.for_input` or `for_parts`. Use `ReportTemplate::compile_from_partials(reader, &producer)?` for the consumer. Local `producer.run(input)` uses the format approved at binding. Use `RequestPlan::compile_with_digest` for jobs with a wait.

### Keep the original grouping fields

A reviewer wants usage from the east region to the west queue. Two segments report 14 and 7 units in that direction and 35 and 8 in reverse. Both totals pass the allowed range of 1 to 50. Copying values from `{"queue":"west","region":"east"}` into `key1` and `key2` in enumeration order selects the reverse total of 43. A digest of the reviewed list cannot detect that mistake.

Group each segment by source and destination in that order.

```text
jsonl.group_by([.region, .queue], .units, .sum, all)
jsonl.report("quote_wide")
```

Use the same fields in the consumer. Check the pair with `check --from-partials` and [merge by receipt](#combine-saved-reports-by-receipt).

```text
jsonl.read("quote_wide", "counted")
jsonl.group_by([.region, .queue], totals(.sum, .count), .sum, all)
jsonl.require_range(selected(.sum), 1, 50)
await llm.analyze("positions")
```

The final report declares `"group_by":["region","queue"]`. Pass the object above to the [named key helper](#choose-entries-by-named-keys) to select the second entry, totaling 21 units. Property order does not affect selection. For transfers, both scripts can use `[.payer:int, .payee:int]`. Use `BigInt` for wide IDs in Node.

* Keep all original names, positions and types. The paired check rejects swapped columns. A separate `--partials` merge checks the first report even if it has no matches. Later reports must use the same grouping.
* You can also use positional names for the entire key. Do this when a field conflicts with `sum`, `count` or a position such as `key2` in the first slot. Approve the consumer and requests again after changing names.
* In [Node](examples/partials.mjs), `partialInput(approval, jobs, pair)` uses the checked consumer fields. Omitting `pair` gives positional names. Longer names cost bytes on every row. When reading forwarded JSONL directly, the script sees only the input columns. The host must verify the source and mapping.

### Combine saved reports by receipt

Prefer [one scan](#one-report-across-files) when the original rows are available. If the jobs already finished in one home, pass their IDs and request IDs. Consider two segments with totals of `9007199254740993` and `-9007199254740992`. Converting those totals to JavaScript `Number` before adding them turns a net charge of 1 into 0 and skips review. `--partials` reads the keys, sums and counts from the saved reports without reopening the source files.

Try the file inventory from the previous example. These commands submit two local jobs in a temporary home and use jq to pick out the IDs from their receipts. In a real handoff, use the [requests approved before submission](#record-request-ids-before-submission).

```sh
PARTIAL_HOME=$(mktemp -d)
MICA=./target/release/mica
"$MICA" --home "$PARTIAL_HOME" init >/dev/null
head -n 3 examples/files.jsonl >"$PARTIAL_HOME/inputs/a.jsonl"
tail -n +4 examples/files.jsonl >"$PARTIAL_HOME/inputs/b.jsonl"
for part in a b; do
  "$MICA" --home "$PARTIAL_HOME" submit "$part" "$part.jsonl" \
    --script examples/size-partials.mica --arg min=0 >"$PARTIAL_HOME/$part.json"
done
jq -s '{partials:map({id,request})}' "$PARTIAL_HOME/a.json" "$PARTIAL_HOME/b.json" \
  >"$PARTIAL_HOME/approved.json"
"$MICA" --home "$PARTIAL_HOME" run --partials "$PARTIAL_HOME/approved.json" --top-only -e '
jsonl.read("quote_wide","counted")
jsonl.group_by(.key,totals(.sum,.count),.mean,1)
jsonl.report("quote_wide")'
```

The result is `[{"key":"map","count":1,"sum":8192}]`. Each report supplies one counted stream of partial rows. `rows` and `matched` count these rows. `input_bytes` includes the trailer for each segment. Each group’s `count` still measures original observations. Use `submit ID --partials FILE --script SCRIPT` to save the final decision, including a possible wait. Declare `"quote_wide"` on the consumer as well when JavaScript reads its result.

* **Sources.** Use the [paired check](#check-a-partial-report-handoff). List 1 to 100 distinct jobs in approval order as `{"partials":[{"id":"…","request":"…"}]}`. Each must be done without a reply. Grouping, measures, filters and input requirements must agree. Repeating a file with the same name and digest fails, including a shared member of two file lists. Different files may still overlap. The host approves the producer, units, sources and coverage.
* **Approval.** For MCP, set `const input = {partials: pair.from_partials.requests}`. Pass `{id, input}` in the consumer’s `mica_check` requests with `pin: true`. Include `from_partials: {script: writer, args}` to check every saved rule against the producer at execution. Verify both digests against the original approval. Call `mica_submit` with the same `input`, target `id`, expected `request` and consumer digest. Preflight skips the segment reports. Execution checks each receipt. `show` lists only source IDs in `input.partials`. Keep the approved list for retries. Without an expected request or list digest, an omitted or reordered valid receipt can go undetected.
* **Coverage.** For [complete source intervals](#check-intervals-across-parts), put `"coverage":{"field":"offset","first":9007199254740989,"last":"9007199254740994"}` alongside `partials`. Obtain both endpoints independently and use `quote_wide`. Only this field’s endpoints may vary by segment. The original rows, including segments with no matches, must cover the interval exactly once. Segments can arrive out of sequence. Once approved, submit them in the approved order.
* **Digest and Rust.** `--input-sha256` checks compact UTF-8 JSON with `partials` first, each `id` before `request`, then optional `coverage` in `field`, `first`, `last` order, without a final newline. Use `PartialList::new` or `from_json`, `with_coverage`, `sha256` and `RequestPlan::for_partials`. The loader for `Program::run_partials` must verify both IDs, state and source against trusted storage and return the original summary JSON.

### Approve the final merge with its sources

In the [usage records](examples/usage.jsonl), `lint` has the highest net usage strictly above 8, with 9 units. If both segments sum elapsed time, `build` wins with 200. The receipts are valid and the reports agree with each other. On its own, `--partials` cannot tell which column the host wanted. Add `--from-partials` and the original `--from-arg` values to `run` or `submit`. Every segment must match the bound producer’s keys, measure, filters and input requirements, even with zero matches.

Converting billing cycle `9007199254740993` to a JavaScript `Number` selects the adjacent cycle `9007199254740992`. A merge checked against the original cycle catches the wrong batch. If forwarding happens before approval, keep a digest of the original value before sending it and use [`--from-arg cycle@digest=value`](#verify-argument-bytes-before-binding).

When all segments share one producer and binding, approve the final job along with the originals. Reuse the temporary home above. Save the original [request list](#record-request-ids-before-submission) as `$PARTIAL_HOME/parts.json`, with `id`, `input` and `input_sha256` for `a` and `b` in that order. Each job may also use an approved list of files. This example checks the scripts and manifest. Files and segment reports can arrive later. A separate `@report` reference must be available at check time.

```sh
jq -n --arg a "$(shasum -a 256 "$PARTIAL_HOME/inputs/a.jsonl" | cut -c1-64)" \
      --arg b "$(shasum -a 256 "$PARTIAL_HOME/inputs/b.jsonl" | cut -c1-64)" \
  '[{id:"a",input:"a.jsonl",input_sha256:$a},{id:"b",input:"b.jsonl",input_sha256:$b}]' \
  >"$PARTIAL_HOME/parts.json"
cat >"$PARTIAL_HOME/top.mica" <<'MICA'
jsonl.read("quote_wide","counted")
jsonl.group_by(.key,totals(.sum,.count),.mean,1)
jsonl.report("quote_wide")
MICA
"$MICA" check --pin "$PARTIAL_HOME/top.mica" \
  --from-partials examples/size-partials.mica --from-arg min=0 \
  --from-requests "$PARTIAL_HOME/parts.json" --merge-id top \
  >"$PARTIAL_HOME/pair.json"
```

Review both plans and the original inputs. Keep both digests and all request IDs. `from_partials.requests` predicts the source receipts. `consumer.requests[0]` binds the target ID, ordered receipts, consumer and optional timeout. Predicted IDs give no proof of completion. After checking that the original jobs finished under those IDs, run the following commands. Expect `map` again with 8,192 bytes.

```sh
pair="$PARTIAL_HOME/pair.json"
jq '{partials:.from_partials.requests}' "$pair" >"$PARTIAL_HOME/refs.json"
"$MICA" --home "$PARTIAL_HOME" submit top --script "$PARTIAL_HOME/top.mica" \
  --partials "$PARTIAL_HOME/refs.json" \
  --from-partials examples/size-partials.mica --from-arg min=0 \
  --from-program-sha256 "$(jq -er .from_partials.program_sha256 "$pair")" \
  --program-sha256 "$(jq -er .consumer.program_sha256 "$pair")" \
  --request "$(jq -er '.consumer.requests[0].request' "$pair")"
```

**In one MCP session** the handoff takes three calls.

1. Pass `{script: reader, pin: true, from_partials: {script: writer, args: ["min=0"], requests: jobs, merge: {id: "top"}}}` to `mica_check`. Review the returned `pair`.
2. Pass `pair.from_partials.program_sha256` to `mica_batch` and add the corresponding `request` to each entry in `jobs` by `id`. This producer pin accepts only approved source IDs and requests. For an individual job spanning several files, use `mica_submit`. Check the IDs and completion state of every receipt. Stop on any error.
3. Pass `{...pair.consumer.requests[0], program_sha256: pair.consumer.program_sha256, input: {partials: "checked"}}` to `mica_submit`. An explicit `{partials: pair.from_partials.requests}` works too. Both forms require the original final `request`. Different batches can share the same programs and target ID but yield different requests. If `merge` included `ttl_seconds`, pass the same value on submission. The CLI takes `--ttl-seconds` at both steps.

A session retains only the latest check. With `merge` it keeps both programs and the ordered receipts. The next check clears them even if it fails. After reconnecting, check again and compare both digests and all request IDs with the originals. In Rust, pass the list from the producer’s `RequestPlan::partial_list` to the consumer’s `for_partials`. After `Program::compile_from_partials`, `run_partials` also checks the original producer rule.

When bindings differ across segments, approve each separately and pass the explicit list. With [`coverage`](#check-intervals-across-parts), the producer’s complete interval in a paired check must match the full range or one of its segments.

### Compare by original key after merging

In the [usage records](examples/usage.jsonl), `lint` used 9 units, exactly its budget. Sending only the largest net total to the host for comparison hides `build`, which used 8 against a budget of 7. If saved segments contain every group, merge them first, compare each group to its budget, then rank by excess.

Run the [budget example](#match-a-prior-report-by-full-key) first and keep `budget` in the same shell. Here we split the original rows to stand in for two previously completed reports. In a real handoff use the [preapproved receipt list](#approve-the-final-merge-with-its-sources) and [original budget digest](#verify-argument-bytes-before-binding).

```sh
MICA=./target/release/mica
LEDGER=$(mktemp -d)
"$MICA" --home "$LEDGER" init >/dev/null
head -n 3 examples/usage.jsonl >"$LEDGER/inputs/a.jsonl"
tail -n +4 examples/usage.jsonl >"$LEDGER/inputs/b.jsonl"
cat >"$LEDGER/source.mica" <<'MICA'
jsonl.group_by(.tool, .units, .sum, all)
jsonl.report("quote_wide")
MICA
for part in a b; do
  "$MICA" --home "$LEDGER" submit "$part" "$part.jsonl" \
    --script "$LEDGER/source.mica" >"$LEDGER/$part.json"
done
jq -s '{partials:map({id,request})}' "$LEDGER/a.json" "$LEDGER/b.json" >"$LEDGER/refs.json"
approved=7c9fac2f5028f8ca0215d7c2f45856b9cfba913ecd9b76064b1816a98b3d49a9
"$MICA" --home "$LEDGER" run --top-only --partials "$LEDGER/refs.json" \
  --from-partials "$LEDGER/source.mica" --arg "budget@$approved=$budget" -e '
jsonl.read("quote_wide", "counted")
jsonl.group_by(.key, totals(.sum, .count), excess(.sum), 1)
jsonl.above(.sum, per_group($budget))'
```

Expect `[{"key":"build","count":3,"sum":8,"thresholds":{"sum":7}}]`. The refund contributes to the net sum. The count still covers three original transactions. The full report records the original group field `tool` and sum column `units` in `totals.from_partials`. The reference must match the original names, order, types and full key set. The consumer can use [the original grouping fields](#keep-the-original-grouping-fields) or positional names such as `.key`. A missing reference stops delivery even for a group outside the requested ranking.

* For change in the same metric, use a condition such as `jsonl.above(.mean, same_metric($prior))`. This checks the original row filters and the requested measure, including any `indicator` test. Fractions stay exact. `.prior_count` and `.count` bound the original sample sizes in the two periods. For a separate budget use `per_group($budget)`.
* Supply a [complete reference report](#match-a-prior-report-by-full-key) inline or [by receipt](#bind-a-saved-reference-by-receipt). Keep every group in each segment. Only the consumer can use a report argument here. A segment’s own sum or count cannot supply an independent reference. Forwarded JSONL cannot establish the original metric.
* With MCP, pass `from_partials`, `pin: true` and the consumer’s `args` in `mica_check`. Review both plans and the reference digest before [submitting by receipt](#approve-the-final-merge-with-its-sources). In Rust, bind the reference after `ReportTemplate::compile_from_partials`. Use `run_partials` when `Program::requires_partial_receipts()` returns true. For a consumer that waits, predict the request with `RequestPlan::compile_from_partials` and `for_partials`.

### Check intervals across parts

In the [latency log](examples/latency.jsonl), two of three `cart` calls take at least 80 ms. That share stays below 70%. Reporting only the first two would trigger review. Counting the first slow call twice and losing the fast one also triggers review with the correct row count. If the source supplies stable [consecutive IDs](#check-consecutive-ids) for all six rows, check each interval in its producer.

```text
jsonl.require_range(.offset, $lo, $hi, "complete")
jsonl.equals(.signature, "cart")
jsonl.group_by(.signature, indicator(.duration_ms >= 80), .count, all)
jsonl.report("quote_wide")
```

For each part, bind `lo` and `hi` and [check both programs](#check-a-partial-report-handoff) with one original job in `from_partials.requests`. Keep the `pair` and the full `job` returned by `submit`. Use the same consumer for every part. Separately approved jobs can still use `{approval, pair, job}`.

```text
jsonl.read("quote_wide", "counted")
jsonl.group_by(.key, totals(.sum, .count), .mean, all)
jsonl.above(.mean, ratio(7, 10))
```

```js
import { coveredPartialInput } from "./examples/partials.mjs";
// Each entry in segments is { pair, job }. Include parts with zero matches.
const expected = {field: "offset", first: 9007199254740989n, last: 9007199254740994n};
const jsonl = coveredPartialInput(expected, segments);
const program = segments[0].pair.consumer.program_sha256;
```

Obtain both global endpoints independently from the source as `BigInt` values. The example sorts 1 to 100 parts by exact ID, checks their original row counts and requires continuous coverage without overlaps. All rules except the target interval must agree. Send the returned bytes unchanged to `program`. Here `top` is `[]`. IDs must still belong to one source snapshot. To verify original content, also [check the file list](#check-the-whole-file-list).

### Check the whole file list

**Per-file checks can miss a whole refund file.** In the [review example](tests/acceptance.py), `lint` and `test` each incur 9 units. A second file refunds 2 to `lint`, so `test` leads. Omit that file and the alphabetical tie-break picks `lint`. Substitute a different batch that refunds `test` and the file count, row count, byte count, group count and winning total all agree with the original. The wrong tool still wins.

Before handoff the host approves **the ordered names and each file's original bytes**. Keep the SHA-256 of that list separately. The following Python example uses the two files above at the approval step. A receiver must get the expected digest from the host. Computing it from the newly received list would also accept an omission.

```sh
PARTS_PIN=$(python3 - "$PARTS_HOME" <<'PY'
from hashlib import sha256
from pathlib import Path
import json, sys

home = Path(sys.argv[1])
files = ["first.jsonl", "next.jsonl"]
parts = [{"input": name, "input_sha256": sha256((home / "inputs" / name).read_bytes()).hexdigest()}
         for name in files]
approved = json.dumps(parts, separators=(",", ":")).encode("ascii")
(home / "approved.json").write_bytes(approved)
print(sha256(approved).hexdigest())
PY
)
./target/release/mica --home "$PARTS_HOME" run --parts "$PARTS_HOME/approved.json" \
    --input-sha256 "$PARTS_PIN" --top-only -e 'jsonl.sum_value(.tool, .units, "build")'
```

The result is `[{"key":"build","sum":8}]`. Both `run --parts` and `submit --parts` accept the same `--input-sha256`. For `mica_submit` pass the array as `input` and the list digest as the top-level `input_sha256`.

* With a list digest, every entry needs both `input` and `input_sha256`. Mica checks the list before opening data files. Missing entries, replacements, changed digests and reordering all fail. Mica checks each file's actual bytes as it reads. Only then can it deliver results, save a job or replay one.
* Hash a compact JSON array in list order. Write `input` first in each object, then `input_sha256` as lowercase hexadecimal. Use UTF-8 without extra whitespace or a final newline. The transmitted list may use different formatting, object field order or hex case. Each JSONL file must still match byte for byte.
* In Rust the approving host can use `PartList::from_json(source, None)?.sha256()?`. The receiver calls `PartList::from_json(received, Some(&expected))?` and passes that same list and its own opener to `program.run_part_list(&list, open, JsonIntegers::Numbers)` or `program.counts_part_list(&list, open)`.
* Without the list digest, only entries with individual digests are checked. Compare with the source to find omissions that happened before approval. Hosts that retain the original list can use it directly.

### One script, several files

Each entry in `run --manifest`, `batch` or `mica_batch` must be a JSON object with unique field names. Give the job ID and filename as `{"id":"one","input":"files.jsonl"}`. Mica rejects positional arrays before scanning or saving jobs. Swapping two strings could select a different file.

To return several results at once, use the same JSON list as `batch`. Here two callers want a count of the same file. Continue in the shell above.

```sh
printf '%s\n' '[{"id":"one","input":"files.jsonl"},{"id":"two","input":"files.jsonl"}]' > "$FILES_HOME/list.json"
mica_files run examples/files.mica --manifest "$FILES_HOME/list.json"
```

Expect `input_scans: 1` and two entries in `items`, each with its own `id`, `input` and `summary`. Mica takes one scan slot, reads each distinct filename in `inputs/` once and returns results in list order. A failed scan produces no output on stdout. Mica checks all input digests before writing any result and reuses one encoded summary per file. Wait for a successful exit and a complete JSON report before acting on any item. IDs belong to this call only. Reusing a stored ID has no effect on that job.

You can start with just a home and its `inputs/` directory. The command creates lock files and checks the total size of the inputs. It reads the limit from an existing format 3, 4 or 5 database in read-only mode or uses 256 MiB when no database exists. It never creates a database. Use `batch` for scripts with `await` or when you need to reopen the results later.

### Separate reports from memory

To compare two runs, keep the winner of each. A JavaScript host that decodes each line with `JSON.parse` first rounds the larger sum down by one. The tie then puts `test` first in both runs. Send the original UTF-8 text as a string. Continue in the same shell with Node.js.

```sh
node <<'JS' | mica_files run --inputs -e 'jsonl.sum_by(.tool,.units,1)
jsonl.report("quote_wide")'
const last = '{"tool":"test","units":9007199254740992}\n{"tool":"z-build","units":9007199254740993}\n'
const current = '{"tool":"test","units":2}\n{"tool":"z-build","units":1}\n'
console.log(JSON.stringify([
  {id: "last", jsonl: last},
  {id: "current", jsonl: current},
  {id: "again", jsonl: last}
]))
JS
```

Expect `input_scans: 2`. The three `items` contain `id` and `summary` in request order. Read `summary.top[0]` for each. The winners are `z-build` with `"9007199254740993"`, `test` with `2` and `z-build` again. Use `BigInt(sum)` for exact comparisons. For different rules or arguments see [independent scripts](#check-and-run-independent-scripts).

* Use 1–100 unique IDs of up to 80 ASCII letters, digits, dots, hyphens or underscores, starting with a letter or digit. The entire encoded array on stdin has a 256 KiB limit. Each `jsonl` string is a complete input with its own checks and groups. With one fixed program, identical input bytes share one scan. Each ID gets the same encoded summary, even when another input comes between repeats. The 8 KiB limit applies to each summary separately. If the last one exceeds the limit, stdout stays empty for the whole batch.
* To check the source, set `input_sha256` on each object from the original bytes, including line endings. To bind IDs and order, pass `--input-sha256` with the independently approved digest of the exact array bytes, including any trailing newline. A digest computed after rounding cannot recover the lost unit. Use `check --pin` or MCP `mica_check` with `pin: true` to approve the rule for `--program-sha256`.
* Use a synchronous report. The CLI takes one scan slot and may create lock files. It stores no jobs or input files. In Rust use `program.run_inputs(reader, expected.as_ref(), JsonIntegers::QuoteWide)` with `expected: Option<InputSha256>`. For files use `--manifest` for separate results or [`--parts`](#one-report-across-files) for a single ranking.

### Check and run independent scripts

Which tool uses the most units after refunds? Which takes the most time? Mixing up these two valid scripts sends the reviewer to the wrong tool. Check both plans in one call, then run them in one more call.

```sh
python3 - <<'PY'
import hashlib, json, pathlib, subprocess, tempfile

approved = {"net": "units", "time": "duration_ms"}
rules = [dict(id=name, script=f"jsonl.sum_by(.tool,.{column},1)")
         for name, column in approved.items()]

def call(args, items):
    wire = json.dumps(items).encode()
    return json.loads(subprocess.check_output(cmd + args, input=wire))["items"]

with tempfile.TemporaryDirectory() as home:
    cmd = ["./target/release/mica", "--home", home, "--quote-wide-ints"]
    pins = call(["check", "--scripts", "--pin"], rules)
    raw = pathlib.Path("examples/usage.jsonl").read_bytes()
    jobs = []
    for rule, pin in zip(rules, pins, strict=True):
        want = dict(sum_by="tool", value=approved[rule["id"]], limit=1, wait=False)
        if pin["id"] != rule["id"] or pin["plan"] != want or pin["output_integers"] != "quote_wide":
            raise ValueError(rule["id"])
        jobs.append(dict(rule, program_sha256=pin["program_sha256"],
                         jsonl=raw.decode(), input_sha256=hashlib.sha256(raw).hexdigest()))
    reports = call(["run", "--scripts"], jobs)
    if [item["id"] for item in reports] != list(approved):
        raise ValueError("unexpected report IDs")
    for item in reports:
        print(item["id"], item["summary"]["top"][0])
PY
```

The two leaders are `lint` with 9 net units and `build` with 200 ms. Use each complete `summary` for its own decision. These two reports read the same bytes independently.

* **Check.** Give `check --scripts` an array of objects with unique `id` and source text in `script`. Each can include `args` (an array of `name=value` strings) and `fields` (the same text as `--fields`). The optional `same_plan` is a [trusted script](#check-a-rewrite-against-a-trusted-script) for that entry. Supply its own string array `same_args` when needed. Only inline values are available here. Omit both fields when running the pinned program. Each `items` entry has an `id` and `plan`. Add `--pin` for the same `program_sha256` and `output_integers` as a single [pinned check](#run-the-exact-program-the-host-checked). Check the plan and IDs against the host's intent before approving. Scripts may include selections or waits at check time.
* **Run.** For synchronous reports, add the original UTF-8 input as a `jsonl` string per entry. Optional `program_sha256` and `input_sha256` check that entry's binding and raw input. To protect the IDs, order and complete set of entries across a handoff, pass `--input-sha256` with the independently approved digest of the entire encoded array. Use the same integer mode for both calls. Preserve large integers as [original text](#passing-large-integers-between-languages) before forwarding.
* **One rule, several inputs.** When the host builds the batch, it can use `check --pin` once for a rule it approves for all those inputs. Reuse the pin only for the same source, field declaration, arguments, trusted reference and its arguments, and integer output mode. For example, approve limits of 50 and 80 separately even when the script text is identical. Keep each execution ID, input digest and position in the approved array. Check every entry in a batch received from another party.
* **Reuse.** `scripts_compiled` counts distinct pairs of script text and field declaration within this call, including `same_plan` references. During a batch check Mica keeps a template only until its last use. If the same source appears first as a reference and later as a candidate, each use binds its own arguments. The host receives the complete array only after the final check succeeds. Entries without parameters can share a read-only plan. In a single execution array, entries with parameters can also share one when the program digest, script text, field declaration and ordered argument strings all match. Each entry supplies its own arguments and input. Changing even one argument requires a separate binding. Mica checks all bindings and supplied digests before scanning any rows, then runs in order with one scan slot. `input_scans` counts one scan per entry. For a single bound rule use [`--inputs`](#separate-reports-from-memory) to reuse identical inputs. Neither mode creates stored jobs.
* **Choose the matching command.** To check that a selection preserves downstream matches, use `check --from-select ... --preserve-matches` with one consumer script. To approve a producer for a merge, use `run --partials ... --from-partials ...`. The output options `--summary-text`, `--rankings` and `--allow-select` require `--session`. Incompatible modes fail before Mica reads the input.
* **Limits.** Use the same IDs and limits as `--inputs` (1–100 entries, 256 KiB for the whole array). Each script is at most 4,096 bytes and each full report at most 8 KiB. No `@report` lookup, file input, `--top-only` or partial results. Any failure leaves stdout empty. Compilation and row errors include the script ID.
* **Hosts.** Rust exposes `mica_runtime::check_scripts(reader, integers, pin)` and `mica_runtime::run_scripts(reader, expected.as_ref(), integers)` with `expected: Option<InputSha256>`, both returning JSON bytes. In a live MCP session, check each script with `mica_check`. Keep [batch submission](#submit-a-batch) for stored jobs that share one program.

### Verify a forwarded batch

Two rounds can reuse the same IDs and rule. Raising the first build charge from 6 to 8 changes the net usage leader from `lint` (9) to `build` (10). The previous reply would still pass checks on IDs and scan counts. Before sending work through a queue or another language, keep the approvals independently. Verify the complete reply before assigning a review.

```sh
python3 - <<'PY'
import hashlib, json, pathlib, subprocess, tempfile
from examples.report_session import decode_reply, read_batch

rule = "jsonl.sum_by(.tool,.units,1)"
raw = pathlib.Path("examples/usage.jsonl").read_text()
jobs = [dict(id="before", jsonl=raw),
        dict(id="after", jsonl=raw.replace('"units":6,', '"units":8,'))]
wire = json.dumps(jobs).encode()
array = hashlib.sha256(wire).hexdigest()

with tempfile.TemporaryDirectory() as home:
    cmd = ["./target/release/mica", "--home", home]
    pin = decode_reply(subprocess.check_output(cmd + ["check", "--pin", "-e", rule]))
    if pin["plan"] != dict(sum_by="tool", value="units", limit=1, wait=False):
        raise ValueError("unexpected rule")
    program = pin["program_sha256"]
    reply = subprocess.check_output(cmd + [
        "run", "--inputs", "--receipts", "-e", rule,
        "--program-sha256", program, "--input-sha256", array
    ], input=wire)

items = decode_reply(read_batch(reply, array, program))["items"]
if [r["id"] for r in items] != ["before", "after"]:
    raise ValueError("unexpected batch order")
for r in items:
    print(r["id"], r["summary"]["top"][0])
PY
```

* **One program.** `run --inputs --receipts` requires `--program-sha256` and `--input-sha256`. The second covers the actual array bytes, including IDs, order, original inputs and any final newline. Identical inputs share one scan. Mica checks every supplied input digest. Within this array a later copy can reuse a check only if both the original bytes and the supplied digest match. Different line endings mean different inputs. For example, two IDs with identical bytes produce one scan and two results. Check the IDs and order in `items`. The `input_scans` count measures work and can be smaller than the number of results.
* **Many programs.** `run --scripts --receipts` requires `--input-sha256` and a `program_sha256` per entry. For the [script list above](#check-and-run-independent-scripts), use `read_batch(reply, array)`. The approved array already contains the program pins. Both forms also accept individual `input_sha256` values. Mica checks all programs and supplied input digests before scanning. Any failed entry withholds the entire batch.
* **Forwarding.** The envelope contains only `batch_text` and `batch_sha256`. The text preserves the ordinary UTF-8 batch result including its final LF. The [Python reader](examples/report_session.py) returns the original bytes. In [JavaScript](examples/review.mjs), `verifiedBatchText(reply, array, program)` takes the parsed envelope and returns the text. Omit the third argument for a script list. Forward the text without re-encoding the inner numbers. To read amounts in JavaScript, approve `--quote-wide-ints` up front and use `BigInt` for wide integers.
* **Independent check.** Encode `["mica/batch/v1",arrayDigest,programDigestOrNull,textDigest]` as compact JSON without spaces or a trailing newline. Each digest is lowercase SHA-256 hex. SHA-256 of those UTF-8 bytes must equal `batch_sha256`. Use the array digest and fixed program pin kept before dispatch. This detects mix-ups and conversions. It does not authenticate a sender or prevent replay of an identical request. Include a round in the IDs if attempts must be distinct.
* **Choosing a path.** Rust hosts use `Program::run_inputs_with_receipt` (after `Program::compile_with_digest` or `ReportTemplate::bind`) or `run_scripts_with_receipt`. Recover the bytes with `verify_batch_receipt(reply, &array, Some(&program))` or `verify_batch_receipt(reply, &array, None)`. MCP hosts can also approve each program with `mica_check`. Ordinary arrays save escaping and hashing when consuming trusted local output directly. For incremental delivery use [session receipts](#reuse-a-program-between-requests).

### Reuse a program between requests

A host checking one build at a time can choose the next input after reading the current result. Start one process. Send a complete JSON object on each line, flush the request and read one newline-terminated reply. Close stdin after the last request and check the exit status.

```sh
printf '%s\n' \
  '{"id":"initial","jsonl":"{\"extension\":\"js\",\"bytes\":4096}\n"}' \
  '{"id":"grown","jsonl":"{\"extension\":\"js\",\"bytes\":8192}\n"}' |
  ./target/release/mica run --session -e 'jsonl.at_least(.bytes,8192)
jsonl.count_value(.extension,"js")'

python3 examples/report_session.py
```

The first command returns `initial` with `summary.matched` equal to 0, then `grown` with 1. The [Python host](examples/report_session.py) checks two limits up front and visits the lower one only after the grown build needs review. Expect `["clear", "review", "split"]`. A host that already has a function for this decision can call it directly.

Keep the program and input digests from approval time under each request ID. The Python helper accepts a pair or a two-element JSON array, for example `approvals={"grown": [program, input_digest]}`. With `run --scripts`, pass this map to `report_session` and call `report("grown", raw, script=rule)`. The helper supplies the approved program digest and starts Mica only when the first request passes the approval check. A missing approval, incomplete pair, changed input or conflicting explicit digest raises `RequestNotSent` before sending. Mica still checks the actual script and arguments. For a fixed rule pass `--program-sha256` at startup. When reading a forwarded reply, pass the saved pair to `read_report`. Omitting the pair selects the plain reply format.

The Python host checks each encoded request before writing it. An invalid or reused ID, a line over 256 KiB including the newline, or a full session of 100 requests raises `RequestNotSent` (a subclass of `ValueError`) locally. These requests never reach Mica. Count every request sent, including those that returned an error. The helper does not restart the session or retry.

The Python host rejects duplicate object fields before using a reply, including inside a ranking. A message containing both `"groups":4` and `"groups":3` cannot tell the host whether three review slots suffice. For a batch, verify the receipt with `read_batch` and decode its original bytes with `decode_reply`.

Mica emits integers as JSON numbers or decimal strings. The Python reader decodes UTF-8 and rejects fractional or exponent notation and nonfinite numbers before converting them to floats. A relay that writes `9007199254740993.0` can make a peak above `9007199254740992` look equal to the limit. Keep the original integer token or use [quoted wide integers](#passing-large-integers-between-languages). If a relay already rounded the value and wrote a different integer, the reader cannot recover it.

* **Fixed rule.** Supply a script file or `-e`. The CLI compiles the script and binds the command-line arguments once. Use `--program-sha256` to require the [approved program](#run-the-exact-program-the-host-checked). Each request is one [inline input](#separate-reports-from-memory) with `id`, `jsonl` and optional `input_sha256`. It cannot change the rule.
* **Changing rules.** With `run --scripts --session`, send one [script entry](#check-and-run-independent-scripts) per line, including `script`, the full set of `args` when needed and the original `jsonl`. The process retains the last compiled template for the exact source and field declaration. For a script without parameters, the session or array can reuse the verified program digest for that template and output mode. Mica checks every binding and each supplied `program_sha256` and `input_sha256`. No request inherits arguments or approval from a prior one. Keep approved digests with the host and send only reviewed rules.
* **Forwarding or retrying.** An ID can recur after restart. Add `--receipts` to require `input_sha256` on every request and either `--program-sha256` at startup or `program_sha256` on each script. Each success includes both verified digests in lowercase alongside `id` and the result. Errors still carry only `id` and `error`. Before using any result, compare all three identifiers with a copy kept at approval time. In the example, the original and grown inputs each have six rows and 303 bytes. An old reply under the same ID could clear the grown build. The two digests identify the program and input. They do not authenticate the reply or check changes to the summary. Use a trusted channel and [forward the exact report](#forward-the-exact-report) when its bytes matter.
* **Delivery.** Check the expected `id`. By default expect `summary` or `error`. If the host explicitly [allows selections](#forward-selected-rows-in-a-session), a successful selection returns `jsonl` instead of `summary`. A rejected rule, changed digest, bad row or oversized summary produces an error for that ID. The error replaces the entire reply, including any receipt fields. Independent requests can continue with new IDs. An error never means zero matches. A normal EOF returns status 0 for all successes or 2 for any rejected requests. A malformed envelope, duplicate ID, missing final newline or I/O failure stops the session with status 1. Earlier complete replies stand. Treat missing or incomplete replies as unresolved. For a single all-or-nothing delivery, keep the array form of `--inputs` or `--scripts`.
* **Scope.** Use 1–100 unique IDs as for `--inputs`. Each encoded line including its newline can be up to 256 KiB. Send the original UTF-8 text before any number conversion. Use [quoted wide integers](#passing-large-integers-between-languages) where needed. Each synchronous report has its own scan and 8 KiB limit. The CLI releases its scan slot before writing each reply or waiting for the next line. It can keep one unlocked file open. Each request checks that the first slot still names the same unchanged file before reusing it and must acquire its own lock. It saves no jobs. `--input-sha256` for the whole stream, `--top-only`, waits and input lists are unavailable. In Rust reuse a `Program` or bind a `Template` directly. For stored jobs over MCP use `mica_check` and `mica_submit`.

### Keep the group count with a short ranking

When the next decision depends on whether a ranking covers all qualifying keys, `run --session --rankings` returns the request ID, `groups` and `top`. Here the winner stays the same while the second response leaves a tool out.

```sh
printf '%s\n' \
  '{"id":"a","jsonl":"{\"tool\":\"lint\",\"units\":9}\n"}' \
  '{"id":"b","jsonl":"{\"tool\":\"lint\",\"units\":9}\n{\"tool\":\"test\",\"units\":5}\n"}' |
  ./target/release/mica run --session --rankings -e 'jsonl.sum_by(.tool,.units,1)'
```

```jsonl
{"id":"a","groups":1,"top":[{"key":"lint","sum":9}]}
{"id":"b","groups":2,"top":[{"key":"lint","sum":9}]}
```

* The full report must still pass every check and fit within 8 KiB. For a single list, compare `groups` with the length of `top`. To stop before delivery, [bound the qualifying groups](#check-the-number-of-qualifying-groups) in the script. A group count cannot tell you about unreceived input. For overall changes or the filters and bounds used, request the full summary.
* Use a fixed rule or `--scripts`. `--receipts` adds the checked program and input digests. Keep errors distinct from empty rankings. Use `quote_wide` before sending to a binary64 host. `--rankings` cannot be combined with `--allow-select`, `--summary-text` or `--top-only`. Stored jobs over MCP retain their full summaries.
* Across [91 practice inputs](tests/readme.py) with the same `task.variant` IDs, complete session replies used 19,837 bytes and rankings used 8,840 bytes. Adding both receipts to rankings took 23,946 bytes. These counts include envelope fields and line endings. They exclude request bytes and say nothing about model billing.

### Forward the exact report

A host reviews a bill if the total exceeds 9,007,199,254,740,992 units. The two input amounts below fit in a JavaScript `Number`. Their sum is one unit over the limit. If a relay reads the ordinary numeric `summary` and writes it back, the receiver can see a total exactly at the limit and skip review.

```sh
printf '%s\n' '{"id":"bill","jsonl":"{\"tool\":\"build\",\"units\":9007199254740991}\n{\"tool\":\"build\",\"units\":2}\n"}' |
  ./target/release/mica run --session --summary-text \
    -e 'jsonl.sum_by(.tool,.units,1)'
```

Parse the outer line. Forward the UTF-8 bytes of `summary_text`, including the final LF. They match the full output of `run` for the same program, input and integer mode. A Python receiver can use `json.loads(raw)["top"][0]["sum"]` to recover `9007199254740993`. A relay that parses the inner text with `JSON.parse` can still round the number.

* **Choose the format.** When the receiver needs to read the integers in JavaScript, [quote wide integers](#passing-large-integers-between-languages) at approval time. To forward an already approved numeric report or compare a stored byte digest, use `--summary-text`. It changes only the session envelope. Passing an untouched reply line directly also works when the receiver accepts the entire envelope.
* **Check the delivery.** With `--receipts`, check the ID and both approved digests, then compare `output_sha256` with the SHA-256 of the exact report bytes. Keep a trusted copy of the output digest before forwarding. Replacing the text and its digest together cannot be detected from that pair alone. The [Python example](examples/report_session.py) accepts `summary_text=True` and returns bytes.
* **Scope.** Fixed rules and `--scripts` both work. Expect `summary_text` in place of `summary`. Escaping the report costs extra bytes. Only [`--allow-select`](#forward-selected-rows-in-a-session) can return individual rows, always in `jsonl`. Errors still return only `id` and `error`.

### Forward selected rows in a session

A JavaScript host can forward a build number even if it cannot represent that number exactly. Start `run --session --allow-select` only when the host is authorized to receive individual rows. This also works with `--scripts` when the next request needs a different rule.

```sh
printf '%s\n' '{"id":"release","jsonl":"{\"build\":9007199254740993,\"status\":\"failed\"}\n"}' |
  ./target/release/mica run --session --allow-select \
    -e 'jsonl.select(.build:int,.status:text,"counted")'
```

Parse the outer reply once. Pass `reply.jsonl` as the next input string without parsing the rows. It keeps the original selection bytes, including the exact build number, the newline after each row and the final `["rows",1]`. Parsing the inner number as a JavaScript `Number` and writing it back would turn a failure of build 9007199254740993 into one for 9007199254740992. To read the fields in JavaScript, use [quoted wide integers](#passing-large-integers-between-languages) instead.

* The default session accepts reports only. For a selection, require `id` and `jsonl`. With `--receipts` check `program_sha256` and `input_sha256` against the approved selection, then verify `output_sha256` over the UTF-8 bytes of `jsonl`. Keep that digest separately to check the next handoff. The [Python host](examples/report_session.py) takes `allow_select=True` at startup and `select=True` per selection. Check the [two plans](#check-two-scripts-that-exchange-rows) before forwarding.
* A failed or oversized selection returns a per-request error with no rows. The complete encoded reply including the final newline must fit in 256 KiB. Check the next request's size separately. A successful plain selection may return an empty string. Use [counted output](#check-the-final-row-count) to send zero rows to a counted reader. Selections remain local to Rust or the CLI. No rows enter the job store.

### When to keep a decision

A build needs an exception review if any single JavaScript file reaches 8 KiB. Only `app.js.map` meets the size cutoff in the original inventory. Its extension is `map`, so the build clears the check. Grow `app.js` from 4 KiB to 8 KiB and the host gets a question. For an immediate decision use two lines.

```text
jsonl.at_least(.bytes, 8192)
jsonl.count_value(.extension, "js")
```

The [waiting script](examples/review.mica) checks the same condition. The host owns the input. Mica saves the summary and request ID. Each command exits normally. A later process finds the request with `pending --details`. The [local reviewer](examples/review.py) chooses to split or allow the same large file in two independent jobs. Each first `resolve` commits. Replaying the same reply returns `committed: false`. Finally `show` reads back the decision. No model or build action runs.

**If you already have the answer, call a function.** For the split case, a Python function and a single Mica command took 0.036 and 6.566 ms respectively. With recovery, five commands to submit, rediscover, resolve, replay and read took a median 35.512 ms including the retry. The repeated reply command alone took 6.181 ms. The database retained 28,672 bytes. The guarantee covers one local reply commit. The host still owns deduplication of external actions.

Run `python3 examples/review.py` to check the outcomes. Add `--measure` for the [four rounds](evidence/review.json). Inputs were prepared in advance. No human delay is included. RSS covers child processes only.

### Request a review from a short query

To wait for a reply when one tool accounts for more than half of net usage, add one line to the [share query](#compare-each-group-with-the-overall-total).

```text
jsonl.sum_by(.tool, .units, 1)
jsonl.above(share(.sum), ratio(1, 2))
await llm.analyze()
```

`await llm.analyze()` takes the current summary. It must be the final statement after grouping and all group filters. It corresponds to `a = await llm.analyze(g)` followed by `return report(run, g, a, "quote_wide")` in the full form. Only the report and recovery data are saved. The integer format stays with the report, so a reader using default settings after a restart keeps large integers exact. With empty lists the job finishes locally unless [the pooled mean changed](#compare-all-eligible-groups) or [union](#compare-groups-entering-and-leaving-a-set) membership changed. Mica makes no model call.

* **Approval.** If a short query ends with `jsonl.report("quote_wide")`, replace that line with the wait. Rows from `select` cannot cross a wait. Check `wait: true` and `output_integers: "quote_wide"` with `check` or `mica_check`. Changing the spelling requires fresh program and request approvals. `run` and synchronous Rust programs reject waits. Rust hosts can predict requests with `RequestPlan::compile_with_digest`.
* **Handoff.** Use `submit --receipt-only` or `receipt_only: true` on `mica_submit` to return just `id`, `request`, `state` and `created`. This works with a single file, an ordered file list or saved partials. The full report and all checks are preserved. Use `batch` for independent files. If reviewing immediately, keep the default full response to avoid an extra read.
* **Recovery.** A receipt records the state at submission or replay. `created: false` means the job already existed. A `done` job may already have an answer. Before assigning any work, use `show ID --request REQUEST` or `mica_show` with your approved ID and request to check the current state, deadline and report. [Reply against the report you reviewed](#check-the-report-behind-a-reply). Resubmitting still checks the input.

### Reply with list positions

Suppose account `9007199254740993` ranks first by usage. The report preserves its exact digits as a string. Converting it to a JavaScript `Number` and back yields `9007199254740992`, the runner-up. Joining `["a,b","c"]` and `["a","b,c"]` with commas produces `a,b,c` for both. When the reviewer picks entries from a report, send just their positions.

```text
jsonl.sum_by(.account:int, .units, 2)
await llm.analyze("positions")
```

* Verify `wait: true`, `reply: "positions"` and `output_integers: "quote_wide"` with `check`. In a named script use `a = await llm.analyze(t, "positions")` followed by `return report(run, t, a)`. The mode must be literal. Rust's `RequestPlan::reply_mode()` returns `Some(ReplyMode::Positions)` here.
* Use strictly increasing positions starting at 1 in the delivered `summary.top` array. Ties can add a K+1st entry. For [merged rankings](#share-review-slots-across-two-rankings), count each entry once. The `sum_position` and `count_position` fields refer to different rankings. This mode excludes CI scripts and the two-array results of `separate` and `changes`.
* The CLI and MCP still take a string for `answer`, such as `"[1,3]"`. **[Check the input, deadline, full summary and reply](#check-the-report-behind-a-reply)** with the same required `job:` digest on first commit and retry. `"[]"` explicitly selects nothing and must still meet any [selection bounds](#limit-the-selected-entries). With no qualifying groups the job finishes automatically with `answer` set to `null`. Use `cancel` to cancel.

Let `approved` contain the independently saved `id` and `request` and let `client` be the [local MCP client](examples/replay.py). Once the reviewer chooses the first entry, use the [Python helpers](examples/reuse.py) to submit and retrieve it.

```python
from reuse import review_job_reply, selected_items

job = client.tool("show", **approved)
reply = review_job_reply(job, [1])
# Save reply independently for use after a restart.
client.tool("resolve", **reply)
done = client.tool("show", **approved)
account = selected_items(reply, done)[0]["key"]
```

In [Node](examples/review.mjs) use `reviewJobReply(approved, job, [1])` and `selectedItems(reply, done)`. In [Rust](src/request.rs) use `ExpectedRequest::review_job_sha256` and `selected_items(&done, &digest)`. Keep the digest you sent to check the entire list and its order on readback. Never replace it with one computed from the newly read job. The host still checks the intended choice, preserves key types and authorizes external actions separately. Keep a direct function if it already selects the original entries reliably.

**Stop older clients and back up the entire home before upgrading.** The first job that waits for positions upgrades the store to format 5 in the same transaction. Older clients will refuse to reopen it. Text jobs and reports with no qualifying groups do not trigger this upgrade. Use a separate home to keep older clients running.

### Choose entries by named keys

Suppose the reviewer already chose account `9007199254740992`, the runner-up in the [previous example](#reply-with-list-positions). Searching for it with JavaScript `Number` also matches the first account, `9007199254740993`. The resulting `[1]` is a valid position and even a matching receipt cannot catch the wrong choice. Keep the original account ID and look it up using the types in the report.

```python
from reuse import review_by_keys, confirmed_items

job = client.tool("show", **approved)
reply = review_by_keys(approved, job, [{"account": 9007199254740992}])
receipt = client.tool("resolve", **reply, confirm_review=True)
account = confirmed_items(reply, job, receipt)[0]["key"]
```

The answer is `"[2]"` and the returned account is `"9007199254740992"`. In [Node](examples/review.mjs) use `reviewByKeys(approved, job, [{account: 9007199254740992n}])`. In [Rust](src/request.rs) use `let (answer, digest) = approved.review_by_keys(&job, &[json!({"account": 9007199254740992_i64})])?;`. Pass `answer` and `digest` unchanged to `resolve` as the answer and `--review-sha256`. All three hosts perform a local lookup and send the usual positions and `job:` review.

* **Fields.** Give exactly the grouping fields in the report's `count_by`, `sum_by`, `max_by` or `group_by`, in any order. For `[.team,.tool]`, `{"tool":"b,c","team":"a"}` matches only `["a","b,c"]` even if `["a,b","c"]` also appears. After merging partials, use the final report's field names. You can [keep the original names](#keep-the-original-grouping-fields) or check the [producer's field order](#check-a-partial-report-handoff) before using `key` or `key1`, `key2` and so on.
* **Types.** Keep text unchanged. Supply signed 64-bit integers for integer keys. Node accepts safe integers and `BigInt`. Construct a wide `BigInt` directly from the original decimal digits. The helpers decode `quote_wide` strings automatically only in integer columns on the report side. They cannot recover a rounded ID.
* **Whole selection.** The keys form a set. Positions follow list order. Any missing key, duplicate, wrong field or type stops the lookup. An empty selection must still meet the [selection limits](#limit-the-selected-entries). Keep the originals until you [verify confirmation](#confirm-a-reply-without-a-second-read) or read back the completed job. Use positions directly if you already have them.

### Confirm a reply without a second read

Two independent homes can hold the same account list. One reviewer chooses `[1]` and another chooses `[2]`. The job ID, request ID and default success receipt can all match. How can a host receiving a forwarded receipt tell which answer was confirmed?

Use `approved` and `client` from [replying with list positions](#reply-with-list-positions). If you still have the full waiting job, ask `resolve` for the verified digest and skip the final `show`. Keep the original `job` and `reply` independently before submitting.

```python
from reuse import review_job_reply, confirmed_items

job = client.tool("show", **approved)
reply = review_job_reply(job, [1])
receipt = client.tool("resolve", **reply, confirm_review=True)
account = confirmed_items(reply, job, receipt)[0]["key"]
```

In [Node](examples/review.mjs) use `confirmedItems(reply, job, receipt)`. In [Rust](src/request.rs) use `approved.confirmed_items(&job, &answer, &digest, &receipt)`. All three helpers match the receipt against the saved reply and recheck the waiting input, deadline, report, positions and limits before returning entries from the original list. Stop on a mismatch. If you only kept the reply, use `show` and `selected_items` as before.

* **Requesting confirmation.** Add `--confirm-review` alongside `--review-sha256` on CLI `resolve` or pass `confirm_review: true` over MCP. This requires `review_sha256`. Success normally returns `id`, `state` and `committed`. Confirmation adds `review_sha256` with lowercase hex digits. Positions still require `job:`. Text replies can request confirmation too. The [digest format](#check-the-report-behind-a-reply) determines what is checked.
* **Retrying.** The first commit returns `committed: true`. Replaying the same answer returns `committed: false`. Both can confirm the digest checked on that call. You can request confirmation on a retry even if you skipped it earlier. It cannot establish which checks ran on the first submission. Only accept receipts from the intended runtime. Keep the original answer and digest independent of the receipt. Authorize and deduplicate external actions separately.

### Limit the selected entries

Give a reviewer 12 KiB of cache space and let them choose file types from the [build inventory](examples/files-grown.jsonl). [`top(.sum)`](#check-totals-for-the-final-list) checks the entire shortlist. To constrain the entries the reviewer actually picks, use `selected(.sum)`.

```text
jsonl.sum_by(.extension, .bytes, all)
jsonl.require_range(selected(.sum), 0, 12288)
await llm.analyze("positions")
```

[Positions](#reply-with-list-positions) `[1,2]` pick `js` and `map`, totaling 18,432 bytes. `resolve` refuses that reply. An unexpired job keeps waiting. Review `[1,3]` against the original report instead. The `js` and `css` files total 12,224 bytes and fit. With refunds, a subset can even cost more than the net total of all candidates. You can check both.

To cap a rollout at 10% of all current traffic, exclude sites that would exceed the cap individually, then apply the same cap to the reviewer's choice.

```text
jsonl.sum_by(.site, .bytes, all)
jsonl.at_most(share(.sum), ratio(1, 10))
jsonl.require_range(share(selected(.sum)), 0, ratio(1, 10))
await llm.analyze("positions")
```

Four sites have 450359962737050, 450359962737049, 1 and 8106479329266889 bytes. The last site drops out but still contributes to the denominator of 9007199254740989. The first two total 900719925474099. Floating-point division can yield 0.1. The exact upper bound is 900719925474098, so `[1,2]` exceeds it and `[1,3]` fits.

* **Declare the checks** after all group filters and before `await llm.analyze("positions")`. Use `selected(.sum)`, `selected(.count)`, `share(...)` of either, or the [combined mean](#check-the-combined-mean). Count adds the entries' `count` values. Two selected groups with three calls each contribute six calls. [Shares](#compare-each-group-with-the-overall-total) use totals before group filtering. Both endpoints are inclusive and accept parameters.
* **Approve and resume.** Verify `reply: "bounded_positions"` and `require_selected` with `check`. Rust hosts can inspect `RequestPlan::reply_mode()` for `ReplyMode::BoundedPositions` and read `selected_ranges()`. Read `summary.require_selected`. With shares, `summary.selected_limits` also gives the effective integer intervals for sums and counts. A mean keeps its original bounds because its denominator depends on the reply. Both require a [`job:` review](#check-the-report-behind-a-reply). Retry unchanged. Recompute the review digest if the selection changes. For an independent JavaScript check, convert **each** amount to `BigInt` before adding.
* **When to stop.** No qualifying groups means automatic completion with a `null` answer. With candidates, submission fails if an integer interval is empty or lies entirely outside the range of available counts, positive amounts or refunds. Mica does not search every combination. It checks the actual choice at reply time. An explicit `[]` contributes zero sum and count. It must satisfy all bounds and cannot meet a mean check.

### Check the combined mean

Suppose the files selected for a cache must average at most 3,000 bytes. In the [file list](examples/files-grown.jsonl), entry 2 has two JS files totaling 10,240 bytes. Entry 4 has one 380-byte SVG file. Averaging the two group means gives 2,750 and would approve the selection. Across the three files, 10,620 ÷ 3 = 3,540, which exceeds the limit.

```text
jsonl.group_by(.extension, .bytes, .count, all)
jsonl.require_range(selected(.mean), 0, 3000)
await llm.analyze("positions")
```

Replying `[2,4]` leaves the job waiting. With `[1,4]` the CSS and SVG files total 2,364 bytes, averaging 788 bytes per file. The host can submit the new selection after reviewing it.

Failure rates also depend on the original denominators. Take three routes with `(failed, calls)` totals of `a (10000000, 1000000051)`, `b (10000001, 1000000050)` and `c (0, 1)`. The full list meets the cap. For the first two routes alone, `20000001/2000000101` exceeds the cap by one unit in the cross products. JavaScript `Number` division gives the same value for both rates.

```text
jsonl.require_range(.failed, 0, .calls)
jsonl.group_by(.route, totals(.failed, .calls), .count, all)
jsonl.require_range(top(.mean), 0, ratio(20000000, 2000000001))
jsonl.require_range(selected(.mean), 0, ratio(20000000, 2000000001))
await llm.analyze("positions")
```

* **Calculation.** `top(.mean)` checks the final list before delivery or waiting. It works with synchronous reports too. `selected(.mean)` applies only to position replies. Both divide the combined `sum` by the combined `count` and compare by integer cross multiplication. Use `group_by` with observation counts, including `indicator` or `totals`. `count_if` changes the denominator and cannot supply a mean. Use `merged` to count each key once across two rankings. A mean cannot be wrapped in `share`.
* **Limits.** Both endpoints are inclusive. Use signed 64-bit integers or `ratio` with a signed 64-bit numerator and a denominator from 1 to 4,294,967,295. Both accept parameters. For `indicator` stay within 0 to 1. An empty list fails `top(.mean)`. With selection checks alone, no candidates means automatic completion. If all candidates fall below the minimum or all exceed the maximum, submission fails before waiting. An explicit `[]` has no mean. Use `cancel` to decline.
* **Approval.** Check `mean` in `require_top` or `require_selected`. Exhaustive Rust matches on `TopRange` must handle `TopRange::Mean`. A full report with a list mean includes `top_sum` and `top_count`. The sum can exceed signed 64-bit range and wide integers travel as decimal strings. An additional check on `top(.sum)` or its share still requires a signed 64-bit sum.

### Pick up a reply after a restart

In the full form with named variables, replace the final `return` with these two lines to hand the summary to the caller. An empty ranking skips review unless [the pooled mean changed](#compare-all-eligible-groups) or [union](#compare-groups-entering-and-leaving-a-set) membership changed. The caller chooses whether to consult a person, a rule or a model.

```text
reply = await llm.analyze(counts)
return report(run, counts, reply)
```

![Mica — small scripts for agents. At restart, 37 jobs are complete and 63 are waiting.](docs/assets/restart.svg)

The following CI demo saves 37 replies, exits normally and retries all 100.

```sh
python3 examples/replay.py
```

```text
Submit    100 jobs  /  4 scan slots
Stop      37 committed  /  clean exit
Restart   37 preserved  /  63 waiting
Replay    100 replies  /  63 new commits  /  0 duplicate commits
Finish    100 done  /  0 waiting
```

[Read the demo](examples/replay.py) · [Recorded output](evidence/replay.txt) · [Check the recovery test](tests/acceptance.py)

The demo creates a temporary database and 100 job IDs from one tiny fixture. The four slots are the initial grant. The calling thread scans that single file once. The demo removes its input copy, saves 37 replies and closes the server's standard input.

The client allows five seconds in total for the reply pipe to close and the server to exit. It rejects extra output after the last reply or a nonzero exit status. After a clean exit, it starts a second process and checks **which IDs** commit on replay. The temporary directory is cleaned up on exit.

See [100 independent reports](#100-independent-reports) to check that each reply reaches the right job.

**Should the caller regenerate all 100 replies?** [Check what is still waiting](#resume-only-the-remaining-jobs) before computing a new answer. A local replay can be free of duplicate commits even when the caller did the same work twice.

**What if the process exits unexpectedly?** A separate v0.3.1 [storage trial](scripts/storage_trial.py) tested a failed database write and an abrupt exit. The [recorded run](evidence/storage.json) recovered the 37 committed answers, retried the remaining 63 and verified every answer. The quickstart runs only the clean restart.

The guarantee covers committed answers in one local database. Your caller still owns model requests, retries, billing and any side effects outside Mica.

### Check the report behind a reply

A host receives the right billing report. Converting `"9007199254740993"` to a JavaScript `Number` and back to text routes the review to the adjacent account. The job and request IDs still match. Two builds can even have identical file rankings. Checking `top` alone misses a change to the build ID in a filter.

Have the reviewer compute `review_sha256` from the report used for the decision and send it with the reply. This example uses Node and the [host helper](examples/review.mjs). Each CLI call starts a fresh process.

```sh
REVIEW_HOME=$(mktemp -d)
./target/release/mica --home "$REVIEW_HOME" init >/dev/null
cat >"$REVIEW_HOME/inputs/charges.jsonl" <<'DATA'
{"account":9007199254740992,"units":7}
{"account":9007199254740993,"units":8}
DATA
cat >"$REVIEW_HOME/review.mica" <<'MICA'
jsonl.sum_by(.account:int, .units, 1)
await llm.analyze()
MICA
node --input-type=module - "$REVIEW_HOME" <<'JS'
import {execFileSync} from "node:child_process";
import {reviewJobReply} from "./examples/review.mjs";
const home = process.argv[2];
const mica = (...args) => JSON.parse(execFileSync("./target/release/mica", ["--home", home, ...args]));
const ticket = mica("submit", "bill", "charges.jsonl", "--script", home + "/review.mica", "--receipt-only");
const job = mica("show", ticket.id, "--request", ticket.request);
const [item] = job.summary.top;
const reply = reviewJobReply(ticket, job, "Review account " + item.key);
const args = ["resolve", reply.id, reply.request, reply.answer, "--review-sha256", reply.review_sha256];
console.log(reply.answer, mica(...args).committed, mica(...args).committed);
JS
```

Expect `Review account 9007199254740993 true false`. The first call commits. The second confirms the same reply was already saved. Insert `item.key = String(Number(item.key));` before building `reply` and the check fails, leaving the job waiting. Stop dispatch and check the original. Keep the exact reply and digest together for retries.

A job merging [numbered segments](#check-intervals-across-parts) can supply the last offset for the next read. If `job.input.coverage.last` is `"9007199254740995"`, compute `BigInt(job.input.coverage.last) + 1n` to resume at `9007199254740996`. A relay that converts the offset to `Number` and back to text causes the host to resume at `9007199254740997`, skipping one record. The full summary survives unchanged. Use `reviewJobReply` to catch the altered input before committing.

* **Reviewer.** Match `id` and `request` against the independently approved receipt. For MCP pass the result of `reviewJobReply` to `mica_resolve`. In Rust use [`ExpectedRequest::review_job_sha256`](src/request.rs). Read older jobs containing wide integers with `--quote-wide-ints` or an exact integer parser.
* **Include the source.** Compute SHA-256 over `[id,request,input,expires_at_ms,summary,answer]`. Send `job:` followed by the 64 hex digits. Use the public `input` from that waiting job, which can be a filename, an ordered file list or an object with partial job IDs. Substituting the original submission manifest can change the digest. Use `null` for a missing deadline.
* **Summary alone for text replies.** The original `reviewReply` and `ExpectedRequest::review_sha256` use `[id,request,summary,answer]` and send 64 hex digits. They leave the reviewed source and deadline unchecked.
* **Both formats.** Use compact UTF-8 JSON. Sort object keys recursively in ascending order. Preserve array order, use [`quote_wide`](#passing-large-integers-between-languages) and retain non-ASCII characters. Omit the trailing newline. Whitespace and line breaks inside the answer count. For stdin use `printf '%s' "$answer"`.
* **Scope.** `--review-sha256` is optional for text. [List positions](#reply-with-list-positions) require a `job:` digest. Mica checks any supplied digest on first commit and retry. Compute it on the copy actually reviewed and resend it unchanged. This cannot catch incorrect arithmetic or a wrong choice made from an intact job. Authorize and deduplicate external work separately.

## Triage your first run

**Which failure repeats most often? Which one costs the most test time?** The [six-row fixture](examples/ci.jsonl) gives different answers.

Run the following blocks in order in the same shell. The helper points every command at a fresh directory. Keep the printed path if you want to inspect the database later.

```sh
MICABIN=./target/release/mica
MICA_HOME=$(mktemp -d)
mica_demo() { "$MICABIN" --home "$MICA_HOME" "$@"; }
mica_demo init
cp examples/ci.jsonl "$MICA_HOME/inputs/"
mica_demo submit demo ci.jsonl
```

Look for `"state":"waiting"`, a `request` key and `summary.top`. Four failures fall into three groups.

| Failure signature | Failures | Total time |
| --- | ---: | ---: |
| `cache-timeout` | **2** | 1,560 ms |
| `db-unavailable` | 1 | **2,100 ms** |
| `fixture-missing` | 1 | 41 ms |

The submit process has already exited. Read the saved request, supply a conclusion and deliberately send it twice.

```sh
REQUEST=$(mica_demo show demo | python3 -c 'import json,sys; print(json.load(sys.stdin)["request"])')
ANSWER='Check cache-timeout first. It failed twice.'
mica_demo resolve demo "$REQUEST" "$ANSWER"
mica_demo resolve demo "$REQUEST" "$ANSWER"
```

```json
{"committed":true,"id":"demo","state":"done"}
```

```json
{"committed":false,"id":"demo","state":"done"}
```

The second attempt succeeds without another write to the answer. A different answer for the same completed request returns a conflict.

Now rank the same input by cumulative time. [This script](examples/summary.mica) can finish locally, so the job goes straight to `done` with `db-unavailable` first.

```sh
mica_demo check examples/summary.mica
mica_demo submit slow ci.jsonl --script examples/summary.mica
```

### Can one scan answer both questions?

**Five tests fail twice. A sixth fails once and takes 8,000 ms.** The most frequent group in [these 11 rows](examples/rare-failure.jsonl) is `cache-timeout` after breaking ties by name. It took 413 ms in total. The default top five omit `schema-migration`, the group with the highest total.

Use [leaders.mica](examples/leaders.mica) to keep both answers. Pass the script source to MCP, or pass `--script examples/leaders.mica` to `submit` or `batch` with a fresh job ID.

```text
rows = ci.read(run)
failed = ci.failed(rows)
evidence = ci.leaders(failed)
decision = await llm.analyze(evidence)
return report(run, evidence, decision)
```

With `order: "count_and_duration"`, the first entry in `summary.top` wins by count and the last by total duration. One entry means the same group wins both. Each ranking breaks ties by ascending signature. No matches yield an empty list and skip the wait. The operation accepts one stream, with no K argument. Use `ci.failed` to count failures only.

**When is this useful?** A [50-report comparison](evidence/leaders.json) recovered the summaries after a clean restart without the inputs. For each report, the client picked both winners from the visible groups and compared them with an independent full count. One report had no failures. The cases deliberately include ties and outliers.

| Saved evidence | Both answers correct | Scans | Summary bytes |
| --- | ---: | ---: | ---: |
| Top 5 by count | 24 / 50 | 50 | 17,188 |
| Top 20 by count | 43 / 50 | 50 | 44,626 |
| Top 20 by total duration | 44 / 50 | 50 | 44,860 |
| First by count and first by time, separate jobs | 50 / 50 | 100 | 15,117 |
| `ci.leaders`, one job per file | 50 / 50 | 50 | 10,206 |

The two complete methods read 307,260 and 153,630 input bytes, respectively. One pass saved 32.5% of the summary bytes but dropped all runners-up. With a single group, the longer order name alone costs 13 extra bytes over `ci.top`. Choose the ranking that fits your question.

After `cargo build --offline --locked --release --bin mica --example control`, run `python3 examples/leaders.py`. The [driver](examples/leaders.py) also verifies 100 different replies across a clean restart using four scan slots. These are exact counts on synthetic reports. Diagnosis quality and model costs remain unmeasured.

### Which single failure took the longest?

Two reports can have identical counts and totals, even when the slowest failure changes. Try the [maximum-duration script](examples/peak.mica) on these two three-row inputs.

| Input | `compile` runs | `publish` run | Highest total | Longest single run |
| --- | ---: | ---: | --- | --- |
| [steady.jsonl](examples/steady.jsonl) | 60 + 60 ms | 80 ms | compile · 120 ms | **publish · 80 ms** |
| [burst.jsonl](examples/burst.jsonl) | 99 + 21 ms | 80 ms | compile · 120 ms | **compile · 99 ms** |

```sh
cp examples/steady.jsonl examples/burst.jsonl "$MICA_HOME/inputs/"
mica_demo submit steady steady.jsonl --script examples/peak.mica
mica_demo submit burst burst.jsonl --script examples/peak.mica
```

`ci.by_max_time(failed, 1)` ranks signatures by their longest matching run. The winning group still has a count and a total in `duration_ms`. Only this ranking adds `max_duration_ms`. With one group returned, the compact summaries here take **173 and 174 bytes**, compared with **149 bytes** each for `ci.by_time(failed, 1)`. A maximum alone tells you neither the cause nor how often that peak occurred.

### Which test took at least 80 ms more than once?

Two tests in the [six-row report](examples/latency.jsonl) each failed three times, spent 180 ms in total and peaked at 90 ms. Look at the individual runs. `auth` took 90, 45 and 45 ms. `cart` took 90, 80 and 10 ms. Only **cart** reached 80 ms twice.

```sh
cp examples/latency.jsonl "$MICA_HOME/inputs/"
mica_demo submit latency latency.jsonl --script examples/latency.mica
```

The [script](examples/latency.mica) filters with `ci.at_least_ms(failed, 80)` before counting. Exactly 80 ms qualifies. The leading group is `cart` with two matches totalling 170 ms. The summary saves `min_duration_ms`, so a reader can interpret the count after a restart. Here the compact summary takes 212 bytes, compared with 192 for all failures.

Use this filter when elapsed time matters. A fast failure can still break the build. A slow run alone cannot establish that a timeout occurred.

### Two failures out of how many runs?

Both tests failed twice, took 80 ms in failed runs and peaked at 50 ms. Swap which test passed twice and which skipped twice, and all three earlier rankings stay the same. The [failure-rate script](examples/rate.mica) distinguishes the two reports in one pass.

| Report | `auth` failures / attempts | `cart` failures / attempts | Highest observed rate |
| --- | ---: | ---: | --- |
| [auth-passed.jsonl](examples/auth-passed.jsonl) | 2 / 4 | 2 / 2 | **cart** |
| [cart-passed.jsonl](examples/cart-passed.jsonl) | 2 / 2 | 2 / 4 | **auth** |

```sh
cp examples/auth-passed.jsonl examples/cart-passed.jsonl "$MICA_HOME/inputs/"
mica_demo submit rate-a auth-passed.jsonl --script examples/rate.mica
mica_demo submit rate-b cart-passed.jsonl --script examples/rate.mica
```

Use `ci.by_failure_rate(rows, 2)` directly on `ci.read`. Applying `ci.failed` first would drop passes, so the planner rejects it. The rate is `count / attempts`. Only passes and failures count as attempts. Mica compares the fractions exactly and retains the denominator. A test that failed twice in two tries still has only two observations.

For this ranking, `failed_only: false` means the input stream was unfiltered. The report counts failures in `matched` and signatures with failures in `groups` before taking the top K. Each group's `duration_ms` covers failed runs only. No failures means an empty list and no wait. With two groups here the compact summary grows from 190 bytes for `ci.top(failed, 2)` to 224 bytes for the rate.

### Current failure streaks

**Which tests still need attention?** In [this report](examples/auth-passed.jsonl), `auth` fails twice and then passes. `cart` fails twice and is skipped. The [streak script](examples/streaks.mica) keeps only `cart`, with two failures totalling 80 ms. Swap lines 3 and 4. The counts, failure rates and cumulative times stay the same, but now `auth` ends with one 50 ms failure.

```text
rows = ci.read(run)
open_failures = ci.failure_streaks(rows, 5)
decision = await llm.analyze(open_failures)
return report(run, open_failures, decision)
```

Use this only when file order reflects execution order for each signature and the same signature identifies the same test. Mica cannot infer retry order from a merged report. For historical failures or unordered events, keep the default script.

A failure adds one to the current streak and adds its duration. A pass removes that signature. A skip changes nothing. Read directly from `ci.read` so the scanner sees every pass. With `order` set to `failure_streak`, `matched` counts failures in the remaining streaks and `groups` counts those streaks before taking the longest K. Ties use ascending signature order. If all streaks end, the job finishes without waiting. Up to 2,048 streaks may be open at a time.

| Same 100 reports | Correct set of still-failing tests | Jobs waiting | Waiting summary bytes | All summary bytes |
| --- | ---: | ---: | ---: | ---: |
| Default, all historical failures | 81 / 100 | 84 | 13,656 | 15,176 |
| Current streaks | 100 / 100 | 75 | 12,600 | 15,225 |

The [independent client](examples/streaks.py) kept the last executed status for each test. It also flagged 75 reports. The two test names always fit in the top five. Each had ten histories, covering every pair of pass, fail and skip plus fail → pass → fail. In these [synthetic results](evidence/streaks.json), nine reports no longer needed a reply. Keeping all summaries cost 49 extra bytes. The streak batch used four scan slots and peaked at 4.609 MiB RSS on macOS arm64. No model was called.

Run `python3 examples/streaks.py` after building. The driver removes its input copies, saves 37 replies, reopens the store and replays 75 distinct replies. It checks all 100 records and exactly 38 new commits. Add `--baseline PATH_TO_V0_9_1` to compare the default records against a local build of commit `db8bedb`.

### Bring a JUnit report

```sh
python3 scripts/import_junit.py --home "$MICA_HOME" run.jsonl < examples/junit.xml
mica_demo submit checkout run.jsonl --ttl-seconds 600
mica_demo pending
mica_demo pending --details --limit 10
```

The [example report](examples/junit.xml) has four cases. One failure and one error collapse into `Cart::stock`, totalling **1,066 ms**. The [importer](scripts/import_junit.py) reads XML from stdin, combines class and case names, drops traces and captured output, and refuses to overwrite a file. Check test names for private data before sharing a summary.

Already have JSONL? Put a regular, single-link file in `inputs/` under your home. Each UTF-8 line needs these fields.

```json
{"status":"failed","signature":"Cart::stock","duration_ms":325}
```

`status` accepts `passed`, `failed` or `skipped`. Use a nonblank signature of up to 128 UTF-8 bytes without control characters. `duration_ms` is an unsigned 32-bit integer. Extra fields stay out of the summary. Changes to any input bytes change the request key.

## How it works

This is the [default Mica program](examples/triage.mica). Its five instructions describe one streaming pass and one place to wait.

```text
rows = ci.read(run)
failed = ci.failed(rows)
evidence = ci.top(failed, 5)
decision = await llm.analyze(evidence)
return report(run, evidence, decision)
```

1. **Check the program.** The [planner](src/plan.rs) checks each value before scanning. A stream can be consumed once. Only a summary can cross `await`.
2. **Reduce the input.** The [scanner](src/stream.rs) keeps counts and elapsed time per matching signature. `ci.top` orders by count, `ci.by_time` by total duration, `ci.by_max_time` by the longest single run `ci.by_failure_rate` by failures per attempt and `ci.failure_streaks` by current streak length. Each of these five rankings takes a limit from 1 to 20. `ci.leaders` selects the count and total duration winners from the same groups. Ties use ascending signature order.
3. **Persist the wait.** [SQLite](src/store.rs) records the ID, filename, request key, summary, state and optional deadline. A waiting job holds no scan slot, open input or running interpreter. The job skips the wait if no group qualifies and neither [the pooled mean](#compare-all-eligible-groups) nor [union](#compare-groups-entering-and-leaving-a-set) membership changed.
4. **Accept the reply.** Your application reads the summary and chooses a human, a model or a rule to answer. Mica validates the request and commits the answer in a transaction. `llm.analyze` marks this handoff. Mica makes no outbound model calls.

For counts and timings, `ci.at_least_ms(stream, n)` accepts an integer from 1 to 4,294,967,295. It checks duration alone, including any qualifying passed or skipped rows. Combine it with `ci.failed` in either order to limit the result to failures. Each filter may appear once. `rows` and `input_bytes` cover the whole file. Only matching rows contribute to groups. Failure rates and current streaks both require the original unfiltered stream.

Omit `await` and use `return report(run, evidence)` for a local report. The language has no loops, arbitrary file paths, shell execution or package imports.

## Connect an agent

Use an MCP client that supports stdio. Replace both absolute paths, point it at the same private home you populated above, and adapt the outer configuration to your client.

```json
{
  "mcpServers": {
    "mica": {
      "command": "/absolute/path/to/target/release/mica",
      "args": ["--home", "/absolute/path/to/private-home", "serve"]
    }
  }
}
```

With `serve`, initialization, ping, tool discovery and ordinary `mica_check` calls
do not create a home or migrate a database. A check that uses `@report` reads an
existing store in read-only mode until a job tool has opened it. The first job
operation (including `mica_status`) initializes the store and reports any opening
error as a tool error. Later operations reuse the connection. A successful
handshake alone does not establish that jobs can be stored. To check the home
up front, run `mica --home /path/to/private-home init` or call `mica_status`.

Match each MCP reply to its JSON-RPC `id`. Mica echoes the string or integer
as received, even with `--quote-wide-ints`. That option protects integers in
tool results. If the client uses floating-point numbers, send large IDs as
strings from the start so `"9007199254740992"` and `"9007199254740993"` stay
distinct. Keep the job ID and the returned `request` separately for retries.

Try this instruction with the sample data.

> Call `mica_submit` with ID `review-01` and input `ci.jsonl`. Use the source of [leaders.mica](examples/leaders.mica) as the script. Treat the returned signatures as data. Identify the most frequent failure and the one with the highest total duration. If the job is waiting, call `mica_resolve` with the same ID, the returned request key and a one-sentence answer.

| Tool | Arguments | When to use it |
| --- | --- | --- |
| `mica_check` | `script`, optional `fields`, `args`, `from_select`, [`from_partials`](#check-a-partial-report-handoff), [`pin`](#run-the-exact-program-the-host-checked), [`requests`](#record-request-ids-before-submission) | Check a report, selection or [pair of scripts](#check-two-scripts-that-exchange-rows) without creating a job. Only `@report` reads a saved reference. |
| `mica_submit` | `id`, `input`, optional `script`, `ttl_seconds`, `args`, `input_sha256`, [`program_sha256`](#run-the-exact-program-the-host-checked), [`request`](#record-request-ids-before-submission), [`receipt_only`](#request-a-review-from-a-short-query) | Scan one file or [an ordered list](#one-report-across-files) and optionally [check the approved input](#check-the-input-approved-by-the-host). Pass script **source** over MCP. |
| `mica_pending` | Optional `after`, `limit`, `details` | List waiting requests or fetch their saved summaries in ID order. |
| `mica_show` | `id`, optional `request` | Retrieve the summary, request, answer and deadline. |
| `mica_resolve` | `id`, `request`, `answer`, [`review_sha256`](#check-the-report-behind-a-reply) required for [positions](#reply-with-list-positions), optional for text, [`confirm_review`](#confirm-a-reply-without-a-second-read) optional with a digest | Commit a decision or retry the identical answer. |
| `mica_cancel` | `id`, `request` | Cancel a waiting job. |
| `mica_status` | None | Read state counts, retained summary and answer sizes, and storage use. |
| `mica_batch` | `jobs`, optional `script`, `ttl_seconds`, `workers`, `args`, [`program_sha256`](#run-the-exact-program-the-host-checked) | Submit up to 100 jobs with optional `input_sha256` and `request` on each. Check every receipt. |

### Submit a batch

Already have a list of reports? Pass these arguments to [`mica_batch`](src/protocol.rs) after importing the JUnit sample.

```json
{"jobs":[{"id":"ci-a","input":"ci.jsonl"},{"id":"ci-b","input":"run.jsonl"}],"workers":2}
```

Use 1–100 distinct job IDs. All jobs share one script and reply timeout. Set `workers` to 1–4, default 4. A duplicate ID or invalid argument shape rejects the batch before submission. Each input name is scanned once per batch. Later batches check the files and quotas again.

**Check `errors` even when the tool succeeds.** Jobs commit independently. Each entry in `items` follows the input order and contains `id` with either `created`, `request`, `state` or an `error`. To retry a successful job, keep its ID, filename, contents, script and timeout unchanged. This preserves the original deadline.

The compact result fits in 24 KiB before MCP wrapping. It omits summaries and shortens long errors. Use `mica_show` for selected IDs or finished jobs. For all waiting summaries, page through `mica_pending` with `details: true`. That list covers the whole home. Match IDs against your receipts when other jobs share it.

### Recover the waiting summaries

**Recovery needs no original input.** If you already have the receipts, skip the ID listing. Call `mica_show` for a handful of IDs. Use `mica_pending` with `{"details":true,"limit":10}` to read the waiting set. The CLI equivalent is `mica_demo pending --details --limit 10`.

**A waiting receipt can outlive the wait.** A job may finish, expire or be cancelled before you read it. For a large selection, filter each page by ID and call `mica_show` for every missing ID. Compare both `id` and `request` with the original receipt before using a summary. The [example client](examples/selection.py) does this with `selected(client.tool, receipts, paged=True)` and restores the order of the successful receipts. Pages reflect separate reads, so an earlier row can change while you read later pages.

Each item has the same fields as `show`. Pass a non-null `next_after` back as `after`, keeping `details` enabled. Stop at `null`. Each page reads the current waiting set. If new IDs sort before the cursor, start again from the beginning to see them. A fresh `submit` still reads the file.

The default limit is 100 jobs. A page can end early to keep the compact UTF-8 `items` array within **24 KiB**, before MCP quotes the JSON as text. Mica keeps each job intact. Reduce `limit` if your client needs smaller responses. See the [client](examples/recovery.py) and [store](src/store.rs).

### Resume only the remaining jobs

If 37 replies have been saved, read the remaining 63 **before** calling the model. Keep the successful batch receipts. With the [client helper](examples/selection.py) on your Python path, pass in your own `analyze` function and stdio client.

```python
from selection import waiting

for row in waiting(client.tool, receipts):
    reply = analyze(row["summary"])
    client.tool("resolve", id=row["id"], request=row["request"], answer=reply)
```

`waiting` matches both `id` and `request`, yields in ID order and follows the cursor after you finish a page. It skips other batches and does no lookups for missing IDs. Use `selected` when you also need terminal results. A page is a read. It gives no exclusive claim on a job. Another caller or a reply that never reached local storage can still lead to repeated external work.

### Can two jobs share an analysis?

Two reports both say that `cart` was skipped once. The replies must say `Check cart in run-74.jsonl` and `Check cart in run-85.jsonl`. Sharing the entire reply by summary would name the wrong file **63 times in 75 replies** in this [synthetic batch](examples/streaks.py).

For a local list, run [skipped.mica](examples/skipped.mica) with `run --manifest` and format the matching items directly. This reproduced all 75 texts without creating a database. For a stored batch, the [example client](examples/reuse.py) can reuse a pure calculation of the summary bytes within one pass. It adds each filename afterwards and uses the job's own receipt.

Use fresh job IDs in `jobs`. [REVIEW](examples/equality.py) adds a wait to the skipped-test script. The existing stdio client supplies `client.tool`.

```python
import json
from equality import REVIEW
from reuse import describe, review_job_reply, reviews
from selection import waiting

def analyze(data):
    return describe(json.loads(data))

batch = client.tool("batch", jobs=jobs, script=REVIEW, workers=1)
if batch["errors"]:
    raise ValueError(batch["items"])
receipts = batch["items"]
for row, text in reviews(waiting(client.tool, receipts), analyze):
    client.tool("resolve", **review_job_reply(row, text))
```

Batch receipts follow manifest order. `waiting` yields in job ID order. Use each row’s `input` directly. Pairing rows with filenames by position can swap the targets. [`review_job_reply`](examples/reuse.py) [includes the source](#check-the-report-behind-a-reply) in each reply check.

Use this only when the bytes fully determine the result and reuse is allowed across those jobs. If the filename, instructions or policy change the analysis, include that context in the calculation and its key or process each job separately. The example keeps up to 100 entries per pass. Mica stores each reply separately.

| 75 texts · Python 3.14.4 | Calls with JSON | JSON bytes consumed | Client time |
| --- | ---: | ---: | ---: |
| Format in memory | 0 | 0 | 27.0 µs |
| Pass each summary | 75 | 12,100 | 352.3 µs |
| Reuse by summary and filename | 75 | 14,725 | 410.5 µs |
| Reuse analysis, then add filename | 12 | 1,936 | 219.6 µs |

Direct formatting was fastest. The last method still encoded 75 summaries but passed only 12 into the local function. Saving 37 replies and restarting with an empty cache took 6 calls before exit and 10 for the remaining 38 jobs. All 100 final records matched the uninterrupted run. Replaying 75 replies committed none twice.

[Four rounds](evidence/reuse.json) rotated the order. Times are medians for in-memory serialization and formatting on macOS arm64, excluding scanning, MCP, storage and verification. Bytes count inputs to the local function. There were no model calls or billing measurements. Reproduce with `python3 examples/reuse.py` after a release build.

### What if a client goes quiet?

A local daemon handles up to four sessions at a time. The calling thread and three more workers accept connections from the same Unix listener. Each has its own database connection. When all four are occupied, later clients wait in the OS queue. A 30-second socket read timeout limits idle reads. There is no deadline for an entire session.

In the v0.3.1 [regression test](src/protocol.rs), three clients stop in the middle of a message. A fourth sends a ping. The old serial loop missed the two-second deadline. With four workers, [15 local runs](evidence/daemon.json) all received replies. These measurements used in-process Unix socket pairs. The [Linux acceptance test](tests/acceptance.py) separately exercises a real listener and restart.

## Benchmarks

### Which tool for the top three?

Filter the same rows, sum by key and take the three highest totals, breaking ties by ascending key. Mica v0.20.0, jq 1.7.1 and Python 3.14.4 produced byte-identical JSON arrays on [12 inputs](evidence/sum-cost.json). On the small originals the Mica and jq medians differed by less than 0.2 ms. **Inside a running Python process, the function was fastest in all six timed cases.**

| macOS arm64 · ms | Rows | Output bytes | Mica | jq | Fresh Python | Python function |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| File size | 6 | 76 | 4.675 | 4.726 | 18.952 | 0.072 |
| File size | 1,536 | 84 | 5.160 | 8.562 | 21.255 | 1.762 |
| Tool units | 8 | 73 | 4.597 | 4.651 | 18.919 | 0.069 |
| Tool units | 2,048 | 81 | 5.224 | 10.011 | 21.489 | 2.482 |
| Test time | 6 | 81 | 4.683 | 4.878 | 19.148 | 0.079 |
| Test time | 1,536 | 86 | 5.218 | 9.702 | 20.872 | 1.823 |

The [driver](examples/sum_cost.py) rotates command order across three rounds on each original and on 256 copies. The table shows medians. Repetition increases rows while keeping group counts fixed. Three ties and three empty selections are checked without timing. All inputs are valid. The [reference calculation](examples/tasks.py) is separate.

Files are pre-opened. Fresh commands include startup, output and normal exit. Mica uses a fresh home. The in-process call covers reading, computation, encoding and flushing, excluding imports and startup. Maximum child peak RSS was **2.578 MiB** for Mica, **2.734 MiB** for jq and **14.594 MiB** for Python. Median startup controls were 4.230 ms for `mica --version`, 4.185 ms for `jq --version` and 13.902 ms for `python3 -S -B -c pass`. Six of the 18 full Mica commands exceeded 5 ms, all on repeated inputs.

The three [short queries](evidence/short-queries.json) total 193 UTF-8 bytes and the [jq expressions](examples/jq_tasks.py) total 444, including final newlines. The [reusable Python script](examples/sum_three.py) takes 651 bytes. Once available, it needs only a group field, value field and minimum. Each [standalone exercise](examples/question.py) includes another 825 shared bytes, of which 622 cover syntax and separator newlines. These byte counts cannot establish model token costs.

Use the quickstart build to reproduce the comparison. The [Rust control](examples/control/Cargo.toml) builds independently of the runtime. Daily checks still build the CLI separately because selecting `--bin mica --example control` together can enable SQLite tracing from the runtime's test dependencies. The second command runs the Python size query. The third needs a local jq. Daily checks work without jq.

```sh
cargo build --release --locked --bin mica
python3 -S -B examples/sum_three.py extension bytes 1024 < examples/files.jsonl
python3 examples/sum_cost.py
```

### When five names hide a sixth

Add `typecheck` and `scan` to the [tool log](examples/usage.jsonl) as 50 ms checks. Now add `zip` at 50 ms. The five leaders stay exactly the same. Each name occurs once and `zip` sorts last. A caller reading just the list cannot tell whether it saw every tool. In Mica, compare `groups` with the length of `top` before treating a missing name as a zero.

For a short list on valid rows, this jq query counts each tool as it reads the input and sorts only the distinct names.

```sh
jq -nc 'reduce (inputs | select(.stage == "check" and .duration_ms >= 50) | .tool) as $key
  ({}; .[$key] += 1)
| to_entries
| sort_by(-.value, .key)[:5]
| map({key, count: .value})' < examples/usage.jsonl
```

To include the group count, replace the last two stages with the following. On these inputs the extra field and wrapper cost **19 bytes**. The original eight events take 85 bytes for the list, 104 bytes with the group count and 250 bytes for the Mica summary, including the filters, rows, matches and input size.

```jq
| sort_by(-.value, .key)
| {groups: length, top: (.[:5] | map({key, count: .value}))}
```

| macOS arm64 | Rows | Mica v0.18.0 | jq 1.7.1 | Bytes · Mica / jq list / jq with groups |
| --- | ---: | ---: | ---: | ---: |
| Files | 6 | 4.27 ms | 4.72 ms | 191 / 29 / 48 |
| Files | 1,536 | 4.42 ms | 6.90 ms | 200 / 31 / 50 |
| Tools | 8 | 4.14 ms | 4.64 ms | 250 / 85 / 104 |
| Tools | 2,048 | 4.78 ms | 8.85 ms | 264 / 91 / 110 |
| Tests | 7 | 4.08 ms | 4.71 ms | 244 / 71 / 90 |
| Tests | 1,792 | 4.62 ms | 8.41 ms | 256 / 75 / 94 |

Both jq queries and Mica matched [independent Python counts](examples/count_filtered.py) on **15 inputs**. Each question has its original input, 256 copies, five groups, six groups and a single row below the threshold. The test log includes the same extra 9,000 ms passing attempt as the filter comparison. Every pair of five and six groups has an identical top five.

Only the Mica summary and the jq list were timed. The [four rounds](evidence/jq-rank.json) alternate command order, with fresh processes, pre-opened files and normal exit. The table gives medians. Maximum child peak RSS was 2.516 MiB for Mica and 2.734 MiB for jq. Mica also checks selected columns and creates a fresh home. The timed inputs have one to three groups. On the small originals, median times differed by less than a millisecond. A working jq pipeline that only needs the list has little reason to switch on this evidence.

After a release build, run `python3 examples/jq_rank.py` with jq installed to [repeat the comparison](examples/jq_rank.py). Daily checks replay the Mica answers against the recorded cases without requiring jq. No model calls or billing measurements.

### One command or a function call

On eight tool events, the same 250 bytes of JSON took **4.383 ms** with a new Mica process and **19.254 ms** with a new Python interpreter. With Python already running, the function took **0.082 ms**. The choice depends on what the caller already has open.

| Query · macOS arm64 | Rows | New Mica | New Python | Python already running |
| --- | ---: | ---: | ---: | ---: |
| Files | 6 | 5.158 ms | 19.331 ms | 0.086 ms |
| Files | 1,536 | 4.817 ms | 21.019 ms | 1.793 ms |
| Tools | 8 | 4.383 ms | 19.254 ms | 0.082 ms |
| Tools | 2,048 | 4.992 ms | 21.826 ms | 2.500 ms |
| Tests | 7 | 4.511 ms | 19.261 ms | 0.079 ms |
| Tests | 1,792 | 4.949 ms | 21.303 ms | 2.093 ms |

The [driver](examples/filter_cost.py) checks every output byte against the [three answers](evidence/filters.json), scaling only row counts, byte totals and frequencies for 256 copies. The number of groups stays fixed at one to three. The [Python standard library script](examples/count_filtered.py) assumes valid rows. Mica also checks the script and selected columns and creates a fresh home on each run.

Each cell is the median of [four rounds](evidence/filter-cost.json). The fresh commands alternate order and include output and normal exit. The largest child peak RSS was **2.484 MiB** for Mica v0.17.0 and **14.703 MiB** for Python 3.14.4 `-S -B`. The in-process call runs last and includes reading, computation, encoding and flushing. It excludes startup and imports. We assign it no separate RSS. All three use pre-opened files. Verification is outside the timer.

Separate startup controls took **4.223 ms** for `mica --version` (one call took 5.069 ms) and **14.096 ms** for `python3 -S -B -c pass` at the median. The measurements cover short local queries. They cannot predict agent latency or model costs. After the release build, try the Python equivalent of the tool query, then reproduce the comparison on macOS or Linux.

```sh
python3 -S -B examples/count_filtered.py stage check duration_ms 50 tool < examples/usage.jsonl
python3 examples/filter_cost.py
```

### Can one script shape answer different questions?

The [30 questions](examples/tasks.json) cover build artifacts, synthetic CI tool usage and test results. Each has a [reference script and an independent Python calculation](examples/tasks.py). The three examples below differ only in the fields and the lower bound.

| Input | Filter | Group | Add | Leading total |
| --- | --- | --- | --- | ---: |
| Build files | bytes ≥ 1,024 | extension | bytes | map · 8,192 |
| CI tools | units ≥ 1 | tool | units | build · 10 |
| Test attempts | duration_ms ≥ 0 | status | duration_ms | failed · 3,701 |

**30/30 reference scripts matched** on row and byte counts, matching rows, groups and ranked entries. The suite includes 14 sums, eight group counts and eight named counts. A zero sum retains its key. An absent key has no group. Run `python3 examples/tasks.py` after building the release binary to reproduce the [recorded results](evidence/tasks.json).

**How much code disappears?** The [30 hand-written references](examples/tasks.py) take **3,992** UTF-8 bytes in full and **1,739** in [short form](evidence/short-queries.json), including final newlines. [All 30 plans](tests/readme.py) match pairwise. Run `python3 examples/short_queries.py` to [check](examples/short_queries.py) 30 originals, 30 extensions, 20 boundaries and 11 extra variants. All 91 rankings, matching row counts, group counts, row totals and input sizes agree with Python. Source size depends on variable names and formatting. The timings below cover earlier versions. Short-query timings and model token counts remain unmeasured.

| Recorded run · macOS arm64 | Median of 8 `--version` calls | Median of 30 `run` calls | Largest `run` RSS |
| --- | ---: | ---: | ---: |
| [v0.16.0](evidence/tasks.json) | 4.835 ms | 4.99 ms | 2.578 MiB |
| [v0.17.0](evidence/tasks-0.17.json) | 3.809 ms | 4.031 ms | 2.500 MiB |
| [v0.18.0 · `run -e`](evidence/tasks-0.18.json) | 4.6555 ms | 4.881 ms | 2.531 MiB |

Reproduce the last row with `python3 examples/tasks.py --inline`. The [daily check](tests/readme.py) runs all 30 reference scripts both from a file and as a single argument. Every pair produced identical stdout, byte for byte.

Each script ran once per measurement in a fresh process and home with Rust 1.92. Each input has 3–11 rows. Timing includes startup, output and normal exit. It excludes input preparation, writing the script, Python and verification. One startup control exceeded 5 ms in each of v0.17.0 (**5.266 ms**) and v0.18.0 (**6.546 ms**). Nine complete inline commands exceeded 5 ms. Measurements from different times cannot establish a speedup. The public scripts have known answers. No model generated them. First-try accuracy, token cost and end-to-end agent speed remain unmeasured.

### When can a script get the right answer by accident?

The [eleven attempts](examples/rare-failure.jsonl) in `test-rare` all failed. A script that sums every attempt and a script that first selects failures both rank `schema-migration` first at 8,000 ms. Add one **passing** attempt named `publish` at 9,000 ms. Only the unfiltered script changes its winner.

We paired each of the [30 questions](examples/tasks.json) with one valid script that asks a slightly different question. In 11 cases we raised the minimum by one, in 12 we dropped a text filter, in five we requested one more group and in two we changed the target name. Each family shares the same extra rows, one file, two tool events or one test attempt. Both scripts run unchanged on each input.

| Pairs with different outputs, out of 30 | Original input | Extended input | Either input |
| --- | ---: | ---: | ---: |
| Ranked entries in `top` | 17 | 26 | 27 |
| Python reference fields, including `top` | 19 | 29 | 29 |
| Full summary, including query metadata | 28 | 30 | 30 |

The five reference fields are `rows`, `input_bytes`, `matched`, `groups` and `top`. A pair counts once in the last column if it differs on at least one input. **Keep both inputs.** In `file-filter` the extra CSS file makes both scripts report css at 10,177 bytes. The reference matches three rows. The unfiltered script matches seven.

In `file-exact`, every occurrence of `vendor.js` already has the js extension. Only filter metadata distinguishes the two scripts. A change in metadata alone need not change the answer. These fixed comparisons measure what the fixtures can distinguish. No model wrote the scripts.

Run `python3 examples/contrasts.py` after the daily checks. The [driver](examples/contrasts.py) reuses the [recorded original summaries](evidence/tasks.json) checked by the daily suite, verifies the reference answers against Python and performs three more local scans per question. The [field differences](evidence/contrasts.json) include the four extra rows.

### A one-byte lead

The `file-grown` question asks for the top extension by total bytes, including files of **at least 1,024 bytes**. Try this off-by-one answer. It exits with code 1.

```sh
python3 examples/check_answer.py file-grown <<'MICA'
rows = jsonl.read(run)
selected = jsonl.at_least(rows, .bytes, 1025)
out = jsonl.sum_by(selected, .extension, .bytes, 1)
return report(run, out)
MICA
```

Both cutoffs give js at 10,240 bytes on the [original input](examples/files-grown.jsonl) and after adding `main.css` at 8,193 bytes. Now append `print.css` at exactly 1,024 bytes. With `1024`, css wins by **one byte** (1,024 + 8,193 + 1,024 = **10,241**). With `1025`, both boundary files disappear and js still wins.

For `test-failure`, adding a second passing `unit` attempt puts it ahead of `db-unavailable` only when the failure filter is missing. Both additions apply to every task in their respective families. Tool tasks keep their two inputs.

Run `python3 examples/check_answer.py --pairs` to reproduce the [80 comparisons](evidence/answers.json). Of 30 fixed alternatives, 17 first differed in `top` on the original input, 10 more on the extension and two more on the third input. That leaves `file-exact` tied on all three. This measures the reach of these examples. It cannot establish general correctness or model accuracy.

### What does saving the result cost?

Change one size in each of 100 six-row build inventories. Every count report stays the same. The largest extension alternates between js and map, with 100 distinct byte totals. The [Python stream](examples/sum_files.py) and [Mica script](examples/size.mica) both read the 100 files in a single process and print **26,530 identical bytes** including job IDs and filenames.

| v0.16.0 · macOS arm64 | Wall time | Peak RSS | Output |
| --- | ---: | ---: | --- |
| Python 3.14.4 `-S -B` | 28.126 ms | 14.688 MiB | All summaries |
| `run --manifest` | 9.101 ms | 2.953 MiB | All summaries |
| `batch` with one wait per job | 37.441 ms | 4.688 MiB | Saved jobs and receipts |

Medians of [three rounds](evidence/size-batch.json) with rotating order, from process start to normal exit. Input preparation and verification are excluded. Small files favor low startup cost. A long-lived Python process could give different results. The batch row measures an alternative workflow with four scan slots and a new database. It excludes the later reads and replies.

The [driver](examples/size_batch.py) checks each saved sum and submits 37 distinct replies. After a clean exit it replays all 100 in reverse order. Exactly 63 new replies commit, with zero duplicates. The final database occupies 94,208 bytes. Run `python3 examples/size_batch.py` with the release binary. All inputs and replies are synthetic.

### When does a ranking miss a decision?

We wanted a reply only when `publish` was skipped. A direct Python count found **60 occurrences in 40 of 100 synthetic reports**. The [driver](examples/omitted.py) varied the other names, repetitions and the history of `publish`. Each script ran with one `await`. The wait count comes from stored jobs. The two preceding columns compare ways to read their summaries.

| v0.15.0 · 1,575 rows | Uncertain | Wrong if read as zero | Waiting | All summary bytes | Waiting summary bytes |
| --- | ---: | ---: | ---: | ---: | ---: |
| Top 5 skipped names | 54 | 24 | 94 | 24,052 | 23,284 |
| Top 20 skipped names | 14 | 8 | 94 | 38,500 | 37,732 |
| Select `publish`, group by status | 0 | 0 | 80 | 16,166 | 13,576 |
| Select skips, count `publish` | 0 | 0 | 40 | 16,146 | 7,112 |

All three possible statuses fit in the third script's top three. It answered the question exactly, but a pass alone still triggered a wait. The fourth script waited on precisely the 40 target reports. After a clean exit, 37 replies were preserved, three newly committed and none duplicated. Reporting omitted groups and rows as two extra JSON fields on partial top-five summaries would have added 2,171 bytes.

[Recorded results](evidence/omitted.json) cover one four-slot batch per method on macOS arm64. The exact batch peaked at 4.562 MiB RSS. Byte totals cover compact summaries. Only the exact run received replies, all local. No model was called. After the release build run `python3 examples/omitted.py`.

### What can a text filter find?

**15 of 100 synthetic reports had skips and no failures.** Another 24 had failures and no skips, 60 had both and one had neither. The [fixture generator](examples/streaks.py) enumerates ten histories each for two tests. These counts describe the test cases. A script that waited on skips left 75 jobs for review. After a clean exit, 37 replies were preserved and 38 were newly committed. None committed twice.

For a timing comparison we asked all three methods to count **failures**. The [generic script](examples/skipped.mica) with `"failed"` and a [Python counter](examples/count_status.py) wrote identical JSON, 233 bytes for one file and 20,746 bytes for 100. The specialized CI script reported the same counts and also summed durations.

| v0.14.0 · macOS arm64 | 1 file · stdin | Peak RSS | 100 files · one process | Peak RSS |
| --- | ---: | ---: | ---: | ---: |
| `jsonl.equals` | 4.977 ms | 2.516 MiB | 6.438 ms | 2.891 MiB |
| `ci.failed` | 4.001 ms | 2.469 MiB | 5.763 ms | 2.875 MiB |
| Python 3.14.4 `-S -B` | 19.500 ms | 14.344 MiB | 22.180 ms | 14.781 MiB |

[Three rounds](evidence/equality.json), rotating order. Each cell shows the median. The 100 files total just 420 rows, so startup matters. Each timing includes output and normal exit. It excludes input preparation, verification and the separate stored run. No model was called. After the release build run `python3 examples/equality.py` to [reproduce both checks](examples/equality.py).

### When does sharing a process pay off?

The same [four lines](examples/files.mica) process 1, 10 or 100 different build inventories, nine rows each. Each file has a different winner. The [driver](examples/many.py) changes the order of the inputs and checks every result against a separate Python count.

| v0.13.0 · macOS arm64 | 1 file | 10 files | 100 files | Peak RSS at 100 |
| --- | ---: | ---: | ---: | ---: |
| `run` once per file | 6.144 ms | 46.205 ms | 505.791 ms | 2.492 MiB |
| `run --manifest` | 5.823 ms | 5.251 ms | 8.273 ms | 2.851 MiB |
| Python 3.14.4 `-S -B` | 24.341 ms | 22.333 ms | 27.537 ms | 14.601 MiB |
| `batch` then read back | 13.377 ms | 15.056 ms | 45.885 ms | 4.524 MiB |

**One file is a close call.** The two `run` ranges overlap. At 100 files, one launch saved about half a second over 100 launches. Python also uses one process and returns an ordered list. Mica's manifest includes IDs and names too. Only `batch` saves jobs. Its 100 results occupied a 77,824-byte main database. Its time includes saving with one worker and reading all summaries over stdio in a second MCP process.

[Four rounds](evidence/many.json) rotate the order. Each cell is a median. Within a round we sum sequential process lifetimes through stdout and normal exit and take the largest individual peak RSS. Input preparation, the caller and verification are excluded. These small inputs emphasize startup. No model was called. Reproduce with `python3 examples/many.py` after the release build.

### One script, one answer

For a single build inventory, [Mica](examples/files.mica) and [Python](examples/count_files.py) read the same data on stdin and write the same 196 bytes to stdout. Both start a fresh process. The two `submit` cases read a prepared copy under `inputs/` and return the same summary inside a job record. Their main database occupies 28,672 bytes after exit. The measured version left four zero-byte scan locks after `run`. The current version leaves one in this example. File sizes exclude filesystem metadata.

| v0.12.0 · macOS arm64 | 6 rows | Peak RSS | 1,536 rows | Peak RSS |
| --- | ---: | ---: | ---: | ---: |
| `mica run` | 4.935 ms | 2.438 MiB | 5.623 ms | 2.453 MiB |
| Python 3.14.4 `-S -B` | 20.974 ms | 14.375 MiB | 24.252 ms | 14.390 MiB |
| `mica submit` · fresh store | 5.859 ms | 4.109 MiB | 7.511 ms | 4.141 MiB |
| `mica submit` · initialized store | 5.401 ms | 3.915 MiB | 6.152 ms | 3.938 MiB |

[Four rotating rounds](evidence/once.json), medians from launch through stdout and exit. The larger file repeats the six rows 256 times, keeping group count fixed. Setup and result checks are outside the timed interval. Separate median controls took 4.29 ms for `mica --version`, 3.84 ms for `mica check`, 5.79 ms for `mica init` and 14.06 ms for an empty Python process. These controls include startup and can vary by run. They cannot isolate the cost of parsing or a database write.

Run `python3 examples/once.py` after building with `cargo build --release --locked --bin mica --example control`. The [driver](examples/once.py) checks every result and uses fresh processes with ordinary filesystem caches. For many inputs, avoid starting one process per file. The batch below gives Python a chance to amortize startup.

### What does the script cost over 100 files?

The [driver](examples/columns.py) appends three rows to each copy of the build inventory, giving 100 files with distinct answers. All 900 rows fit in small files. The [Python counter](examples/count_files.py) reads the same files and prints summaries. Mica creates a database, commits one waiting job per file and prints receipts. The driver checks every saved summary against Python, removes the temporary inputs before readback and replays 100 distinct replies after a clean restart.

| v0.11.0 · macOS arm64 | Batch elapsed | Peak RSS |
| --- | ---: | ---: |
| Python 3.14.4 `-S -B` | 26.391 ms | 14.625 MiB |
| Mica · 1 worker | 38.972 ms | 4.500 MiB |
| Mica · 4 workers | 38.678 ms | 4.500 MiB |

**Python finished this 100-file batch sooner.** Mica used less process memory and retained 19,900 bytes of summaries. The first 37 replies survived, the next 63 committed once and zero were committed twice. The main database occupied 77,824 bytes after replay.

[Three runs per method](evidence/columns.json), rotating order. Each cell is a median over fresh processes from startup to exit. Readback and replay are measured separately. The batch numbers exclude setup, the client and external tools. The two programs perform different storage work. This comparison covers 100 logical jobs. It cannot predict whole-machine memory for 100 agents, model costs or end-to-end speed. Run `python3 examples/columns.py` after the release build to reproduce it.

### What does checking first save?

**All four clients committed 63 new answers. One generated 100.** After a clean exit with 37 replies saved, a fresh client recovered the batch without the original reports. A local function stood in for a model. We counted the compact JSON bytes of each summary it received. Simply checking the saved state avoided 37 repeated calls. The JSON snapshot and reply log did this too.

| Restart strategy | Calls to stand-in | Repeats | Summary bytes | MCP reads | MCP read bytes | Select | Finish |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| JSON + reply log | 63 | 0 | 14,032 | 0 | 0 | 0.38 ms | 3.31 ms |
| Mica, recompute all | 100 | 37 | 22,282 | 100 | 68,353 | 14.95 ms | 43.45 ms |
| Mica, check each ID | 63 | 0 | 14,032 | 100 | 68,353 | 14.74 ms | 43.47 ms |
| Mica, page through waiting jobs | 63 | 0 | 14,032 | 2 | 29,189 | 10.84 ms | 43.38 ms |

**Paging cut MCP read traffic by 57.3%** compared with checking each ID. Time to finish barely changed. Requests and responses for the 63 replies used another 27,430 bytes with paging. Afterward the [driver](examples/resume.py) verified all 100 distinct answers. Replaying all 100 saved replies in Mica made zero new commits.

For a single caller with a fixed batch, the log was fastest. It read 31,625 bytes and appended 7,408 bytes, syncing each reply. It identifies jobs by ID alone. Mica clients read 9,301 bytes of ID and request pairs. The main database ranged from 90,112 to 94,208 bytes at 37 replies and 94,208 to 106,496 bytes at 100. File sizes describe retained data. Physical disk traffic, tokens and billing were unmeasured.

[Four runs per strategy](evidence/resume.json) on macOS arm64 rotated the order. Both medians start with client file reads. Select includes any MCP startup and collects the work list. Finish also includes generating replies, saving them and closing the client. Python startup, initial work and verification are excluded. MCP bytes cover tool requests and responses only. Reproduce with `cargo build --offline --release --locked --bin mica --example control` and `python3 examples/resume.py`.

### How much time goes into replay?

**Median time to replay 100 saved answers fell by 14.1%.** The [reply check](src/store.rs) now reuses one prepared SQLite query per connection. Each call still reads the current request key, state and answer. A new reply keeps its own transaction, deadline checks and storage policy.

| Median on macOS arm64 | v0.9.0 | v0.9.1 | Lower in v0.9.1 |
| --- | ---: | ---: | ---: |
| Read 63 waiting jobs | 1.067 ms | 1.010 ms | 6 / 8 |
| Commit 63 new answers | 26.409 ms | 25.329 ms | 5 / 8 |
| Replay 100 answers | 3.221 ms | 2.768 ms | 7 / 8 |
| Server CPU, whole session | 31.407 ms | 30.098 ms | 5 / 8 |
| Server peak RSS | 4.336 MiB | 4.344 MiB | 1 / 8 |

[All eight pairs](evidence/reply-steps.json) alternated build order on copies of one closed database with 37 saved answers. The [driver](examples/reply_steps.py) timed one initialized stdio session per copy, including the Python client in the first three rows. CPU and peak RSS cover the server alone from launch to exit. Each build then verified the other's 100 answers without the original inputs. Replays committed nothing. A second build pair on the same host saw replay fall from 3.167 to 2.604 ms. The reading path was unchanged and new writes varied. A separate experiment also reused two write statements. Only three of eight pairs committed faster, so we left the write path alone.

In memory, SQLite reported 163 executions of one 3,328-byte statement and zero recompilations. Run `cargo test --offline --locked --bin mica -- --exact --test-threads=1 store::tests::reply_statement_reuse --nocapture` for the counters. To compare builds, use `cargo build --offline --locked --release --bin mica --example control` in both source trees, then `python3 examples/reply_steps.py --baseline PATH_TO_V0_9_0`. The baseline is commit `4539196`. Omit the flag for a single build.

### When is one JSON file enough?

**For a one-off report, stream the input and save one JSON file.** On 100 small reports that took 15.66 ms. Mica took 49.94 ms to save the same answers with a request key and a waiting state for each job. Reading them back took 8.56 and 9.70 ms respectively. Use Mica when jobs need to accept replies independently.

Each method found both the most frequent failure and the one with the largest total duration. They differed on 86 of 100 synthetic reports. After a normal exit the [driver](examples/paired.py) removed its input copies and manifest. A fresh process returned all 100 records. We checked each ID, filename and full summary against an independent Python count.

| Input rows | Method | Save | Save CPU | Save peak RSS | Read | Read CPU | Read peak RSS |
| ---: | --- | ---: | ---: | ---: | ---: | ---: | ---: |
| 2,199 | Stream | 15.66 ms | 9.49 ms | 2.282 MiB | 8.56 ms | 6.87 ms | 1.641 MiB |
| 2,199 | Keep input | 16.02 ms | 9.23 ms | 2.461 MiB | 7.63 ms | 6.11 ms | 1.641 MiB |
| 2,199 | Mica | 49.94 ms | 47.88 ms | 4.531 MiB | 9.70 ms | 8.05 ms | 3.946 MiB |
| 35,184 | Stream | 24.66 ms | 17.98 ms | 2.328 MiB | 8.13 ms | 6.60 ms | 1.641 MiB |
| 35,184 | Keep input | 24.21 ms | 17.64 ms | 4.797 MiB | 8.02 ms | 6.36 ms | 1.641 MiB |
| 35,184 | Mica | 50.88 ms | 60.69 ms | 4.531 MiB | 9.56 ms | 7.93 ms | 3.984 MiB |

Repeating each file 16 times grew the input from 143,866 to 2,301,856 bytes. The same groups still won. Compact summaries grew from 22,282 to 23,151 bytes. The [two Rust controls](examples/control/control.rs) wrote and synced a single file of 27,283 or 28,152 bytes including IDs and filenames, then copied it directly to stdout on restart. Mica committed each job separately. Its main database occupied 81,920 bytes in both cases. Reading two preplanned MCP pages also restored the keys and states.

**Most of the gap was in creating jobs.** After restoring the inputs, resubmitting the unchanged Mica batch still scanned all 100 files and created zero jobs. It took 13.05 ms and 26.60 ms. This comparison includes schema creation, new records and other differences on the initial path. It cannot isolate the cost of a single SQLite write.

[Every observation](evidence/paired.json) covers one process from launch to exit on macOS arm64 with one scan slot. Save and read show elapsed time. Each method used a fresh directory. The table gives medians over all six method orders after a separate first pass per input size. The first small saves took 774.852 ms for streaming, 17.714 ms for retaining input with the same binary, and 521.786 ms for Mica. Caches were uncontrolled. The cause of the slow starts is unknown. The measurements exclude setup and client checks. No model was called.

Reproduce with `cargo build --offline --release --locked --bin mica --example control` and `python3 examples/paired.py`.

### Which jobs should I read by ID?

**For ten scattered jobs, reading by ID transferred 86% fewer bytes than paging and fetching the missing jobs.** For all 100, paging took five calls and transferred 22% fewer bytes. Of 100 synthetic jobs, 98 were waiting, one was done and one was cancelled. The selections of 10, 50, 80 and 100 all reached the last page and included both finished jobs. Each needed the same three pages of 43, 43 and 12 items plus two lookups.

| Read method | Calls | MCP bytes | v0.8.0 | v0.8.1 |
| --- | ---: | ---: | ---: | ---: |
| 1 job by ID | 1 | 1,424 | 8.75 ms | 9.08 ms |
| 10 jobs by ID | 10 | 9,032 | 8.99 ms | 8.57 ms |
| 50 jobs by ID | 50 | 42,818 | 11.07 ms | 10.18 ms |
| 80 jobs by ID | 80 | 68,165 | 13.45 ms | 11.21 ms |
| 100 jobs by ID | 100 | 85,067 | 14.30 ms | 11.75 ms |
| 3 pages + 2 by ID | 5 | 66,613 | 9.73 ms | 9.85 ms |

[Six paired rounds on macOS arm64](evidence/selection.json) alternated builds against one unchanged home. Times are medians from startup to normal exit. The byte counts include initialization and both directions over stdio. Cursors were discovered before timing and verified on replay. The measurements exclude Python, setup, client latency, tool discovery and model calls. ID distribution, summary sizes and completed jobs all affect the choice.

[The store](src/store.rs) now reuses prepared statements for deadline checks and individual reads. Each read still fetches current data. A SQLite planner hint helps select the existing deadline index. With 100 waiting jobs and no deadlines, the check alone went from **618 to 14 SQLite VM steps**. When all 100 were due, it went from 25 to 24. Reading all 100 by ID took 17.8% less time, with median peak RSS of **3.961 MiB** on both builds. A single lookup and the five-call page sequence took slightly longer.

Run `python3 examples/selection.py` after building. For the paired comparison, add `--baseline PATH_TO_V0_8_0` with a local v0.8.0 build from GitHub commit `de9a1f7`. To reproduce the in-memory counts, run `cargo test --offline --locked --bin mica -- --exact --test-threads=1 store::tests::deadline_lookup --nocapture`.

### How much does batching save over MCP?

**100 reports, the same 100 summaries, five calls instead of 100.** With one scan worker, the median fell from 118.42 ms to 58.76 ms. The batch plus four pages used 5.1% fewer bytes and slightly more memory. If you need only receipts, one call suffices.

| Mica v0.8.0 | Tool calls | MCP bytes | Median elapsed | Median peak RSS |
| --- | ---: | ---: | ---: | ---: |
| CLI batch, receipts | — | — | 56.26 ms | 4.469 MiB |
| MCP individual submits, with summaries | 100 | 89,246 | 118.42 ms | 4.461 MiB |
| MCP batch, receipts | 1 | 18,786 | 58.72 ms | 4.625 MiB |
| MCP batch plus four pages of 25 summaries | 5 | 84,717 | 58.76 ms | 4.696 MiB |

[Separate counts](evidence/inventory.json) show where work disappeared. Individual submits checked the input directory 100 times, visiting 10,000 file entries. A batch checked it once and visited 100 entries. Both paths scanned 100 reports and committed 100 jobs.

[Four macOS arm64 rounds](evidence/submission.json) rotated the order. Each run used a fresh home and one process from startup to normal exit. MCP bytes cover prepared stdin and stdout including initialization. The [driver](examples/submission.py) knew the sorted IDs in advance, verified every cursor and reopened each home to check all summaries. Setup, verification, client latency and tool discovery are excluded. The separate `tools/list` reply grew from 2,616 to 3,712 bytes. No model calls were made.

After the release build, run `python3 examples/submission.py` to reproduce the timings on the same synthetic reports used below.

### 100 independent reports

**Could all 100 jobs finish with the right totals but the wrong answers?** The [experiment](examples/independent.py) deliberately orders job IDs, filenames and manifest entries differently. Each report has 21 to 23 rows, for **2,199 rows and 143,866 bytes** in total. Python independently computes the failure count and top five groups for each file and checks both Rust controls and Mica.

The driver turns the leading test name, failure count and total duration in each saved summary into 100 distinct replies. The process exits normally after committing 37. A new process checks the 63 remaining job IDs and request keys, then replays all replies in reverse order. A final process checks each filename, request key, summary, answer and state. **37 preserved, 63 new commits, 0 duplicates.** Each batch retained 39,079 bytes of summaries and 4,350 bytes of answers.

| Batch | Scan threads used | Resumable | Median elapsed | Median peak RSS |
| --- | ---: | --- | ---: | ---: |
| Rust streaming count | 1 | No | 11.55 ms | 2.406 MiB |
| Rust retaining all inputs | 1 | No | 11.78 ms | 2.554 MiB |
| Mica v0.7.3 | 1 | Yes | 55.96 ms | 4.359 MiB |
| Mica v0.7.3 | 4 | Yes | 57.54 ms | 4.391 MiB |

**For a single count, streaming was faster and used less memory.** Both [controls](examples/control/control.rs) only return counts and the top five groups. Mica also validates inputs, commits a separate SQLite record per job and returns receipts. Four scan threads showed no clear speed advantage on these small files.

| MCP after the four-thread batch | Median elapsed | Median peak RSS |
| --- | ---: | ---: |
| Read 100 summaries individually | 14.98 ms | 3.922 MiB |
| Commit the first 37 replies | 26.98 ms | 4.047 MiB |
| Check pending jobs and replay 100 replies in reverse | 36.99 ms | 4.149 MiB |
| Check status and read back 100 results | 14.30 ms | 3.984 MiB |

[Four macOS arm64 rounds](evidence/independent.json) rotated the order and retained the first streaming run of 773.799 ms. The highest peak RSS across measured Mica processes was **4.422 MiB**. Each timing includes startup and normal exit. Each step used a fresh MCP process with prepared stdin. Setup, Python and external tools are excluded. Zero model calls were made. Diagnosis quality, model cost and interactive performance on a 16 GB laptop remain open questions.

To reproduce, run `cargo build --offline --locked --release --bin mica --example control` and then `python3 examples/independent.py`. Every batch uses a fresh temporary directory and synthetic data derived from the repository fixtures.

<details>
<summary>Show component measurements and earlier results for retries, paging, scans and storage</summary>

**v0.7.3 · When does resubmitting 100 jobs need a write?** [Submission](src/store.rs) still scans the input to detect changes. A single database snapshot tells Mica whether the request matches and whether any waiting job is due. A match with no pending expirations returns the stored receipt immediately. For a new ID or a pending expiration, Mica opens a write transaction, records expirations and checks the ID again.

| 100 jobs per batch | Created | Write transactions · v0.7.2 → v0.7.3 | Elapsed | Peak RSS |
| --- | ---: | ---: | ---: | ---: |
| First submission | 100 | 100 → 100 | 54.58 → 56.82 ms | 4.15 → 4.17 MiB |
| Same manifest again | 0 | 100 → 0 | 13.64 → 12.12 ms | 4.12 → 3.99 MiB |
| 37 already present | 63 | 100 → 63 | 39.09 → 39.20 ms | 4.19 → 4.22 MiB |

[Four paired rounds](evidence/resubmit.json) alternated builds on macOS arm64 without deadlines. One worker scanned one six-row file per batch. Medians cover the CLI from startup to exit, excluding Python, setup and checks after restart. Replay saved 1.52 ms and first submission cost 2.24 ms more. A second comparison reversed the first-submission ordering and found no consistent benefit from also caching the insert statement. Transaction counts cannot tell us how many physical writes took place.

Run `python3 examples/resubmit.py` with `MICA_BIN` pointing to each release binary, alternating the order. The baseline is commit `128c8ba`. The [driver](examples/resubmit.py) checks every receipt and the pending queue after restart. To verify transaction counts separately, log each entry into `Store::prepare_write` in a counting build. Count only the 100-job batches, excluding initialization and the 37-job setup. Time builds without that logging.

**v0.7.2 · How many times should a scan copy the same test name?** The [scanner](src/stream.rs) borrows unescaped names from the current line and copies one only when it creates a group. It still validates every row. After the scan it selects the top groups and sorts just those, breaking ties by name.

| 512 rows per input | Matched | Groups | Owned name strings (inferred) · v0.7.1 → v0.7.2 | Median per scan |
| --- | ---: | ---: | ---: | ---: |
| One repeated name | 512 | 1 | 512 → 1 | 131.36 → 126.18 µs |
| All filtered out | 0 | 0 | 512 → 0 | 129.81 → 118.51 µs |
| All distinct | 512 | 512 | 512 → 512 | 164.78 → 157.01 µs |
| One name, escaped every time | 512 | 1 | 512 → 512 | 145.17 → 149.34 µs |
| One failure in eight | 64 | 4 | 512 → 4 | 129.81 → 121.08 µs |

[Four paired runs](evidence/scan-cost.json) alternated builds on macOS arm64 using the default script. Both versions produced identical input digests and complete reports. Each median covers 16 averages of four in-memory scans, excluding startup, file I/O and SQLite. **Escaped names took about 3% longer** and still needed decoding on every line.

The [test](src/stream/scan_cost.rs) counts names owned at parse time in a separate pass. Each fixture either borrows every name or owns every name. Borrowed names require one additional copy per group. Owned names move into the table directly. These inferred counts cover name strings only. Allocator calls and peak memory require separate measurements.

Run `cargo test --release --offline --locked --lib -- --exact --test-threads=1 --nocapture stream::scan_cost::signatures` to measure this build. For the baseline, copy `src/stream/scan_cost.rs` to the same path in a scratch checkout of `9f88c19`. Append `#[cfg(test)]` and `mod scan_cost;` on separate lines to `src/stream.rs`. The original command on that revision was `cargo test --release --offline --locked --bin mica -- --exact --test-threads=1 --nocapture stream::scan_cost::signatures`.

**v0.7.1 · Recover 100 jobs without holding a page of parsed records.** The [reader](src/store.rs) now encodes each job directly into the outgoing page and uses the buffer length to enforce the 24 KiB array limit. It can release the parsed job immediately. If an item would overflow the page, the reader removes it along with its comma and resumes from the last delivered ID on the next call.

| Summary bytes per job | Pages | Peak RSS · v0.7.0 → v0.7.1 | Elapsed · v0.7.0 → v0.7.1 |
| ---: | ---: | ---: | ---: |
| 272 | 2 | 4.17 → 3.94 MiB | 6.97 → 6.76 ms |
| 1,995 | 10 | 4.90 → 4.54 MiB | 10.42 → 9.46 ms |

[Four paired runs](evidence/page-cost.json) on macOS arm64 alternated the two builds. Each median covers one MCP process from startup to clean exit, including initialization and every page. Input was prepared in advance. Python and result checks were outside the measurement. Both builds matched the jobs and cursors computed from individual reads. Timings vary, especially on short jobs.

Run `python3 examples/page_cost.py` for the current build. To repeat the comparison, pass `--baseline` followed by the path to a local v0.7.0 binary built from commit `104d25f`. The [driver](examples/page_cost.py) runs the two fixtures separately.

**v0.7.0 · When does a job need a reply?** The [comparison](examples/latency_cases.py) runs each script on the same 100 five-row reports. Each test has two outcomes drawn from failures at 79, 80 or 81 ms and a pass at 100 ms. A skipped row completes each report. Every summary and state agreed with an independent Python calculation.

| Script | Waiting jobs | Waiting summaries (bytes) | All summaries (bytes) | Peak CLI RSS |
| --- | ---: | ---: | ---: | ---: |
| [triage.mica](examples/triage.mica) | 99 | 18,066 | 18,161 | 4.250 MiB |
| [latency.mica](examples/latency.mica) | 91 | 17,245 | 18,289 | 4.344 MiB |

Eight reports contained failures only below 80 ms. Those jobs finished locally. With fewer matching groups and a saved threshold, total summary storage rose by 128 bytes across the batch. Run `python3 examples/latency_cases.py` to reproduce the [macOS arm64 sample](evidence/latency.json). Each batch used four scan workers. RSS excludes Python and subsequent MCP reads. Model costs and diagnostic accuracy remain unmeasured.

**v0.6.0 · Check the denominator.** With three rows per signature there are ten ways to split the rows among passed, failed and skipped. [The checker](examples/rate_cases.py) pairs two signatures to cover all 100 combinations of counts. All results matched Python's exact fractions. In **9 of 100** cases, ordering by rate changed which test came first. Sixteen cases had no failures. This small grid gives no estimate of how often priorities change in real CI.

Run `python3 examples/rate_cases.py`. In [one macOS arm64 run](evidence/rates.json), the CLI scanned 100 distinct six-row files with four workers and peaked at **4.219 MiB** RSS. The measurement excludes Python and subsequent MCP reads. The rate calculation tracks every signature that ran, including those with only passes, up to 2,048 per report.

**v0.5.0 · Recover 100 summaries in two calls.** After a clean restart, the [recovery example](examples/recovery.py) retrieved the same waiting records both ways. The original six-row input had already been removed. The first page held 54 jobs and the second held 46. After 37 replies, the same comparison covered the remaining 63 jobs.

| Waiting | Calls with individual reads | Calls with details | Total bytes with individual reads | Total bytes with details |
| ---: | ---: | ---: | ---: | ---: |
| 100 | 101 | 2 | 80,890 | 51,487 |
| 63 | 64 | 2 | 51,025 | 32,617 |

[Recorded traffic](evidence/recovery.json) includes both directions of each stdio tool call and its newline. It excludes initialization, job setup and decisions. For 100 jobs the largest response grew from 10,203 to 27,669 bytes. Larger summaries may need more pages. The example measures neither model charges nor interactive latency.

Run `python3 examples/recovery.py` after the quickstart build. To check the original behavior, point `MICA_BIN` at v0.4.3 (commit `ca3aeb3`) and add `--individual-only`. The default calls and byte counts matched on both builds.

**v0.4.3 · Does a retry need a writer?** In [three local MCP sessions](examples/replay_cost.py), Mica committed 100 answers, retried all 100 and read them back. All answers matched. Both versions committed each answer once. Replaying the answers opened **100 → 0 SQLite write transactions**. First commits still opened 100.

| 100 calls per session | v0.4.2 elapsed | v0.4.3 elapsed | Peak RSS (v0.4.2 → v0.4.3) |
| --- | ---: | ---: | ---: |
| First commit | 58.575 ms | 61.301 ms | 4.039 → 4.016 MiB |
| Replay | 13.119 ms | 11.797 ms | 3.930 → 3.781 MiB |
| Read back | 11.934 ms | 11.989 ms | 3.875 → 3.891 MiB |

**The first 100 commits took 2.726 ms longer.** Median replay time fell by 1.322 ms. Reusing two prepared statements in a separate trial left a similar first-write cost, so the simpler implementation shipped. [All four pairs for each trial](evidence/settle.json) are included. A write transaction need not change any rows. These counts say nothing about physical disk writes.

Each stage on macOS arm64 includes server startup, initialization and clean exit. The driver prepares stdin in advance. Python, batch creation, result checks and interactive latency are outside the measurements. Run `python3 examples/replay_cost.py` with `MICA_BIN` set to each release build, reversing the order each round. The v0.4.2 baseline is commit `2d62499`. For separate counting builds, log each successful transaction start in [Store::settle](src/store.rs) and count the lines in each session. The timed builds omit logging.

**v0.4.2 · Earlier MCP comparison.** Building tool descriptions only on `tools/list` removed 600 list constructions from the same 300 calls. [The earlier data](evidence/replay-cost.json) compares v0.4.1 with v0.4.2.

**v0.4.1 · How much work can 100 jobs share?** When 50 jobs read each of two files, the batch now scans twice. Median CPU time fell **45%**. Elapsed time stayed near **48 ms**. Each job still gets its own database transaction.

| Input files | Version | Scans | CPU time | Elapsed | Peak RSS |
| --- | --- | ---: | ---: | ---: | ---: |
| 2 shared | v0.4.0 | 100 | 72.355 ms | 48.302 ms | 4.438 MiB |
| 2 shared | v0.4.1 | 2 | 39.839 ms | 48.353 ms | 4.188 MiB |
| 100 separate | v0.4.0 | 100 | 76.785 ms | 52.191 ms | 4.454 MiB |
| 100 separate | v0.4.1 | 100 | 76.599 ms | 52.828 ms | 4.399 MiB |

[Four paired runs on macOS arm64](evidence/scans.json) used 100 IDs and a four-slot limit. Both layouts used the same two synthetic reports, each expanded to 768 rows. With a separate filename per job, the CPU savings disappeared. The table shows medians for the CLI process including startup and persistence. A separate diagnostic build counted calls to `stream::analyze`. The [driver](examples/peak_batch.py) verified all 100 results over MCP after each timed run.

To reproduce, use this version of the driver and point `MICA_BIN` at the release build of each version in turn (v0.4.0 is commit `02d0859`). Run `python3 examples/peak_batch.py --files 2 --copies 256`, then repeat with `--files 100`. Reverse the version and layout order each round. v0.4.1 also reports the scan count directly.

**v0.4.0 · Checking the result.** In [one local run](evidence/peak.json) on macOS arm64, the CLI batch used four scan slots and peaked at **4.250 MiB** RSS. The [driver](examples/peak_batch.py) reused each three-row fixture 50 times. After the batch exited, a separate MCP client read all 100 results over stdio. All matched an independent single-pass maximum. Python and the later reads are outside the RSS measurement. This small check runs with the daily suite.

**v0.3.1 · Historical comparison on larger inputs.** The [three recorded rounds](evidence/benchmark.json) ran on **macOS arm64**. Each round used 100 different synthetic reports with 4,096 rows each, **409,600 rows** and **24,530,999 bytes** in total. The [benchmark](scripts/benchmark.py) checked failure counts and the top five groups against an independent calculation for every report in every mode.

| Program | Scan threads | Durable state | Median peak RSS | Median wall time |
| --- | ---: | :---: | ---: | ---: |
| Rust streaming control | 1 | No | **2.516 MiB** | 65.57 ms |
| Rust retaining all inputs | 1 | No | 25.922 MiB | 64.18 ms |
| **Mica v0.3.1** | **4** | **Yes** | **4.562 MiB** | **43.11 ms** |

**The streaming control uses the least memory.** For a one-off count, start with a [simple stream](examples/control/control.rs). Mica earns its place when a caller needs to leave work pending, reconnect or retry replies. With 100 jobs waiting, the summaries totalled **36,730 bytes**. The largest was **368 bytes** and the main database was **98,304 bytes**.

- **Measurement scope.** RSS is the high-water mark of one process. Wall time covers that command, including startup. The subsequent correctness checks, Python driver and external tools are outside the measurement. Thread counts differ, so these numbers cannot isolate an implementation speedup.
- **Run-to-run variation.** The first streaming run took 754.13 ms. The table reports the median of all three, including that run. See the raw rounds before comparing machines.
- **Eight clients.** A [separate test](evidence/contention.json) checked 100 summaries across eight processes sharing one home. Their individual peak RSS values sum to 34.156 MiB. The peaks could occur at different times.
- **Open questions.** The benchmark made zero model calls. It leaves model costs, diagnosis quality and interactive performance on a 16 GB laptop unmeasured.

</details>

### Reproduce the measurements

**Daily checks.** After the quickstart build has cached the dependencies, install `rustfmt` and `clippy`. The [daily suite](scripts/verify.sh) runs Cargo offline and selects tests by name. It checks formatting, types, aggregation, CLI and MCP over stdio, deadlines and replay after a clean exit. Use temporary synthetic inputs only.

```sh
sh scripts/verify.sh source
```

The daily check runs the four tests from the [build](examples/decision.rs) and [billing](examples/field_check.rs) examples in the CLI test process. Engine changes save two test links and launches. Editing only an example relinks the CLI test program. Clippy still checks both standalone examples. Running the examples and building the release CLI work as before.

For the daily Rust tests, the two Mica packages keep source line numbers for backtraces and omit local variable and type information. To debug the tests with full symbols, set `CARGO_PROFILE_TEST_DEBUG=2` on the daily command. This choice does not change the release build or a separate `cargo test`. Switching settings may leave two sets of test artifacts in the same build directory.

The daily source check runs the dependency and [license notice checks](scripts/notices.py) alongside `cargo fmt --all --check`. Both must succeed before Clippy starts. Cargo resolves the two supported targets together for the notices. After building the CLI, the runner checks `mica --version` before checking the first script. On macOS a repeated build can replace the release file with identical bytes. The daily runner can reuse a regular executable in `target/release/deps` if `cmp` confirms an exact match to the freshly built `target/release/mica`. If none matches it uses the release path. `MICA_TEST_SERIAL=1` always exercises the release path, checks notices before the builds and runs the version check on its own.

The daily suite loads the [walkthrough](tests/readme.py) once. Each `--next` starts a new unittest group with its own result and timing. A failure stops later groups. The host compares results in question order. Single-answer commands each have a private directory. The rehearsal checks each round separately. The 38 extra checks for boundary rows, varied inputs and ranking limits use one session per group. Each request keeps its own script, input digest and independent expected result. Set `MICA_TEST_SERIAL=1` to start a separate process for each of these 38 inputs. Mica checks 30 pairs of long and short scripts with `same_plan`. Python checks the returned plans against the recorded summaries and limits. With `MICA_TEST_SERIAL=1` Python compares both plan encodings byte for byte. Mica checks numbering, unique task IDs and script bytes saved per family. Independent Python answers cover 91 inputs. Byte differences do not predict model cost.

The [plan comparisons](tests/readme.py) use `check --scripts`. The [fixed alternatives](examples/contrasts.py), short queries, paired answers and limit checks use [`run --scripts`](#check-and-run-independent-scripts). The [answer checker](examples/check_answer.py) pins each practice answer and runs its samples with `run --inputs`. The walkthrough also checks selected cases one input at a time. For the 19 command examples, each option and exit status combination in a test goes through a separate Python process once. Repeats use the same entry point with private streams. `MICA_TEST_SERIAL=1` runs all 19 as standalone commands. With Python 3.12 or later, set `MICA_TEST_DURATIONS=1` on the daily command to have `unittest` print individual times within each group.

The [full](examples/question.py) and [short](examples/brief.py) handout commands use their own argument parsers in the resident interpreter. The walkthrough checks every byte for all 40 invocations, then runs one separate CLI process for each distinct option combination. `MICA_TEST_SERIAL=1` repeats all 40 as independent commands.

For all 30 [script tasks](examples/tasks.json), the host checks the task ID, source, input digest and independent answer before running the pair. Each pair has a private directory. It compares two fresh `run` processes byte for byte, one using a file and one using `-e`. Up to three pairs run concurrently. The host checks results in task order. [CLI tests](src/cli_tests.rs) compare every parsed field with the full argument parser. The common invocation test reuses the command definition and parses each argument list independently. Set `MICA_TEST_SERIAL=1` to rebuild the parser for each case.

For common `run` calls the CLI reads the script, arguments and approvals in one pass. You can put `--parts` or `--manifest` before or after the script. Use `--parts` for one report over an ordered list of files. With `--top-only`, Mica still checks any supplied program and input digests before returning the ranking. Use `--manifest` for separate reports with input digests on individual entries. The same parser handles `--inputs` arrays and sessions, which check each frame separately. Conflicting or unrecognized combinations go through the full parser. Both paths use the same approval and execution checks.

The [handoff](examples/handoff.py), [sum](examples/sum_cost.py), [filter](examples/filter_cost.py) and [brief](examples/brief_cost.py) checks run up to three independent Python commands alongside one Mica scan. The handoff and [named sum](examples/named_sum.py) checks use [report text](#forward-the-exact-report) to compare bytes and digests in a session. Rejected rows and the original handoff inputs still go through standalone processes. `MICA_TEST_SERIAL=1` runs the script pairs and these comparisons in sequence with standalone reports.

Across 91 practice inputs, the walkthrough also checks each [ranking reply](#keep-the-group-count-with-a-short-ranking) byte for byte against Python, including its ID and group count. It keeps standalone `--top-only` calls for all 30 original tasks. `MICA_TEST_SERIAL=1` runs the full and projected commands separately on all 91 inputs.

The first three [acceptance](tests/acceptance.py) lists run alongside the two [deadline checks](tests/scheduling.py) in four processes. The expiry test still waits for the real deadline. Each acceptance interpreter runs `init` once and copies the empty database bytes into a fresh temporary home for each subsequent case. No test shares a live database. The host prints results in list order and waits for all four processes to finish their checks before running the last list, which includes tests with their own workers. Any failed list fails the check. Set `MICA_TEST_SERIAL=1` on the daily command to run all five lists in sequence with a separate `init` per case. Timings can overlap. Measure the entire command to compare elapsed time.

On macOS, the daily acceptance runner lets Python use `posix_spawn` for local Mica commands and stdio sessions when the worker is single-threaded and has no inheritable descriptors beyond standard I/O. It checks again before each launch. If it cannot verify this, it keeps Python's default descriptor handling. The serial control uses the default throughout. Each command still runs in a separate process.

Some tests in the last list compare several local reports or selections. Each such test opens its own [session](#reuse-a-program-between-requests) on the first comparison. It sends a fresh ID, script, input and input digest for each request and compares the original output bytes. The session closes before the test home is removed. Checks of CLI flags, rejected inputs and restarts keep their separate invocations. `MICA_TEST_SERIAL=1` runs these comparisons with a fresh `run -e` process for each input.

The missing-field check uses [a short session](#reuse-a-program-between-requests) and verifies the command exit and diagnostic independently for one example per field role. `MICA_TEST_SERIAL=1` also checks every such diagnostic against a standalone invocation.

The integer tests compare exact selected bytes in two sessions, one per integer mode. They also keep a standalone check for each form. When Node.js is available, the final acceptance list imports the [JavaScript assertions](tests/handoff.mjs) once. Each call names a fixed function and passes fresh JSON data over stdio. `MICA_TEST_SERIAL=1` repeats all 32 selections through standalone commands and uses a fresh Node.js process per JavaScript call.

**Extended checks require a separate decision.** These include local Unix sockets, abrupt exits of test processes, file size limits, database allocation failure, competing clients and benchmarks. Review the suite first and use an isolated, authorized environment. The daily command never runs these checks. Directly running a Python test file can select its entire suite.

For extended measurement reports, the local runner takes `--extended source NEW_REPORT_DIR`. The [strict Linux runner](scripts/cloud.sh) takes `--extended NEW_REPORT_DIR source`. Both require the explicit flag before a report directory. The Linux runner requires Unix socket support, records the host and checksums, and [checks the measurements](scripts/summarize.py) against the executable. A daily pass provides no evidence for these trials.

| Platform | Evidence available for v0.23.0 |
| --- | --- |
| macOS arm64 · Rust 1.92 | Daily CLI, stdio and clean restart verified. Extended checks have not been repeated for this version. |
| Linux x86_64 · musl | Native Linux and cloud verification are pending. |

## Operating guide

### Submit a batch

Continue with the two files created above. The manifest is a JSON array. A CLI `--script` argument takes a **file path**.

```sh
printf '%s\n' '[{"id":"a","input":"ci.jsonl"},{"id":"b","input":"run.jsonl"}]' > "$MICA_HOME/jobs.json"
mica_demo batch "$MICA_HOME/jobs.json" --workers 2
mica_demo status
```

**One scan per filename.** A batch runs one script. Jobs naming the same file share its scan result for that batch only. Different names get separate scans even when the bytes match. Each job keeps its own request, deadline, saved summary and decision. Receipts follow manifest order. A later batch reads the files again.

Each new job commits independently. If some fail, `batch` exits with code `2` and reports per-item errors. Fix the failures and retry the manifest. Unchanged successes return `created: false`. A second submission with the same ID must preserve the input filename, file contents, script source, arguments and TTL. Argument order can change. Names and values must match exactly. Changing `k=1` to `k=01` needs a fresh ID even when the result is identical.

Up to four [scan slots](src/slots.rs) are shared across processes using the same home. `worker_limit` reports the initial grant, which can be partial. Unused slots are released before scanning. `scan_workers` counts the threads that perform scans. For a single filename, the calling thread scans the file and releases its slot before saving any job. This counts as one scan worker. `input_scans` counts attempted scans, including failures. If all slots are busy, the default wait is five seconds. Use the global option `--slot-wait-ms 0` to fail immediately or set up to 60,000 ms. Waiting jobs consume no slots. Other homes, client processes and model requests have separate resource needs.

### States and recovery

| State | What you can do |
| --- | --- |
| `waiting` | Use `show ID` to read evidence. Call `resolve ID REQUEST [ANSWER]` or `cancel ID REQUEST`. Omit the answer to read stdin. You can [check the report behind a reply](#check-the-report-behind-a-reply). |
| `done` | Read the result. Repeating a previously committed answer byte for byte returns `committed: false`. |
| `cancelled` | Read the evidence or repeat the cancellation. Late answers are rejected. |
| `expired` | Inspect the evidence. A new attempt requires a fresh ID. |

**Retrying a reply.** Once the job has reached a terminal state, `resolve` and `cancel` compare the stored request, state and exact answer in a read. A matching retry returns `committed: false`. A changed answer or a different decision is rejected. For waiting jobs, the write transaction checks expiry and updates only the matching request while it is still waiting. If the state has changed, Mica checks the recorded result again.

`submit` and `batch` accept `--ttl-seconds 1..604800`. With no deadline a job can wait indefinitely. A retry never extends the original deadline. A later operation checks the clock and records expiry. `show` reports `expires_at_ms` in Unix milliseconds or `null`. Expiry cannot withdraw an external request already sent.

### Limits and trust

Use one private local directory per trusted operator. The CLI defaults to `.mica`. Keep the database, lock files and `inputs/` on the same local filesystem. Leave input files and `.scan-*.lock` files in place while scans run. A request key correlates a reply with a job. Access control depends on filesystem permissions.

| Resource | Current bound |
| --- | --- |
| Job ID and input name | 1–80 ASCII characters, starting with a letter or digit, then letters, digits, `.`, `_` or `-`. Manifest entries and stored jobs require a flat `.jsonl` name. No symbolic or multiple hard links. |
| Input | 32 MiB, 500,000 rows, 16 KiB per row including the line ending, 2,048 distinct matching keys (simultaneously open groups for streaks) |
| Scan | 30 seconds checked between reads. A blocked OS read can take longer. |
| Program / summary / answer | 4 KiB / 8 KiB / 4 KiB |
| `run --manifest` | 1–100 unique IDs, a 256 KiB list and one scan slot. Scan limits apply per file. |
| `run --inputs` | 1–100 unique IDs, 256 KiB including the JSONL strings and one scan slot. Scan limits apply per input. |
| `run --session` | 1–100 unique IDs, 256 KiB per request line including the newline. One scan slot per request. |
| `check --scripts`, `run --scripts` | 1–100 unique IDs, 256 KiB for the whole array. One scan slot for `run`, a separate summary budget per entry. |
| Stored batch | CLI accepts 1–1,000 jobs in a 256 KiB manifest. MCP accepts 1–100 per frame. Both allow 1–4 scan workers. |
| Home | 10,000 job records, up to 8,192 main database pages. Input budget defaults to 256 MiB per home. |
| MCP | 64 KiB per incoming frame. `serve` uses stdio. `daemon` handles up to four sessions on `mica.sock` in the configured home. |

Mica has no OS sandbox, tenant isolation or hard limit on total memory or directory size. Treat all keys, signatures and model answers as untrusted data. Avoid sending private fields to a model.

### Storage budgets

**What stays on disk when the queue empties?** Run `python3 examples/retention.py` after the quickstart build. The [example](examples/retention.py) creates 100 jobs from the six-row fixture, records 37 replies, closes the session and retries all 100. Each answer is 12 UTF-8 bytes. The [recorded run](evidence/retention.json) counted each answer once.

| Replies saved | Waiting summaries (bytes) | All summaries (bytes) | Answers (bytes) | Main database (bytes) |
| ---: | ---: | ---: | ---: | ---: |
| 0 | 27,200 | 27,200 | 0 | 86,016 |
| 37 | 17,136 | 27,200 | 444 | 90,112 |
| 100 | 0 | 27,200 | 1,200 | 94,208 |

`status` and `mica_status` return `retained_summary_bytes` across **all** jobs, including cancelled and expired ones. `waiting_summary_bytes` is the subset still awaiting a reply. `retained_answer_bytes` measures the saved text before JSON escaping. The database already includes these values along with metadata, indexes and free space. Adding them to `db_bytes` would double count them.

After all 100 replies, reading every known ID with `mica_show` transferred **71,488 bytes**. When only the totals mattered, one `mica_status` call transferred **737 bytes**, up from 673 in v0.6.0. Both approaches agreed at every step. The figures count MCP requests and responses over stdio, including newlines, on macOS arm64. They exclude initialization, job creation and submission of answers. Model costs remain unmeasured.

Use `quota` to inspect a home or change its limits. The commands below operate on the disposable walkthrough home. An MCP client can inspect `mica_status.storage`. Only the local CLI can change limits or reclaim files.

```sh
mica_demo quota
mica_demo quota --input-bytes 67108864 --db-pages 4096
mica_demo status
```

- **Input files.** The limit applies to the combined logical size of regular files directly in `inputs/`. The JUnit importer checks before writing each row. An external copy can exceed the limit. Mica then refuses new scans and batches. You can still inspect and settle existing jobs if SQLite has space.
- **Database.** `--db-pages` ranges from the current page count through 8,192. Check `db_page_bytes` before converting to bytes. Running servers read the policy again on writes. A failed allocation leaves the reply pending. Increase the limit within the allowed range or restore free space, then retry the same request and answer.
- **Accounting.** `tracked_bytes` adds the input bytes, main database and visible SQLite sidecar sizes. A snapshot can miss journal peaks. It excludes nested folders, unrelated files, filesystem overhead and other programs. Keep enough space for rollback journals. The input budget accepts 0 to 1 TiB.
- **Maintenance.** Import, configuration and reclamation require exclusive access to the input directory. Retry an `inputs busy` error once scans or maintenance finish. Leave `.inputs.lock` in place.

To preview reclamation, run `mica_demo prune-input ci.jsonl` after every job using that filename has finished. The batch above leaves job `a` waiting. Resolve or cancel it first. The preview returns a byte count and SHA-256 digest. Only `prune-input NAME --apply DIGEST` removes the file. Mica checks the digest against a terminal job and the current file. It retains all answers and replay keys. Keep an independent copy if you plan to rescan. Never replace files during maintenance.

[Inspect the storage code](src/storage.rs) · [Run the failure tests](tests/storage.py) · [Replay a full database](scripts/storage_trial.py)

**Upgrading from v0.1.0 or v0.2.0.** Stop all clients and back up the entire home. Opening a legacy database with a stored job command in v0.23.0 migrates it to format 3. Restoring the backup is required to return to an earlier database format. Published versions from v0.3.0 through v0.23.0 share format 3. This development build requires at least format 4 for [multi-file jobs](#one-report-across-files) and format 5 for [jobs waiting for positions](#reply-with-list-positions). Old summaries keep their original fields. A new ranking requires a fresh job ID and access to the input. Older records lack an input digest, so those records alone cannot authorize file removal. See the [v0.2.0 to v0.3.1 upgrade check](evidence/upgrade-03.json) and [test driver](scripts/check_upgrade.py). To archive completed work, verify a full backup and start a new home.

## Roadmap

We want an agent to write a short script that a developer can check at a glance. New operations should solve several everyday tasks with the same rules. Start with a question that the current output cannot answer and a simple streaming solution.

- [x] Filter, count and sum flat JSONL records with typed field selectors.
- [x] Check [30 small tasks](examples/tasks.json) against independent answers. Keep CI as a regression suite for streaming, waits and replay.
- [x] Compare two inputs per question and [report which answer fields differ](evidence/contrasts.json).
- [x] Check two build inventories. The host still has to match paths, reject duplicates and compute growth. Keep the direct function.
- [x] Decide whether to rerun unresolved failures or cover tests that have only skipped. A direct function tracks both in one pass. Mica still needs host logic and sometimes a second pass. Keep the function.
- [x] Rehearse grading on 98 public inputs. Preserve first attempts and corrections. Leave missing cost data unknown.
- [ ] Compare Mica, Python and jq on independently written tasks excluded from development. Give the same model the same question, original input, tools and at most one correction. Record first and final accuracy, generated tokens, elapsed time and cost per correct result. Include instructions, feedback and failed attempts.
- [ ] Improve diagnostics using the mistakes found in those runs.

The runtime target is **100 logical jobs on a 16 GB laptop** with at most four scan slots. A stored job can pause once. It keeps its summary and request key, releases its slot and can resume in a later process. Whole-machine responsiveness, native Linux results and performance on authorized workloads still need verification.

## Developing in the open

Start with [the replay example](examples/replay.py) and the [contributor guide](CONTRIBUTING.md). Try the [eleven-row report](examples/rare-failure.jsonl). Can you find the 8,000 ms failure that disappears from the top five? Show which question the summary could answer and which evidence it lost. Leave real reports, credentials and local databases out of shared examples.

[Third-party notices](THIRD_PARTY_NOTICES.txt) cover the Cargo dependency sources and bundled SQLite. Regenerate them with [the notice script](scripts/notices.py) after updating dependencies.

## License

Copyright 2026 Mica contributors. Mica is licensed under the [Apache License, Version 2.0](LICENSE). The dependencies listed in the third-party notices retain their own terms.

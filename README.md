**English** · [简体中文](README.zh-CN.md)　 / 　[Quickstart](#quickstart) · [Rust](#run-inside-a-rust-process) · [MCP](#connect-an-agent) · [Full guide](GUIDE.md)

# Mica

**A small scripting language for AI agents.** Give Mica a few lines of typed code and a stream of JSON objects. It checks the script, reads the stream once and returns a compact answer. The host keeps control of the data and decides what happens next.

v0.23.0 · Experimental · Rust library · Local CLI · MCP over stdio · [Apache-2.0](LICENSE)

**Which file type takes up the most space in this build?** Keep files of at least 1 KiB. Add their sizes by extension and return the top three.

```text
jsonl.at_least(.bytes, 1024)
jsonl.sum_by(.extension, .bytes, 3)
```

```json
[{"key":"map","sum":8192},{"key":"js","sum":6144},{"key":"css","sum":1024}]
```

In [this build](examples/files.jsonl), one source map takes up more space than both JavaScript files combined. Try [the next build](examples/files-grown.jsonl) with the [same script](examples/size-short.mica). One file grew by 4 KiB. The counts are unchanged, and JavaScript now leads with **10,240 bytes**.

**Experimental applications**　Start with [build review](examples/apps/decision/main.mica) or [room booking](examples/apps/booking/main.mica). Build from source to use the separate `mica app` entry. Released builds and ordinary scripts keep their existing interfaces. [Run, check and modify the applications](docs/apps/README.md). [Share modules across applications](docs/apps/README.md#share-modules-across-applications). [Keep bookings across requests](docs/apps/README.md#one-booking-across-processes) and [locate conflicts under a new policy](docs/apps/README.md#change-a-policy-without-losing-bookings).

## Quickstart

Use a Unix shell, Rust 1.89 or newer, Cargo and a C compiler for bundled SQLite. The first build needs cached dependencies or network access. Hosts that provide SQLite can [build a smaller CLI](GUIDE.md#use-system-sqlite). Running Mica needs no API key.

```sh
git clone https://github.com/coderneme/mica.git
cd mica
cargo build --release --locked --bin mica
./target/release/mica run --top-only examples/size-short.mica < examples/files.jsonl
```

Leave off `--top-only` for the full report. It tells you how many rows matched and whether any groups were left out of the ranking. To reject an extra qualifying group, [check the count before the cutoff](GUIDE.md#check-the-number-of-qualifying-groups). For repeated decisions [keep the count with each ranking](GUIDE.md#keep-the-group-count-with-a-short-ranking). A malformed row stops the command before it prints an answer.

## How it works

| What you need | What to use |
| --- | --- |
| A number for a decision | [Check whether a slow call also incurred a charge](examples/paid-check.mica) with `Program::matched` |
| Number of qualifying groups | [Filter group totals](GUIDE.md#which-groups-qualify-for-review) and read `groups` or use Rust's `Program::counts` |
| Same group count, different keys | [Check the approved set](GUIDE.md#check-which-groups-qualify) after filtering, including keys below the cutoff |
| Same keys, wrong tool over budget | [Check increases and decreases separately](GUIDE.md#check-which-groups-increased-or-decreased) before either list is shortened |
| Totals by account or build number | [Group by integer keys](GUIDE.md#group-by-integer-keys) to preserve adjacent wide IDs and break ties by numeric value |
| Net usage per project and tool | [Group by multiple fields](GUIDE.md#group-by-multiple-fields) and check each component of the key |
| Every qualifying group | Use [`all`](GUIDE.md#return-every-qualifying-group) to require the complete list. An oversized report fails before delivery |
| Tools meeting both a count and a net usage threshold | Check both with [`group_by`](GUIDE.md#count-and-sum-for-the-same-group). Use [`count_if`](GUIDE.md#count-charges-and-keep-refunds) to count charges and keep refunds |
| Which tool had the largest single charge? | [`max_by(.tool, .units, 1)`](GUIDE.md#rank-by-the-largest-observation) keeps the peak even when a refund cancels the charge |
| Stage with the longest average duration | [Rank by mean](GUIDE.md#rank-by-mean) with `.mean` and keep the exact sum and count for review |
| Use a prior average as a threshold | Pass the [original sum and count](GUIDE.md#use-a-previous-mean-as-a-threshold) with `ratio($sum, $count)`. Use [`above`](GUIDE.md#review-only-groups-above-a-threshold) to exclude equal means |
| Different budgets for each tool | Use [`per_group(.budget)`](GUIDE.md#compare-each-group-with-its-own-threshold) for a column or [`per_group($budget)`](GUIDE.md#match-a-prior-report-by-full-key) to look up a budget by key before ranking |
| Does the prior report use the same metric and filters? | [`same_metric($prior)`](GUIDE.md#check-the-same-metric-across-reports) checks them before reading the current input. [Bind a saved reference by receipt](GUIDE.md#bind-a-saved-reference-by-receipt) |
| Compare two builds in one log | [`same_metric(.build == $old: int)`](GUIDE.md#compare-two-periods-in-one-scan) checks both builds in one scan |
| Did every slow case recover? | [Pair the inputs before filtering](GUIDE.md#pair-inputs-before-filtering) to distinguish zero matches from an incomplete run |
| Compare sizes for the same set of files | [`jsonl.require_pairs(.path: text)`](GUIDE.md#check-that-both-periods-cover-the-same-objects) checks paths before ranking extensions |
| Which tools gained or lost the most usage? | [`changes(.sum, same_metric(.period == "old"))`](GUIDE.md#rank-increases-and-decreases-together) ranks both directions in one scan and reports exact signed differences. Add [`"overall"`](GUIDE.md#compare-all-eligible-groups) to check the full change before either cutoff |
| Which groups entered or left the list? | Use [`"union"`](GUIDE.md#compare-groups-entering-and-leaving-a-set) in `changes` to include new and departing groups and show how much each contributed |
| Which tool went furthest over budget? | [`excess(.sum)`](GUIDE.md#rank-by-the-amount-over-a-threshold) ranks each tool by net usage minus its own budget. You can also [require a minimum net usage](GUIDE.md#apply-a-common-minimum-and-a-group-reference-to-the-same-measure) |
| Which group of files grew fastest? | [`growth_rate(.sum)`](GUIDE.md#rank-by-growth-rate) ranks by exact rate and can [require both an absolute and a relative increase](GUIDE.md#require-both-an-absolute-and-a-relative-increase) |
| Does any tool use over half the total? | [`share(.sum)`](GUIDE.md#compare-each-group-with-the-overall-total) checks each tool’s share of net usage before taking the top results |
| Busiest node within 10% of total traffic | [Pick a canary](GUIDE.md#pick-a-canary-with-a-traffic-cap) using `at_most(share(.sum), ratio(1, 10))` before ranking |
| Do all canaries together fit within 10%? | Check [`share(top(.sum))`](GUIDE.md#check-totals-for-the-final-list) on the final list and stop delivery if it exceeds the cap |
| Stage with the highest share of slow calls | [Rank by share](GUIDE.md#rank-by-share) using `indicator(.duration_ms >= 50)` or [compare each call with its own budget](GUIDE.md#compare-each-call-with-its-own-budget) |
| Largest group within budget | Apply [`at_most` or `below`](GUIDE.md#set-an-upper-bound-on-groups) to sums, counts or exact means before limiting the ranking. Use [each group's own budget or prior result](GUIDE.md#set-a-different-cap-for-each-group) when limits vary |
| Which tool has room for a new job? | Use [`headroom(.sum)`](GUIDE.md#rank-by-remaining-capacity) to rank tools by budget minus net usage after excluding those without enough room |
| Route with the lowest failure rate | Compare exact ratios with [`asc(.mean)`](GUIDE.md#rank-by-the-lowest-value) or change the direction of just the second measure |
| Prefer the higher total when counts tie | [Rank by two measures](GUIDE.md#rank-by-two-measures) before applying the limit. [Wrap long calls](GUIDE.md#wrap-long-calls) as needed |
| Review every group tied for first place | Use [`with_ties(1)`](GUIDE.md#keep-ties-at-the-cutoff) in the limit position |
| Require a sole leader before review | [Stop if a tie crosses the cutoff](GUIDE.md#stop-if-a-tie-crosses-the-cutoff) with `reject_split_ties(1)` |
| Find the most frequent charges and the highest net usage | Use [`separate`](GUIDE.md#rank-count-and-sum-separately) for two rankings from one scan |
| Review each tool once across both rankings | [`merged(2)`](GUIDE.md#share-review-slots-across-two-rankings) allows at most two distinct tools and preserves both positions |
| Charges and refunds for one tool span files | Use [`run --parts`](GUIDE.md#one-report-across-files) to filter and rank groups after reading all records |
| Compare the winner of each run | Wrap original JSONL text with [`run --inputs`](GUIDE.md#separate-reports-from-memory) to keep reports independent and wide integers exact |
| Compare different scripts or arguments | [Check and run a list](GUIDE.md#check-and-run-independent-scripts) with `--scripts`. A failed entry stops the whole delivery |
| Match a forwarded batch to its approved inputs and programs | Add `--receipts` to `run --inputs` or `run --scripts` and [verify the complete reply](GUIDE.md#verify-a-forwarded-batch) before reading any item |
| Choose the next input after seeing a result | Keep [one local process](GUIDE.md#reuse-a-program-between-requests) with `run --session`. For forwarded replies, add `--receipts` and check the ID and digests. Use [`--summary-text`](GUIDE.md#forward-the-exact-report) for the original report bytes |
| Forward selected rows without rounding build numbers | [Allow selections in the session](GUIDE.md#forward-selected-rows-in-a-session) and pass the `jsonl` string intact |
| Complete sums and counts arrive in parts | [Check both scripts](GUIDE.md#check-a-partial-report-handoff), [keep the original fields](GUIDE.md#keep-the-original-grouping-fields) and [combine observations](GUIDE.md#combine-partial-reports) with `totals(.sum, .count)` |
| Different thresholds or names for one rule | [Pass values with `--arg`](GUIDE.md#pass-values-to-the-same-script) or reuse a Rust `Template` |
| Individual rows in input order | [Select paths and sizes](examples/paths.mica) with `jsonl.select` |
| Distinguish zero matches from an incomplete transfer | Use [`"counted"`](GUIDE.md#check-the-final-row-count) on both sides to check the final count of each input |
| Two scripts that exchange rows | [Check both ends](GUIDE.md#check-two-scripts-that-exchange-rows) with `check --from-select`. Add [`--preserve-matches`](GUIDE.md#keep-the-rows-the-consumer-needs) to detect upstream filters that could drop needed rows |
| Catch a script or argument change after approval | Use [`check --pin`](GUIDE.md#run-the-exact-program-the-host-checked) and verify the digest at execution |
| Recover a missing receipt after an input changes | [Record request IDs before submission](GUIDE.md#record-request-ids-before-submission) and check the saved job with `show --request` |
| Detect missing rows or whole files in transit | Use [`--input-sha256`](GUIDE.md#check-the-input-approved-by-the-host) for one input or [the ordered file list](GUIDE.md#check-the-whole-file-list) |
| Stop on a repeated file path or billing event | Declare the [unique identity](GUIDE.md#reject-duplicate-identities) before filtering |
| Did both builds measure the intended files? | Check an [approved inventory](GUIDE.md#check-an-approved-inventory) for omissions or substitutions shared by both builds |
| Select one billing cycle or build ID | [Match an exact integer](GUIDE.md#match-an-exact-integer) with `jsonl.equals` |
| Distinguish a small file from a missing inventory entry | [Require a matching input row](GUIDE.md#require-a-matching-input-row) before filtering |
| A host that accepts only a limited integer range | Check each input value or final group sum with [`jsonl.require_range`](GUIDE.md#check-integer-ranges-before-delivery) |
| Consecutive source IDs with missing or repeated entries | [Require each ID exactly once](GUIDE.md#check-consecutive-ids) and [check intervals across parts](GUIDE.md#check-intervals-across-parts) for separate reports |
| Slow calls cannot exceed total calls in any part | Check each row with [`jsonl.require_range(.slow, 0, .calls)`](GUIDE.md#use-bounds-from-the-same-row) before combining parts |
| Large integers in JavaScript | Write with [`--quote-wide-ints`](GUIDE.md#passing-large-integers-between-languages) and read with [`jsonl.read("quote_wide")`](GUIDE.md#reading-integers-forwarded-by-a-host). You can also [check reformatted values](GUIDE.md#check-values-after-reformatting) |
| Dispatch by exact IDs and totals after a restart | [Declare `"quote_wide"` in `report`](GUIDE.md#keep-large-integers-exact-after-a-restart) to store quoted wide integers |
| Approve a rewritten rule | [Compare the full plan](GUIDE.md#check-a-rewrite-against-a-trusted-script) with `check --same-plan` before pinning. [Bind trusted values](GUIDE.md#bind-trusted-values-independently) with `--same-arg`. For two scripts [check both plans](GUIDE.md#approve-both-stages-of-a-handoff) with `--from-same-plan` and `--same-plan` |
| Feedback before opening a log | [`check --fields` or `mica_check`](GUIDE.md#check-fields-before-submission), or [`Program::compile_for`](examples/field_check.rs) in Rust |
| A decision that can wait | Submit [a short query](GUIDE.md#request-a-review-from-a-short-query) or [a named script](examples/review.mica). On `resolve`, [check the reviewed report and source](GUIDE.md#check-the-report-behind-a-reply) and optionally [confirm the reply](GUIDE.md#confirm-a-reply-without-a-second-read) |
| Pick entries without copying account IDs or compound keys | Choose [by position](GUIDE.md#reply-with-list-positions) or [by named keys](GUIDE.md#choose-entries-by-named-keys). Check their [total or share](GUIDE.md#limit-the-selected-entries) or [combined mean](GUIDE.md#check-the-combined-mean) before committing. |

Use Mica when an agent needs to change a rule over a stream. If your application already has parsed records and a function that accepts the threshold, [pass the number directly](GUIDE.md#should-an-agent-write-a-new-rule).

## Run inside a Rust process

Point the host's Cargo.toml at the checkout. The Cargo package remains `mica-runtime`. Existing imports using `mica_runtime` still work.

```toml
[dependencies]
mica = { package = "mica-runtime", path = "../mica", default-features = false }
```

This skips Mica's CLI parser and bundled SQLite when building the library. The default build still includes the CLI and MCP server. Compile once and reuse the rule on two builds.

```rust
use mica::Program;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let rule = Program::compile(
        "jsonl.at_least(.bytes, 8192)\njsonl.count_value(.extension, \"js\")"
    )?;
    let before = br#"{"extension":"js","bytes":4096}"#;
    let after = br#"{"extension":"js","bytes":8192}"#;
    assert_eq!(rule.matched(&before[..])?, 0);
    assert_eq!(rule.matched(&after[..])?, 1);
    Ok(())
}
```

[Embedding guide](GUIDE.md#run-inside-a-rust-process) · [Runnable Rust example](examples/decision.rs) · [Compiler](src/plan.rs)

## Connect an agent

For a single answer, use `mica run` or the Rust library. When a job needs a later reply, the host can submit it through [MCP over stdio](GUIDE.md#connect-an-agent). A waiting job releases its scan slot. Mica stores the summary and request ID. The host decides whether to ask a person, apply a rule or call a model.

![After a clean restart, 37 saved replies are preserved and 63 jobs are still waiting.](docs/assets/restart.svg)

In the [local replay](examples/replay.py), the host resubmitted all 100 replies after a clean restart. Mica committed the remaining 63 with [zero duplicate local commits](evidence/replay.txt). The host is responsible for external actions.

## Benchmarks

The [30 public exercises](examples/tasks.json) have hand-written answers and [independent checks](tests/readme.py). Agent first-attempt accuracy and model cost savings are still unmeasured. [See the comparisons with Python and jq](GUIDE.md#benchmarks).

## Roadmap

Can the same agent deliver a correct answer at lower cost with Mica than with Python or jq? The [roadmap](GUIDE.md#roadmap) calls for independent tasks, first-attempt scores and the full cost of retries. You can [contribute a case](CONTRIBUTING.md) where a plausible script gives the wrong answer.

[Language and runtime guide](GUIDE.md) · [Limits](GUIDE.md#limits-and-trust) · [Storage budgets](GUIDE.md#storage-budgets) · [Third-party notices](THIRD_PARTY_NOTICES.txt)

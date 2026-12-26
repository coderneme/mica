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

## Quickstart

Use a Unix shell, Rust 1.89 or newer, Cargo and a C compiler for bundled SQLite. The first build needs cached dependencies or network access. Running Mica needs no API key.

```sh
git clone https://github.com/coderneme/mica.git
cd mica
cargo build --release --locked --bin mica
./target/release/mica run --top-only examples/size-short.mica < examples/files.jsonl
```

Leave off `--top-only` for the full report. It tells you how many rows matched and whether any groups were left out of the ranking. A malformed row stops the command before it prints an answer.

## How it works

| What you need | What to use |
| --- | --- |
| A number for a decision | [Check whether a slow call also incurred a charge](examples/paid-check.mica) with `Program::matched` |
| Individual rows in input order | [Select paths and sizes](examples/paths.mica) with `jsonl.select` |
| Feedback before opening a log | [Check the script against field names and types](examples/field_check.rs) with `Program::compile_for` |
| A decision that can wait | [Save a review request](examples/review.mica) with `submit` and resume with `resolve` |

Use Mica when an agent needs to change a rule over a stream. If your application already has parsed records and a function that accepts the threshold, [pass the number directly](GUIDE.md#should-an-agent-write-a-new-rule).

## Run inside a Rust process

Point the host's Cargo.toml at the checkout. The Cargo package remains `mica-runtime`. Existing imports using `mica_runtime` still work.

```toml
[dependencies]
mica = { package = "mica-runtime", path = "../mica" }
```

Compile once. Reuse the rule on two builds without starting a process or opening a job database.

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

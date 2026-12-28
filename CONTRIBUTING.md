# Working on Mica

[English README](README.md) · [中文说明](README.zh-CN.md) · [中文贡献指南](#参与开发)

## Try a second input schema

Take the [file inventory script](examples/files.mica) and change only its field selectors and threshold. Try it on [test events](examples/ci.jsonl). Compare the output with a streaming count, then explain what survives the wait. For a new operation, show a second use case with a different schema.

## Find a failure the summary misses

The [eleven-row fixture](examples/rare-failure.jsonl) contains five failures that repeat and one slow failure that occurs once. Imagine your question is *Which failed test consumed the most time?* The default top five omit the answer.

From the root of a source checkout, run the following on Unix.

```sh
cargo build --release --locked --bin mica
CASE_HOME=$(mktemp -d)
mica_case() { ./target/release/mica --home "$CASE_HOME" "$@"; }
mica_case init
cp examples/rare-failure.jsonl "$CASE_HOME/inputs/"
mica_case submit frequency rare-failure.jsonl
mica_case submit duration rare-failure.jsonl --script examples/summary.mica
```

| Field | `frequency` | `duration` |
| --- | --- | --- |
| Matching rows / distinct groups | 11 / 6 | 11 / 6 |
| First signature | `cache-timeout` | `schema-migration` |
| Total for the first signature | 413 ms | 8,000 ms |
| Includes `schema-migration` | No | Yes |
| State | `waiting` | `done` |

All five repeating groups have the same count, so the first column uses the signature as its tie-breaker. The second script changes the ranking and skips the external wait. Neither report establishes **causality**. [Two three-row inputs](examples/peak_batch.py) show a different limit. Even returning every group leaves the longest individual run unknown. The [new ranking](examples/peak.mica) retains the maximum. Try finding a question it still cannot answer and estimate the cost in bytes of preserving the missing information.

Try `mica_case submit both rare-failure.jsonl --script examples/leaders.mica` in the same shell. The [two winners](examples/leaders.mica) fit in 229 bytes of summary. To test whether a summary is sufficient, look for two inputs that produce the same saved fields but different answers. The [comparison](examples/leaders.py) includes three such pairs. Can your question distinguish another pair?

## How we decide what to change

Start with a failing example or a measurement. Name the data that must survive, who owns it and the point at which it may be released. Look for a simpler representation that makes an invalid state impossible. Keep existing jobs readable and explain any compatibility change. Compare with the simplest working baseline and include the case where the change stops helping.

## Where to start

| Change | Read first | A useful check |
| --- | --- | --- |
| Language or type checking | [plan.rs](src/plan.rs) | Reject a row stream crossing an external wait. |
| Aggregation | [stream.rs](src/stream.rs) | Cover ties, very long names and a group just outside the cutoff. |
| Recovery | [store.rs](src/store.rs) | Prove an old or conflicting answer cannot overwrite a committed one. |
| Storage | [storage.rs](src/storage.rs) | Check a rejected write, a retry, and the previous answer after restart. |
| Worker limits | [slots.rs](src/slots.rs) | Show the fifth scan waits and a killed worker releases its slot. |
| MCP | [protocol.rs](src/protocol.rs) | Exercise stdio with [a real client](examples/replay.py). |
| Command line | [main.rs](src/main.rs) | Check JSON, exit codes and partial batch retries. |

## Make a change reproducible

1. Use the smallest synthetic fixture that exposes the behavior. Include OS, architecture, Rust version, command, expected output and actual output. Strip private paths, real logs, credentials, model prompts and databases.
2. Add a focused test. Keep CLI and MCP behavior consistent. When adding a limit, include a case at the boundary and a failure just beyond it. Check that committed answers still survive.
3. Run the [daily checks](scripts/verify.sh) with cached dependencies, Rust, Cargo, rustfmt, Clippy, a C compiler and Python 3.10+. New tests stay outside the daily list until reviewed. In `tests/acceptance.py`, the first three daily lists run alongside two explicit checks from `tests/scheduling.py`. Preserve the real expiry wait. Put fixed Node.js assertions in [handoff.mjs](tests/handoff.mjs). Pass only names and JSON data between calls. Keep batch scans, nested workers and external tools in the final list. Keep the [extended checks](GUIDE.md#benchmarks) separate and report what actually ran.
4. For a performance change, keep inputs and thread counts comparable, rerun [both controls](examples/control/control.rs), report individual rounds and explain which processes are measured. Keep the original baseline intact.
5. Update both guides when a command or guarantee changes. Keep the READMEs focused on the first working example. A report of a skipped or failed check is useful evidence.

```sh
sh scripts/verify.sh source
```

The [engine package](engine/Cargo.toml) builds [the compiler and scanner](src/lib.rs) independently of the CLI. This lets Cargo compile the engine while it builds SQLite. Hosts still depend on `mica-runtime` at the repository root. Its [library entry point](src/runtime.rs) re-exports the same types used by the CLI.

Put library regression cases in [src/tests.rs](src/tests.rs). They compile against the same library interface that hosts use. Editing an assertion can reuse both the engine and release CLI. Keep checks that need private state [inside the engine](src/engine_tests.rs).

Put CLI argument tests in [src/cli_tests.rs](src/cli_tests.rs) so editing them alone leaves the release program up to date. For a new shortcut, compare every parsed field with clap and check that ambiguous or conflicting arguments still reach clap for diagnostics.

Run `cargo test --offline --locked --lib -- --exact tests::saved_conditional_counts_keep_zero_and_net_totals` from the workspace root to check one case. The default workspace includes both libraries. Selecting only `-p mica-runtime` skips internal engine tests, and selecting only `-p mica-engine` skips host API tests. Run the full daily checks before submitting.

To check the build after editing the language, run `cargo build --offline --locked --release --example control` from the repository root. The [control package](examples/control/Cargo.toml) shares the lockfile and output directory. It should reuse the existing control after a runtime-only edit. Keep the CLI build separate.

Keep the [synchronous library](GUIDE.md#run-inside-a-rust-process) usable without the default `cli` feature. After changing dependencies, build it with `cargo build --offline --locked --release -p mica-runtime --lib --no-default-features`. The daily source checks inspect the library's dependency tree. The release profile optimizes bundled SQLite for size. Run Cargo from the checkout root to use the [job store module settings](GUIDE.md#bundled-sqlite). When tuning it, measure clean build time and check saved jobs as well as in-memory reports.

Please submit only material you have the right to share. Unless you explicitly state otherwise, contributions intentionally submitted for inclusion in Mica are governed by Section 5 of the [Apache License 2.0](LICENSE). Avoid posting security-sensitive details publicly.

## 参与开发

试试只改[清单脚本](examples/files.mica)的字段和门槛，能否用来统计[测试记录](examples/ci.jsonl)。把结果和简单流式计数对照，并说明哪些数据需要跨过等待点。提出新操作时，请举出另一个字段结构不同的使用场景。

先用失败样例或测量说明问题。明确哪些数据必须保留、由谁持有、何时可以释放。优先选能消除非法状态的数据结构。保护现有任务和接口，说明兼容性变化。与最简单的可行方案比较，并写清优化在什么情况下失效。

先跑上面的两条 `submit` 命令。样例中五种故障各出现两次，另有一个 `schema-migration` 只出现一次，却耗时 8,000 毫秒。按频次取前五名会遗漏它，按累计耗时排序则会把它排在第一位。两种统计都不足以直接认定故障根因。

在同一个终端里运行 `mica_case submit both rare-failure.jsonl --script examples/leaders.mica`，229 字节的摘要可以同时保留这两个结果。要检验摘要是否够用，可以找两份摘要各字段都相同、问题答案却不同的输入。[对照程序](examples/leaders.py)包含三组这样的反例。

[三行样例](examples/peak_batch.py)揭示了另一个局限。即使保留了全部分组，按次数或累计耗时排名的摘要也无法回答哪次失败最慢。[新脚本](examples/peak.mica)保留了最大值。可以试试它还漏掉了哪些证据，并估算保存这些信息需要增加多少字节。

- 使用合成样例，记录环境、命令、预期值和实际值。不要公开真实日志、模型提示词、凭据、机器路径或任务数据库。
- [引擎包](engine/Cargo.toml)独立构建[编译器和扫描器](src/lib.rs)，Cargo 可以同时编译引擎和 SQLite。宿主继续依赖仓库根目录的 `mica-runtime`，它的[库入口](src/runtime.rs)重新导出 CLI 使用的同一组类型。
- 库的回归用例放在 [src/tests.rs](src/tests.rs)，通过宿主使用的库接口检查结果。单改断言可以复用引擎和发布版 CLI。需要访问私有状态的检查保留在[引擎内部](src/engine_tests.rs)。
- 从工作区根目录用 `cargo test --offline --locked --lib -- --exact tests::saved_conditional_counts_keep_zero_and_net_totals` 单跑一项。工作区默认包含两个库。只选 `-p mica-runtime` 会跳过引擎内部测试，只选 `-p mica-engine` 会跳过宿主接口测试。提交前仍跑完整日常检查。
- 修改语言实现后，可在仓库根目录运行 `cargo build --offline --locked --release --example control`。[对照程序](examples/control/Cargo.toml)共用锁文件和输出目录。只改运行时源码时，应能复用原有对照程序。请单独构建 CLI。
- [同步库](GUIDE.zh-CN.md#在-rust-进程内运行)应能关闭默认的 `cli` 功能。改动依赖后，用 `cargo build --offline --locked --release -p mica-runtime --lib --no-default-features` 构建。日常源码检查会核对这棵依赖树。发布配置对随附的 SQLite 按体积优化。从仓库根目录运行 Cargo，应用[任务库的模块配置](GUIDE.zh-CN.md#内置-sqlite)。调整时要测量干净构建时间，并验证保存任务和内存内报告。
- 修改脚本、调度或恢复行为时，覆盖正常值、边界值和越界失败，并确认已有结论仍可读取。CLI 与 MCP 的行为应保持一致。
- 缓存依赖后运行 `sh scripts/verify.sh source`，说明实际覆盖范围。新用例经审阅后再加入日常清单。`tests/acceptance.py` 的前三组和 `tests/scheduling.py` 的两项期限检查同时执行。保留真实等待。把固定的 Node.js 断言放进 [handoff.mjs](tests/handoff.mjs)，调用时只传名称和 JSON 数据。批量扫描、自带工作线程或调用外部工具的用例放到最后一组。[专项验收](GUIDE.zh-CN.md#性能实测)单独报告。性能比较要写清输入、线程数、测量范围和每轮结果，保留原来的对照数据。
- 命令或行为有变动时同步更新两种语言的手册。README 聚焦第一个能运行的例子。仅提交有权分享的材料。除非你明确另行声明，为合入 Mica 而主动提交的贡献按 [Apache License 2.0](LICENSE) 第 5 条处理。

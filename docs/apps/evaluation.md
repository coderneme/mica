# Measuring change cost / 变更成本评测

## Public regression

Run from the repository root with cached dependencies, Python 3.10+, `CARGO_NET_OFFLINE=true`, `CARGO_BUILD_JOBS=4` and `RUST_TEST_THREADS=4`. Each script works offline. No script submits a model request.

```sh
python3 tests/apps/replay.py
python3 tests/apps/e2e.py
python3 tests/apps/check.py run -- python3 tests/apps/reference.py
python3 tests/apps/check.py run -- python3 tests/apps/adapter.py
python3 tests/apps/measure.py final
python3 tests/apps/score_test.py
python3 tests/apps/score.py
```

The [public cases](../../tests/apps/cases.json) contain independent expectations. [Replay](../../tests/apps/replay.py) builds the CLI, runs both [frozen applications](../../tests/apps/before/decision/main.mica) and both current applications, checks their Mica tests and runs both Python versions. [Per-case records](results/final.json) include wall time, exit status, stream lengths and output or error. The measurement alternates language order by case. It times encoding one request, starting a fresh interpreter or CLI, checking a response and exiting. It bypasses the Python routing adapter for Mica. It excludes Cargo builds, code edits and the independent Agent experiment. Captured times are observations from one machine with variable load. Public examples give no estimate of general Agent productivity.

从仓库根目录执行上面的离线命令。`replay.py` 会核对工具链源码、两版应用摘要和重放前后的可执行文件，编译出的二进制允许跨机器不同。`measure.py base --apps tests/apps/before` 可逐项采集变更前数据。每个案例用独立进程，按题交替运行顺序，计入请求编码、启动、执行与宿主核验。真实 Agent 的读写、人工介入和重试成本另行核算。公开题不能用于估计模型表现。

## Reviewed receipts only / 只读人工核对的回执

`python3 tests/apps/score.py` prints [an unmeasured result](results/agent.json). Pass a private JSON manifest path to aggregate evidence collected under a separate authorization. The reader accepts data only. Never execute a submitted program from the receipt. The synthetic score tests check arithmetic only.

For each independent suite, pre-register the full task roster including unanswered tasks. Freeze the exact model version, prompt and initial materials, available tools and grants, feedback, price schedule, wall clock and attempt budget. Use the same roster and equivalent budgets for both languages. Hold out independent creation, change and repair tasks. Preserve both the first attempt and its feedback. A reviewer records the complete acceptance result after regression and authority checks. Allow at most one repair after failure. A denied action or regression disqualifies a pass. Retain a separate private audit trail for any manual assistance. Compare only matched tasks and quality gates.

清单顶层包含 `protocol` 和 `tasks`。协议固定 `model_version`、`initial_materials`、`tools`、`feedback`、`budget`、`suite`，仅独立题集标记 `independent: true`。每题记录 `id`、`language`、`kind`（`create`、`change`、`repair`）、`read_context_tokens` 和按时间排序的 `attempts`。未回答也保留一次记录，避免改变分母。输入中不存程序、密钥或真实业务数据。

| Field | Meaning / 含义 |
| --- | --- |
| `status` | `pass`, `fail`, `invalid`, `timeout` or `no_answer`. A pass requires full acceptance. |
| `input_tokens`, `output_tokens` | Total model input including feedback and cached tokens, plus generated output. Count these two totals once. |
| `read_context_tokens` | Per-task source and interface tokens read before editing. A separate view of input cost. |
| `tool_tokens`, `doc_tokens`, `cached_tokens` | Input subsets. Keep them separate from the sum. Retry input and output also appear separately. |
| `elapsed_ms` | Nonoverlapping elapsed time per attempt, including reading, generation, tool feedback, testing, review and human delays. |
| `cost_microusd` | Actual attempt cost in integer millionths of a US dollar. Include failed attempts. Leave unknown prices null. |
| `interventions`, `denied_actions`, `regressions` | Human intervention count, unapproved action attempts and failed regression checks. |

一次通过率和最终通过率以全部计划任务为分母。修复成功率分母为首轮全部失败，未修复也计入。每个正确任务费用为全部尝试费用之和除以最终通过数。零成功时保留总费用并将单位费用留空。缺失任一计量则该项汇总留空。总 Token 只相加模型输入和输出，文档、缓存、工具及修复分项不重复加总。人工介入同时记录次数和所耗时间，除非已有真实费率，不折算费用。

No independent Agent experiment, TypeScript, Blood, Grace, multi-service benchmark or adoption trial ran. The goals of halving total tokens, cutting edit context by 80%, raising first success by 20 percentage points and reaching 90% repair success remain hypotheses.

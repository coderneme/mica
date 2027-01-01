# One function, five compiler commands · 五种语言的编译对照

This optional offline experiment measures the cost of invoking a tool on a small
function. It does not rank compilers. [compare.py](compare.py) extracts
`classify` from the [decision example](../../examples/apps/decision/main.mica).
The four inputs (hits, limit) are (0, 1), (1, 1), (2, 1) and (2, 2). The expected
sequence is `clear`, `review`, `split`, `review`. Only that function is shared.
The wrappers return an array or print lines. No input scan or query is in this fixture.

本实验用同一个已有函数，观察从执行编译命令到返回结果需要多久。每个工具交付的内容不同。
这组输入只检查零命中、恰好到上限、超过上限和提高上限。完整应用的首次查询计划另测。

## Reproduce · 复测

Use Python 3.10+ on macOS with existing local builds. Run from the repository root.
Set the four variables below to **absolute paths** to the three source trees
and the unpacked Blood release. The script does not fetch tools. The build phase
executes the generated examples once per product after timing and checks Mica's
result separately. Use reviewed sources and trusted local compilers.

从仓库根目录运行。将 `TJ`、`GRACE`、`ICHOR` 指向相应源码根目录，`BLOOD` 指向解压的发行目录。
需准备下表中的编译器。脚本使用独立临时目录。生成产物后才核对结果，核对时间不计入编译。
任何一份不符合预期就终止该阶段。保留本地 JSON，不把它当成可直接发布的报告。

| Tool | Source | Preparation in the corresponding tree |
| --- | --- | --- |
| Mica 0.23.0 | [18d08cb](https://github.com/coderneme/mica/tree/18d08cb2d65ce113b80aea2173d3e7e458d5b339) | Rust 1.92.0, `cargo build --locked --offline --release --bin mica` |
| TinyJIT 0.1.0 | [261cca8](https://github.com/RSI-Labs/TinyJIT/tree/261cca83609b95c6ca6023940df2c2cb8787fe87) | `make -j4 CC=clang tj` |
| Grace 0.5.7 | [2be0a9e](https://github.com/egoist/grace/tree/2be0a9e1da90f5424c01280cdbd4336e0bb7aa9c) | `GRACE_THREADS=4 sh bootstrap/build.sh` |
| Ichor 0.13.0 | [e6e66b7](https://github.com/yetone/ichor/tree/e6e66b799132fc29a9e66c7b0ce7b2acffa83b4a) | Unpack the host seed. Build `compiler/ichorc.ichor` to `build/ichor` as in [bootstrap](https://github.com/yetone/ichor/blob/e6e66b799132fc29a9e66c7b0ce7b2acffa83b4a/bootstrap/bootstrap.ichor). |
| Blood 0.0.30 | [official release](https://github.com/anomalyco/blood/releases/tag/v0.0.30) | Bundled compiler and std-store, offline, local toolchain |

```sh
set -eu
out=$(mktemp -d)
for phase in version check build build check version
do
    report=$(mktemp "$out/$phase.XXXXXX")
    python3 scripts/compile/compare.py "$phase" \
        --mica "$PWD/target/release/mica" --tj "$TJ/tj" \
        --grace "$GRACE/build/grace" --ichor "$ICHOR/build/ichor" \
        --ichor-runtime "$ICHOR/runtime/runtime.ichor" --blood "$BLOOD/blood" > "$report"
    echo "$report"
done
```

## Measurement · 口径

- Each invocation starts a new process. The clock starts before process creation and
  stops at `wait4`. Times include startup, file I/O, diagnostics and exit. Version
  commands provide context only. Subtracting them would not isolate compilation.
  Peak RSS is a high-water mark for a process, never a sum across children.
- Each block rotates and reverses the order. Every directed pair of distinct tools
  occurs twice **within** the rounds of each pass. The log retains both the previous
  program within a round and the actual preceding timed program across round boundaries.
  Pair observations by pass, phase and round. `seq` is the actual zero-based order.
- A check round first uses separate new source, home and cache directories for each
  language. It immediately repeats the same order and directories with new processes.
  The OS file cache is left alone. A repeat alone does not prove a cache hit.
  Grace explicitly reported all 20 repeat hits and no initial hits. TinyJIT's module
  cache was off. Blood used a fresh local cache per round and its distributed standard
  library. The portion of repeat time attributable to cache reuse is unknown.
- Each build round starts in fresh directories. TinyJIT emits a serialized artifact
  without JIT execution. Grace and Blood use release builds. Ichor uses its native
  default and an explicit runtime path. Mica checks applications in memory and
  has no corresponding standalone build here. Build times include any linking.

每轮按顺序启动独立进程，先用新目录检查，再按原顺序在同一目录复查。仅 Grace 的复查有明确命中记录。
每种前后组合在轮内出现两次。版本命令、检查和生成产物分别采样。时间包含启动、读写和退出，
不能把表中差值解释为解析或类型检查提速。峰值为单进程口径。未清系统缓存。

## Observations · 实测

Two passes in opposite phase order on one macOS arm64 host. Times in ms are
medians [minimum, maximum] over 20 commands per cell, or 16 for products.
RSS is the largest observed process peak in MiB for the respective columns.
Independent sums of wall time, CPU time and memory observations were checked
with Mica and Python. bbench 0.1.0 ingested all 364 timings in order with
`--no-verify`. Semantic checks use the actual products separately.

| Tool | Version | Check | Repeat check | Product | Max RSS, version / check / repeat / product |
| --- | ---: | ---: | ---: | ---: | --- |
| Mica | 2.95 [2.81, 4.56] | 3.36 [2.73, 4.86] | 3.18 [2.87, 3.60] | — | 2.28 / 2.67 / 2.67 / — |
| TinyJIT | 2.89 [2.65, 3.16] | 3.12 [2.81, 4.45] | 3.00 [2.75, 3.57] | 3.52 [3.05, 5.04] | 1.41 / 1.58 / 1.58 / 1.59 |
| Grace | 2.67 [2.43, 3.35] | 7.47 [6.56, 8.41] | 6.36 [5.77, 8.21] | 13.87 [12.23, 15.01] | 1.72 / 16.30 / 14.84 / 38.97 |
| Ichor | 2.33 [2.07, 2.87] | 2.87 [2.48, 3.87] | 2.74 [2.47, 3.42] | 10.93 [10.16, 11.56] | 1.42 / 4.19 / 4.17 / 18.17 |
| Blood | 3.34 [3.19, 3.71] | 179.80 [168.11, 271.78] | 6.58 [6.24, 8.06] | 577.48 [558.12, 619.38] | 3.77 / 129.12 / 12.25 / 211.30 |

Mica checks the application. TinyJIT compiles bytecode during `--check`.
Ichor checks through its intermediate representation. Other tools perform
their own language checks. No common internal stage or native-link time was
isolated across all five tools. All 64 products and both Mica runs matched
the expected sequence. During setup, an Ichor build without the runtime path
returned success but its product could not load. That run was excluded.
TinyJIT's artifact hashes varied across directories despite equal results.

每格列两轮合计的中位数和最小、最大值，单位毫秒。只有最后一列是峰值内存，单位 MiB。
Mica 检查应用，TinyJIT 检查时还生成字节码，Ichor 生成中间表示，不能直接排名。
64 份产物与两次 Mica 独立运行都得到预期结果。预试时 Ichor 没有指定运行库，构建成功但产物不能加载，
未计入正式结果。TinyJIT 在不同目录生成的文件摘要有差异，业务输出相同。

## Separate experiment · 完整应用的首次查询计划

The following diagnostic used the original 849-byte application, including
its embedded query. It is separate from the command harness. Start with
the source in memory, create an empty project each time, and measure from
`Project::parse` through the return of `Project::check`. Record
`Template::compile` only in a separate instrumented build. Exclude file
I/O, startup, execution and destruction. Do not reuse plans.

Three measurement builds (whole, stages, resource counters) each had two
byte-identical copies. Each of 24 cycles started with a recorded predecessor
followed by all 36 ordered file transitions exactly once. Each process compiled
48 times. For each transition type below there are 48 observations per build.
Later is the median of iterations 2–48 within a process, then across processes.
All values are in µs. Cumulative columns use measured sums.

| Scope and preceding file | First | Second | Later | First 5 | First 16 | All 48 |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Plan, same file | 17.896 | 1.583 | 0.667 | 22.562 | 36.085 | 59.417 |
| Plan, other copy | 20.146 | 1.625 | 0.667 | 25.417 | 39.270 | 61.457 |
| Whole, same file | 48.458 | 15.625 | 5.958 | 98.750 | 188.084 | 384.603 |
| Whole, other copy | 51.021 | 15.334 | 5.959 | 100.209 | 191.459 | 387.772 |

The first plan still took about 27 times the subsequent median with the
same preceding file. Pairing by target file and cycle, switching copies
cost a median 2.812 µs on that first plan. A separate counter build saw the
same median number of minor faults in both first-plan groups. It recorded
higher user and system CPU time on the first plan than later. Fault counts
alone do not explain timing differences. We did not ship a compiler change.

完整应用在另一次进程内实验中从已读源码开始，每次新建项目，不复用计划。完整编译不插入分段计时。
表中为微秒。即使前一进程使用同一个文件，首次计划仍约为后续的 27 倍。按同一目标文件和轮次配对，
换用相同字节的副本，首次计划中位差为 +2.812 微秒。另一个带计数的版本里，首次计划的用户态和系统态
时间都高于后续。切换副本前后的首次轻微缺页中位数相同。不能把差异全部归给缺页或前序文件。

### Pair by compilation number · 按编译序号配对

In the counter build above, read `ru_minflt` just before starting the plan
timer and just after stopping it. Match processes by cycle and target file.
Compare first plans separately. Switching the preceding file from the target
to its identical copy took longer in **37 of 47** pairs with equal first-plan
fault counts. The median difference was **+2.041 µs**. One pair had unequal
counts. This measurement uses a different build from the timing table.

For iterations 2–48, compare the same iteration number in both processes.
Keep an iteration if one process had one minor fault and the other had
zero. Subtract the zero-fault time from the one-fault time. Within each
process pair, group differences by which process had the fault. Average
the two group medians. Skip pairs missing either group. Report the median
across retained pairs.

计数版在计划计时前后读取 `ru_minflt`，按轮次和目标文件匹配进程。先单看首次计划。
前一个进程从同一文件换成同字节副本后，首次轻微缺页数相同的 47 对中有 37 对变慢，
中位差 +2.041 µs。另 1 对次数不同。计数版与上表的计时版分开报告。

第 2 至 48 次只比较相同序号。每对进程中，仅取一方轻微缺页一次、另一方零次的序号，
用前者耗时减后者耗时。按发生缺页的一方分组，各取中位差，再平均。只保留两个方向都有
观测的进程对。下表按保留的进程对取中位数。后两行仅切换前一个程序的两个同字节副本。

| Preceding files · 前序文件 | Pairs · 保留对数 | Median difference · 中位差 (ns) |
| --- | ---: | ---: |
| Counter, target vs copy · 计数版原件与副本 | 13/48 | +1000.50 |
| Whole, two copies · 完整计时版两副本 | 18/48 | +963.75 |
| Stages, two copies · 分段计时版两副本 | 21/48 | +1020.50 |

These are selected observations. Multiplying by the first plan's fault
count would assume all faults cost the same. Check the complete compilation
in independent builds before keeping a change.

At [d5e4db3](https://github.com/coderneme/mica/tree/d5e4db350ca4233e6a62d69f2c2a29cc9d834d77),
we tried skipping the reverse field lookup after all parameter
types matched and the field and parameter counts agreed. For baseline A and
candidate B, use AABBA, ABBAA, BBAAB and BAABB equally often. The first
process sets the predecessor. Of the next four, compare the mean of B
against the mean of A. Each process sums 48 complete compilations without
stage timers. The median difference was −2.592 µs over 128 groups in two
build directories and +0.897 µs over 128 groups in two fresh directories.
We kept the original check.

这些数据经过筛选，不能用约 1 µs 乘首次缺页数估算首编代价。改动还要用独立构建复核完整编译。
在 d5e4db3 上，参数类型全部匹配且字段数等于参数个数时，我们试过省去反向查找。原版 A 和候选 B 等量
轮换上述四种顺序，首个进程只决定前序，后四个进程按版本各取两次均值再相减（B 减 A）。
每进程累计 48 次完整编译，关闭分段计时。两个构建目录共 128 组的中位差为 −2.592 µs，
换两个新目录复测 128 组为 +0.897 µs。保留原检查。

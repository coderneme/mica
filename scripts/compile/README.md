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

### Run the identical-build control · 复跑同版本对照

Use [noise.py](noise.py) on macOS with Python 3.10+, the Rust toolchain and
cached dependencies. Run each command separately from the repository root.
Set `SCRATCH` to an existing directory with room for two release builds.

```sh
python3 scripts/compile/noise.py whole --scratch "$SCRATCH" > whole.json
python3 scripts/compile/noise.py plan --scratch "$SCRATCH" > plan.json
python3 scripts/compile/noise.py prepared --scratch "$SCRATCH" > prepared.json
```

Each command copies the working sources once and adds timers in that temporary
copy only. It runs two offline Cargo builds with separate empty target
directories and requires two distinct files with identical bytes. The probe
checks the fixed input digest. Each process compiles from scratch 48 times.
Each mode places its timer at different points in the compiler.
Keep the JSON for local analysis.

在仓库根目录分别运行。每条命令只改临时源码，核对固定输入摘要，离线构建两份字节相同的独立程序。
每进程从空项目编译 48 次。原始 JSON 留在本地。

| Mode · 模式 | Timed work · 计时范围 |
| --- | --- |
| `whole` | Parse through the end of checking · 解析到检查结束 |
| `plan` | One embedded `Template::compile` · 仅编译内嵌查询 |
| `prepared` | From the same call through field validation and storing the template · 从同一调用开始，含字段准备、参数匹配和保存模板 |

The intervals overlap. Compare builds within each mode. Moving a timer can
change the code layout, so subtracting modes cannot isolate field validation.
三段范围重叠。移动计时点可能改变代码布局，应在同一模式内对比构建，不能靠跨模式相减计算参数匹配耗时。

Each run records the first use of both files separately, then 16 groups of
five processes using the four orders above. For each metric, AA means file
A ran just after A. Compare B to A with `(AB + BB − AA − BA) / 2`. Compare
switching to repeating with `(AB + BA − AA − BB) / 2`. Take the median of
each contrast across groups. All output times are in nanoseconds.

两个文件各自首次使用的数据单列。随后按上文四种顺序各跑四组，每组五个进程。
AA 表示前一进程和当前进程都用 A。分别按上式计算B 相对 A、切换文件相对沿用文件的差，
再在 16 组中取中位数。输出以纳秒计，表中换算为微秒。

The grouped reports from `noise.py` and `layout.py` also give
`first_minus_later_ns` for each target file. A process contributes its first
time minus its own median for compiles 2–48. For A, `same` uses AA and
`switch` uses BA. For B they use BB and AB. Each column takes the median
across groups. Compute `switch_minus_same` **within each group** first.
The pooled `same_ns` and `switch_ns` can hide a difference between builds.

两份程序分开看首次额外耗时。每个进程用第一次减去本进程第 2 至 48 次的中位数。
目标 A 比较 BA 与 AA，目标 B 比较 AB 与 BB。先在每组内算切换减沿用，再取各组中位数。
`--file-use` 使用另一种顺序，仍单独报告。

| Plan · 计划 (ns) | Target · 目标 | Same · 沿用 | Switch · 切换 | Paired difference · 配对差 |
| --- | --- | ---: | ---: | ---: |
| Identical bytes · 相同字节 | A | 11292 | 12645.5 | +1500 |
| | B | 11208 | 12542 | +1396 |
| Single pass · 单次排序 | A | 14396 | 18750.5 | +3854 |
| | B | 9646 | 12770.5 | +2916 |
| Relink control · 独立重链接 | A | 10687.5 | 13395.5 | +2604.5 |
| | B | 10875 | 13187.5 | +2375.5 |

One run per condition with [this compiler](https://github.com/coderneme/mica/tree/3c608943145a2a6df6e89bd1c6ad5b5d82d2ab1b)
and Rust 1.92.0 on arm64 macOS. Use `plan --fixed-path --remap-source`
with the scratch directory above. Run `noise.py` for identical bytes,
`layout.py --single-pass` for ordinary A versus ordered B, and add
`--relink-control` to order both. Compare files within a run only.

各条件各跑一轮，每轮 16 组。单次排序对照中，A 沿用时首次和后续的中位数为
15021 和 625 ns，B 为 10292 和 645.5 ns。即使文件字节完全相同，切换文件也会影响
首次开销。只比较同轮结果，不能用跨轮差值估算排序收益。

On the same host with [6bef25d](https://github.com/coderneme/mica/tree/6bef25d398afebb6016bc766754b6f53f4caf13b)
and Rust 1.92.0, one run of each mode gave the following medians in µs.
The first two columns group by the preceding file. The final two are
paired first-compilation contrasts, so they can differ from subtraction
of the first two columns.

| Mode · 计时段 | First, same · 首次沿用 | First, switch · 首次切换 | Later, same · 后续沿用 | First B − A · 首次文件差 | First switch − same · 首次切换差 |
| --- | ---: | ---: | ---: | ---: | ---: |
| Plan · 计划 | 16.916 | 20.583 | 0.667 | −0.552 | +3.208 |
| Whole · 完整编译 | 34.083 | 37.271 | 5.813 | +0.292 | +3.271 |

An earlier run before adding the order summary gave +0.417 µs for the first
plan's B − A difference. Even the sign changed between runs. This control
can reveal variation between identical programs. It cannot establish a speedup
or isolate the cost of a page fault. Keep separate source builds as a further
check on sensitivity to layout.

同机使用 6bef25d 和 Rust 1.92.0，每种模式各测一轮。前两列按前序文件分组，
末两列为组内配对差的中位数，不能直接由前两列相减得到。增加顺序汇总前的试跑中，
首次计划 B 减 A 为 +0.417 µs，复跑时方向反转。这个对照可以发现相同程序之间的波动。
它无法证明编译提速或给出每次缺页的耗时。还需用不同源码目录的独立构建复核布局影响。

### Change just the Cargo target path · 只改变构建输出目录

On arm64 macOS, run the same two builds with different target directory
lengths. Keep the source directory fixed. The probes run from equally long
paths. This control checks whether a timing difference can appear without
a source change. Use the same scratch directory for all five commands.

在 arm64 macOS 上，固定源码路径，改变两次构建的输出目录长度。
两份计时程序从等长路径启动。用这个对照检验源码未变时能出现多大的时间差。
五次命令使用同一个已有临时目录。

```sh
for run in whole-1 plan-1 identical plan-2 whole-2
do
    if [ "$run" = identical ]; then
        python3 scripts/compile/noise.py whole --fixed-path --scratch "$SCRATCH"
    else
        python3 scripts/compile/noise.py "${run%-*}" --target-control --fixed-path --scratch "$SCRATCH"
    fi
done
```

By default the two files must still match byte for byte. With
`--target-control`, the file lengths, section names, addresses, sizes,
offsets and all file-backed section contents must agree before timing.
Check both full hashes and `differing_bytes_outside_sections`. Zero means
that this build gave another identical pair. Use `--file-use` separately.

默认仍要求两份文件逐字节相同。启用 `--target-control` 后，计时前核对
文件长度、区段名、地址、大小、偏移和所有写入文件的区段内容。
请同时核对两个整文件摘要与区段外不同字节数。若为零，此轮得到的仍是
相同文件内容的对照。`--file-use` 需单独运行。

Compiler sources at [7797d0c](https://github.com/coderneme/mica/tree/7797d0cb8c9686779e4f5cf9dc07bc4e07e4c34b),
Rust 1.92.0. Paired B minus A in µs across 16 groups. Each target-control
pair differed by 48 bytes outside sections. For each mode both full hashes
repeated across runs. The middle run used the default identical-build check.

编译器源码见上方提交。每行 16 组，沿用上文的组内前序平衡方法，
取 B 减 A 的配对中位差，单位微秒。每对变更目录的程序只在区段外有
48 字节不同。各模式复测时两个文件的摘要均分别重现。中间一轮使用默认对照。

| Run · 轮次 | First · 首次 | Second · 第二次 | Later · 后续 | Σ5 | Σ16 | Σ48 | Σ48 MAD |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| whole-1 | −1.375 | +0.615 | +0.052 | +1.948 | +3.051 | +6.198 | 3.867 |
| plan-1 | −0.334 | +0.125 | −0.011 | −0.375 | −2.043 | −2.529 | 0.886 |
| identical | +1.594 | +0.052 | −0.021 | +3.552 | +1.916 | +1.332 | 6.632 |
| plan-2 | −0.115 | +0.042 | −0.020 | +0.041 | −0.261 | −0.667 | 1.208 |
| whole-2 | −1.854 | −0.386 | +0.083 | +0.229 | +0.242 | +3.061 | 7.265 |

Both target-control runs showed a shorter first whole compilation and a
longer total for 48. The second total shift was smaller than its median
absolute deviation. For consecutive uses of the same file the first plan
took 13.667 and 13.896 µs, versus 0.666 µs later in both runs. File
differences alone cannot account for this first-use cost. Repeat the
control with the actual builds before attributing small shifts to an edit.

两轮完整首编都较快，48 次累计都较慢。第二轮累计差值小于组间绝对偏差中位数。
沿用同一文件时两轮首次计划耗时分别为 13.667 和 13.896 微秒，后续均为
0.666 微秒。仅凭文件差异无法解释这笔首次开销。评估小改动时，在相同构建条件下
复测对照，保留整文件摘要。以上差值不能当作编译优化收益或固定校正量。

### Account for the first compilation · 分解同一次首编的额外耗时

```sh
python3 scripts/compile/noise.py stages --fixed-path --scratch "$SCRATCH" > stages-1.json
python3 scripts/compile/noise.py whole  --fixed-path --scratch "$SCRATCH" > whole-control.json
python3 scripts/compile/noise.py stages --fixed-path --scratch "$SCRATCH" > stages-2.json
```

Use `stages` to locate costs and the separate `whole` run to judge a change.
In each process, `groups[].ns[]` contains four aligned arrays of 48 times.
`parse` includes lexing. `plan` covers the single nested query compilation.
`other_check` is the remaining time through the end of checking, including
type checks, template storage and probe overhead. These three add up to
the instrumented `whole` for each compilation. Do not combine this mode
with `--file-use`.

用 `stages` 定位成本，另跑无内部计时的 `whole` 判断改动效果。每进程的四组时间按编译序号对应。
解析含词法分析，计划只含一次内嵌查询编译，其余检查含类型核对、模板保存及探针开销。
三段逐次相加等于插桩版完整编译。分段模式使用平衡分组，不与 `--file-use` 同用。

`by_stage` reports each component independently. For an additive breakdown,
`mean_excess_ns` subtracts a single later compilation from the first in each
process. Choose the median by whole time among iterations 2–48, breaking
ties by earlier iteration. Average the differences separately for the
32 repeats and 32 switches. Exclude first file uses and the first process
of each group.

`by_stage` 分段独立统计，中位数不能相加。要分解首编多出的时间，读 `mean_excess_ns`。
每进程将后 47 次按完整耗时排序，同值以先发生者在前。首次的各段都减去排在第 24 位的那次对应值。
排除文件首用和每组设定前序的进程，沿用与切换文件各 32 次，分别取均值。

Mica `06bc718` compiler sources, Rust 1.92.0, arm64 macOS, µs.
Both stage runs produced byte-identical executables.
编译器源码、路径与构建条件固定，两轮分段程序逐字节一致。下表为平均额外耗时，单位微秒。

| Run / preceding file · 轮次与前序 | Parse · 解析 | Plan · 计划 | Other check · 其余检查 | Whole · 合计 |
| --- | ---: | ---: | ---: | ---: |
| 1 same · 沿用 | 13.707 | 13.986 | 4.082 | 31.775 |
| 1 switch · 切换 | 14.867 | 16.781 | 4.728 | 36.376 |
| 2 same · 沿用 | 14.827 | 16.565 | 4.572 | 35.964 |
| 2 switch · 切换 | 17.007 | 19.608 | 5.542 | 42.156 |

With the same preceding file, first-plan medians were 14.604 and 16.209 µs.
Both later medians were 0.625 µs. The separate whole run measured 33.105
and 5.667 µs for first and later compilation. Keep comparisons within a
batch. Even unchanged code varied between runs.

沿用同一文件时，两轮首次计划中位数为 14.604 和 16.209 µs，后续均为 0.625 µs。
独立的完整编译对照首次 33.105 µs，后续 5.667 µs。相同程序跨批次仍有波动，改动应在同批配对。

### Does the result depend on the preceding file? · 区分沿用与切换

For each metric in a grouped report, compare B with A twice in each
group. Use `BB − AA` when both processes repeat the preceding file and
`AB − BA` when both switch. The second letter identifies the current
file. The two medians can have opposite signs even for identical
builds. Check both before attributing a small difference to a change.

每组按前序文件分别算两次 B 减 A。第二个字母表示本次计时的进程。
前后沿用同一文件时取 `BB − AA`，都切换文件时取 `AB − BA`。
即使两份程序字节相同，两种结果也可能方向相反。判断小幅改进前先核对两者。

| Field in `noise.py` and `layout.py` | Across groups · 跨组统计 |
| --- | --- |
| `median_b_minus_a_same_ns` | Median of repeat differences · 沿用时的差值中位数 |
| `median_b_minus_a_switch_ns` | Median of switch differences · 切换时的差值中位数 |
| `median_b_minus_a_ns` | Median of the two differences averaged **within each group** · 两种差先在组内平均，再跨组取中位数 |
| `mad_b_minus_a_ns` | Median absolute deviation of those group averages · 组内平均差与其中位数的绝对距离，再取中位数 |

Run the `whole` command above with `--fixed-path`. In two controls on one
arm64 Mac with Rust 1.92.0, A and B were byte-identical within each run. Each row is
the paired difference for **48 whole compilations** in µs across 16 groups.
The unscaled MAD describes variation between groups. It gives no confidence
level or threshold for accepting a change.

在上文 `whole` 命令中加 `--fixed-path`。同一台 arm64 Mac、Rust 1.92.0，
两轮各自独立构建的 A 和 B 字节相同。
下表为每进程 **48 次完整编译累计** 的配对差，单位微秒，每轮 16 组。
MAD 原值描述组间波动，不能据此判定显著性或设定合入门槛。

| Source · 源码 | Repeat · 沿用 | Switch · 切换 | Balanced · 组内平均再取中位数 | MAD |
| --- | ---: | ---: | ---: | ---: |
| [27111d1](https://github.com/coderneme/mica/tree/27111d158a7b5e41678aacc1c24fc60769a36bdb) | +0.709 | −2.710 | −0.573 | 6.707 |
| [8b135d6](https://github.com/coderneme/mica/tree/8b135d6bf4e47b091cfb991395df2eb9e60e3c3d) | +2.544 | −3.641 | −2.387 | 4.573 |

Recompute these fields on saved `groups` with `summarize` as shown below.
The separate `--file-use` report uses a different design.
可用下文的 `summarize` 从已有 `groups` 重算，无需重编。
单独的 `--file-use` 报告使用另一种排列。

### Separate file identity and first use · 区分文件身份和首次使用

On a scratch volume supporting hard links, run either command above with
`--file-use`. It replaces the 16 groups with eight blocks. Each block uses
one build as the immediate predecessor of **every** measurement. All 82
processes run the same 48 independent compilations. Times stay in ns.
The JSON keeps both the predecessor (`before_ns`) and the observation (`ns`).

在支持硬链接的临时卷上，给上面的命令加 `--file-use`。每轮共 82 个进程，
先单列两份构建各自的首次使用，再测八组。每组固定一份构建，在每次观测前
都运行这份构建。每进程从头编译 48 次。原始数据保留前序进程和当前进程的读数，单位为纳秒。

| Case | Executable · 程序文件 |
| --- | --- |
| S | Same file and name · 沿用前序文件和文件名 |
| L | Hard link to S · 同一文件的另一个名字 |
| N | Other independent build, already used · 已用过的另一份独立构建 |
| F | First use of a new byte-identical copy · 新副本首次使用 |
| R | Second use of that copy · 同一副本第二次使用 |

For each predecessor, S, L, N and F each occupy every position once.
R is always last, with the same predecessor between F and R. Check R
against N for possible order or file effects. Compute each difference
within a block before taking the median. Keep the **entire** first-use
process separate, including its later compilations.

每份前序程序下，S、L、N、F 各占前四个位置一次。R 固定在最后，F 和 R 之间
也会运行前序程序。用 R 与 N 的差检查顺序或文件差异。先在组内相减，再取中位数。
文件首用会影响同进程的后续读数，分析时单列整个首用进程。

Two runs per mode on one host at [c881cd9](https://github.com/coderneme/mica/tree/c881cd9a8e5ea90cfac4b3d093f545e1fd16881e)
with Rust 1.92.0 gave these paired medians in µs over 16 blocks per mode.
“Later” uses each process's median for compilations 2–48.

同机使用 c881cd9 和 Rust 1.92.0，每种模式独立跑两轮，表内是各 16 组的配对差
中位数，单位为微秒。后续取每个进程第 2 至 48 次编译的中位数。

| Mode · 计时段 | First L−S | First N−S | First F−R | First R−N | Later F−R |
| --- | ---: | ---: | ---: | ---: | ---: |
| Plan · 计划 | +0.021 | +4.729 | +203.834 | −0.291 | +0.833 |
| Whole · 完整编译 | +0.667 | +11.666 | +335.980 | +1.313 | +6.458 |

The first plan took 16.708 µs after the same file and 21.375 µs after
the other build. Later plans took about 0.667 µs in both cases. Match
the preceding file and its usage history before attributing a change
to compiler code. These controls do not identify a specific OS mechanism.

沿用文件和切换到另一份已用过的构建时，首次计划分别为 16.708 和 21.375 微秒，
后续都约为 0.667 微秒。比较编译器改动时要匹配前序文件和文件使用历史。
这些对照无法识别具体的系统机制。

## Does compiler layout affect the first plan? · 函数布局对首次计划的影响

On arm64 macOS with the Apple linker, use the same scratch directory as above.
[layout.py](layout.py) calls the existing [compiler probe](noise.py) on two temporary
release builds of the same source. A emits a link map. B uses an order file
derived from that map to bring plan parsing, field registration, operand
handling and constraint checks together. No ordering applies to normal builds.

在使用 Apple 链接器的 arm64 macOS 上，指定已有临时目录。A 构建生成链接映射，
B 据此将计划解析、字段登记、操作数和约束检查函数排到一起。两版源码相同。
普通构建保持原样。Rust 符号格式和链接器行为依赖工具链版本。

```sh
python3 scripts/compile/layout.py plan --scratch "$SCRATCH"
python3 scripts/compile/layout.py whole --scratch "$SCRATCH"
```

The probe checks selected symbol names and sizes and requires fewer pages
containing their entry points. It reports the first process for each file
separately. In each of 16 groups the first process sets the predecessor.
Average the two B times and subtract the mean of the two A times across
AA, AB, BA, BB. Each process compiles from scratch 48 times. “Later” is
the median of 2–48. Startup, reading, teardown and execution are outside
the timers. Use the raw groups to pool runs before taking medians.

脚本核对所选函数的名称、大小和入口页数。每个文件的首用进程单列。
每次测量有 16 组，每组先运行一个进程确定前序文件，然后覆盖四种前后组合。
组内 B 的两次均值减去 A 的两次均值。每进程独立编译 48 次，后续取第 2 至
48 次的中位数。计时不含启动、读取、销毁与执行。合并时先汇集各组差值再取中位数。

Two runs per mode on one host with [c8c9bf9](https://github.com/coderneme/mica/tree/c8c9bf96bd3d367d0026d55a5508599c967292bd)
and Rust 1.92.0 placed 46 entries on 4 instead of 10 pages of 16 KiB.
Paired medians in µs over 32 groups per mode follow. Negative is faster.
The plan is part of the whole compilation and is timed in a separate build.

同机每种模式各两轮。46 个函数入口从分布在 10 页变为 4 页，每页 16 KiB。
表内为各 32 组的配对中位差，单位微秒，负值表示更快。单独测量的计划段已包含在完整编译中。

| B − A | First · 首次 | Second · 第二次 | Later · 后续 | Σ5 | Σ16 | Σ48 |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Plan · 查询计划 | −4.021 | −0.052 | −0.0005 | −3.792 | −6.575 | −7.072 |
| Whole · 完整编译 | −3.521 | +0.105 | +0.021 | −5.697 | −3.198 | −1.854 |

The first plan improved in 32/32 groups and the first whole compile in
30/32. Whole compilations 6–16 together cost an extra 1.970 µs at the
median. Only 20/32 groups improved over all 48. Build B reused dependencies
and still took an additional 7.60–7.69 seconds. Linking also moves other
code. Entry pages do not measure faults or identify the cause of every
first-use cost. These timings alone do not verify output equivalence.

首次计划 32 组都更快，完整首编 30 组更快。完整编译第 6 至 16 次累计反而慢了
1.970 微秒，全部 48 次仅 20 组更快。B 复用依赖后仍需额外构建约 7.60 至 7.69 秒。
链接也会移动其他代码。入口页数不能直接换算为缺页次数，首次开销仍有其他来源。
仅凭计时无法验证编译结果一致性。

A separate 48-pair run with alternating order used the same grouping and
independent timers. The first plan's median minor-fault count fell from
15 to 12. bbench 0.1.0 flagged the first plan as faster and the first
whole compile as inconclusive. Whole compilation over 48 calls moved
the other way (+1.206 µs). These timings lack per-sample result hashes.
In a separate check without timers, Blood 0.0.30 and a byte comparison
agreed on 60 plan records and 114 outputs and diagnostics, including
70 expected failures. No production compiler settings changed.

另做 48 对交替测量，沿用相同的函数分组，单独构建计时版与计数版。
首次计划的轻微缺页中位数从 15 降到 12。bbench 判定首次计划更快，
完整首编未定。48 次完整编译累计反向变慢 1.206 微秒。计时样本没有逐次结果摘要。
另用无计时标记的构建经 Blood 和逐字节比对，60 份计划与 114 份输出及诊断
均一致，含 70 份预期失败。以上结果仅适用于本次构建与样例。

### Build the grouped binary in one pass · 单次构建排序版

For the same arm64 macOS toolchain, [plan-cc](plan-cc) is an optional
linker driver for the release binary. Run from the repository root with
Python 3.10+, Apple developer tools and the existing Cargo cache. Set
`SCRATCH` to an existing directory with room for a clean release build.

在同一 arm64 macOS 环境，从仓库根目录运行。需要 Python 3.10 或更高版本、
Apple 开发工具和已有 Cargo 缓存。`SCRATCH` 指向有足够空间的现有临时目录。

```sh
out=$(mktemp -d "$SCRATCH/mica-order.XXXXXXXX")
cargo rustc --offline --locked --release --bin mica --jobs 4 --target-dir "$out" -- \
    -C "linker=$PWD/scripts/compile/plan-cc"
```

The resulting `$out/release/mica` has no timers. The driver reads symbol
names from this link's ThinLTO engine objects with `nm`, writes a temporary
order file and invokes Apple's `cc` once. No earlier executable, link map or
saved symbol hashes are needed. This depends on Rust's object names and
symbol format. Use a fresh target directory after changing the driver or its
selection rules. The regular `cargo build` path stays unchanged.

产物 `$out/release/mica` 不含计时标记。驱动用 `nm` 读取本次链接的引擎目标文件，
生成临时顺序表，调用一次 Apple 的 `cc`。无需旧可执行文件、链接映射或预存的符号哈希。
本方法依赖 Rust 的目标文件名和符号格式。改动驱动或选择规则后换用空目标目录。
普通 `cargo build` 沿用原路径。

To measure it, add `--single-pass` to either `layout.py` command above.
The comparison still needs two binaries. It builds B first and A second
in independent empty targets. Both emit maps for verification. The
original two-pass experiment remains available without this flag.

复测时在上方任一 `layout.py` 命令后追加 `--single-pass`。对照需要两份程序。
先生成 B，再生成 A，分别使用空目标目录。两份链接映射仅用于核对。省略该选项
仍可复跑原有的两次构建实验。

On the same arm64 host with Rust 1.92.0, both build paths produced the same
grouped machine code in the release binary's `__text` section. The one-pass
path eliminated the second build. The regular build remained 48 bytes
smaller. We built two pairs without probes in B A A B order. Each
cell gives A → B. Peak RSS is the largest single process reported by
`wait4`. Adding a newline to `src/plan.rs` rebuilt two packages.

本机 Rust 1.92.0 的单次排序版与原两次排序版的发布程序 `__text` 段逐字节相同。
普通版比排序版小 48 字节。下表不含 Mica 计时探针，按 B、A、A、B 顺序构建。
每格为普通版 A → 单次排序版 B。峰值是最高单进程 RSS。
重编通过在 `src/plan.rs` 末尾增加换行触发，涉及两个包。

| Release build · 发布构建 | Wall s · 墙钟秒 | CPU s · CPU 秒 | Peak MiB · 峰值 |
| --- | ---: | ---: | ---: |
| Clean 1 · 干净 1 | 18.550 → 19.476 | 58.43 → 58.50 | 524.17 → 524.64 |
| Clean 2 · 干净 2 | 18.803 → 18.650 | 58.78 → 58.67 | 524.05 → 527.19 |
| Rebuild 1 · 重编 1 | 11.606 → 11.775 | 34.94 → 35.15 | 526.77 → 526.09 |
| Rebuild 2 · 重编 2 | 11.447 → 11.581 | 34.72 → 35.04 | 526.41 → 527.11 |

Two independent runs per mode of `--single-pass` again placed 46 entries on
4 pages instead of 10. The following paired median differences in µs use
the same groups and timing boundaries as above.

每种模式独立运行两轮，46 个函数入口仍从 10 页集中到 4 页。沿用上面的分组和
计时边界。单位微秒，合计行汇集两轮的 32 组配对差后取中位数。

| B − A | First · 首次 | Second · 第二次 | Later · 后续 | Σ5 | Σ16 | Σ48 |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Plan 1 · 计划 1 | −3.406 | −0.010 | 0 | −3.625 | −3.165 | −2.468 |
| Plan 2 · 计划 2 | −4.500 | −0.00025 | +0.021 | −4.292 | −5.176 | −3.086 |
| Plan pooled · 计划合计 | −3.927 | −0.00025 | +0.021 | −3.687 | −4.207 | −2.718 |
| Whole 1 · 完整 1 | −3.271 | −1.730 | −0.021 | −5.001 | −2.927 | −1.540 |
| Whole 2 · 完整 2 | −4.063 | +0.355 | +0.010 | −5.386 | −2.448 | −2.615 |
| Whole pooled · 完整合计 | −3.542 | −1.344 | −0.021 | −5.178 | −2.801 | −2.134 |

The first plan improved in 32/32 groups, the first whole compile in 30/32.
Later plans slowed in 22/32. Over 48 whole compiles only 20/32 groups
improved. The two clean build pairs moved in opposite directions and both
rebuilds were slower. The driver remains opt-in.

首次计划 32 组都更快，完整首编 30 组更快。后续计划有 22 组变慢。
完整编译 48 次累计只有 20 组更快。两对干净构建方向相反，两对重编都更慢。
排序驱动保持可选。

In another 48 pairs alternating A/B and B/A, bbench 0.1.0 rated the first
plan faster (ratio 1.339, interval 1.256–1.464) and the first whole
compilation inconclusive due to noise. This timing-only check used no
per-sample digests. Separately, Blood 0.0.30 and byte comparisons matched
60 plans and 114 outputs and diagnostics from the uninstrumented release
binaries, including 70 expected failures.

另做 48 对交替测量，bbench 判定首次计划更快，完整首编因波动未定。
计时样本无逐次摘要。另用 Blood 和逐字节比对，普通版和单次排序版的
60 份计划及 114 份输出与诊断均一致，包含 70 份预期失败。

### Keep key parsing with its caller · 让分组键解析靠近调用方

The earlier tables use the 46-entry selection in [8f1b0d3](https://github.com/coderneme/mica/tree/8f1b0d3/scripts/compile).
The decision sample compiles `count_value` through a closure inside
`Predicates::step`. Both layout commands now keep this function's closures
in the group. On the same toolchain this adds two entries (2,868 bytes)
to the **selection**. Both one-pass release binaries were 3,834,288 bytes.
The same 48 functions spanned six 16 KiB pages before and four after.
These counts describe addresses in a link map, not pages actually loaded.

上表使用 [8f1b0d3](https://github.com/coderneme/mica/tree/8f1b0d3/scripts/compile) 的 46 项选择规则。样例中的
`count_value` 通过 `Predicates::step` 内的闭包解析分组键。两种布局命令现在
都把这个函数的闭包纳入排序。所选范围增加两个入口，共 2,868 字节。两版单次排序
发布程序均为 3,834,288 字节。按映射统计，同一组 48 个函数覆盖的 16 KiB 页
从 6 个减至 4 个。实际加载的页数不能从映射直接读出。

**New vs previous one-pass selection** · **新旧单次排序对照**

Build each selection with the same probe and reverse build order in a
second clean directory. Use two byte-identical copies per selection.
In each group run 17 processes covering all 16 ordered pairs of files
once. Average the eight observations per selection after the leading
process, then take the median of group differences in µs. There were
30 groups per build and mode. File first use was measured separately.
The second directory reproduced the function positions and sizes within
each selection, but the full code section differed between directories.

两种选择规则用相同探针编译，在第二个空目录反转构建顺序。每版使用两份
字节相同的副本。每组 17 个进程覆盖全部 16 种有序文件组合，去掉首个进程后，
每版各 8 个观测取均值，求新减旧的组间中位差，单位微秒。每个目录每种模式
30 组。文件首次使用单列。两目录相同选择下的函数位置和大小一致，完整代码段有差异。

| Change · 改变量 | First · 首次 | Second · 第二次 | Later · 后续 | Σ5 | Σ16 | Σ48 |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Plan · 计划 | −0.755 | −0.029 | −0.013 | −1.438 | −0.878 | −1.514 |
| Whole · 完整 | −1.325 | −0.552 | −0.044 | −2.263 | −0.677 | −3.136 |

First plan and first whole compilation improved in 55/60 and 50/60 groups.
Whole compiles 6–16 changed by −0.604 µs in the first directory and
+3.859 µs in the second, where all 30 groups regressed. Interleaving
all four binaries in 30 more groups, with every ordered pair once per
group, gave −0.985 and +3.220 µs for this window. Whole totals over 48
compiles improved by 5.750 and 2.760 µs respectively.
In 48 additional alternating pairs, bbench 0.1.0 called all 18 timing-only
comparisons inconclusive. First-plan ratio 1.031 (0.908–1.305), first
whole ratio 1.038 (0.919–1.169). Timed records have no output digest.

首次计划和完整首编分别有 55/60、50/60 组更快。完整编译第 6 至 16 次累计
在第一目录少 0.604 微秒，第二目录多 3.859 微秒，后者 30 组全部变慢。
将四份程序交错运行，另做 30 组，每组覆盖全部有序组合一次。这一段分别变化
−0.985 和 +3.220 微秒，完整 48 次累计分别快 5.750 和 2.760 微秒。
另取 48 对交替进程，bbench 0.1.0 对 18 项计时均判未定。首次计划倍率
1.031（0.908–1.305），完整首编 1.038（0.919–1.169）。计时样本无输出摘要。

Blood 0.0.30 and independent byte comparisons matched 60 plans and
114 outputs and diagnostics across both uninstrumented versions. Tracked
heap peaks were unchanged. In a separate probe median process peak RSS at
the first compile boundary grew by 48 KiB. The two clean Rust build pairs
changed by −0.040 s and +0.523 s, with peak RSS up 1.53 and 2.48 MiB.
Keep this optional.

两版无计时标记的发布程序经 Blood 0.0.30 与独立字节比对，60 份计划和
114 份输出及诊断均一致。活跃堆峰值相同，另行计数的首编结束时进程峰值
RSS 中位数上升 48 KiB。两对 Rust 干净构建耗时分别变化 −0.040 和 +0.523 秒，
单进程峰值分别增加 1.53 和 2.48 MiB。该选择仍为可选项。

**Current `--single-pass` vs regular layout** · **本版与普通布局对照**

Two runs per mode of the commands above with `--single-pass`, pooled over
32 groups. Entry pages for these 48 functions went from 11 to 4. The
difference includes both layout changes. The second whole compile slowed
in 30/32 groups, even though the first improved in all 32.

上面的命令加 `--single-pass`，每种模式跑两轮，合并 32 组。48 个函数的入口页数
从 11 减至 4。该差值包含两轮布局改动。完整首编 32 组都更快，第二次却有
30 组更慢。

| B − A, µs · 微秒 | First · 首次 | Second · 第二次 | Later · 后续 | Σ5 | Σ16 | Σ48 |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Plan · 计划 | −5.157 | −0.115 | −0.00025 | −5.188 | −4.906 | −5.219 |
| Whole · 完整 | −6.667 | +1.542 | −0.042 | −2.490 | −1.668 | −5.934 |

With the same file as predecessor, median first/later plan times were
15.937/0.667 µs (A) and 11.313/0.666 µs (B). With the other file they
were 19.521/0.667 and 14.146/0.666 µs. The first plan still costs about
17–21 times as much as a later one on this sample.

前一进程使用同一文件时，首次和后续计划中位数为 A 版 15.937/0.667 微秒，
B 版 11.313/0.666 微秒。切换文件时分别为 19.521/0.667 和 14.146/0.666 微秒。
在这份样例上，B 版首次计划耗时仍约为后续的 17 至 21 倍。

### Find when a change pays off · 检查哪几次编译变慢

Both `noise.py` and `layout.py` now include `paired_windows` in reports
with `groups`. Each key gives the first and last compilation numbers,
inclusive. Sum that range within each process, compare B with A in the
same group, then take the median across groups. Counts refer to groups
where B was faster, slower or tied. The original `later` metric is the
median time of calls 2–48 within one process. The new `2-48` measures
their **total**. Ranges overlap, so keep them separate.

含 `groups` 的两种报告都提供 `paired_windows`。每个区间含首尾两次。
先在单个进程内累计，再在组内比较 B 和 A，最后跨组取中位数。
同时列出 B 更快、更慢和持平的组数。原 `later` 取进程内第 2 至 48 次
的单次耗时中位数，新 `2-48` 取这 47 次的累计。区间有重叠，不能相加。

Recheck a saved report from the repository root without rebuilding.
Pass one file at a time. The separate `--file-use` experiment has a
different order and no such groups.

在仓库根目录即可复核旧报告，无需重编。每次读取一份。单独的
`--file-use` 实验顺序不同，不适用此分组。

```sh
python3 - whole.json <<'PY'
import json
import sys
from scripts.compile.noise import summarize

with open(sys.argv[1], encoding="utf-8") as source:
    print(json.dumps(summarize(json.load(source)["groups"])["paired_windows"], indent=2))
PY
```

In the 32 groups per mode from the [949d7f4](https://github.com/coderneme/mica/tree/949d7f446cc15b6fcda486af76c320555b9a11b5/scripts/compile)
single-pass comparison above, subtracting the median first-plan difference
from the median difference for the first 16 plans gave +250.75 ns. Directly pairing plans 2–16 gave
−84.25 ns. Only 17 of 32 groups improved. A sign change this small
does not establish a speedup.

回放上文 949d7f4 的单次排序对照，每种模式 32 组。用前 16 次计划累计差的
中位数减去首次差的中位数，得到 +250.75 纳秒。直接配对第 2 至 16 次则是
−84.25 纳秒。仅 17 组更快，这个例子说明计算次序会影响判断，无法证实提速。

| B − A, µs · 微秒 | 2–5 | 6–16 | 17–48 | 2–16 | 2–48 |
| --- | ---: | ---: | ---: | ---: | ---: |
| Plan · 计划 | −0.467 | +0.667 | −0.699 | −0.084 | −0.073 |
| Whole · 完整 | +4.375 | +1.573 | −2.530 | +5.958 | +2.010 |
| Whole slower groups · 完整变慢组数 | 31 | 20 | 3 | 27 | 22 |

One fresh run per mode on the same compiler source gave +3.334 µs
for plans 2–16 and −0.280 µs for whole compiles 2–16 (16 groups each).
Over all 48, the paired differences were −2.614 and −8.959 µs.
The executable digests differed between builds. Even a separate control
with byte-identical files gave +1.237 µs for whole compiles 2–48.
Compare independent builds before attributing a difference to a change.

同一编译器源码另做一轮，每种模式 16 组。第 2 至 16 次的计划累计差
+3.334 微秒，完整编译累计差 −0.280 微秒。全 48 次分别为 −2.614 和
−8.959 微秒。不同构建的程序摘要有差异。另用两份字节相同的文件做对照，
第 2 至 48 次完整编译也相差 +1.237 微秒。判断改动效果还要跨独立构建复核。

## Repeat a clean build at the same path · 固定路径重新构建

Both scripts accept `--fixed-path`. Use the same existing scratch directory
and run one command at a time. Each run creates `mica-compile` inside it,
refuses an existing entry and removes its own directory on exit. The default
still uses a random directory. Neither mode reuses build outputs.

两个脚本都可选用 `--fixed-path`。指定同一个已有临时目录，逐条运行。
每次新建子目录 `mica-compile`，同名项已存在时停止，退出时清理本次目录。
默认仍用随机目录。两种方式均从头构建。

```sh
set -eu
: "${SCRATCH:?Set SCRATCH to an existing directory}"
for mode in plan whole whole plan
do
    python3 scripts/compile/layout.py "$mode" --single-pass --fixed-path --scratch "$SCRATCH" >> layout.jsonl
done
python3 scripts/compile/noise.py whole --fixed-path --scratch "$SCRATCH" > control.json
```

Start with an empty report file. Compare `source_sha256` and each build's
`sha256` across runs of the **same mode**. Source paths can appear in the
binary. Even equal-length paths gave different files with identical machine
code in the text section. Keep different digests separate when estimating
timing variation for one executable.

从空报告文件开始，按模式分别核对输入和 A、B 各自的摘要。源码路径可能进入
可执行文件。即使目录名等长、代码段相同，整份文件仍可能不同。估计同一产物
的波动时只合并对应摘要相同的记录。

On the [27111d1](https://github.com/coderneme/mica/tree/27111d158a7b5e41678aacc1c24fc60769a36bdb)
compiler source, both rebuilds reproduced both digests per mode on macOS
arm64. Each row below is the median paired difference across 16 groups,
in µs. A uses normal layout, B groups compiler functions. The last row
compares identical files.

在这台机器上，两轮各自重建后，同一模式下 A 和 B 的摘要分别复现。
每行给出 16 组配对差的中位数，单位为微秒。A 为默认布局，B 将编译函数
集中排列。最后一行是相同字节的独立构建对照。

| B − A | First · 首次 | 2–16 | 1–48 |
| --- | ---: | ---: | ---: |
| Plan 1 · 计划 | −4.375 | −0.186 | −4.565 |
| Plan 2 · 计划 | −3.896 | −0.302 | −5.281 |
| Whole 1 · 完整 | −6.459 | −7.457 | −11.231 |
| Whole 2 · 完整 | −4.031 | −6.460 | −7.837 |
| Whole control · 完整对照 | −1.000 | −0.436 | −0.573 |

A separate set of builds at a shared source path and a four-file order
balance gave **+7.838 and +7.470 µs** for whole compiles 2–16 (30 groups
per comparison). Retesting those binaries in the two-file order above
still gave +7.415 and +7.686 µs. Changing the order alone did not resolve
the reversal. The default compiler layout stays unchanged.

另两对构建共用一个源码路径，平衡四份文件的前序顺序，每对 30 组。完整编译第
2 至 16 次累计反而慢了 **7.838 和 7.470 微秒**。沿用这两对产物，换回上表的双文件顺序，
仍慢了 7.415 和 7.686 微秒。只调整顺序没有消除分歧，原因尚未确定。
默认编译器布局保持原样。

## Register a leading input range · 登记首条输入范围

When a range introduces the input contract, the compiler can register its
fields before sharing the contract and layout. Later declarations use the
existing copy-on-write path. The first range now reserves one slot. A second
range may require earlier growth.

如果第一条输入约束是范围声明，编译器先登记字段，再共享输入约束和字段布局。
后续声明沿用写时复制。首个范围只分配一个位置，第二条可能更早触发扩容。

We used the same 849-byte decision example and the two timing boundaries in
[noise.py](noise.py). The baseline was [5189d35](https://github.com/coderneme/mica/tree/5189d35430c44d3d08d7d8c4e307352056353b9e).
Only the compiler changed. Each process compiled 48 fresh projects.
Later is the median of compiles 2–48. The last two columns are cumulative.
Times are in µs, with negative differences favoring the change.

沿用 849 字节的审核样例，分别计时嵌入查询和未分段的完整编译。每进程独立编译
48 次，后续单次取第 2 至 48 次的中位数，末两列为累计时间。单位为微秒，负差表示更快。

| Measurement · 计时 | First · 首次 | Second · 第二次 | Later · 后续 | 1–16 | 1–48 |
| --- | ---: | ---: | ---: | ---: | ---: |
| Plan before · 原计划 | 19.573 | 1.687 | 0.651 | 36.802 | 58.229 |
| Plan after · 新计划 | 17.724 | 1.693 | 0.646 | 35.022 | 56.523 |
| Paired change · 计划配对差 | −1.786 | −0.011 | −0.010 | −1.474 | −2.268 |
| Whole before · 原完整编译 | 46.609 | 15.296 | 5.771 | 180.067 | 367.348 |
| Whole after · 新完整编译 | 45.339 | 15.396 | 5.771 | 174.757 | 363.656 |
| Paired change · 完整配对差 | −1.344 | −0.057 | 0.000 | −4.477 | −4.641 |

This comparison used four build directories on one arm64 Mac. For each
pair of directories, six batches each included five sequences of 17
processes. Exclude file first use and the initial process per sequence.
Average each executable's four observations across all predecessors,
then compare within each directory. Take the median across sequences,
then across the 24 directory and batch combinations. Pairs share batches.
Compute differences before either median.

四个目录分两对，每对六批，每批五组，每组 17 个进程。文件首用和组首单列。
每个程序在四种前序下各测一次，先取均值，再在同一目录内相减。组间取中位数后，
再对 24 个目录与批次组合取中位数。每对目录共享批次，各列的配对差均先于两次
中位数计算。

First plan and first whole compile improved in all four directories.
In one directory, 48 whole compiles cost **5.170 µs more**. A separate
48-pair check with bbench found first-compile timing inconclusive.
The plan requested 192 fewer heap bytes. Peak live heap growth across
the whole compile remained 18,638 bytes. Results are specific to this
input and these builds.

四个目录的首次计划和完整首编都更快，但一个目录的 48 次完整编译累计
**慢了 5.170 微秒**。另取 48 对交替样本，bbench 对首编未给出确定结论。
计划少申请 192 字节，完整编译活跃堆增量峰值仍为 18,638 字节。结论限于本样例和本机构建。

### Field registration in the order file · 排序表中的字段登记

After [8b135d6](https://github.com/coderneme/mica/commit/8b135d6bf4e47b091cfb991395df2eb9e60e3c3d),
the old order-file check stopped the optional build at
`missing InputRequirements.field`. The release map now places field
registration in `RequiredLayout.field`. Both layout modes check for this
symbol and include `RequiredLayout` alongside `InputRequirements`.

8b135d6 调整字段登记后，旧检查仍查找 `InputRequirements.field`，导致可选构建
中止。两种排序方式现按发布版映射核对 `RequiredLayout.field`，
同时保留 `InputRequirements` 和 `RequiredLayout` 中的编译函数。

One fixed-path run per row on arm64 macOS with Rust 1.92.0 and the compiler
from 8b135d6. Values are paired medians in µs for B minus A across 16 groups.
The 50 selected function entries occupied 11 pages in A and 4 in B.
Both layouts reduced first-compile time. In the single-pass run, whole
compilations 17–48 together took longer in 13 of 16 groups.

同一 arm64 Mac、Rust 1.92.0 和 8b135d6 的编译器。每行固定路径运行一次，
取 16 组 B 减 A 的配对中位数，单位微秒。50 个函数入口覆盖的页数从 11 降到 4。
两种排序都缩短了首编。单次排序时，完整编译第 17 至 48 次累计有 13 组更慢。

| Mode · 方式 | First · 首次 | Later · 后续 | Σ1–5 | Σ1–16 | Σ17–48 | Σ1–48 |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Map, plan · 映射排序，计划 | −5.156 | +0.0005 | −5.459 | −5.146 | +0.448 | −4.905 |
| Map, whole · 映射排序，完整 | −3.500 | −0.010 | −6.052 | −7.854 | −0.011 | −8.406 |
| Single pass, plan · 单次排序，计划 | −4.042 | +0.0005 | −4.261 | −4.832 | +0.729 | −3.511 |
| Single pass, whole · 单次排序，完整 | −3.906 | +0.083 | −5.855 | −9.562 | +3.812 | −6.575 |

An exploratory bbench 0.1.0 replay split each group into repeats and
switches. Both subsets favored the ordered build for the first plan.
For the first whole compile with single-pass ordering, both were
inconclusive. The timing samples have no output hashes. In separate
release builds without timers, Blood 0.0.30 and byte comparisons agreed
on 60 plans and 114 output and diagnostic checks, including 70 expected
rejections. The ordered executable grew by 32 bytes. Ordering remains opt-in.

bbench 0.1.0 分开复算沿用和切换两组，首次计划均支持排序版更快。
单次排序的完整首编在两组中都未定。计时样本没有逐次产物摘要。
另用无计时标记的发布版经 Blood 0.0.30 和字节比对核对 60 份计划及
114 组输出与诊断，含 70 组预期拒绝，均一致。排序版多 32 字节，仍需显式启用。

### What four entry pages can hide · 函数入口页数的局限

`layout.py` reports both `entry_pages` and `code_pages`. The latter counts
distinct pages intersecting the selected symbol ranges in the link map.
Neither counts page faults. In `builds.B.order_in_a`, each value is a
zero-based position in A, listed in B's address order. The first five
values `[0, 1, 2, 49, 3]` show that A's last entry moved to fourth in B.
The two-pass build preserved the order. Both variants had 50 entries
on four pages. A separate trial grouping one more range parser kept
four entry pages but extended 56 bytes onto a fifth page.

`entry_pages` 只计函数起点，`code_pages` 统计链接映射中所选函数范围覆盖的不同页，
两者均不能用来推断缺页次数。`builds.B.order_in_a` 按 B 的实际地址顺序列出每个函数
在 A 中从零开始的序号。单次排序的前五项为 `[0, 1, 2, 49, 3]`，第 50 项移到第 4 位。
两次构建的映射排序保留了原顺序。两种方法都是 50 个入口、4 页。另一个试验把范围
端点解析也放到一起，入口仍占 4 页，但末尾 56 字节落在第 5 页。

Two independent build directories, same compiler as
[64e9770](https://github.com/coderneme/mica/tree/64e97702cce506d165d8ec3abd6e5bbc446b6044),
arm64 macOS, 16 KiB pages, Rust 1.92.0. Each row compares the existing
single-pass option with the default in 16 groups. Paired median
differences in µs, B minus A. Sum the times **within each process**
before pairing. `paired_windows` now splits 17–48 while retaining the total.

两次独立构建，沿用同一程序，比较已有单次排序版与普通版。每行 16 组，单位微秒，
为 B 减 A 的配对差中位数。各区间先在进程内求和，再配对。新增两个区间，
保留原有的 17 至 48 次累计。各列中位数不能相加。

| Build · 构建 | First · 首次 | Second · 第二次 | Later · 后续 | 1–5 | 1–16 | 17–24 | 25–48 | 1–48 |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 1 plan · 计划 | −4.833 | +0.0005 | +0.021 | −4.655 | −5.605 | −0.021 | +0.575 | −4.688 |
| 2 plan · 计划 | −4.907 | −0.083 | +0.0005 | −4.468 | −6.979 | +0.280 | +0.313 | −6.091 |
| 1 whole · 完整 | −2.594 | −0.656 | +0.094 | −4.063 | −10.771 | +0.677 | +3.428 | −7.103 |
| 2 whole · 完整 | −2.917 | +0.084 | +0.021 | −3.583 | −4.084 | −0.426 | +1.042 | −3.574 |

Whole compiles 25–48 took longer in 15/16 and 11/16 groups. Restoring
the order alone gave opposite results across directories in a separate
comparison. Grouping the extra range parser also failed to show a
consistent benefit. Both changes stayed experimental.

第 25 至 48 次完整编译分别有 15/16、11/16 组更慢。另做对照时，恢复函数顺序
在两个目录的效果相反，增加范围端点解析也未表现出稳定收益。两项试验均未改变构建方式。

### Measure a usable query template · 量到查询模板可用为止

Grouping compiler functions can speed up `Template::compile` while
slowing down the next step. In the decision example, `matched` still has
to check the arguments and save the template. Use `prepared` to time both
compilation and these steps in one interval.
The application resolves the input record type before this interval.
Each repetition starts with a new project. No rows are read.

`matched` 在编译查询后还要检查参数并保存模板。函数布局调整后，查询计划生成
可能变快，后续检查却可能变慢。`prepared` 将这几步连续计时，起点在应用解析出参数记录类型之后。
每次都从新项目开始，不读取数据行。

```sh
python3 scripts/compile/noise.py prepared --scratch "$SCRATCH" --fixed-path
python3 scripts/compile/layout.py prepared --scratch "$SCRATCH" --fixed-path --single-pass
```

Same [compiler](https://github.com/coderneme/mica/tree/b1ec0a624e8edffbfaa5cb9781a957524729d6a4)
and fixture, arm64 macOS, Rust 1.92.0. First compare byte-identical
executables, then compare the existing optional single-pass order (B)
with the default (A) in two fresh runs. Each row covers 16 groups.
Values in µs are medians of paired B minus A differences. The two
first-call columns by predecessor compare BB with AA and AB with BA.
Balance within each group before taking the median. MAD measures
the spread of the balanced first-call differences. “Later” uses the median
of calls 2–48 in each process. Totals use sums within each process.

同一程序先比较两份字节相同的文件，再分别重建两次，比较可选的单次排序与普通版。
每行 16 组，单位微秒。首次按前序文件分为沿用和切换，分别计算 BB 减 AA、AB 减 BA。
每组先平衡两类前序再取中位数，MAD 表示首次平衡差值的中位绝对偏差。
后续取每进程第 2 至 48 次的中位数，累计先在各进程内求和。

| Build · 构建 | First, repeat · 沿用 | First, switch · 切换 | First, balanced · 平衡 | MAD | Second · 第二次 | Later · 后续 | 1–5 | 1–16 | 1–48 |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Identical · 同字节 | +0.083 | +0.771 | +0.334 | 0.458 | −0.021 | −0.00025 | +0.637 | +0.479 | +0.438 |
| 1 | −3.688 | −4.688 | −4.479 | 0.490 | −0.063 | −0.001 | −3.937 | −4.750 | −5.705 |
| 2 | −3.167 | −2.876 | −2.990 | 0.365 | −0.063 | −0.0205 | −2.938 | −3.666 | −3.522 |

First preparation was faster with the optional layout in all 32 groups.
Even in the identical control, switching files added 3.104 µs to first
preparation compared with repeating a file. The two layout runs reproduced
each executable byte for byte, yet the size of the benefit varied. These
times cover the embedded query through storage in the compiler. Check
`whole` separately before deciding whether a change helps the application.

排序版首次准备在 32 组中都更快。另在同字节对照中，切换文件比沿用同一文件多花 3.104 µs，这是切换本身的差值。
两次布局对照中对应程序逐字节一致，首次准备的收益仍有波动。判断整个应用编译能否受益，
还要单独看 `whole`。

### Separate source paths from file switches · 区分源码路径和文件切换

On arm64 macOS, compare the same probe built under two existing
scratch directories of different lengths. Use a clean Cargo environment
with no custom Rust flags. The option passes one `--remap-path-prefix`
to Cargo via `CARGO_ENCODED_RUSTFLAGS`, including the engine dependency.
It maps the temporary source root to `.` for that build. It does not
change the checkout or the default release build. The scripts reject
existing `RUSTFLAGS` or `CARGO_ENCODED_RUSTFLAGS` in this mode.

在 arm64 macOS 上，用两个路径长度不同的已有临时目录逐条复测。
选项把临时源码根目录映射为 `.`，作用于本次构建及其依赖。保持默认发布构建不变。
使用没有自定义 Rust 参数的环境。若已设置上述任一环境变量，脚本会停止。

```sh
set -eu
: "${SHORT:?}" "${LONG:?}"
for dir in "$SHORT" "$LONG"
do
    python3 scripts/compile/noise.py whole --scratch "$dir" --fixed-path --remap-source
done
measure_order() {
    python3 scripts/compile/layout.py "$1" --scratch "$2" --fixed-path --remap-source --single-pass
}
measure_order plan "$LONG"
measure_order plan "$SHORT"
measure_order whole "$SHORT"
measure_order whole "$LONG"
```

Compare `code_sha256` for the same mode and layout across directories.
It covers the bytes of `__TEXT,__text` reported by `otool -l`. In
`noise.py` the two files must still match in full and share one code
digest. In `layout.py` check each build separately. Keep different full
digests separate in repeatability estimates, even when code matches.

只在同一计时模式和布局下跨目录比较 `code_sha256`。它只覆盖机器指令段。
`noise.py` 仍要求 A、B 整文件逐字节一致，共用一个代码摘要。
`layout.py` 分别报告每份产物。即使代码相同，整文件摘要不同也要分开估计波动。

With [1a8f807](https://github.com/coderneme/mica/tree/1a8f807813a131f24fd1d326a0a534cbd6131808)
and Rust 1.92.0, increasing the source path by 12 bytes changed the
ordinary `whole` probe's code digest. Two source path strings grew by 24 bytes
in total. After remapping, each probe below reproduced its code digest
in both directories. Full digests still differed across roots.
Each row shows 16 groups in µs, using the same paired medians as above.
A and B are identical files built independently for the control. For
the layout rows B uses the optional order. No output hashes were
collected per timed sample.

使用相同的编译器和示例，普通 `whole` 计时程序的源码路径加长 12 字节后，
两处路径字符串合计增加 24 字节，代码摘要也变了。映射后，下表每种构建的
代码摘要都能跨目录复现，整文件摘要仍不同。每行 16 组，单位微秒，沿用上节
的配对中位数。对照组为独立构建的同字节文件，布局组 B 为可选排序版。
计时样本没有逐次输出摘要。

| Probe · 模式 | Root · 目录 | First · 首次 | MAD | Second · 第二次 | Later · 后续 | 1–5 | 1–16 | 1–48 |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Control · 对照 | Short · 短 | −0.157 | 0.719 | +0.063 | −0.010 | +0.291 | +0.657 | −0.251 |
| Control · 对照 | Long · 长 | +0.594 | 1.282 | −0.240 | −0.011 | +0.582 | +0.260 | −1.604 |
| Plan · 计划 | Short · 短 | −4.563 | 0.594 | −0.021 | +0.021 | −4.875 | −6.071 | −4.675 |
| Plan · 计划 | Long · 长 | −3.802 | 0.666 | −0.020 | +0.020 | −3.636 | −4.051 | −2.936 |
| Whole · 完整 | Short · 短 | −5.792 | 1.438 | +2.344 | −0.094 | +0.270 | −3.134 | −6.726 |
| Whole · 完整 | Long · 长 | −3.719 | 0.708 | +1.708 | −0.010 | −2.365 | −0.927 | −2.438 |

Even in the controls, switching files added 2.41 and 6.85 µs to the
first whole compile compared with repeating a file. The optional layout
reduced first-call times in both runs. The second whole compile slowed
in both, and the first five combined changed direction. Keep the order
optional. These runs cannot isolate an effect of path length on timing.

两次对照中，切换同字节文件相对沿用同一文件，完整首编分别多花 2.41 和
6.85 微秒。可选布局在两次复测中都缩短了首编，但完整编译第二次都变慢，
前五次累计一组慢、一组快。继续保留为实验选项。两次复测无法单独确定路径
长度对时间的影响。

### Group the call reader's string helpers · 收拢读取调用时用到的字符串函数

Results in this section refer to [64d353c](https://github.com/coderneme/mica/tree/64d353c294875564b1dc9693a88c86e3968ed6aa). The next section covers the current driver.

本节记录 64d353c 的实验，当前驱动见下一节。

In the two-pass experiment the reader calls string helpers outside the
original group. The link map contains several copies. Append only
`trim_matches` and `trim_end_matches` from the object containing
`syntax::Calls::next`, keeping the order of the other functions. The two
bodies added 840 bytes to the selection. On arm64 macOS with Rust 1.92.0
the same 52 functions covered five 16 KiB pages before and four after.
The two ordered release files were both 3,834,272 bytes. Default builds
and the single-pass driver are unchanged.

两次链接实验按链接映射中的目标文件区分同名函数，只把调用读取器所在文件的
两份空白处理函数追加到排序表，原有函数顺序不变。在上述环境，新增范围共
840 字节，相同 52 个函数覆盖的 16 KiB 页由 5 页减至 4 页。两份排序后的
发布程序大小相同。普通构建和单次链接驱动保持原样。

Run in a clean checkout with the existing fixture, using an existing scratch
directory. Each command compares the regular layout with the grouped one.
Rebuild [6561b0c](https://github.com/coderneme/mica/tree/6561b0ce757e50fa8c8fa77b11d618e0229cdf01)
at the same path for the previous selection. Do not subtract medians across runs.

在干净检出中用原示例和已有临时目录运行。每条命令比较普通版和排序版。
复测旧选择时在相同路径使用上述提交。不要直接相减不同轮次的中位数。

```sh
for mode in whole plan prepared
do
    python3 scripts/compile/layout.py "$mode" --scratch "$SCRATCH" --fixed-path --remap-source
done
```

**Incremental effect of the two helpers · 仅比较增加两个函数前后**

For this table, compare the two ordered binaries directly. In each source
root link both orders from the same map. Reverse build order in the second
root. Each group covers all 16 ordered predecessor/current pairs of the four
files after one seed. For the copy controls replace the two builds of each
version with two copies of that version from one root. Keep first file use
separate. Reverse the sequences in alternate batches. Take the median of
30 within-group differences per row (six batches of five). Each process
uses the 48 independent compiles described above. Negative means faster, in µs.

下表直接比较两种排序版。每个源码目录从同一映射生成新旧两版，第二目录
反序构建。副本对照中每版只用指定目录的产物，各复制两份。文件首用单列。
每组先设前序，再覆盖四个文件的 16 种有向相邻组合。六批各五组，隔批反序。
每组内分别求两版均值，新减旧，再对 30 个差取中位数。单位微秒，负数较快。

| Builds · 构建 | Stage · 阶段 | First · 首次 | Second · 第二次 | Later · 后续 | 1–5 | 1–16 | 1–48 |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Both roots · 两目录 | Plan · 计划 | −0.248 | +0.026 | −0.010 | −0.636 | −1.164 | −1.587 |
| Copies 1 · 副本一 | Plan · 计划 | +0.120 | −0.094 | 0.000 | +0.166 | −0.874 | −0.472 |
| Copies 2 · 副本二 | Plan · 计划 | −0.253 | +0.148 | −0.010 | −0.891 | −0.755 | −2.226 |
| Both roots · 两目录 | Whole · 完整 | −3.193 | +0.440 | −0.005 | −4.451 | −6.149 | −4.776 |
| Copies 1 · 副本一 | Whole · 完整 | −3.088 | −1.034 | −0.013 | −5.951 | −6.388 | −5.243 |
| Copies 2 · 副本二 | Whole · 完整 | −3.078 | +1.833 | +0.005 | −2.693 | −6.445 | −5.586 |

The first whole compile improved in 29, 29 and 28 groups out of 30.
First plan time did not consistently improve. In the experimental
single-pass order, 48 plans took 1.673 µs longer in total. Its two-root
whole difference was −2.589 µs with a range of −6.056 to +1.548 µs
(10th to 21st of 30 paired differences). Keep the existing single pass.
bbench 0.1.0 found the 48-compile comparisons restricted to same-file
predecessors inconclusive. Timing samples have no individual output hashes.
Separately, Blood 0.0.30 checked 60 plans and 114 outputs and diagnostics
between the two ordered builds, including 70 expected rejections. All matched.

三组对照中完整首编分别有 29、29、28 组更快。首计划未稳定改善。单次链接
实验的 48 次计划累计多 1.673 微秒，完整编译累计少 2.589 微秒，30 个配对差的
第 10 至 21 项为 −6.056 至 +1.548 微秒，保留原单次链接方案。仅取前序沿用
同一文件的组，bbench 对完整 48 次未判胜。计时样本无逐次输出摘要。
另用 Blood 核对两次链接的新旧版，60 个计划和 114 条输出与诊断逐字节相同，
含 70 个预期拒绝。

### Reproduce the map order in one link · 一次链接复现映射排序

The one-pass driver now reads each symbol's object and cold-function flag
from Apple `nm -n -m -o -U`. It preserves input order within each class,
puts cold functions last among plan symbols, then appends the call reader's
string helpers. Ordinary Cargo builds do not use this driver.

单次链接驱动现在从 Apple `nm` 读取目标文件和低频标记。同一类内保持输入
顺序，先列普通计划函数，再列低频计划函数，最后追加调用读取器所在目标
文件的空白处理函数。普通 Cargo 构建保持原样。

Use the one-pass build command above for a release executable. To verify
placement, compare the two experiments at the same path. Each invocation
also builds an ordinary control. Build times for that control are separate
from Mica compiler times.

要生成发布程序，使用上文的单次构建命令。要核对实际布局，在相同路径
逐条运行以下对照。每条命令都会另建普通版用于比较。

```sh
python3 scripts/compile/layout.py whole --scratch "$SCRATCH" --fixed-path --remap-source
python3 scripts/compile/layout.py whole --scratch "$SCRATCH" --fixed-path --remap-source --single-pass
```

Check `builds.B.matches_map_order` in each report. It compares B's addresses
in order with the selection derived from A, which can move helpers past
cold functions. Compare B's `code_sha256` across reports for the same mode.
Matching order alone does not establish identical instructions. The binary
may have a different full digest even when the code sections match.

两份报告里的 `builds.B.matches_map_order` 都应为真。它按地址核对 B 的实际
次序与 A 的映射生成的排序表。排序表把辅助函数移到低频函数之后，可能和 A
的地址次序不同。还需按模式比较两份报告里 B 的 `code_sha256`。即使代码段
一致，完整程序的摘要仍可能不同。

**Build cost · 构建成本**

On arm64 macOS with Rust 1.92.0, the release binary and both compiler
probes (plan and whole) matched the two-pass order for all 52 symbols.
The code sections matched byte for byte. Full file digests differed.
The two methods produced release binaries of 3,834,272 bytes.

在 arm64 macOS 和 Rust 1.92.0 上，无计时发布版、计划计时版和完整编译计时版
均复现了两次链接的 52 个函数次序。机器指令段逐字节相同，整文件摘要有别。
两种方法的发布程序均为 3,834,272 字节。

Two rounds used the same source path, empty targets, offline locked builds
and four Cargo jobs. Each method rebuilt after one extra newline in
`src/plan/syntax.rs`. Run the rows top to bottom, then bottom to top.
Times sum only the Cargo invocations for one result, including the first
build needed to produce the map. Peaks are the maximum single-process RSS
across those invocations. Each cell gives the two rounds in order.

同一源码路径，空目标目录起步，离线、锁定依赖、四个 Cargo 构建任务。每种
方法完成干净构建后，在上述源文件末尾加一个换行并重编。第一轮顺序如表，
第二轮反向。每格按轮次排列。耗时只计取得一份结果所需的 Cargo 命令，含
生成映射的第一次构建。峰值取各次命令的最高单进程 RSS。

| Method · 方案 | Clean s · 干净 | Rebuild s · 重编 | Clean MiB · 干净 | Rebuild MiB · 重编 |
| --- | ---: | ---: | ---: | ---: |
| Two passes · 两次 | 27.363 / 25.840 | 19.915 / 19.143 | 515.92 / 518.28 | 526.41 / 525.91 |
| New one pass · 新单次 | 19.567 / 18.447 | 12.107 / 11.568 | 516.12 / 517.19 | 525.66 / 527.50 |
| Previous one pass · 旧单次 | 19.357 / 19.439 | 12.233 / 12.213 | 515.95 / 515.97 | 526.06 / 526.73 |

Skipping the extra build saved 7.39–7.80 s from clean targets. Two rounds
do not show a consistent peak memory saving or a clean build win over
the previous one-pass driver.

省去第二次构建后，干净构建节约 7.39 至 7.80 秒。与旧单次驱动相比，
干净构建一轮慢、一轮快。两轮没有显示稳定的峰值内存收益。

**Compilation from memory · 从内存源码开始编译**

Compared with the [previous one-pass driver](https://github.com/coderneme/mica/tree/64d353c294875564b1dc9693a88c86e3968ed6aa),
the first whole compile improved in 28, 26 and 25 of 30 groups. The same
fixture, four-file protocol and units as in the previous section apply.
Positive values mean slower. Each comparison used separate plan and whole
timers. The last row holds the code section fixed and changes the build method.

沿用上一节的样例和四文件配对方法，分别构建计划计时和完整计时程序。
前三行比较新旧单次驱动。每行 30 组，完整首编分别有 28、26、25 组更快。
末行比较单次和两次链接，代码段相同。单位微秒，正数较慢。

| Comparison · 对照 | First plan · 首计划 | Plans 1–48 · 计划累计 | First whole · 完整首编 | Whole 1–5 | Whole 1–16 | Whole 1–48 |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Both roots · 两目录 | +0.138 | −1.625 | −2.625 | −2.149 | −3.122 | −4.831 |
| Copies 1 · 副本一 | +0.182 | −0.662 | −2.521 | +0.893 | −3.796 | −10.068 |
| Copies 2 · 副本二 | +0.091 | −1.586 | −3.510 | −3.979 | −0.439 | −3.885 |
| One minus two passes · 单次减两次 | +0.515 | −0.494 | +0.146 | +0.419 | −1.817 | −6.197 |

The first plan did not improve. Even with matching code, 48 whole compiles
differed by 6.197 µs. Treat the cumulative differences cautiously. bbench
0.1.0 found the same-file comparisons inconclusive for 48 whole compiles.
Timing samples lack individual output hashes. Blood 0.0.30 separately
compared the new binary with both references. The same 60 plans and 114
output and diagnostic records matched byte for byte, including 70 expected
rejections.

首计划没有提速。相同代码段的对照也出现 6.197 微秒的累计差，解读累计
结果时要保留这一波动。bbench 对前序沿用同文件的完整 48 次比较未判胜。
计时样本没有逐次输出摘要。另用 Blood 将新版分别与旧单次版、两次链接版
对照，同一批 60 个计划和 114 条输出与诊断均逐字节相同，含 70 个预期拒绝。

### Measure variation with the layout held fixed · 固定布局测量波动

Run this control alongside a layout change. Use arm64 macOS, an existing
scratch directory and a fresh output file. Run the commands serially.
Each invocation builds the same probe twice in independent, empty targets.
Both builds use the single-pass driver. The script requires different
executable digests, identical machine code in `__TEXT/__text`, and the same
addresses and sizes for the selected functions. Other bytes may differ.
For byte-identical controls use [noise.py](noise.py).

评估布局变更时可加做这组对照。在 arm64 macOS 上指定已有临时目录，使用
新的输出文件，逐条运行。每次在两个空目标目录分别构建同一计时程序，两边
都启用单次排序。脚本要求整文件摘要不同、机器指令相同、所选函数的地址和
大小一致。其他字节可能不同。逐字节相同的对照由 [noise.py](noise.py) 提供。

```sh
set -eu
: "${SCRATCH:?Set SCRATCH to an existing directory}"
for mode in whole plan plan whole
do
    python3 scripts/compile/layout.py "$mode" --fixed-path --remap-source \
        --scratch "$SCRATCH" --single-pass --relink-control >> relink.jsonl
done
```

On Rust 1.92.0 with [this compiler](https://github.com/coderneme/mica/tree/aa344a949d9436b92b959ba70311038a8ac39341),
both rounds reproduced the digest of A and the digest of B within each mode. Each row gives
the median of 16 paired B minus A differences in µs. Each group covers AA,
AB, BA and BB once, averaging the two times per file before subtraction.
First use of each file is separate. Each process compiles the same in-memory
source 48 times from scratch. Later takes the median of calls 2–48 **per
process**. Whole has no timer inside the compile. Plan times only the
embedded query in a separate build.

同一模式下，两轮都重现了 A、B 各自的整文件摘要。单位为微秒，正数表示 B
较慢。每组覆盖 AA、AB、BA、BB，先按文件取两次均值，再求 B 减 A，表中
给出 16 组差值的中位数。首用另记。每个进程从内存源码独立编译 48 次，
后续取该进程第 2 至 48 次的中位数。完整编译无内部分段计时，内嵌查询
在另一份程序中单独测量。

| Mode · 模式 | First · 首次 | Second · 第二次 | Later · 后续 | 1–5 | 6–16 | 1–16 | 1–48 |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Whole 1 · 完整一 | −6.115 | −0.052 | +0.031 | −10.083 | +2.001 | −8.511 | −9.948 |
| Whole 2 · 完整二 | +0.500 | +1.146 | +0.073 | −1.896 | +5.624 | +4.760 | +7.989 |
| Plan 1 · 计划一 | −0.865 | +0.042 | 0.000 | −0.500 | −1.979 | −1.573 | −1.063 |
| Plan 2 · 计划二 | −0.709 | −0.010 | +0.00025 | +0.177 | −1.209 | −1.937 | −1.489 |

The 48-compile difference changed sign. Its median absolute deviation
was 11.373 and 16.356 µs. A small difference on a single pair of builds
can survive repeated runs and still fail to reproduce on another pair.
Check the control, then repeat with fresh builds before attributing a
difference to a source change. The control does not identify the cause.

完整编译 48 次的差值发生反转，两轮差值的中位绝对偏差分别为 11.373 和
16.356 微秒。固定一对文件重复测量，可能一直观察到同向差异。换另一对
文件后未必能复现。先看对照，再独立构建复测，才能判断是否值得保留源码
改动。本组对照无法确定波动的原因。

### Pages outside the order file · 排序范围以外的代码页

Even the [decision query](../../examples/apps/decision/main.mica) enters
`check_partial_count`, `check_pair_identity` and `check_score_bounds`.
All three can return at their first guard. The layout report now includes
`builds.A.extra_check_entry_pages` and the corresponding value for B.
These count distinct pages containing the three entries outside the pages
already covered by the selected function bodies. A missing or ambiguous
symbol gives `null`. Run the [existing layout comparison](layout.py) or
the relink control above. The order file and timing boundaries stay the same.

现有样例也会进入这三个检查函数，可能在第一项判断后就返回。运行前述
布局对照或重链接对照即可查看新字段。它统计三个函数入口所在的页，去重并
扣除所选函数体已覆盖的页。任一符号缺失或不唯一时给出 `null`。排序表和
计时边界保持不变。静态位置无法说明某页是否已驻留或何时发生缺页。

On arm64 macOS with Rust 1.92.0, 16 KiB pages and the
[previous layout](https://github.com/coderneme/mica/tree/347015e0d316305627d955bd8cb729adc706a42d),
both the plan and whole probes covered 4 pages of selected code and
2 extra pages of check entries. Two experiments tried to reduce that gap.
The first replaced the three optional field helpers for typed lists,
typed columns and group tests with the three checks. The second appended
the checks while preserving all 52 original function positions.
Neither experiment changed the compiler source.

原排序下，计划和完整编译的计时程序均覆盖 4 页所选代码，另有 2 页包含
检查入口。试验一用三个收尾检查替换排序表中解析类型列表、带类型的列和
分组条件的三个辅助函数。试验二保留原有 52 个函数的位置，将检查追加到
末尾。两种试验均未修改编译器源码。

| Layout · 布局 | Selected pages · 所选函数体 | Extra pages · 额外入口页 | First plan · 首计划 µs | First whole · 完整首编 µs | Whole 1–48 · 完整累计 µs |
| --- | ---: | ---: | ---: | ---: | ---: |
| Replace, root 1 · 替换一 | 4 | 0 | −0.721 | −0.982 | +5.299 |
| Replace, root 2 · 替换二 | 4 | 0 | −0.625 | +0.154 | −3.128 |
| Replace, relinks · 替换后重链接 | 4 | 0 | −0.979 | −0.203 | +3.773 |
| Append, both roots · 追加 | 5 | 0 | +0.654 | +2.227 | +6.609 |

Times are median paired differences from the previous single-pass layout.
Positive means slower. Each row uses eight batches of four rotations.
Each rotation covers all 16 predecessor pairs once, then compares the
average of two files per side. The first two rows use identical copies
within each side. The third uses independent links within one root and
the fourth uses one file per root. First use is separate. In a separate
instrumented build, replacement reduced median first-plan minor faults
from 9 to 7. The 48-compile peak RSS rose by 32 KiB. Neither change gave a
consistent whole-compile improvement, so both were dropped.

各行相对原单次排序取配对差的中位数，正数较慢。每行 8 批，每批轮换
4 次，每次覆盖全部 16 种前序组合，比较两边各两份文件的均值。前两行
每边用同字节副本，第三行用同目录独立链接的程序，第四行两目录各取
一份。首用另计。额外计数的构建中，替换后首次计划轻微缺页中位数从
9 降至 7，48 次编译后进程峰值 RSS 的中位数增加 32 KiB。两种改法
都没有稳定改善完整编译，均未采用。

### Hold the target fixed · 固定目标文件，区分前序

Use `--copy-control` to measure the cost of changing files within one batch.
Run from the repository root with the same scratch directory as above.

在仓库根目录运行。沿用上文的临时目录。第三条命令用两次相同排序的独立链接做对照。

```sh
for mode in plan whole
do
    python3 scripts/compile/layout.py "$mode" --scratch "$SCRATCH" \
        --fixed-path --remap-source --single-pass --copy-control
done
python3 scripts/compile/layout.py plan --scratch "$SCRATCH" \
    --fixed-path --remap-source --single-pass --copy-control --relink-control
```

A and B each have a separate byte-identical copy, a and b. The report
keeps four first uses separate. Four rotations each start with one
predecessor and cover all 16 ordered pairs once, for 72 processes in all.
Each file appears once at every position across rotations.

A、B 各有一份字节相同的独立副本 a、b。四个文件的首用另记。随后轮换四组，
每组首个进程只设定前序，再覆盖全部 16 种相邻组合。每个位置四个文件各出现
一次。合计 72 个进程，每个进程从头编译 48 次。

In this mode `copy_contrasts_ns` replaces the two-file summaries. For
target A, AA and aa are `same`, Aa and aA are `copy`, and BA, Ba, bA and ba
are `other`. B follows the same rule. Take the mean in each cell, subtract
within each rotation, then take the median across rotations.
`first_minus_later` uses each process's own later median before averaging.

此模式用 `copy_contrasts_ns` 代替双文件汇总。按目标构建区分前序是同一文件、
同构建的另一个文件或另一构建。先在组内按条件取均值，组内相减，再取四组差值
的中位数。首次额外耗时先在每个进程内用首次减去后 47 次的中位数。

One run per command, arm64 macOS, Rust 1.92.0. Values in µs, positive
means slower. The first three data columns measure first compiles.

每条命令各一轮。单位为微秒，正值较慢。前三列数值为首编，最后一列为完整编译累计。

| Contrast · 差值 | Plan · 计划 | Whole · 完整 | Relink plan · 重链接计划 | Whole Σ48 · 完整累计 |
| --- | ---: | ---: | ---: | ---: |
| `b_minus_a_same` | −4.282 | −4.542 | −0.323 | −7.388 |
| `b_minus_a_copy` | −5.282 | −5.240 | −0.084 | −5.874 |
| `b_minus_a_other` | −5.484 | −6.558 | +0.193 | −4.902 |
| `A_copy_minus_same` | +3.417 | +6.062 | +2.271 | +2.322 |
| `A_other_minus_copy` | +0.406 | +0.948 | −0.630 | +0.754 |
| `B_copy_minus_same` | +2.240 | +4.531 | +4.343 | +5.439 |
| `B_other_minus_copy` | −0.193 | +0.177 | −0.724 | +2.525 |

A's first plan took 3.417 µs longer after its copy than after itself.
Changing the predecessor from the copy to the other build added just
0.406 µs in this batch. The relink contrast changed sign. Four rotations
cannot establish a stable speedup or explain the operating system's role.

目标为 A 时，仅把前序换成同字节副本，首次计划就多用 3.417 微秒。
再把前序换成另一构建，组内差值的中位数为 +0.406 微秒。重链接对照中
B 与 A 的差值出现变号。四组结果不足以确定稳定收益或操作系统层面的原因。

### Compare two compiler revisions · 两版编译器同路径配对

Use two trusted local Mica trees. Run the tool from the tree under test (B).
Pass the baseline root (A) with `--baseline`. Both builds use the current
probe, the same temporary source and Cargo target paths, and the same
849-byte input. Each starts from an empty directory. The tool keeps A's
binary outside the build directory, then rebuilds B and alternates the two
files in the existing 16 balanced groups. Each invocation measures 82 compiler processes
including two file first uses, which are reported separately.

在待测源码树 B 中运行。将 `base` 设为可信的本地 Mica 基线源码树 A，
`scratch` 设为已有的临时工作目录。两个版本均会编译并运行。
先用当前源码与自身对照，再比较两个版本。固定路径时，临时目录下的
`mica-compile` 必须尚不存在。每条命令单独运行。

```sh
python3 scripts/compile/noise.py plan --scratch "$scratch" --fixed-path --baseline . > control.json
python3 scripts/compile/noise.py plan --scratch "$scratch" --fixed-path --baseline "$base" > plan.json
python3 scripts/compile/noise.py whole --scratch "$scratch" --fixed-path --baseline "$base" > whole.json
```

Check `compiler_inputs.A` and `compiler_inputs.B` for unintended changes.
They list relative paths and SHA-256 digests of copied files before inserting
timers. Equal inputs still require identical binaries. Different inputs can
produce identical binaries. Use `builds` to check the artifacts. With
`--remap-source` the comparison reports `code_sha256` separately for A and B.
Source comparison excludes `--file-use`.

`median_b_minus_a_ns` 是各组内 B 减 A 的中位差，负值表示 B 用时较少。
每组同时覆盖同文件和换文件两种前序。进程内从头编译 48 次，后续单次
取第 2 至 48 次的中位数。单测 `plan` 与未分段 `whole`，不要相加。
核对两份插桩前的文件清单、程序摘要和独立的正确性回归。计时本身
不能证明两版输出相同。对调两棵树复测时，保持测量脚本相同并反转差值符号。

A discarded change combined the construction and sharing of input
requirements. Only `src/plan.rs` differed from
[c620ded](https://github.com/coderneme/mica/tree/c620dedce5b4ef9188916739731c559319484a44).
The table shows candidate minus original in µs on arm64 macOS with Rust 1.92.0.
Each row is one run. Reversing the trees reproduced both binary digests for
each mode. The control compares two identical builds of the original.

| Probe · 计时 | First · 首次 | Second · 第二次 | Later · 后续 | First 5 · 前五次 | First 16 · 前十六次 | All 48 · 累计 |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Plan control · 同版计划 | -0.416 | 0.000 | 0.000 | -0.302 | +0.281 | +0.097 |
| Plan · 计划 | -0.323 | -0.062 | +0.021 | +0.740 | +0.351 | +0.788 |
| Plan reversed · 计划反向 | -1.281 | +0.093 | +0.001 | +0.333 | -0.824 | -0.541 |
| Whole · 完整 | -0.385 | -0.156 | -0.021 | -2.646 | +0.377 | -0.486 |
| Whole reversed · 完整反向 | -0.667 | -0.177 | -0.042 | -2.177 | -1.583 | -0.903 |

In a separate four-file check with two more source roots, the first plan
was 1.188 µs faster, but 48 complete compilations took 4.203 µs longer.
The last 32 accounted for most of the loss. We kept the original compiler.

这次候选把输入约束的构造与共享放在一起。同源码对照也测到了首次差异，
不能把一次小幅领先当作稳定收益。另取两个目录，各建一对程序，在每组中
配平四个文件的 16 种前序组合。32 组中有 24 组的完整 48 次累计变慢，
其中第 17 至 48 次的配对中位差为 +4.157 微秒。两个目录分别慢了
6.802 和 1.795 微秒。保留原编译器。各列独立取中位数，不能相加。

### Repeat both revisions at a second target path · 两个构建目录交叉复核

On arm64 macOS, add `--target-control` to `--baseline` when a small win
could depend on the build directory. Use the same local trees as above.
Set `base=.` for a same-source control.

```sh
python3 scripts/compile/noise.py whole --scratch "$scratch" --fixed-path --baseline "$base" --target-control > crossed.json
```

Four clean builds share one temporary source path. A and B use the first
target path. D and C use the second in reverse build order. A/C are the
baseline, B/D the tree under test. Each revision must have identical inputs
and matching Mach-O sections across paths. `differing_bytes_outside_sections`
reports A vs C and B vs D under keys A and B. Check `builds` for full hashes.

Compare `code_sha256` for A vs B and C vs D before attributing a timing
change to different instructions. This hashes each Mach-O `__TEXT,__text`
section after timing, even without `--remap-source`. Keep the full hashes
for pairing. Other sections can differ even when the instructions match.

For example, on [522c500](https://github.com/coderneme/mica/tree/522c500287a1f0150d8e45c61512d1a5772ca4f9)
with Rust 1.92.0, adding `#[inline]` to `InputRequirements::new` changed
the file hashes but left the instructions identical in both the plan and
whole probes. Replacing that attribute with a blank line at the same path
reproduced both binaries byte for byte. The hint showed no code change.

双目录对照会在计时后输出四份指令区摘要，无需改动构建参数。
同目录比较 A 和 B、C 和 D。一次普通内联提示改变了文件摘要，指令却完全相同。
在相同位置只多留一个空行，也重建出了与提示版逐字节一致的两份计时程序。
这种情况下不能把用时差归为内联收益。配对仍以完整文件摘要为准。

Four file first uses are separate. Each of four groups starts with one
predecessor and covers all 16 ordered file pairs, including repeats
(72 processes in all). For each file, average the four observations within
a group. `crossed_ns` reports the median of each group contrast, including
`average` = ((B−A) + (D−C)) / 2 and `difference` = (D−C) − (B−A).
For `stages`, look under `by_stage` for each phase. A sign change calls for
replication. This check cannot identify the cause of a timing shift.

在上面的同路径配对命令中同时启用两个选项。每个版本在两处独立构建，
第二处颠倒构建顺序。先核对同版本的源码、段布局和内容。文件首次使用单列，
每组内每个文件各跟在四种前序之后一次。先在组内计算差、两处平均差和两处之差，
再分别取中位数。各列不能相加，也不能用表中两个中位数重算平均差。

One discarded change added an ASCII fast path for leading whitespace in
`src/plan/syntax.rs` relative to [fa7a4a9](https://github.com/coderneme/mica/tree/fa7a4a94d1536f7f309f2719bd05d5dfbcfdc495).
One run per mode, Rust 1.92.0, arm64 macOS. Times in µs, negative means faster.

| Probe · 计时 | Pair · 配对 | First · 首次 | Second · 第二次 | Later · 后续 | First 5 · 前五次 | First 16 · 前十六次 | All 48 · 累计 |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Plan · 计划 | B-A | +1.198 | -0.093 | -0.026 | +0.959 | +1.105 | +0.710 |
| Plan · 计划 | D-C | +1.719 | +0.182 | -0.010 | +3.053 | +1.703 | +0.546 |
| Plan · 计划 | average | +1.823 | +0.058 | -0.021 | +2.102 | +1.495 | +0.562 |
| Whole · 完整 | B-A | +2.521 | +1.740 | -0.011 | +1.516 | +8.786 | +5.240 |
| Whole · 完整 | D-C | +0.203 | -0.234 | 0.000 | -2.110 | -3.266 | -5.082 |
| Whole · 完整 | average | +1.539 | +0.649 | +0.005 | +0.685 | +2.942 | +0.745 |

前导空白的候选改动使后续单次查询计划略快，但两个目录的首次计划都变慢。
48 次完整编译在两处得出了相反结论。另取两批各 32 组，跨两处的完整
累计配对中位差分别为 +3.647 和 +2.195 微秒。保留原编译器。

## Checking edits in memory

Use the [Rust checker](../../docs/apps/README.md#recheck-application-sources-in-a-rust-process)
with `--no-default-features --features app-check`. The [six-entry check](../../tests/app_check.rs)
compares incremental and fresh diagnostics and impacts. Each entry has a separate
set of bindings. Of the 19 statically associated tests for `rules.mica`'s
`conflicts`, 9 belong to the first entry. The last entry loads the symbol but
its `main` does not reach it. All 19 existing tests passed before and after an
equivalent change to the comparison. The checker itself never runs them.

The following local measurements use the decision example and Rust 1.92.0 on
macOS arm64. For each revision, construct an owned file map before timing. Start
one clock around the sequence, pass each map to `Checker::check`, keep the checker
or replace it with a fresh one before every check, and drop the last checker
before stopping. Both sides consume the same sources. This includes invalidation
and destruction but excludes file I/O, source preparation and process startup.
Each row uses 24 pairs with alternating order. Report medians in µs, the median
of paired differences (reuse minus fresh), and the speed ratio interval from
bbench 0.1.0. Timings used `--ingest-jsonl --no-verify`. Blood separately compared
32 CLI results and 32 static check outcomes including ten rejected revisions.

| Sequence | Module parses skipped | Fresh | Reuse | Paired change | Faster | Ratio interval |
|---|---:|---:|---:|---:|---:|---|
| new | 0 | 77.50 | 75.21 | -0.44 | 13/24 | 0.955–1.104 |
| edits | 15 | 362.50 | 262.08 | -100.69 | 24/24 | 1.346–1.400 |
| mixed | 9 | 355.38 | 299.21 | -47.00 | 24/24 | 1.137–1.199 |
| held | 11 | 343.79 | 279.02 | -68.71 | 24/24 | 1.238–1.268 |
| wholesale | 0 | 356.85 | 333.69 | +1.50 | 11/24 | 0.966–1.074 |

For reproduction, D is the current `examples/apps/decision` pair of main and
tests. O uses `tests/apps/before/decision`. Each variant starts from D.
L tightens `hits == 0` to `hits==0`. T gives each `return main` in tests three
spaces between words. P adds a newline before `fn main`. S drops the test file.
The new row checks D once. Edits use D T D L D P D L D T D L D P D T.
Mixed uses D D L D T P O D L T D S D O O D. Wholesale alternates D O eight
times. Held uses a separate ordering of formatting edits and both snapshots.
Independent builds also favored local and mixed edits. Neither the first check
nor wholesale replacement had a reliable advantage. The two medians can differ
in direction from the paired change.

Across edits, allocation requests fell from 4,848 to 2,658. In a separate
allocator trace the incremental heap peak above the preloaded inputs rose
from 30,001 to 30,146 bytes. The last project retained 29,510 bytes including
its sources until drop. For the default CLI the unsegmented `whole` probe
on the single main file showed +4.27 µs for the first compile (median absolute
deviation 5.44 µs) and +8.43 µs over 48 (21.59 µs). This does not establish
a default speedup. The first embedded plan still cost about 19–22 µs extra
depending on the preceding file.

### Five tools after the change

Using [the same harness](compare.py), tools, inputs and measurement definitions
as above, we ran two passes on [fa8b468](https://github.com/coderneme/mica/tree/fa8b468a9e40d7752fd2fe4021deaaba470f5ad7)
and two on the updated sources. Each set includes 364 commands, with version
observations kept separate, 64 verified products and two Mica output checks.
Cells below show the updated command median [min, max] and the largest process
peak for each column. The separate baseline Mica check and repeat medians were
3.63 and 3.74 ms. New processes do not use the Rust session. Independent
batches and different compiler endpoints do not support a speed ranking.

| Tool | Check (ms) | Repeat (ms) | Product (ms) | Peak RSS (MiB) |
|---|---:|---:|---:|---|
| Mica | 4.50 [3.10, 6.07] | 4.06 [3.14, 8.65] | — | 2.67 / 2.67 / — |
| TinyJIT | 3.85 [3.15, 6.02] | 4.09 [3.09, 6.87] | 3.73 [3.46, 5.03] | 1.58 / 1.58 / 1.59 |
| Grace | 9.64 [7.68, 13.31] | 8.68 [6.57, 12.66] | 14.69 [13.61, 17.38] | 16.34 / 14.88 / 39.00 |
| Ichor | 3.77 [2.80, 5.14] | 3.80 [2.83, 5.80] | 11.73 [10.83, 14.15] | 4.17 / 4.19 / 18.34 |
| Blood | 182.68 [166.28, 2003.97] | 8.27 [6.96, 10.09] | 605.27 [591.21, 747.62] | 127.97 / 12.25 / 214.62 |

### 进程内增量检查

[可选 Rust 入口](../../docs/apps/README.zh-CN.md#在-rust-进程内连续检查源码)以宿主明确给出的文件为限。
[六入口检查](../../tests/app_check.rs)逐项对照完整重编。共享函数关联测试数依次是 9、1、2、3、4、0。
末项加载了定义，但从主函数不可达。静态关联和测试执行分别核对，等价改写前后各通过 19 项既有测试。

上表每组 24 对。计入整串检查、失效处理和最终释放，输入已在内存中。局部、混合和留出顺序都减少了重复解析。
局部修改时累计申请次数减少，堆增量峰值多 145 字节。首检和整批替换没有确定收益。
五语言表是新进程命令的时间与峰值内存，复查与进程内增量检查分开。
默认 CLI 的完整首编有变慢的观测，差值小于该批的绝对中位差，原因未定。

### Rechecking changed bodies

This comparison starts from the [module checker at a66a2de](https://github.com/coderneme/mica/tree/a66a2de152ab0d1bbfed99c4f971fffa7a55d495).
Both sides reuse modules. Use the same timing boundary as above, with one
checker per entry. For each of 16 revisions submit all six file maps in
[fixture order](../../tests/app_check.rs), 96 calls including the initial checks.
Alternate the original with the fixture's equivalent `conflicts` comparison
(shared), or with its single test rename in the first entry (local). Other
rows use the decision sequences above. We rebuilt both versions in reverse
order and repeated the comparison. Each column of changes uses 24 alternating
pairs. Negative values mean less time for the new checker.

| Sequence | First paired change (µs) | Rebuild medians (µs), old → new | Rebuild paired change (µs) | Faster pairs, first / rebuild |
|---|---:|---:|---:|---:|
| Shared | -1,144.6 | 2,677.5 → 1,554.0 | -1,096.9 | 24 / 24 |
| Local | -140.6 | 1,314.6 → 1,171.6 | -140.7 | 22 / 19 |
| Edits | -9.7 | 293.3 → 277.7 | -16.7 | 17 / 18 |
| Mixed | -10.0 | 319.3 → 323.1 | +1.9 | 15 / 10 |
| Held | -10.8 | 298.5 → 285.2 | -7.1 | 16 / 17 |
| Wholesale | +1.8 | 363.5 → 366.8 | +6.8 | 10 / 8 |
| New | +0.4 | 81.1 → 80.4 | +0.7 | 11 / 11 |

bbench's shared speed ratio intervals were 1.674–1.729 and 1.690–1.732.
It flagged both local runs as noisy and found no clear change for mixed,
wholesale or new. Blood compared 48 six-entry and 32 decision checks to fresh
checks, including 16 expected errors. We compared diagnostics and static
impact reports separately from timing, ignoring successful parse reuse counts.

A separate trace counted 65 initial function and test bodies. A shared edit
rechecked six instead of 65, a local rename one instead of 15. Allocation
requests for the shared sequence fell from 29,474 to 25,094. Peak additional
heap above inputs stayed at 584,322 bytes and the six projects retained
606,728 bytes before drop. The local heap peak rose by 30 bytes, edits by
1,127. Across the rebuild pairs the highest process RSS went from 4,720 to
4,672 KiB for shared and from 2,608 to 2,672 KiB for edits.

The default single-file `whole` probe showed +1.21 µs on the first compile
and +4.05 µs over 48 (median absolute deviations 2.13 and 5.67 µs).
The first query still took roughly 20–21 µs longer than later queries.
These observations do not establish a speedup for the default compiler.

Build costs are separate. In one clean release CLI pair (`cargo build
--offline --locked --release -p mica-runtime --bin mica`), elapsed time went
from 19.65 to 20.11 s, CPU from 61.25 to 61.63 s and maximum single-process
RSS from 517.11 to 520.33 MiB. Both files were 3,834,240 bytes. For a debug
library build with `--no-default-features --features app-check` and
`CARGO_INCREMENTAL=1`, a clean build took 7.76 → 7.93 s. In separate copies,
changing `Scope::new`'s local map initializer from `BTreeMap::new()` to
`BTreeMap::default()` and back took 225 → 217 and 212 → 214 ms respectively.
Peak RSS for those rebuilds was 150–152 MiB. These single observations say little
about trends. RSS excludes the simultaneous sum across build processes.

### 仅重查受影响的函数体

两版均启用 Rust 进程内复用。每轮 16 版，按[六入口用例](../../tests/app_check.rs)顺序逐一提交，
计入初次检查和最终释放。共享修改把每次重查的函数体和测试体从 65 个减至 6 个，单入口测试改名从 15 个减至 1 个。
共享修改两轮各 24 对均更快，额外堆峰值不变。单入口改名仍有明显波动。
混合修改两轮方向相反，整批替换略慢，局部修改序列的堆峰值有所增加。默认首编未证实提速。

### Sharing syntax between entries

We compared [24bee5d](https://github.com/coderneme/mica/tree/24bee5da09031bb31918710308286f048c5a9238)
with [explicit syntax sharing](../../docs/apps/README.md#recheck-application-sources-in-a-rust-process).
Use the in-memory timing boundary above, one checker per entry. Follow the
[six-entry test](../../tests/app_check.rs) in order. The first checker supplies
`rules.mica` to the other five and `state.mica` to entries two and three.
The fourth supplies `calendar.mica` to the last two. Use a fixed array of
up to two bindings per call. The baseline uses `check` with the same complete
source maps. Time the whole sequence including the first checks and final
drop. Build with Rust 1.92.0 in release mode on macOS arm64. Run 24 pairs,
alternating which version goes first. Build both again in reverse order
and repeat. Times are per sequence in µs. Changes are paired medians.

| Six-entry sequence | Parses, old → new | First change | Rebuilt medians, old → new | Rebuilt change |
|---|---:|---:|---:|---:|
| Original once | 23 → 14 | -140.9 | 643.0 → 516.3 | -124.7 |
| Original 16 times | 23 → 14 | -146.0 | 692.5 → 559.2 | -126.5 |
| Shared edits | 113 → 29 | -705.7 | 1,525.5 → 884.2 | -639.2 |
| Local renames | 38 → 29 | -159.3 | 1,084.6 → 960.6 | -129.5 |
| Combined | 79 → 30 | -445.3 | 1,375.4 → 983.9 | -386.8 |

Shared and local use the alternating sequences above. Combined repeats
(shared edit, original, local rename, shared edit) four times. Counts are
submitted modules minus reported skips, cross-checked by source and binding.
All five sequences improved in every pair. The unchanged and local rows
include savings from the initial checks. For shared edits bbench's ratio
intervals were 1.744–1.772 and 1.701–1.745. Separate allocator traces showed
25,094 → 9,560 requests, 584,322 → 394,256 bytes of peak heap above preloaded
inputs and 606,728 → 403,359 bytes retained by six checkers before drop.
Maximum process RSS in the rebuilt pairs was 4,672 → 4,512 KiB.

<details>
<summary>Shared edits, individual paired times in nanoseconds (old first in odd rounds)</summary>

```csv
round,old,new,rebuilt_old,rebuilt_new
1,1579833,905666,1520125,872334
2,1646209,904375,1530833,877458
3,1614208,1046792,1524583,896417
4,1623167,967000,1526917,872000
5,1635333,936250,1507792,906708
6,1649458,933084,1525084,884166
7,1632875,936334,1525458,896583
8,1656500,943917,1533791,882667
9,1613458,973042,1527958,896792
10,1671334,911583,1538000,872833
11,1629541,931000,1544208,874417
12,1614042,875958,1523292,908167
13,1662958,938459,1520250,900458
14,1653375,927500,1516125,865417
15,1676209,962375,1519458,904583
16,1646500,928250,1528250,892666
17,1679959,976750,1533958,898333
18,1624917,890291,1542875,861417
19,1649291,941083,1525458,876375
20,1610125,923750,1521750,884250
21,1629292,946250,1522834,895042
22,1673125,930833,1534625,875416
23,1592792,905208,1522125,894667
24,1602125,914250,1533125,877875
```

</details>

For the single-entry decision sequences we found no consistent speedup.
On edits, the paired change was -1.3 then +5.4 µs, retained heap increased
80 bytes and rebuilt peak RSS rose from 2,624 to 2,720 KiB. A prototype
kept entire obsolete bodies until the end of an edit. Releasing them before
reparsing cut the added peak heap from 10,660 to 80 bytes on this sequence.

Using the same Rust build controls as above, clean release CLI elapsed time
was 19.03 → 18.99 s, CPU 58.88 → 58.79 s, maximum single-process RSS
514.83 → 518.11 MiB and both binaries were 3,834,240 bytes. Clean debug
library builds took 7.61 → 7.43 s, incremental rebuilds 185.5 → 211.9 ms
and 185.4 → 190.0 ms on restoration. These single build pairs are descriptive.
The separate single-file `whole` probe showed -3.78 µs on the first compile
and -4.37 µs over 48 (median absolute deviations 2.65 and 11.90 µs).
The default CLI has no cross-entry sharing. This one comparison cannot
attribute a default speedup to the change.

Blood separately compared 48 six-entry and 32 decision checks against full
recompilation, plus 32 CLI output and diagnostic comparisons. The existing
19 tests passed for both the original and equivalent edit. A query template
prepared against a different parameter record can hide a type mismatch.
Modules containing `matched()` always prepare their own queries per entry.

### 跨入口共享解析

按[六入口回归](../../tests/app_check.rs)的顺序显式指定共享文件。每个入口独立核对类型、导入和静态影响。
首次共 23 个文件绑定，实际解析 14 次。连续 16 版共享修改从 113 次解析降至 29 次，独立重建后整轮中位用时从
1.53 降至 0.88 毫秒，六个检查器合计少留存 203,369 字节。计入首轮和最终释放。单入口无稳定提速，
编辑时额外留存 80 字节。Rust 增量重编在这次对照中较慢。上述收益限于宿主明确复用的跨入口检查。

### Declaration source ranges

The [entry-sharing checker](https://github.com/coderneme/mica/tree/a5f853ca2f56ddd2649877f8b4e909514db5d754)
made a separate allocation for each reference-counted declaration. A trace of
the 16 decision edits found 85 such allocations, offset by two removed when
scheduling the test module. It also found 85 copies of signatures and 85
copies of bodies including their signatures. The checker already owns the
source. Keeping byte ranges into that revision removes both copies. An edit
compares the old and new ranges against **their own** files. Shared syntax
still requires identical input bytes.

We used the same sequences and two builds per revision as above. Both sides
share modules. Times in µs cover the entire in-memory sequence including
release. Negative paired changes favor ranges. Counts come from separate
allocator runs. Both builds agreed on all counts and heap measurements.

| Sequence | Requests, old → new | First paired change | Rebuilt medians, old → new | Rebuilt change |
|---|---:|---:|---:|---:|
| Decision once | 311 → 291 | -1.7 | 81.7 → 80.3 | -2.4 |
| Edits | 2,671 → 2,501 | -13.7 | 279.2 → 268.5 | -14.2 |
| Mixed | 3,254 → 3,042 | -6.2 | 322.5 → 301.6 | -22.3 |
| Held | 2,845 → 2,655 | -13.0 | 287.8 → 271.2 | -14.9 |
| Wholesale | 4,239 → 3,951 | -16.7 | 372.3 → 347.9 | -21.4 |
| Six entries once | 5,165 → 5,035 | -9.7 | 555.6 → 549.4 | -4.2 |
| Six entries unchanged | 5,345 → 5,215 | -4.3 | 596.7 → 592.2 | -8.8 |
| Shared edits | 9,560 → 8,710 | -22.7 | 935.6 → 871.6 | -57.1 |
| Local renames | 12,575 → 12,145 | -20.4 | 1,016.6 → 991.6 | -15.7 |
| Combined | 11,437 → 10,763 | -30.5 | 1,038.6 → 985.9 | -49.6 |

Only decision edits cleared bbench's speed threshold and noise checks in
both builds (ratio intervals 1.033–1.075 and 1.022–1.081). On that sequence
heap peak above inputs fell from 31,353 to 30,651 bytes and retention from
29,702 to 27,653. On shared edits the corresponding figures were
394,256 → 367,154 and 403,359 → 375,888. Peak process RSS across the rebuilt
pairs was 2,736 → 2,640 KiB and 4,592 → 4,320 KiB respectively. An initial
12-pair trial had wholesale replacement 3.2 µs slower.

<details>
<summary>Decision edits, individual new minus old times in ns, one row per build, old first in odd rounds</summary>

```text
-22875 -13500 -7084 -25875 -5208 -12166 -28584 -11959 -8666 -19792 -11541 -16624 7417 -13834 -15458 -15583 23042 -30542 -500 -31251 -2709 -19916 61875 -26333
-34750 -5000 -49917 -36042 -5667 -28208 27167 -4208 -5583 -40875 -19375 23541 -27250 -10833 -17125 -21166 13208 -4374 6833 -13042 -7875 -34292 -19083 -15292
```

</details>

The single-file probe includes registering the entry source during parsing
when the compiler keeps ranges. Only the input string is recovered for the
next independent compile. One comparison showed +1.43 µs
on first compilation and -5.81 µs over 48 (median absolute deviations
2.49 and 16.33 µs). The first plan still took 23.2 or 24.2 µs longer
than later plans depending on the previous executable.

With the same Rust build commands, a clean CLI pair took 21.02 → 21.83 s
(65.52 → 68.89 s CPU, maximum single-process RSS 515.48 → 515.39 MiB).
The release binary grew 32 bytes to 3,834,272. A clean debug library pair
took 8.78 → 8.71 s. An incremental edit took 206.7 → 207.1 ms and restoring
it took 206.3 → 213.4 ms. These are single observations.

Blood compared 80 static outcomes and 32 CLI results. Separately, 20 expanded
context and impact comparisons covered UTF-8 comments, changed offsets,
a type error and restoration. Tests with six entries retained the same 19
static associations. All 19 tests passed on both equivalent sources.

### 声明直接引用本版源码

检查器用字节范围定位签名与正文，编辑时分别从新旧源码取值。十组编译序列的申请次数、
额外堆峰值与留存均下降。两轮都得到 bbench 明确提速结论的只有单入口连续编辑。
六入口共享修改仍只解析 29 次，额外堆峰值减少 27,102 字节。展开的源码和错误位置逐项对照旧版。

### Reusing declarations inside an edited file

Against [40152c6](https://github.com/coderneme/mica/tree/40152c6437cf34e64387736e48da7260fe77e63a),
use the same six-entry bindings and decision sequences above. Both versions
share modules. The Rust checker still lexes an edited file. It can skip
rebuilding a declaration when its source bytes, offsets and coordinates
match in that file. It prepares bodies with `matched()` again. Offsets alone
miss edits that exchange spaces and newlines.

Each build used 24 alternating pairs. We timed all 16 revisions including
the first checks and final drop (96 calls with six entries). Declaration
counts come from a separate trace at syntax node construction. Paired
changes are medians in µs, new minus old. Intervals are bbench speed ratios
for the independent rebuild, with timing and correctness checked separately.

| Edits | Declarations built | First change | Rebuilt medians, old → new | Rebuilt change | Ratio interval |
|---|---:|---:|---:|---:|---:|
| Local renames | 215 → 80 | -162.33 | 929.02 → 753.77 | -176.12 | 1.217–1.241 |
| Shared | 125 → 80 | -43.06 | 864.10 → 820.75 | -41.69 | 1.037–1.071 |
| Combined | 177 → 81 | -123.12 | 929.90 → 811.31 | -119.33 | 1.137–1.157 |
| Decision edits | 85 → 51 | -2.42 | 236.25 → 233.12 | -4.02 | 0.999–1.031 |
| Decision mixed | 106 → 97 | +1.87 | 268.29 → 272.88 | +4.81 | 0.960–1.004 |

Only the first three rows cleared bbench's threshold in both builds.
Unchanged inputs, first checks, held edits and wholesale replacement
were inconclusive. Local renames used 7,075 allocation requests instead
of 12,145. Peak heap above inputs stayed at 367,154 bytes. Retention rose
by 50 bytes and maximum process RSS in the rebuild went from 4,336 to
4,368 KiB. On held edits the extra heap peak rose 280 bytes.

In a separate unsegmented default compilation probe, the paired change
was -0.83 µs on the first call and +0.18 µs over 48 calls (median absolute
deviations 0.75 and 1.99 µs). No sustained speedup was established.
A separate instrumented probe put first query preparation 0.55 µs slower.
The new build's first plan still took 14.73–16.42 µs longer than later
plans depending on the preceding executable.
One clean CLI build pair took 19.07 → 18.39 s, maximum single-process
RSS 520.69 → 516.31 MiB, binary size unchanged at 3,834,272 bytes.
An incremental debug library rebuild took 226.47 → 220.62 ms and restoring
the source took 191.28 → 193.42 ms. These are single pairs.

Blood compared 80 static outcomes including 16 expected diagnostics and
32 CLI results. We also checked fresh and incremental impacts at every step
of the seven edit sequences. A [regression test](../../src/app/compiler.rs)
checks node identity, changed line and column positions, and decoded strings
after a reused declaration.

### 复用改动文件中位置不变的声明

六入口连续修改 16 版，局部改名、共享函数等价改写和两者交替在两次构建中都更快。
局部改名时，实际构造的声明从 215 个降到 80 个，整批堆峰不变，留存多 50 字节。
单入口混合修改两次分别慢 1.87 和 4.81 微秒，计时区间没有给出确定结论。
默认首编、整批替换和无修改复查也没有确定收益。

### Tokenizing only the changed parts

Compared with [8d115cf](https://github.com/coderneme/mica/tree/8d115cf424b67ea7fd51bfa3d3064efa675d2ff8),
the in-memory checker now skips the lexer as well as the parser for intact
declarations occupying whole lines. It still checks offsets and line numbers.
A part that fails to parse triggers the normal full check, preserving the
first diagnostic even when a later line has a lexical error. Run the
[regressions](../../src/app/compiler.rs) and [six-entry comparison](../../tests/app_check.rs)
with the optional checker enabled.

```sh
cargo test --locked --offline -p mica-runtime --no-default-features --features app-check \
  --lib --test app_check -- app_check::tests shared_symbol_across_explicit_entries shared_modules_keep_entry_local_diagnostics
```

Use the same 16 revisions and sharing order as above. Both sides reuse syntax.
Separately count lexer tokens excluding end markers, and decoded literals
before any parser reuse. The reductions matched the old parser's skipped
tokens and strings by revision and file. Both builds used 24 alternating
pairs. Changes are paired medians in µs over all 96 checks including drop.

| Edit | Tokens | Strings | First change | Rebuilt medians, old → new | Rebuilt change | Rebuilt ratio interval |
|---|---:|---:|---:|---:|---:|---:|
| Local renames | 16,073 → 6,818 | 1,270 → 355 | -140.56 | 756.02 → 641.35 | -119.02 | 1.174–1.193 |
| Shared | 9,458 → 6,908 | 400 → 295 | -53.65 | 789.54 → 754.29 | -33.44 | 1.040–1.051 |
| Combined | 13,204 → 6,908 | 871 → 327 | -115.65 | 806.04 → 708.38 | -96.88 | 1.123–1.151 |

Local renames requested 2,010,067 → 1,081,012 bytes cumulatively. Peak live
heap above inputs changed only from 367,154 to 366,832 bytes. Retained heap
was unchanged. Maximum process RSS was 4,384 → 4,352 KiB in the first build
and 4,368 → 4,384 KiB in the second.

bbench found all three sequences faster in both builds. Other results were
inconclusive. The two-file decision check regressed by 3.08 and 3.71 µs
and wholesale replacement by 3.79 and 4.42 µs. The latter requested 1,920
extra bytes cumulatively. Single-entry edits improved by 2.60 and 6.17 µs.

The separate single-file default probe showed -1.67 µs on first compilation
and -8.81 µs across 48 (median absolute deviations 2.75 and 7.83 µs).
Instrumented separately, the first plan still took 16.98–18.31 µs longer
than later independent plans, depending on the preceding executable.
Blood compared 80 static outcomes and 32 CLI results outside timed runs.
One clean CLI build took 19.11 → 18.85 s with maximum single-process RSS
519.66 → 519.69 MiB. A debug library rebuild took 196.24 → 193.06 ms,
then 194.81 → 200.09 ms to undo the edit. These single observations do not
establish a build speedup.

### 跳过整行未改声明的词法分析

六入口连续编辑三组均在两次构建中提速。按版本和文件逐个核对，少生成的词元与
少解码的字符串恰好对应上版解析器跳过的部分。局部改名的累计申请字节减少约 46%，
堆峰只降了 322 字节。单入口首次检查及整批替换两次都偏慢，尚无确定结论。

### Keeping the last unbound query in one checker

Compared with [05644e8](https://github.com/coderneme/mica/tree/05644e8e892a41f1f36432a58279769cc24756b3),
a [Rust checker](../../src/app/compiler.rs) can now reuse a template across
edits with identical decoded query text. It always validates a new call's
parameter fields. Use the decision sequences and in-memory timing boundary
above. For a control with no hits, alternate D with a copy that adds spaces
after both commas in `require_range`, eight times. Both sides use one checker
throughout each sequence and include its final release.

Count template compilation and field checks separately from timing. Bind each
checked template with `minimum=1` and `minimum=8192` and use `require_same_plan`
against a fresh compile. The five rows and the initial check gave 130 matching
comparisons. Each build used 24 alternating pairs. Times are in µs per 16
revisions. Changes are medians of paired differences, new minus old.

| Decision sequence | Templates, old → new | Field checks | First change | Rebuilt medians, old → new | Rebuilt change | Rebuilt ratio interval |
|---|---:|---:|---:|---:|---:|---:|
| Edits | 11 → 1 | 11 | -20.44 | 246.19 → 224.31 | -22.12 | 1.080–1.112 |
| Mixed | 12 → 1 | 12 | -31.29 | 279.04 → 259.38 | -19.44 | 1.062–1.085 |
| Held | 9 → 1 | 9 | -22.77 | 245.42 → 230.85 | -14.29 | 1.035–1.086 |
| Wholesale | 16 → 1 | 16 | -31.21 | 326.48 → 296.44 | -28.69 | 1.086–1.109 |
| Different spelling | 16 → 16 | 16 | -2.73 | 213.35 → 209.62 | -3.65 | 1.006–1.038 |

Only the four repeated-query sequences cleared bbench's threshold in both
builds. The first decision check was noisy. Shared edits and local renames
across six entries without queries were slower by 5.71 and 3.85 µs on the
rebuild, both inconclusive. Blood compared 80 static outcomes and 32 CLI
results separately from timing.

Decision edits used 2,105 allocation requests instead of 2,264. Peak heap
above inputs rose 152 bytes and retention rose 160 bytes. Peak process RSS
in the rebuilt pairs went from 2,672 to 2,640 KiB. Changing the spelling
every time added 16 requests and 1,034 bytes to peak heap. Six checkers
without queries retained 48 more bytes in total.

The single-file default probe always creates a fresh project. It showed
+2.99 µs on first compilation and +2.63 µs over 48. Repeating with
`--target-control` gave +1.08 and -0.09 µs on first compilation, -0.56
and +2.12 µs over 48. We did not establish a consistent change. The separate
instrumented probe still showed 13.35–15.13 µs of first-plan overhead.

One clean CLI build took 19.26 → 19.30 s, maximum single-process RSS
519.72 → 521.08 MiB, binary size 3,834,272 → 3,850,832 bytes.
A debug library rebuild took 266.92 → 233.15 ms and reverting the edit
took 208.68 → 208.62 ms. Build measurements are single pairs.

### 同一检查器复用最近的未绑定查询

查询文本不变时，四组连续编辑在两次独立构建中都更快。16 版局部编辑仍核对
11 次参数字段，只生成一次计划。两种参数值共核对 130 份计划，全部与独立重编一致。
每次都改查询文本的对照仍编译 16 次。局部编辑多留存 160 字节，六个没有查询的
入口合计多留存 48 字节。默认首编未见稳定收益，CLI 体积增加 16,560 字节。

### Reusing declarations after a change in line width

Against [0774c5a](https://github.com/coderneme/mica/tree/0774c5af0b0511ccafcf7215bd04843cdac64b8d),
the Rust checker can keep a declaration at the same line and column even
when earlier lines change width. In five of the 16 additional hits during
local edits, the byte shift differed from the change in total file size.
The checker finds the actual line, verifies the complete declaration and
reparses a moved node if another entry still holds it.

Repeat the in-memory comparisons above with both sides retaining their
checkers. Counts include the initial parse. Each build used 24 alternating
pairs per sequence. Times are in µs for all 16 revisions, including teardown.
The two delta columns are medians of paired differences, new minus old.

| Sequence | Declarations parsed | First build Δ | Rebuild medians | Rebuild Δ |
|---|---:|---:|---:|---:|
| Decision edits | 51 → 35 | -21.25 | 238.96 → 209.29 | -31.38 |
| Held | 69 → 56 | -10.10 | 255.67 → 236.12 | -21.29 |
| Mixed | 97 → 90 | -0.27 | 277.44 → 264.75 | -14.23 |
| Wholesale | 144 → 144 | +3.15 | 318.35 → 321.02 | +5.25 |
| Different spelling | 25 → 25 | +4.98 | 234.69 → 242.96 | +9.27 |
| Six entries, shared edit | 80 → 80 | +7.23 | 798.75 → 822.81 | +26.75 |

Only decision edits on the rebuild cleared bbench's threshold (ratio interval
1.117–1.166). The first build was noisy. For these edits, allocation requests
fell from 2,105 to 1,471 and peak live heap above inputs from 30,642 to
28,226 bytes. Peak process RSS was 2,592 → 2,656 KiB and 2,656 → 2,640 KiB.
Changing the query each time added 30 requests. Six checkers retained 520
fewer bytes altogether. After the initial revision, 15 shared edits parsed
`conflicts` 15 times but checked its body 90 times, once per entry per edit.
Changing only one entry’s test name did not recheck that function.
Blood compared 80 static outcomes and 32 CLI results.
All 130 bound plan comparisons matched independent compilation.

The separate default probe showed +1.05 µs on first compilation and -4.61 µs
over 48 (median absolute deviations 2.54 and 7.99 µs). The separate plan
probe still showed 18.98–22.67 µs of first-plan overhead in the new build,
depending on which executable ran just before it.
One clean CLI build took 19.92 → 20.12 s with maximum single-process RSS
518.59 → 515.72 MiB and unchanged size of 3,850,832 bytes. One debug
library rebuild took 249.97 → 248.27 ms and reverting the change took
232.00 → 240.18 ms. These single pairs do not establish a build speedup.

### 复用行列未变、字节位置移动的声明

16 版局部编辑少解析 16 个声明，其中 5 个的偏移变化与文件总长度变化不同。
分配请求减少约 30%，堆峰下降 2,416 字节。两次构建的整轮配对中位都缩短，
仅第二次通过 bbench 的提速判定。每次改查询、整批替换和六入口共享修改
均偏慢。六入口合计少留存 520 字节，关联名单和 19 项测试结果保持一致。
共享函数后续 15 次修改只解析 15 次，仍按入口检查函数体 90 次。
默认首编的差异仍在波动范围内。

### Sharing a check when a module has no imports

Compared with [5db6e00](https://github.com/coderneme/mica/tree/5db6e0055df212dc98b905766db67824afd46b11),
the [in-memory checker](../../src/app/compiler.rs) reuses successful checks
of identical, explicitly shared modules without imports. Repeat the six-entry
sequences above with syntax sharing on both sides. Count body checks in
`check_definitions` separately from timings, recording the entry, file and
declaration at each revision. Compare against independent full checks.

The first six checks visited 65 → 50 bodies. Across the next 15 shared
edits, `conflicts` was parsed 15 times in both builds and its body checked
90 → 15 times. The interleaved sequence checked it 48 → 8 times. A local test
rename never rechecked it. The ordered visits outside shared `rules.mica`
were unchanged. The [regression](../../tests/app_check.rs) also changes a
function name in a valid donor and leaves an old caller in the receiver.
The receiver must still report the same error as an independent full check.

Each row covers all 16 revisions and final release, in µs. Each build used
24 alternating pairs. Changes are paired medians, new minus old.

| Six entries | First build Δ | Rebuild medians | Rebuild Δ | Rebuild ratio interval |
|---|---:|---:|---:|---:|
| Shared edit | -50.85 | 801.83 → 761.04 | -40.29 | 1.042–1.065 |
| Interleaved | -30.27 | 735.81 → 706.65 | -30.38 | 1.030–1.056 |
| Local rename | -15.96 | 642.19 → 628.48 | -14.58 | 1.005–1.035 |
| Unchanged | -12.98 | 544.21 → 540.52 | -8.67 | 1.005–1.028 |

Only shared and interleaved edits cleared bbench's threshold in both builds.
The shared edit used 6,895 → 6,815 allocation requests, unchanged retention
and 112 more bytes of peak live heap. Peak process RSS was 4,336 → 4,288
and 4,336 → 4,304 KiB. Single-entry decision edits used 32 more bytes of
peak heap. Changing query spelling every time was slower by 4.50 and 1.71 µs,
both inconclusive. Blood separately compared 80 static and 32 CLI outcomes.

The default CLI excludes the optional checker. The fixed-path default
probe produced byte-identical binaries and a paired median difference
of +0.30 µs on first compilation (MAD 1.32 µs). One clean CLI build took
18.90 → 18.48 s, peak single-process RSS 515.47 → 515.78 MiB, binary size
unchanged at 3,850,832 bytes. The separate release library with `app-check`
took 8.37 → 8.29 s from clean directories in the second build. Its peak
rose from 513.98 to 515.77 MiB. One debug rebuild took 271.13 → 237.62 ms
and reverting that edit took 240.67 → 228.05 ms. These single pairs cannot
establish build performance.

### 复用无导入共享模块的检查

同一份共享代码在六入口间复用检查，后续 15 次修改中，`conflicts` 的函数体
从检查 90 次降至 15 次。共享和交错修改在两次独立构建中均提速，六入口留存
不变，堆峰多 112 字节。依赖其他模块的代码仍在各入口检查，调用方的旧签名
错误仍与全量重编一致。默认 CLI 未启用此功能。

### Reusing checks across imports

Compared with [c8338ec](https://github.com/coderneme/mica/tree/c8338ec555e91aeec56c0c59052f054d72074cd0),
the Rust checker verifies the complete source of each reachable dependency
before reusing a shared module's type check. The [field type regression](../../src/app/compiler.rs)
keeps a direct import unchanged and changes a field in an indirect import.
Both a new receiver and a revision must report the same error as a full check.

Use the six-entry order and explicit bindings above. For the importing-module
row, alternate the original sources with copies of `state.mica` and
`calendar.mica` containing one more space after `==` on the line with
`!ascii(`. Start with the originals and repeat the pair eight times. This
isolates recompilation after a body edit without changing the rule. The
16 revisions include the first load, 96 checks and final teardown. Each
build used 24 alternating pairs. Times in µs exclude file I/O and process
startup. Changes are medians of paired differences, new minus old.

| Six entries | First build Δ | Rebuild medians | Rebuild Δ | Rebuild ratio interval |
|---|---:|---:|---:|---:|
| Importing modules | -181.21 | 1,366.06 → 1,168.56 | -199.19 | 1.166–1.177 |
| Shared function | -19.75 | 725.58 → 699.10 | -26.17 | 1.027–1.049 |
| Unchanged after first load | -15.04 | 556.77 → 532.15 | -22.15 | 1.033–1.055 |

These three sequences cleared bbench's threshold in both builds. In the
first row, body checks fell from 50 to 42 on first load and from 90 to 30
across later edits. Parsing counts were unchanged. The checker also borrows
names during traversal and keeps unchanged import tables. Allocation requests
fell from 15,185 to 14,344. Peak heap above inputs fell by 90 bytes with
unchanged retention. Peak process RSS moved in opposite directions, 4,480 →
4,512 and 4,496 → 4,416 KiB. Blood separately compared 176 static results
and 32 CLI outcomes. All 19 associated tests passed on the original and both edited snapshots. Single-entry results were inconclusive.

The fixed-path default CLI probe built identical binaries. One clean build
of the optional release library took 8.55 → 8.53 s with peak single-process
RSS 515.39 → 514.83 MiB. A debug rebuild took 200.25 → 204.87 ms and
reverting the change took 205.13 → 202.48 ms. These are single pairs.

### 跨导入复用检查

六入口首次检查少查 8 个函数体。交替修改两个带导入模块的空格，后续 15 次修改
的函数体检查从 90 次降到 30 次。两套构建各 24 对，整轮都更快。依赖按逻辑名
逐一核对完整源码，间接字段变更仍报原错误。留存不变，进程峰值一升一降。
默认 CLI 没有启用该检查器，单入口没有稳定提速证据。

### Parsing one token at a time

The default compiler and the opt-in Rust checker now read the next token
as needed. They no longer keep token and decoded-string vectors alongside
the syntax tree. If parsing stops early, scanning continues to the first
lexical error or the end of the part. This preserves diagnostic priority.
The expression limit still counts consumed tokens. The [compiler tests](../../src/app/compiler.rs)
cover the 256-token boundary and character columns after non-ASCII text.

Compare [9099a93](https://github.com/coderneme/mica/tree/9099a937772798f95b8fc72cd558cdd940c7b7fe)
with this tree using the six entries, edit sequences and 24 alternating
pairs per build above. First load checks all six entries once. Longer rows
include that load, 15 edits and teardown. Times in µs exclude process startup
and input. Deltas are medians of paired differences.

| Six entries | First build Δ | Rebuild medians | Rebuild Δ | Rebuild ratio interval |
|---|---:|---:|---:|---:|
| First load | -47.63 | 518.69 → 484.00 | -35.46 | 1.048–1.109 |
| Shared function | -41.31 | 740.15 → 694.40 | -49.31 | 1.047–1.112 |
| Importing modules | -72.25 | 1,238.75 → 1,159.46 | -84.50 | 1.063–1.079 |

All three cleared bbench’s threshold in both builds. Blood compared 176
static outcomes and 32 CLI results separately. All 19 associated tests
passed on each of three snapshots. The same declarations and bodies were
processed. On the importing-module sequence, cumulative heap requests fell
from 2,562,272 to 1,250,720 bytes. Peak live heap above preloaded inputs fell
from 366,342 to 351,292 bytes, with the new peak during a later type check.
First load alone peaked at 336,282 bytes. Retention was unchanged. Peak RSS
on the longer sequence fell from 4,496 to 4,208 and 4,400 to 4,144 KiB.

For the single-file decision example, repeat `noise.py whole` and
`noise.py stages` with `--baseline` and `--fixed-path`. Across 16 balanced
groups, uninstrumented first compilation changed by -4.19 µs (MAD 3.02),
later compiles by -0.07 (0.11) and the 48-compile total by -12.58 (20.80).
With stage timers, first compilation changed by +0.48 and the first query
plan by -0.19 µs. Single-entry mixed edits and whole-source replacements
were inconclusive on rebuild.

One clean release CLI build took 21.05 → 19.89 s, peak single-process RSS
506.72 → 516.77 MiB. The binary stayed at 3,850,832 bytes. An incremental
debug build of the checker after switching `Map::new()` to `Map::default()`
in the parser took 225.63 → 242.64 ms. Reverting took 230.67 → 230.26 ms.
Single pairs cannot establish build speedups.

### 逐个读取词元

默认编译器和可选的 Rust 增量检查器都取消了整段词元和字符串列表。遇到语法
错误仍会扫描余下源码，保留词法错误优先级。六入口首轮、共享函数修改和
导入模块修改在两次构建中都更快。导入模块序列的累计申请量下降约 51%，
堆峰下降约 4%，留存不变。三份快照各自的 19 项关联测试全部通过。单文件
首编加上分段计时后差值反向，首次查询计划仍有额外成本。Rust 构建峰值和
一次增量重编耗时有上升，尚无稳定构建提速证据。

# 应用开发版验收记录 / Application development build

The application work started at `f57a14c` and was integrated with `34c08ad`. Its application compiler, runtime, standard operations, adapter and CLI remained identical for both policy changes. The public fixtures establish regression behavior only. [Usage](README.md) · [使用说明](README.zh-CN.md) · [Baseline](design.md) · [Cost protocol](evaluation.md)

## 合入主线后的复验 / Verification on main

开发记录基于 `f57a14c`。合入 `34c08ad` 时，原[工具链清单](results/freeze.json)覆盖的 15 个 Rust 文件已有变化。单独保存[合并版清单](results/merged-freeze.json)和[同一二进制的两版回放](results/merged-replay.json)。两段应用改动的文件与补丁均未变化，下面的提交范围可从公开历史复核。

| 离线检查 | 合并版实测 |
| --- | --- |
| 日常入口 | 266 项 Rust、204 项宿主检查通过。关闭默认特性的嵌入库和 control 示例分别构建通过 |
| 变更前后 | Mica、Python 分别从 14/14 到 23/23。初版应用内测试为 3 + 5 项，变更后为 5 + 9 项 |
| 直接运行 | Rust 对照仍返回 clear、review、split。审核上限和预约间隔仅修改应用。原始检查包与仓库副本各自核验了两种实现 |
| 边界 | 7 组端到端检查和 2 组计量自测通过。基线等待任务删除原件后可恢复，重复答复未写入，冲突被拒绝，旧版能读回 |
| 未测 | 真实 Agent 的首次正确率、修正、Token 和交付成本均无实测值 |

The integrated CLI replayed both policies on one build. Each implementation passed 14 baseline and 23 final cases. Replay checks the source manifest, application files, test names, case IDs, failure codes and binary stability within the run. Different machines can produce different binary digests. Historical timings below describe the development branch.

## 减少示例宿主启动开销 / Defer help formatting in the example host

每次提交、查询或取回回执都会启动一次 Python 命令时，拼装帮助信息也有代价。只准备当前命令仍会触发第一次排版。改用标准参数组，把命令说明留给[顶层帮助](README.zh-CN.md#只运行核准过的文件)，由同一个解析器继续处理参数、重复选项和必填项。单独计时的 8 次调用中，准备参数的 CPU 时间合计从 88.3 ms 降至 12.0 ms。常规 64 例与窄屏彩色 13 次复查的标准输出、标准错误和退出状态均与原版一致。

We compared the [example host](README.md#run-the-files-you-reviewed) at `0e99490` with this change on Python 3.14.4. Both used the same executable and the same 100 application tests, including both help checks. We ran the daily source checks, parallel application tests, offline replay and compatibility check with a warm reference build, in that order. No extra timing inside the host was enabled for these four runs.

| Order | Full wall time (s) | Application tests (s) | CPU (s) | Highest single-process RSS (MiB) |
|---|---:|---:|---:|---:|
| Original | 25.223 | 16.693 | 54.783 | 99.03 |
| Changed | 23.461 | 14.734 | 50.505 | 97.50 |
| Changed | 22.886 | 14.444 | 49.243 | 97.55 |
| Original | 23.236 | 15.406 | 51.673 | 99.45 |

The two pairs saved 1.762 s and 0.350 s overall. Stages outside the application tests took 0.197 s and 0.611 s longer. The highest RSS came from daily checks in all runs. Application test RSS fell 0.22 MiB in one pair and rose 0.60 MiB in the other. Two pairs on one interpreter give limited evidence. The Rust executable was unchanged. Cold builds, other Python versions and long-lived callers were outside this comparison.

## 回执按文本编号查找 / Look up receipts by text ID

在上限为 6 的空账本上，两次都申请 4。编号 `"1"` 获准，`"01"` 被拒绝。两份回执版本均为 1，已用额度均为 4。重复预约也会得到同一版本的成功和重复答复。`4ba34f7` 的 Python 调用者把第二个编号转成数字后，SQLite 会匹配第一个文本编号。[保留原始编号](README.zh-CN.md#只读核对重试条件)才能取回正确决定。

In four synthetic histories we passed an integer stripped of a leading zero, two booleans and an integer rounded through a double. The previous [receipt and retry lookups](README.md#match-a-retry-without-submitting-it) returned a different request’s success in all eight calls. They now reject all eight. Both text IDs still retrieve the exact stored bytes. A valid but unknown ID still returns `None`. A caller that has already turned the wrong number back into valid text must recover the original ID independently.

### 复查诊断开销 / Revisiting diagnostic cost

对 `d138845` 和 `4ba34f7` 使用同一构建目录和固定的 100 项旧验收。关闭分项计时，两对中新版分别多用 348 和 134 毫秒墙钟时间，CPU 多用 123 和 18 毫秒。另两对分项计时中，每轮有 51 次 `app test`，这些子进程的 CPU 合计分别增加 15.6 和 15.5 毫秒，包含启动和编译。不能据此把整轮差异归因于比较路径。

In the instrumented runs, constructing the Python host argument parser across 594 fresh processes consumed 6.97–7.02 CPU seconds per run. This includes setup on the first use of the parser. Parsing the arguments that followed was much cheaper. These separate runs locate work to investigate. They do not predict the wall time saved by changing it.

## 在测试中定位不同的字段 / Locate a difference inside a test

把[改期与调额](README.zh-CN.md#一次请求改期或调额)的 17 份候选交给同一版测试。与 `d138845` 一样，6 份有效候选通过，11 份错误候选在相同条件处失败。按文件、行、列分组只有 4 处。再区分 `difference_path` 后有 8 处。原有 8 个误放行案例还可用重开库后的记录和回执独立复算，路径全部吻合。其余 3 个案例按测试的操作逐项核对。

A failed [replacement check](README.md#replace-a-booking-or-allocation-in-one-request) can now point to the retained job’s ticket or the replacement booking’s end time. The first differing field can also be a consequence of an earlier error. For instance, losing the second booking shifts another record into its position. Two bugs that leave the same counter unchanged still share one diagnostic. The path contains neither operand.

另用 24 次比较和 11 种表达式核对两边交换、嵌套记录、前缀列表、短路、辅助函数及错误恢复。步骤上限为 20 时通过，降到 19 时两版都拒绝。原预约和额度测试仍为 5,160 和 8,332 步。用旧版 CLI 建立的预约库和额度库都拒绝未核准的新部署。核准切换后可重放原答复，立即回退可恢复原部署和状态。

The release CLI grew from 3,850,784 to 3,867,328 bytes on one build. Two alternating pairs used the same 100 parallel application checks from `d138845`, switching only the executable. The first pair took 17.088 s before and 17.627 s after. The second took 16.730 s before and 16.318 s after. CPU time increased by 1.852 and 0.362 s. Peak single-process RSS changed by +496 and −208 KiB. These runs include fresh Python processes and local storage. They do not isolate the cost of locating differences. Agent repair time remains unmeasured.

## 同时核对替换结果与归属 / Check ownership after a replacement

两笔等额申请 A 和 B 各占 4，编号分别为 1 和 2。把 A 调为 3 后，某个合成候选返回正确的总额 7 和新编号 3，却把 B 改成了 1 号。另一个候选返回改期成功，重开库后另一笔预约却消失了。两份候选均通过 `fb6573e` 的原验收。相同请求号和字节能重放原答复，无法证明其余状态正确。

The [booking](../../examples/transactions/tickets/checked/tests.mica) and [allocation](../../examples/transactions/total/allocations/tests.mica) suites now compare the full expected state and reply after a successful replacement. They also try A with B’s live ticket. A move must fail and a resize must return `stale` with the original ledger. Only the two Mica suites changed. Both deployed programs stayed the same.

用相同的工具链、初始两笔记录和候选，分别把原测试与新测试作为 `--suite` 传给升级预览。每次使用独立临时库。没有附加测试时，这些候选都能通过现有状态核验。通过附加测试后才应用、提交变更、重新打开库、重放并对照独立预期。核对失败必须来自执行期 `E_TEST`，原库字节不变。

| Synthetic candidates | Valid accepted before and after | Faulty accepted before | Faulty accepted after |
| --- | ---: | ---: | ---: |
| Initial comparison | 4/4 | 5/7 | 0/7 |
| Additional checks | 2/2 | 3/4 | 0/4 |

The additional checks included saving the old interval under a new ticket, assigning the replacement to another ID and changing the other job’s name. Three faulty cases across the two sets already failed the old tests. These examples do not establish a general detection rate. Running the four calendar tests took 5,160 steps, up from 4,929. The seven ledger tests took 8,332 steps, up from 8,007. Each new suite needed a fresh approval. Both upgrades rolled back before a new request and retained the original receipts.

## 本地库的启动开销 / Opening a local store

100 项应用验收占上一轮复用旧版后两次总耗时的约 70%。在 POSIX 上用 Python 3.14.4 检查 `receipt` 与 `store-id`，发现旧宿主每次启动时，光是为 SQLite 构造本地文件地址就会载入 `urllib.request`。两条命令的导入记录各有 150 个不同模块。改为直接转义文件系统字节后各为 113 个。其他平台保留原路径，本轮未测。

The [store selection test](README.md#pin-the-store-before-queuing-a-request) uses a POSIX filename containing spaces, non-ASCII text, `%2F`, `#` and `?mode=ro`. It writes and cancels a booking, then recovers the original receipt with only the host installed. Ten additional synthetic filenames matched the original URI in both modes. The host rejected a different store ID on every path.

关闭导入计时，用同一份 CLI 和新版测试交替比较 `ce447f0` 的宿主与新实现。每轮按下一节的命令依次执行日常检查、并行应用验收、策略回放和复用旧版的恢复检查，包含核对结果的时间。保留所有子进程和重启步骤。另一次尝试在回放中重新构建了不同摘要的 CLI，未计入。首次构建、打包和手册复验另计。[核对目标库](README.zh-CN.md#排队前核对目标库)的步骤保持不变。

| Order | Host | Whole run (s) | CPU (s) | Highest single-process RSS (MiB) | Application checks within run (s) |
| --- | --- | ---: | ---: | ---: | ---: |
| 1 | Original | 25.920 | 57.399 | 97.50 | 18.101 |
| 2 | POSIX bytes | 22.898 | 50.841 | 97.45 | 15.162 |
| 3 | POSIX bytes | 22.852 | 50.503 | 97.48 | 15.111 |
| 4 | Original | 25.429 | 57.414 | 99.06 | 17.437 |

Mica grouped the timings and Python independently checked the sums. Elapsed time fell by 3.022 and 2.577 seconds. Application checks accounted for 2.939 and 2.326 seconds of the savings. These two local pairs measure a workflow that repeatedly starts Python. They do not establish gains for a resident host, the Rust engine or other Python versions.

## 复用固定的旧版构建 / Reuse the pinned baseline build

每次运行 [跨版本检查](README.zh-CN.md#重复核对跨版本恢复) 都要用 `f57a14c` 建立等待任务，删除原始输入后用当前版恢复。首次答复提交一次，重复答复不再写入，冲突被拒绝，旧版读回相同结果。选择可信的 `--build-dir` 可以复用旧程序的源码目录和 Cargo 构建。每次仍与 Git 归档比对文件名和内容并调用 Cargo。使用少文件、多文件、内容变化的副本分别复核，三次均在构建前停止。关闭 Python 断言时也会停止。

The [optional build directory](README.md#repeat-the-cross-version-check) keeps the old sources and build products. Each run uses a fresh job store. Reusing just the Cargo target with a new source location still rebuilt two crates and took 11.07 s on the second run. With stable source and build locations, initial setup including the first compatibility check took 18.17 s and retained 145.4 MiB of files. The default command still builds from scratch.

两对按全新、复用、复用、全新顺序执行。每轮从工作树的日常检查开始，依次运行 100 项并行应用验收、两版策略回放和跨版本恢复。表中的时间包括结果核对。复用列使用准备好的目录。未计入打包、源码包重建、手册验证或远端操作。

| Order | Older build | Whole run (s) | CPU (s) | Highest single-process RSS (MiB) | Compatibility within run (s) |
| --- | --- | ---: | ---: | ---: | ---: |
| 1 | Fresh | 43.308 | 112.699 | 503.56 | 17.993 |
| 2 | Reused | 25.602 | 57.055 | 97.48 | 0.576 |
| 3 | Reused | 25.683 | 57.673 | 97.55 | 0.578 |
| 4 | Fresh | 43.160 | 112.322 | 504.19 | 18.086 |

The measured path ran `sh scripts/verify.sh source`, `python3 tests/apps/e2e.py --parallel`, `python3 tests/apps/replay.py`, then `python3 tests/apps/compat.py` with the indicated build choice. CPU sums the child workloads. Peak RSS is the largest individual peak observed across those steps. Whole runs saved 17.706 and 17.477 seconds. In the second pair the remaining work took 31 ms longer. All four runs checked the same cases and recovery outcomes. Two local pairs give no estimate of first-time setup savings or Agent costs.

## 保留嵌套的恢复标识 / Keep a nested recovery identifier

在预约和额度的合成变体中，将策略放在 `policy` 记录下。`27da706` 要求调用方重写整个记录才能更改单项设置。替换时省略恢复标识，原先被拒绝的未核对请求就能成功。改用[嵌套字段](README.zh-CN.md#只改嵌套记录中的一项设置)后，两份配置均与手工保留标识的完整原文相同。整块替换仍可执行，核准前须审阅遗漏的字段。

Run `python3 tests/apps/e2e.py Upgrades.test_one_setting_keeps_other_tokens_and_uses_the_reviewed_bytes`. The [field update](README.md#update-one-setting-inside-a-record) keeps a wide integer, escaped keys and surrounding whitespace. Replacing the parent instead identifies an omitted field and cannot use the approval for the single change. Rollback restores the original bytes.

## 核对预约编号归属 / Check which booking owns the ticket

`39b38de` 的正常规则保留了正确的预约。在副本中把 `calendar.mica` 的取消条件缩为 `slot.ticket == ticket`，两个入口的 Mica 测试仍通过。用第一笔的 ID 配第二笔的编号，实际被取消的是第二笔。另一个只在核验入口拒绝所有取消的候选也通过了升级预览。[两笔有效预约的正反检查](README.zh-CN.md#用两笔有效预约核对取消)使三次错误放行都被拦住。原业务代码、宿主和编译器未改。

Run `python3 tests/apps/e2e.py BookingTickets` after building the release CLI. Across the two entries, the [cancellation tests](README.md#test-a-cancellation-against-two-live-tickets) accept both original programs and reject candidates that use just the ID or just the ticket. They also catch a checked entry that refuses all cancellations. The checked upgrade preview rejected all three incorrect candidates when supplied with the new suite. The plain entry has no upgrade review.

## 拒绝详情保留一个单位的差额 / Preserve a one-unit excess

在 `635983e`，示例宿主已能按 `--quote-wide-ints` 交付成功结果。提交和观察失败时，双精度客户端仍可能把总额和限额读成相等。[拒绝详情](README.zh-CN.md#精确读取拒绝详情中的金额)沿用成功回执的整数格式，默认交付保持原样。测试分别核对两种输出以及拒绝前后的数据库字节。

Run `python3 tests/apps/e2e.py Transactions.test_quoted_total_and_original_receipt_survive_restart`. Reading the numeric total and limit as binary64 yields the same value. With [quoted rejection details](README.md#read-exact-amounts-in-a-rejection), both `submit` and `observe` preserve the one-unit difference and the small row number stays numeric. The rejected request leaves no receipt.

## 区分两份程序的迁移拒绝 / Identify a failed migration call

在 `7fe64c7` 上，两份同名程序都能对 `9007199254740993` 报出相同位置、相同消息的 `E_REJECT`。分别把转换或核验上限调低 1，原始错误仍然相同。[定位迁移失败](README.zh-CN.md#定位迁移失败)用宿主记录的阶段、部署和状态摘要区分两次调用。两次拒绝都没有交付结果，原库逐字节不变。

Run `python3 tests/apps/e2e.py Upgrades.test_migrated_state_must_survive_a_second_check` after building the release CLI. The two programs report an identical rejection at the same location when either limit is one below the exact input. The [migration diagnostic](README.md#locate-a-migration-failure) identifies the program and state in each case. Both refusals leave stdout empty and the store unchanged.

## 分散耗时最长的升级检查 / Distribute long upgrade checks

在 `ce220d4` 的 100 项应用验收中，串行测得最慢的三项都分到了第一个进程。用 Mica 排名，按同一批耗时复算，把这三项分别排到三个进程的开头。其余项目仍按发现顺序轮流分配。三项的选择是静态的，项目变化后要重新测量。串行入口和每个用例内的操作顺序保持原样。

At `ce220d4` all three longest checks in a serial run landed on the first worker. Mica ranked the 100 durations. The parallel runner now starts each worker with one of these upgrade cases and distributes the rest in discovery order. The selection is fixed and may need revisiting as tests change. Serial execution and the steps inside each case are unchanged.

| 配对 / Pair | 原整轮 / Before | 新整轮 / After | 原并行段 / Before parallel | 新并行段 / After parallel | CPU 增量 / Added CPU | 单进程峰值增量 / Peak per process |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| 先原后新 / Old first | 26.64 s | 23.14 s | 19.50 s | 16.10 s | +0.64 s | +304 KiB |
| 先新后原 / New first | 25.90 s | 23.24 s | 18.76 s | 16.04 s | +0.74 s | +48 KiB |

同一程序和已构建目录，整轮计时涵盖日常检查、并行应用验收和双实现策略回放。并行段包含在整轮内。两轮组间用时差从 5.55 和 5.57 秒降至 0.73 和 0.63 秒。在临时副本中加入错误额度断言，整组仍失败且 100 项都有记录。只有两对，不能外推其他环境或 Agent 成本。

The same executable and warm build directory were used throughout. Each round timed daily checks, parallel application checks and policy replay for both implementations. The parallel segment is included in the round. The gap between fastest and slowest workers fell from 5.55 and 5.57 seconds to 0.73 and 0.63. A false quota assertion in a temporary copy failed the run with all 100 cases accounted for. Two pairs do not establish performance elsewhere or predict agent cost.

## 给旧状态换结构 / Convert a stored layout

两份旧状态在直接升级时均因 `E_INPUT` 被拒绝。普通预约没有日历编号，已使用额度则是整数。增加可选的独立 Mica 转换后，[预约示例](README.zh-CN.md#给已有预约编号)按原顺序编号，可在新请求提交前恢复原列表。五组可控顺序的 22 项核对包括转换后、提交前的另一笔预约、只增加查询回执和另一份核准先行提交。三次过期提交均未覆盖先提交的决定。

Both direct upgrades failed with `E_INPUT`. Stored bookings lacked a calendar and the quota used a bare integer. An optional, separately selected Mica converter [numbers bookings](README.md#number-existing-bookings) in saved order. The old list can be restored before a new request commits. Five controlled sequences covered 22 checks. A competing booking, a lookup receipt and a winning upgrade each invalidated a pending commit.

另在临时副本中把额度整数改为带字段的余额，核对 27 项，包括 0、6、9007199254740993 和有符号 64 位上限的原值与回退。把两个作业的 4 和 2 对调后，目标程序仍接受总额 6，独立目标摘要阻止了错误归属。没有独立明细时不应尝试分配。

A separate temporary application converted an integer to a named balance. Its 27 checks included exact round trips for 0, 6, 9007199254740993 and the signed 64-bit maximum. Swapping amounts 4 and 2 between jobs still passed the target's quota check. The independently reviewed state digest rejected that assignment. A trusted breakdown is essential.

## 限制局部上下文的范围 / Keep context within a definition

分配账本的 `usage` 展开正文原先包含下一函数的说明，查询输出从 1714 字节增到 1804 字节。在预约示例副本里为下一条记录加注释，`CheckedPolicy` 的查询输出也从 736 字节增到 792 字节。按各自没有这段注释时的输出大小设置上限，`context` 和 `impact` 四次都失败。用[更新后的工具链](results/current-freeze.json)重查，四次均返回与无相邻注释时相同的字节。另核对八组源码中的 24 个定义，包含中文、字符串、行末、文件末尾和两种换行。输入源码仍按全文计量，运行结果和测试报告未变。未测模型用量。

The expanded `usage` body in the allocation ledger included the next function's comment, raising the report from 1,714 to 1,804 bytes. Adding a comment for the next record in a booking copy raised the `CheckedPolicy` report from 736 to 792 bytes. At the original output limits, both `context` and `impact` failed in both examples. All four now match the output without the adjacent comment byte for byte. Checks covered 24 definitions across eight sources, including Unicode, strings, end of file and both LF and CRLF. Full source limits, execution results and test reports held. Model usage was not measured.

## 历史查询和重试条件 / History and retry conditions

预约和按笔分配各核对 16 种组合。原提交和查询分别选择不附条件、只附版本、只附策略或两者都附。固定请求号和原字节，普通历史查询命中 18 次，其中 10 次省略了原有条件。[只读核对重试](README.zh-CN.md#只读核对重试条件)只命中完全一致的 8 次。32 次结果与按条件是否存在独立计算的预期、Python `replay` 和原部署下的实际重试一致。库文件保持原字节。另用只有宿主和数据库的目录核对 14 项，包括宽整数、错误目标库和重复条件。

For bookings and allocations, both the original and the lookup used one of four combinations of revision and policy conditions. Of 32 lookups with matching IDs and bytes, history returned 18 results. Ten omitted an original condition. [Matching a retry](README.md#match-a-retry-without-submitting-it) returned the eight exact matches. All 32 decisions agreed with an independent comparison, Python `replay` and actual retries on the original deployment. Database bytes were unchanged. Fourteen additional checks used only the host and store, including wide integers, a different store ID and repeated conditions.

## 保留改名前的调用位置 / Keep the location of a stale reference

在临时副本中分别只改带编号预约的 `applyRequest` 和分配账本的 `usage` 定义。用 `context` 和 `impact` [查询旧名](README.zh-CN.md#改名后找出旧引用)，原先四次都指向入口第 1 行。现在四次均与静态检查一致，分别指向第 71、62 行。修复后原有测试全部通过。另核对 30 次查询，10 次补上引用，20 次保持原有输出字节。更换[工具链](results/current-freeze.json)后要重新核准部署。

Renaming just the definitions of `applyRequest` in checked bookings and `usage` in the ledger left stale calls. Both [queries for the old name](README.md#find-references-after-a-rename) used to point to line 1. All four now preserve the static check location, line 71 or 62. The full application tests passed after editing the calls. Of 30 additional queries, ten gained reference information and twenty kept identical output bytes. A new executable needs fresh deployment approval.

交替核对两款应用和两条命令，各做三对。先查询旧名，缺少定位时补跑检查。两版都按事先固定的修改修复，再静态检查和运行完整应用测试。每次从四个进程减到三个。12 对的墙钟和 CPU 时间中位分别减少 4.61 和 3.45 毫秒，最高单进程峰值中位增加 24 KiB。未计入构建、人工判断或模型费用。

Three alternating pairs per application and command measured lookup, a fallback check when needed, predetermined edits, a fresh check and the full application tests. Each repair used three processes instead of four. Across twelve pairs the median reductions were 4.61 ms elapsed and 3.45 ms CPU. Median peak single-process memory rose by 24 KiB. Builds, human decisions and model costs were outside this measurement.

## 修改事务测试后核对实际执行名单 / Check which transaction tests ran

在分配账本的 `tests.mica` 中加入 `test quota_answer_not_verified { return 4 + 4 == 7; }`。在 `bb9811a` 上，单独运行会报 `E_TEST`，100 组宿主验收却全部通过。另一方面，给带编号的预约新增合法测试还要同步修改 Python 名单。现在[同一条命令](README.zh-CN.md#修改后核对事务示例)会拒绝前者，接受后者。核对范围为六份选定的事务测试文件，目前共 20 项。保留原有必测项和指定依赖，名单核对无法证明同名断言的内容没有变弱。

At `bb9811a` a false assertion in the allocation ledger failed on its own and went unnoticed by all 100 host cases. A valid addition to the checked ticket suite required a separate Python edit. The [host checks](README.md#check-the-transaction-examples-after-editing) now compare declarations with actual results for six selected transaction suites, currently 20 tests. They preserve required names and selected dependencies. Reusing a name for a weaker assertion can still evade a name check.

在临时副本中核对 23 组变体。六份文件各试一次新增失败断言、同数量换掉原用例、重复声明。另三组合法新增、一组同时修改六份文件和一组整轮漏检复现均符合预期。首版曾因其他测试先失败而误判升级诊断，改用固定小样例核对位置，同时保留真实测试集对错误候选的拒绝检查。

All 23 temporary variants behaved as expected. Each suite was checked for a false assertion, a renamed required test and a duplicate. Three valid additions and two full runs covered additions across all six files and the original missed failure. An early draft assumed one test always failed first. A fixed example now checks the diagnostic location while the evolving suites still exercise the bad candidates.

日常检查、并行宿主验收和策略回放交替各跑两对，旧流程另跑分配账本。新流程用时变化为 −219 和 +304 毫秒，CPU 时间增加 167 和 486 毫秒，最高单进程峰值分别减少 304 和 2048 KiB。样本不足以判断提速。

Two alternating pairs timed daily checks, parallel host checks and policy replay. The old workflow also ran the ledger separately. Elapsed time changed by −219 and +304 ms, CPU time by +167 and +486 ms, and peak single-process memory by −304 and −2048 KiB. These observations do not establish a speedup.

## 原记录随替换一起提交 / Replace a record in one transaction

额度上限 8，A 已占 4，想调到 5。预约 A 想改到另一个时段。每例核对四种情况，包括无人竞争、目标已占、两次请求间被占和被占后再核对版本。拆成先释放再申请，八组里六组失去原记录。改用[一条请求](README.zh-CN.md#一次请求改期或调额)，两组成功，六组保留原记录。交错时让另一请求在首次求值和提交之间生效。带版本条件时停止，不带时按新状态重算。

A job using 4 wants 5 under a limit of 8. A booking needs a different slot. Each example covered a free target, an occupied target, a competing request and the same competition with a revision guard. Splitting release and acquisition lost the original in six of eight cases. With [one request](README.md#replace-a-booking-or-allocation-in-one-request), two changes succeeded and six kept the original. The competitor committed between evaluation and commit. A stale revision stopped the request. Without that condition the host evaluated the new state.

业务与新增应用测试都在四份 `.mica` 文件中。Python 回归只调整了应发现的预约测试名单，事务宿主、编译器和运行时未改。另有 12 项跨版本核对、21 项边界检查。已满号的预约簿仍可报告冲突，只有确实需要新编号时才因编号上限停止。原有额度的 82 项对照结果相同。

Business logic and application tests changed in four `.mica` files. The Python test inventory gained one expected booking test. The transaction host, compiler and runtime stayed fixed. Checks covered 12 upgrade cases and 21 boundaries. At the ticket limit a conflicting move still returns a conflict. Only a valid replacement needs a fresh ticket. All 82 prior allocation checks kept their outcomes.

只比较能得到相同最终业务状态的成功路径。一个 Python 进程预先选定程序，从查看原记录到按版本提交并重开连接核对每份写入回执，每例六对交替。一次调额和改期的配对中位分别节省 6.34、6.40 毫秒。各少一份写入回执，版本只增加一次。未测人工审阅、部署和模型成本。

Timing compared successful paths with byte-identical final business state. A resident Python process staged the application in advance. Each of six alternating pairs per example included observation, revision-guarded submission and reopening the store to verify every write receipt. Median paired savings were 6.34 ms for resizing and 6.40 ms for moving. Each replacement wrote one fewer receipt and advanced the revision once. Human review, deployment and model costs were unmeasured.

## 查看后仍可回退 / Observe before deciding to roll back

预约和额度两例都在升级后保留了旧回执。只读旧回执拿不到当前合同，提交查询又会关闭立即回退。新增[只读观察](README.zh-CN.md#查看当前状态并保留回退机会)复用应用本身的规则。在两例中查看当前结果后，用查看前的同一份核准成功回退。另行提交产生回执时，回退仍然停止。

Both booking and allocation upgrades retained old receipts. Those receipts lacked the current contract, and submitting a query closed immediate rollback. The host now evaluates the same application rules for a [read-only observation](README.md#observe-without-closing-rollback). In both cases the original rollback approval still worked after observation. A separate new receipt still prevented rollback.

两款应用共 36 项核对，含错库、规则、版本、输入位置、状态变化和读取期间的交错提交。另做 8 项整数及字节上限检查。原例将整数列表同时写入结果和状态，先碰到 Mica 包含状态在内的输出上限。改用保持空状态的例子，独立核对宿主普通和宽整数答复的 65,536 字节边界。

Across both applications 36 checks covered the selected store, policy, revision, input location, proposed state changes and interleaved updates. Eight more checks covered integer precision and byte limits. Including the same integer list in the result and state reached the Mica output limit first. Keeping state empty isolated the host's 65,536-byte boundary with and without wide integer quoting.

从查看到按版本归还额度或取消预约，再重开连接核对提交回执。每格六对，交替先后。表中为提交查询用时减去只读观察用时的配对中位，单位为毫秒。常驻进程提前选定了程序，命令行每次重新启动 Python。未计入建库和人工核准。

Each pair covered lookup, revision-guarded release or cancellation, then reopening to verify the committed receipt. Each cell shows the median time saved in milliseconds over six alternating pairs, comparing a submitted query with observation. The resident process staged the program once. CLI runs started Python for each command. Setup and human approval were excluded.

| 应用 / App | 常驻 Python / Resident | 三次启动 / Three CLI calls |
| --- | ---: | ---: |
| 额度 / Quota | 0.77 | 4.22 |
| 预约 / Booking | 0.71 | 8.98 |

额度命令行六对都更快，预约五对更快，一对慢 0.021 毫秒。两款应用都少写一份查询回执。需要日后取回原查询答复时仍用 `submit`。

All six quota CLI pairs were faster. Five booking CLI pairs were faster and one was 0.021 ms slower. Both applications skipped a lookup receipt. Use `submit` when the exact lookup response must remain available for later replay.

## 恢复时缺少额度回执 / Missing quota receipts after restore

上限 8，A 占 4 后留一份副本。原库再给 B 分配 4，拒绝 C 的 4。副本缺少这两份回执，未绑定的 C 重试却获批准，只核对部署和配置也会如此。预先核对原库标识或在原申请中指定合同，都能防止误投。对于缺少这些条件的历史请求，[恢复时指定新标识](README.zh-CN.md#恢复额度账本)，让 Mica 拒绝未带当前合同的新申请。

With a limit of 8, save a copy after A takes 4. The original then grants B another 4 and denies C's 4. Both receipts are missing in the copy. An unbound retry of C succeeds even when checking the same deployment and configuration. Pinning the original store ID or including its contract prevents this mistake. For historical requests that lack those conditions, [set a fresh recovery ID](README.md#recover-a-quota-ledger) so Mica requires the current contract on new takes.

从 c873759 和当前示例各建一份账本，分别做 18 项检查。两组共拦下 12 次缺少或带错合同的写入，已有回执原样重放。核对了立即回退、调整上限、再次恢复和独立保留的原库。新增的第六项应用测试在只接受新配置、未检查合同的临时规则上报 `E_TEST`。默认配置下前一轮 82 项结果一致。

Ledgers created by c873759 and by the updated example each passed 18 checks. Together they stopped 12 writes with missing or stale contracts and replayed retained receipts unchanged. Checks included immediate rollback, a limit change, another recovery ID and preservation of the original store. The sixth application test returned `E_TEST` on a temporary rule that accepted the new configuration but skipped the guard. The previous 82 checks kept their outcomes with the default policy.

同一 Python 进程预先选好程序，交替比较直接申请与先查询再申请。每步都在新连接提交并重开读回。六对中后者均较慢，配对中位多 6.17 毫秒，多一份回执。此处只测新申请，未计入查找原回执、人工核对或部署时间。查询会结束立即回退，缺失的历史仍须独立查证。

Six alternating pairs compared a direct take with a lookup followed by a take. One Python process staged the program ahead of time, opened a connection for each submission and reopened it to read the receipt. The second path always took longer, with a median paired increase of 6.17 ms and one extra receipt. This covers a fresh decision only. Locating historical receipts, human review and deployment were unmeasured. A new lookup closes immediate rollback. Evidence of the original decision must still come from an independent source.

## 一笔额度只能归还一次 / Release an allocation once

在上限 8 的账本里，A、B 各占 4。归还 A，再用另一请求号归还 A，最后让 C 申请 5。原整数规则无法区分第二次归还 A 和首次归还 B，按新需求有两步结果不符。新示例只增加两份 `.mica` 文件，沿用原宿主和可执行文件。按[示例](README.zh-CN.md#按笔归还额度)复核，A 只能归还一次，C 被拒绝。临时去掉编号比较后，换号重新分配测试以 `E_TEST` 失败。

With a limit of 8, A and B each take 4. Release A twice under different request IDs, then request 5 for C. The integer rule cannot distinguish the second release of A from the first release of B. Two decisions differ from the new requirement. The [example](README.md#release-one-allocation) adds two `.mica` files and keeps the host and executable unchanged. Only one release succeeds and C is denied. Omitting the ticket comparison in a temporary copy made the reallocation test fail with `E_TEST`.

独立 Python 账本核对了 51 步，包括原三组各五步、重新分配和精确整数。另有八组受控交错和一组提前归还，核对了两个请求读到同一旧状态、变更规则、迟到重试等情况。22 项切换与拒绝检查覆盖空账本回退、原回执、过期预览和无归属明细的旧累计值。未做压力测试。

An independent Python ledger matched 51 steps, including the original three five-step sequences, reallocation and wide integers. Eight controlled interleavings and one early release covered requests reading the same state, changed policy and late retries. Another 22 transition and rejection checks covered rollback of an empty ledger, historical receipts, stale approvals and old totals without ownership. Load behavior remains untested.

在结果一致的五步中，依次分配 A、B，再分别归还，最后分配 C。两种规则各测六轮，交替先后，同一 Python 进程预先选定程序，每步重开连接提交，再重开读回。按笔流程五轮较慢，整组配对中位多 0.857 毫秒。五次请求正文共从 7 增至 329 字节，回执从 1,500 增至 1,623 字节，最大状态从 3 增至 91 字节。只需要总数时保留原规则。

For a matched sequence, take A and B, release each once, then take C. Six pairs alternated order in one Python process with the application staged in advance. Each step opened a connection to submit and reopened to check the receipt. Tracking ownership took longer in five pairs. The median paired increase was 0.857 ms for all five steps. Request bodies grew from 7 to 329 bytes in total, receipts from 1,500 to 1,623 bytes, and the largest encoded state from 3 to 91 bytes. Keep the original rule for totals alone.

## 排队请求投错库 / A queued request reaches a different store

两份额度账本上限均为 10，版本均为 1，分别用掉 9 和 5。申请 2 在原库应被拒绝，误投另一库却成功。同一预约时段在两库分别冲突和空闲。版本与规则检查都能通过。现在可以在排队前保留目标库标识，提交和读取时用 `--expect-store` 核对。错库已有同号同内容回执时也不会取回它。

Two ledgers at revision 1 share a limit of 10. A request for 2 should be denied at 9 but succeeds at 5. The same booking slot can also be busy in one store and free in the other. Checking the deployment, configuration and revision alone allowed both misrouted requests. A previously selected store ID now stops them, even if the other store already holds a receipt for the same ID and bytes.

两款应用共 68 次命令行核对，其中 32 次预期拒绝，覆盖新写入、重放、搬移、同路径重建、升级、回退与变更回执。未指定时保留原行为。旧库切换之前不接受临时文件摘要来代替持久标识，切换后仍能读取原答复。常驻 Python 每款六对，从打开连接到提交和重开读回，中位配对耗时分别增加约 0.014 和 0.110 毫秒。回执大小不变。

Across both applications 68 CLI checks included 32 expected refusals. These covered new writes, replay, moves, replacements, upgrade, rollback and change receipts. Unpinned access kept its behavior. A legacy file stamp could not stand in for a persistent ID. Its original reply remained readable after transition. In one Python process, six pairs per application measured opening, submitting and reopening to read the receipt. Median paired time rose by about 0.014 ms for quotas and 0.110 ms for bookings. Receipt sizes were unchanged.

## 减少回归准备时间 / Reduce test setup time

三组用例分配不变，换库检查所在组在两轮中分别多用 2.11 和 1.99 秒。准备空库时直接调用已有 Python 宿主，当时每轮少启动 43 个 Python 进程。各用例仍建独立临时库，使用实际 Mica 程序。启动、命令行建库、重放和切换都有单独验证。对照两种建库方式时，两个入口的初始状态、权限、部署和首答一致，库标识各自独立。三种无效入口都在创建文件前停止。

The group covering database replacement grew by 2.11 s and 1.99 s in two runs. Calling the same Python host directly for empty test stores avoided 43 Python launches per run in this comparison. Each store remains independent and uses the actual Mica executable. Dedicated CLI, restart, replay and transition checks still run. Both setup paths agreed on state, permissions, deployment and first responses for two entries, issued distinct IDs and rejected three invalid setups before file creation.

| 顺序 / Order | 日常 / Daily (s) | 100 项并行 / Applications (s) | 回放 / Replay (s) | 整轮 / Wall (s) | CPU (s) | 峰值 / Peak (MiB) |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| 原版 / Prior | 5.579 | 17.848 | 1.532 | 24.966 | 54.625 | 97.58 |
| 复用 / Reuse | 5.706 | 15.896 | 1.476 | 23.086 | 51.235 | 97.52 |
| 复用 / Reuse | 5.665 | 16.005 | 1.500 | 23.177 | 51.359 | 98.11 |
| 原版 / Prior | 5.611 | 17.110 | 1.491 | 24.219 | 54.521 | 97.58 |

整轮从日常 `verify.sh source` 到 `tests/apps/e2e.py --parallel` 和 `tests/apps/replay.py` 完成，直接测墙钟。两对使用同一份已构建的程序和相同测试分组，省时 1.88 和 1.04 秒。日常部分两对都略慢，第二对最高单进程内存增加约 0.53 MiB。没有计入打包和干净重建。

Two alternating pairs used the same built executable and the same test groups. Wall time from the start of daily checks through parallel application tests and replay fell by 1.88 s and 1.04 s. Daily checks alone took slightly longer both times. Peak is the highest RSS reported by `wait4` across stages. It increased by 0.53 MiB in the second pair. Combined worker memory, packaging and clean builds are outside this comparison.

## 同一路径换库 / A different store at the same path

两个普通库的预约、版本和回执数量相同，请求号不同。先关闭并保留原件，在原路径新建另一库。旧核准误把最短间隔改成 15 分钟，拒绝相邻预约。反向回退又误放行。现在两次均在写入前停止，原库和异路径四次对照仍正确。用旧宿主建的六个库重新预览后可切换，历史回执可读。另有六次迁移和六次反向回退均读回预期状态，八次误用其他库核准均被拒绝。

With matching bookings, revisions and receipt counts, an approval once crossed between independent stores at the same path. This wrongly refused an adjacent booking on upgrade and accepted one on rollback. Both attempts now stop before writing. Four controls also passed. Six legacy stores changed after fresh reviews and retained receipts. Six migrations and six reversals reproduced the expected state. All eight attempts to use another store's approval failed.

同一 Python 进程中交替测量新建、首订、重开、升级、回退和重放，每种模式八对。普通库多占 4 KiB，配对耗时中位增加约 0.18 毫秒。上下文库大小不变，耗时中位差约 −0.01 毫秒。恢复同份备份到原路径仍可能带回同一标识。

We alternated hosts for creation, first booking, reopening, upgrade, rollback and replay in one Python process. Across eight pairs per mode, plain stores used 4 KiB more with a median paired increase of about 0.18 ms. Context stores had the same size and a median paired change of about −0.01 ms. Restoring a backup at its old path can still restore the same identity.

## 建库前核对事务模式 / Check the transaction mode before creation

把预约、带序号预约和额度入口各按两种模式建库，分别提供或省略核验请求。原先六次模式错误中，三次在核验时停止，三次在建库后首次提交时才失败。现在六次都在创建文件前停止。六次正确选择均能提交、重新打开并取回原回执。另用 32 组声明对照旧版实际执行，10 组可用，22 组不匹配。旧库切换时，原预览失效，重新核准、回退后原回执仍一致。

Across three applications, two modes and two review choices, all six mismatches now stop before file creation. Previously three failed during review and three on the first submission. All six matching cases retained the reply after reopening. An additional 32 entry shapes agreed with actual execution on the previous build, including ten compatible shapes. An old preview failed after the build changed. Reapproval and rollback preserved the original receipt.

同一 Python 进程交替测量，从准备源码到首个答复读回或报错，每种条件 12 对。普通建库成功时配对耗时中位数增加 0.211 毫秒，带核验成功时减少 0.143 毫秒。模式错误时分别减少 5.303 和 4.307 毫秒。三份入口的普通静态报告逐字节不变，展开后各增加 187 至 268 字节。这些小样本没有证明正常请求提速。

In one Python process we alternated builds from source selection to reading back the first receipt or receiving an error. With 12 pairs per condition, the median paired change for valid setups was +0.211 ms without a probe and −0.143 ms with one. For mismatches it was −5.303 ms and −4.307 ms respectively. Ordinary check output was byte-identical for the three entries. Expansion added 187–268 bytes. This small comparison shows no consistent speedup for valid setups.

## 从累计值升级到额度 / Upgrade a running total to a quota

在用量 10、上限 10 时申请 1。最初用 `fail`，不产生回执。释放 1 后，同一请求重试成功。现在[额度应用](README.zh-CN.md#重试时保留额度拒绝)保存拒绝，只有新请求可以使用释放的额度。原累计程序、工具链和宿主未改。两个请求争取最后一个单位，先提交者成功，另一个重算后拒绝。独立整数对照覆盖 75 项，26 次允许、25 次业务拒绝、7 次核验兼容、17 次停止执行。

At 10 of 10 units a request for one more originally used `fail`, leaving no receipt. After a release the same request succeeded. The [quota example](README.md#keep-a-quota-denial-on-retry) records the denial. Only a fresh request can use the released unit. The original total, toolchain and host are unchanged. When we interleaved two requests for the last unit, one committed and the other was denied on recheck. An independent integer reference agreed on 75 cases, including 26 approvals, 25 denials, 7 compatible reviews and 17 execution errors.

## 排队时规则变化 / A policy change while queued

用同一个程序分别把间隔从 15 分钟改成 5 分钟和反向调整。八次请求中有两次决定会改变。指定 `--if-policy` 后，八次都在执行前停止。另八次只改其他房间，按原规则放行五次、判定冲突三次。直接要求旧版本会拦下全部十六次。重试能取回原冲突决定。没有记录条件的回执不能事后补证。两种交付格式仍须在写入前满足字节上限。

Changing the gap from 15 minutes to five or back would reverse two of eight decisions. A policy condition stopped all eight requests before execution. When only another room changed, five bookings succeeded and three conflicted under the reviewed rules. Requiring the earlier state revision stopped all sixteen. A retry returns the original conflict. The host cannot infer missing policy evidence from today's configuration. Both delivery formats must still fit the response budget before commit.

## 调用函数时复用参数 / Reuse values across calls

预约规则会把整个预约簿交给辅助函数。现在传入局部变量时，函数可直接读取该值。重新赋值只替换局部绑定。`test_rebinding_one_argument_keeps_its_alias_and_the_caller` 将同一列表传两次，先排序，再给第一个参数追加元素。另一个参数和调用方仍看到原列表。执行仍需 26 步、调用深度 3。预算少一个单位仍拒绝。

同机对照 `4a089a9` 与候选实现，按不同顺序运行 26 笔和 52 笔互不冲突的预约，从启动 `app run` 到宿主核对完整结果。每种规模两批，每批六对。26 笔的配对中位耗时分别减少 0.39、0.42 毫秒，52 笔减少 1.69、1.88 毫秒。空列表两批均慢约 0.08 毫秒。构建审核的另一批慢 0.055 毫秒。小样本仅说明这些任务。

The booking rules pass the whole calendar to helpers. Functions can now read a local argument directly. Assignment replaces a local binding. The regression passes one list twice, sorts it and appends to the first parameter. The other parameter and the caller retain the original list. It still takes 26 steps at depth 3. Reducing either budget by one still fails.

We varied the run order on one machine, comparing the candidate with `4a089a9` from `app run` startup through verification of the full result. In two sets of six pairs per size, the median paired savings for 26 nonoverlapping bookings were 0.39 and 0.42 ms. For 52 bookings they were 1.69 and 1.88 ms. Empty lists took about 0.08 ms longer in both sets. A separate build review sample took 0.055 ms longer. These small samples cover only the tasks measured.

## 测试中哪一项为假 / Locate a false test condition

在同一份预约测试中，忽略间隔与取消后仍占用时段都指向 `reject_until_cancelled`。现在分别指向 `denied` 和 `freed` 的比较。六个错误候选原有三种诊断，补充位置后可区分五种。两处同时写错时，首个失败仍可能一样。无需重跑表达式。原测试成功时仍用 2,503 步。改动涉及[工具链清单](results/current-freeze.json)。更换可执行程序仍需重新核准部署。

Both ignoring the gap and keeping a cancelled booking used to point to `reject_until_cancelled`. The new locations distinguish the comparisons of `denied` and `freed`. Six faulty candidates gave three distinct diagnostics before and five now. Two defects can share the same first failure. The evaluator uses the original execution. The passing suite still takes 2,503 steps. This changes the toolchain. Review the deployment again before switching executables.

## 冲突来自哪里 / Identify the source of a conflict

在 `Upgrades.test_upgrade_conflict_identifies_the_suite_or_the_reviewed_snapshot` 中，候选规则误拒恰好相隔五分钟的预约。库中只有一笔预约时，测试样例报第 1、2 笔冲突。加入第二笔后，核验库中数据时出现完全相同的 `E_REJECT` 消息。前者现在附测试文件摘要，后者仍附原有快照信息。两次均未写库或返回核准值。

The candidate in this regression rejects bookings exactly five minutes apart. With one saved booking, the test reports a conflict between entries 1 and 2. After saving a second booking, the store review produces the identical `E_REJECT` message. The first error now carries `suite_sha256`. The second retains its original `review`. Both leave the database unchanged and return no approval.

## 改配置后重评同一对预约 / Change only the policy

最初两份测试都只用五分钟的配置。把新预约、旧预约核验或两处的最短间隔固定为五分钟，测试仍能通过。对照真实实现和这三个候选，选取间隔五分钟的同一对预约，分别设置四、五、六分钟，检查新预约与已有预约核验。24 项对照中原有 4 次错误放行。现在只改两份 Mica 测试，就能在生成核准值前拦下这 4 次。两份测试合跑的步数从 1,779 增加到 3,140。独立的 48 次升级后请求覆盖其他间隔、两个顺序和跨房间情形，40 次放行，8 次冲突。取消后原冲突回执不变，新请求可预约。未改引擎、宿主或预约程序。

The initial suites always used a five-minute policy. They passed when new bookings, review of saved bookings or both always used five minutes. We compared those three variants and the original with the same two bookings five minutes apart. We tried required gaps of four, five and six minutes for both decisions. Changing only the two Mica tests caught all four false acceptances among these 24 checks before approval. Running both suites together rose from 1,779 to 3,140 steps. A separate 48 requests after upgrade covered other gaps, both booking orders and different rooms. Forty succeeded and eight conflicted. After cancellation the original conflict replayed and a fresh request succeeded. The engine, host and booking code stayed unchanged.

## 升级前的独立测试 / Independent upgrade tests

三种候选改动都能保留现有预约。它们分别在新请求中忽略间隔、拒绝恰好达标的预约、确认取消却仍占用时段。仅核验现有状态，三者都能生成预览。[单独选择测试](README.zh-CN.md#升级前验证新请求)后，三种错误均在核准前被拦住。只检查取消重订仍会漏掉等号错误。候选程序自带测试时，外部文件若只有辅助函数也会被拒绝。

五个预约入口受 `conflicts` 影响的应用内测试由 9、0、0、3、3 项变为 9、1、2、3、3 项，仍需独立核验持久化。旧库迁移期间，测试后收到另一请求的回执，即使预约状态不变也会使原核准失效。重新审阅后可完成迁移，旧版能读回原回执并回退。

普通和带序号的预约簿各交替两批，每批六组。从启动到核验预览，加入验收比只核验旧状态多用 4.91 至 7.48 毫秒，预览多 103 字节。相对单独运行测试再预览，配对中位变化在少 1.14 到多 0.88 毫秒之间。单独运行不绑定测试摘要。

Three candidate edits preserved the existing booking but ignored the gap for new requests, rejected an exact gap or acknowledged cancellation without releasing the slot. All obtained a preview with state checks alone. [Requiring the reviewed suite](README.md#test-the-candidate-before-upgrading) stopped all three before approval. Testing only cancellation and retry missed the equality error. An external file with only helpers fails even when the candidate has passing tests.

Across five booking entries, local tests affected by `conflicts` changed from 9, 0, 0, 3, 3 to 9, 1, 2, 3, 3. Separate persistence checks remain necessary. A new receipt after testing invalidated a pending migration even though bookings stayed unchanged. A fresh review allowed migration. The old build read the original receipt and rolled the migration back.

Two batches of six alternating triples for each of two booking applications measured startup through verified preview. Adding tests cost 4.91 to 7.48 ms in paired medians over state checks alone and added 103 bytes. Against running tests and preview separately, paired medians ranged from 1.14 ms faster to 0.88 ms slower. Separate commands did not bind the test digest.

## 达标组数 / Qualifying groups

两项告警原本无法单靠应用的命中行数区分。两个服务各错一次或同一账户收支相抵时，均命中两行、零组达标。[显式取组数](README.zh-CN.md#统计达标组数)后，43 个对照与 Python 按键复算及原引擎的完整报告一致。其中 26 个对照若看榜单长度会少算。另有 24 个边界用例，7 项交付，17 项按预期拒绝。查询本身拒绝空输入。需要将空输入视为放行时，由应用明确处理。

可选实参多计一步。程序增加 16,560 字节。保持三参数调用，交替比较前后两个程序，从启动到核验结果，每批六对。两批单次构建审核的配对中位耗时分别少 5.5、多 71.5 微秒。一次审核 72 份清单时分别多 73.5、少 19.5 微秒。没有稳定提速。

Two services failing once each and a charge fully offset by a refund both match two rows with zero qualifying groups. [Counting groups explicitly](README.md#count-qualifying-groups) agreed with an independent Python calculation and the previous engine's full report in all 43 cases. Counting ranking entries would have undercounted in 26. Another 24 boundary cases produced seven results and 17 expected refusals. The query rejects empty input. An application that accepts empty input must handle it explicitly.

The optional argument costs one step. The executable grew by 16,560 bytes. For the existing three-argument call, two batches of six alternating pairs measured startup through verified output. Median paired time for a single build review fell by 5.5 µs then rose by 71.5 µs. For 72 manifests per invocation it rose by 73.5 µs then fell by 19.5 µs. There was no consistent speedup.

## 应用查询参数 / Application query parameters

原来整数 7 可以传给文本条件，漏掉账号 `007`，真正的文本编号却无法传入。参数改名、多余字段和投影查询能通过检查并在空输入分支返回零。[按查询核对绑定](README.zh-CN.md#同时按文本编号和整数阈值匹配)后，这些错配都在静态检查时被拒绝。29 项独立核对中，13 个文本值的结果与旧版 JSONL 引擎和 Python 逐行计算均一致。无效分组名仍拒绝。另对构建审核的两种输入规模核对 24 项结果、用量和限额，原版与新版输出和错误字节一致。

每个调用位置复用自己的模板。与同样能检查参数、每次重新编译的版本交替比较，两批各六对，每次处理 72 份清单，含启动、运行和结果核对。仅用整数时配对中位少 30 和 69 微秒，混合文本和整数时少 106 和 33 微秒。其他输入的结果有反向变化，单次执行未证实稳定提速。最终程序比原版大 32 字节。工作负载为合成或公开输入，未测真实 Agent 成本。

The old application accepted integer 7 for a text condition and missed account `007`, but rejected a text argument. Renamed and extra arguments and projection queries could survive checking and an empty input. [Matching the query contract](README.md#match-text-ids-and-integer-thresholds) catches these mismatches statically. Of 29 independent checks, 13 compared text matches against both the previous JSONL engine and a Python row count. Invalid group names still failed. Another 24 build-review checks across two input sizes preserved result, profile and error bytes.

Each call site keeps its own unbound template. Against the same type checks with recompilation, two batches of six alternating pairs each processed 72 manifests per invocation including startup and result verification. Median paired savings were 30 and 69 µs for integers, 106 and 33 µs for mixed arguments. Other workloads showed reversals. Single runs showed no consistent speedup. The final binary grew by 32 bytes over the original. Public and synthetic examples do not establish Agent costs.

## 核准唯一的部署变更 / One deployment decision per command

分别预览 5 分钟和 15 分钟间隔。单用前者的核准值不能启用后者，但把两个值依次传入时，旧宿主会按最后一个执行。[部署命令](README.zh-CN.md#保留预约并更换规则)现在拒绝重复指定，Python 回退也拒绝额外配置。14 个对照中原有 8 次写入，修改后 14 次全部拒绝，另 18 次参数组合也未写入。改用唯一核准值后，升级、增加座位数的迁移和回退均可完成，应用和变更回执保持可读。

A five-minute approval alone could not activate a fifteen-minute policy. Supplying both approvals used to apply the last one. [Deployment commands](README.md#change-a-policy-without-losing-bookings) reject repeated instructions, and Python rollback rejects an extra configuration. Eight of 14 cases previously wrote to the store. All 14 and 18 additional cases now fail without writes. Single approvals still allowed an upgrade, a seat-count migration and rollback with application and change receipts intact.

## 取消前只接受一个版本条件 / One revision condition per decision

第 1 版的预约被取消，原编号在第 3 版重新使用。要求第 1 版的迟到取消原本就会失败，但再附一个第 3 版条件，旧宿主会按最后一个条件删除替换后的预约。现在[提交或查询](README.zh-CN.md#只修改刚刚查看的版本)时只能指定一个条件。44 项额外核对中，18 次重复条件和 16 次条件不符均无写入，8 次历史查询或条件匹配返回原件，2 次在核对后只带第 3 版条件成功提交。

After a booking ID was reused at revision 3, a delayed cancellation for revision 1 failed as intended. Adding a second condition for revision 3 used to cancel the replacement. [Submissions and lookups](README.md#act-on-the-revision-you-reviewed) now reject repeated conditions. In 44 additional checks, all 18 repeated conditions and 16 mismatches left the database unchanged. Eight history or matching lookups returned the original answers and two corrected submissions used only the approved condition.

## 写入前核对状态 / Check state before commit

两个能通过静态检查的程序分别将整数保存为文本、将订单保存为只有编号的记录。首次请求成功，重启后原请求号也能读回成功回执，新请求却无法读取状态。[复用字段检查](README.zh-CN.md#写入前检查下一次要读取的字段)让两者都在首次写入前停止。另将 20 个候选字段交给旧版程序实际读回，8 个可读的全部通过，12 个不可读的全部拒绝且位置一致。旧版建库的预约经升级和回退仍能重放，回退后旧版继续拒绝重复预约。

在已打开的本地库上用新旧宿主及各自程序交替两批，每批每种输入六对。从提交到核对结果，含启动 Mica 和写入事务。预约的配对中位分别少 199.5 和多 72 微秒，32 行需补默认数量的订单分别多 157 和 4 微秒。未见稳定提速。未测线上服务和真实 Agent。

Two programs committed unreadable state. One saved an integer as text and one omitted a required quantity. Both replayed success after restart and blocked a new request. [Field reuse checks](README.md#check-a-field-before-saving-it) now stop both before commit. Of 20 more fields fed back to the previous build, all eight readable values passed and all 12 failures matched the prior reader's location. A booking survived upgrade and rollback with its receipt and conflict rule intact.

Two batches of six alternating pairs per input measured submission through verification on open stores, including Mica startup and commit. Median paired booking time fell by 199.5 µs then rose by 72 µs. For 32 order lines needing a default quantity, it rose by 157 and 4 µs. There was no consistent speedup. Service and Agent performance remain unmeasured.

## 事务回执的整数精度 / Integer precision in receipts

用 Python 将 JSON 整数读成双精度浮点数，模拟只支持这种数字的客户端。两笔各自安全的金额合计为 9007199254740993，读回时少一，恰好落到限额上。相邻的两个大序号也被读成了同一个数。[按字段读取精确整数](README.zh-CN.md#精确交付累计金额)后，两次判断都与独立整数计算一致。额外 45 次核对包括 11 组与 Rust 输出的对照和 4 次交错核对。新请求的响应加引号后恰好 65,536 字节可提交，多一字节会拒绝，状态和回执均不写入。

每种输入交替六组，比较同一 Python 宿主开启和关闭转换。单笔超宽结果和含 65 个超宽整数的结果分别增加 2 和 130 字节。保持连接读回回执，配对中位分别多用 12 和 24 微秒。首次提交含启动 Mica、提交和解码，配对中位分别多用 33.5 和少用 3 微秒。未测真实客户端或 Agent 成本。

A simulated binary64 reader missed an overrun by one unit and merged two consecutive sequence numbers. With [quoted delivery](README.md#deliver-exact-totals) and exact decoding, both decisions matched an independent reference. The 45 additional checks included 11 comparisons with Rust output and four interleaving checks. A 65,536-byte quoted response committed. One more byte prevented both writes.

Across six alternating sets per input, quoting one or 65 wide integers added 2 or 130 bytes. Median paired overhead for receipt lookup on an open connection was 12 or 24 µs. First submission including Mica startup, commit and decoding took 33.5 µs more or 3 µs less. These small samples establish no general speed advantage. Real clients and Agent costs remain unmeasured.

## 输入错误的位置 / Input error locations

同样把整数写成布尔值时，原有报告无法区分审核程序的两个字段，也无法区分两笔预约的四个时间位置。[输入路径](README.zh-CN.md#定位无效输入)在错误返回时由已知字段和下标组成。对照[上一份工具链清单](https://github.com/coderneme/mica/blob/7327d3437834580a68658b42aa736b53b28bf680/docs/apps/results/current-freeze.json)，36 项输入错误保留了原诊断并补充路径，另外 17 项成功、拒绝和预算检查的输出与退出状态不变。

在同一台机器上交替两批，每种情况每批八对，计入启动、运行和结果核对。两笔操作的请求配对中位多用 23、14 微秒，72 笔操作少用 67、86 微秒，末项错误时分别少用 12 和多用 32 微秒。可执行文件增大 16,544 字节。样本有限，未测实际 Agent 修复率。

[Input paths](README.md#locate-invalid-input) distinguished six previously ambiguous input positions. All 36 input errors retained their existing diagnostic fields, and 17 other outcomes matched byte for byte. Paired timings were mixed, with a small increase for short valid requests. The current CLI is 16,544 bytes larger on this build.

[事务宿主](README.zh-CN.md#定位无效输入)对照了建库、提交和升级中的 22 次拒绝。14 次输入错误在外层多出路径，每次增加 26 至 46 字节，原消息和核验快照不变。另 8 次业务或宿主拒绝没有新增路径。失败不占用新的请求号。另用一款处理明细列表的程序验证了数组位置和已有状态与候选类型不兼容的情况。

In 14 of 22 refusals the [transaction host](README.md#locate-invalid-input) exposed a path without requiring the caller to decode a nested diagnostic. The host now decodes the application error and repeats the path in the outer response. The remaining eight refusals had no input path. No reduction in overall runtime or model cost was measured.

## 核准实际执行的文件 / Reviewing the deployed files

等长改动可以让计费结果从 8 变成 0、构建审核从复核变成拆分、预约从拒绝冲突变成重复订入。三组静态检查报告均未变化。[示例宿主](README.zh-CN.md#只运行核准过的文件)复用已有部署身份，在交付输入或新建库前拒绝不符的内容。核准原规则建库后，两笔重叠预约产生一条有效预约和两份回执，状态版本为 1。Rust 工具链、业务规则和已有库格式保持不变。

对构建审核、批量预约各轮换六种执行顺序。核准值已备好，计到收到并核对结果。直接运行未核对部署的 CLI 中位用时分别为 5.00、4.28 毫秒。每次启动 Python 宿主并核对部署为 59.57、55.46 毫秒。复用 Python 进程并逐次暂存核对为 6.81、6.86 毫秒。未计入人工审核，样本仅用于说明本地开销。

[Reviewing the deployed files](README.md#run-the-files-you-reviewed) caught three edits that preserved the static report. The optional host path costs more. Across six orders per application, the two median times were 55–60 ms with a fresh Python host, about 7 ms with an existing interpreter and 4–5 ms for direct execution without deployment checks. These measurements exclude approval and model costs.

对两个可核验的预约入口，原来负数和文本间隔都能建库，四次首次预约均失败。使用 [init --check](README.zh-CN.md#建库前核对初始配置) 后，14 次核对中的 10 个无效配置在建库前被拒绝，4 个有效配置均可建库、预约和重放。另一个应用返回兼容却试图写入初始记录，也被拒绝。两种入口各交替六对，从启动宿主到读回第 0 版与空回执，核验的配对中位开销分别为 5.63 和 4.40 毫秒。

[Initial review](README.md#review-the-initial-configuration) rejected ten invalid configurations before store creation. All four valid cases supported the first reservation and its replay. The extra application invocation cost a median 5.63 ms for plain bookings and 4.40 ms for tickets across six local pairs each.

## 同一份规则供多个入口使用 / Sharing a rule across entry points

[显式选择模块](README.zh-CN.md#跨应用共用模块)省去了把导入文件复制到入口目录这一步。一个最小例子中，沿用旧副本会返回 4，指定新规则后返回 8。对四个应用入口做了 48 项对照，显式选择与旧版手工放入正确文件的结果一致，包含权限、输入和预算拒绝。两个已有数据库分别验证了升级、重放和回退。事务宿主仍核对部署身份。

对预约核验入口，依次运行检查、上下文、影响分析和测试，计到宿主解码完成。两批各六轮交替测量。与每轮重新复制四个文件相比，直接选择在 12 轮都更快，两批配对中位节省 1.091 和 0.860 毫秒。与已备好文件的目录相比，只有 4 轮更快，中位多用 0.183 和 0.072 毫秒。本机构建的 CLI 增大 16,640 字节。未测模型成本。

[Explicit module selection](README.md#share-modules-across-applications) changed three Rust files since the [previous manifest](https://github.com/coderneme/mica/blob/e5ea376d183b247c448a1efda647942e8079a64d/docs/apps/results/current-freeze.json). Replay uses the [current toolchain](results/current-freeze.json) for both policies. All 48 comparisons matched the earlier CLI with the intended sources in place. Selecting files directly saved time in all 12 local runs that included copying, but only four against a prepared directory. Keep the reviewed files fixed between commands.

## 定位规则冲突 / Locating a rejection

三条有效预约中，冲突可能出现在第 1、2 条，第 1、3 条或第 2、3 条。原版对这三种输入返回完全相同的 `E_REJECT`。新版[预约核验](../../examples/transactions/checked/main.mica)在候选规则拒绝后复用 `conflicts` 找到第一对，报告从 1 开始的两个位置。只在拒绝路径查找。另一项金额累计检查报告首个越限行号和精确累计值。两种诊断都由 Mica 代码明确选取整数字段。

在[端到端检查](../../tests/apps/e2e.py)中，取消一条无关记录后，原来的第 2、3 条移动到了第 1、2 条。两次拒绝均未改写数据库。另一项交错检查在读取第 2 版后提交取消，原诊断仍指向第 2 版，重新预览第 3 版通过。四条预约的 24 种保存顺序分别取 3 个间隔，独立对照确认 24 组可保留、48 组冲突且位置相符。

这次修改了应用前端和求值器，不能计为仅修改应用。字段读取只复制被选中的字段，仍对原记录计费。审核、预约和核验程序在源码、输入、输出、步数和深度的边界与少一单位处都和旧引擎一致。原开发版和合并版清单继续保留，`python3 tests/apps/replay.py` 现在对照[当前工具链](results/current-freeze.json)，仍用原有两套应用、固定答案和错误码。

The optional [integer details](README.md#locate-a-rejected-record) on `fail` required a language change. The checked booking entry identifies one conflicting pair in the reviewed snapshot. A separate example reports the first row over a limit and its exact running total. Both use the same diagnostic contract. Replay verifies the current source manifest and runs the original policies on one executable.

## 可复核的提交

| 阶段 | 公开提交 | 实际变化 |
| --- | --- | --- |
| 基线 | `f57a14c668ac51e825480ddacd7264ba86f6a7c8` | 0.23.0，干净工作树。旧 CLI 拒绝 app，原审核例仍可运行 |
| 冻结 | `48fba5eb55704fadbbf1e5e527e1a3448918d1bb` | 独立前端、通用求值器、两款固定规则应用、检查器和对照 |
| 审核上限 | `89f80c10c2106e1bfec655afcad3e13b80cbc414` | 两份 .mica，增加 20 行，删除 6 行 |
| 预约间隔 | `f075da9e4dd0999ece5bfc6ceae1f2680a3f8a12` | 四份 .mica，增加 36 行，删除 10 行 |

[冻结清单](results/freeze.json) 覆盖 Rust 源码、构建配置、依赖锁、适配器、检查器、对照和可执行文件。两次变更后均执行 `python3 tests/apps/measure.py freeze | cmp - target/app-audit/freeze.json` 与首次留存的清单比较，一致。默认发布配置 CLI 的 SHA-256 为 `e34fea8a065aaa5a0408605c30b9e93e146c39f3883ef6fc14f1245711156961`。这是开发分支一次构建的身份。文档、快照、兼容回放与评测工具在两个变更区间外单独交付。包含 Git 历史时可复查以下范围。

```sh
git diff --stat 48fba5e 89f80c1
git diff --stat 89f80c1 f075da9
python3 tests/apps/check.py scope 48fba5e 89f80c1 examples/apps/decision
python3 tests/apps/check.py scope 89f80c1 f075da9 examples/apps/booking
python3 tests/apps/check.py scope 48fba5e f075da9 examples/apps/decision examples/apps/booking
```

源码包也带有[初版审核](../../tests/apps/before/decision/main.mica)、[初版预约](../../tests/apps/before/booking/main.mica)、[新版审核](../../examples/apps/decision/main.mica)、[新版预约](../../examples/apps/booking/main.mica) 和 [Python 初版](../../tests/apps/reference_base.py)、[Python 变更版](../../tests/apps/reference.py)。`python3 tests/apps/replay.py` 使用同一份二进制重放两版和独立预期。

## 原开发分支的运行和反例

| 验收 | 结果 |
| --- | --- |
| 原例 | `cargo run --offline --locked --release --example decision` 依次为 clear、review、split。原样例未改 |
| 基础 | [Mica 与 Python 各 14/14](results/base.json)。[应用测试](results/base-tests.jsonl) 共 8 项 |
| 变更前 | 新增用例 [1/9](results/before-changes.log)。D11 因未知字段拒绝，尚未实现上限校验 |
| 审核 | [首次静态失败](results/decision-red.json) 后，审核 11/11。两个合格文件，默认 split，配置 2 变为 review。连同基础预约共 [18/18](results/decision-stage.json) |
| 预约 | [缺少 gap](results/booking-red.json) 后改动入口、规则和状态。签名变更暴露 [旧调用少一个参数](results/booking-impact-red.json)。修正两处测试调用后，先订早场和先订晚场、恰好等于下限、取消后重订均通过 |
| 最终 | [Mica 与 Python 各 23/23](results/final.json)，含 14 项原行为和 9 项变更。原包黑盒检查器也为 23/23。[审核测试](results/decision-tests.json) 5 项，[预约测试](results/booking-tests.json) 9 项 |
| 局部维护 | [签名和依赖](results/context.json)、[展开正文](results/expanded.json)、[受影响测试](results/impact.json)。加入约 19 KB 的不相关模块，默认上下文未包含它。把房间比较替换为 true 后，完整测试拒绝错误版本 |
| 失败交付 | [诊断样本](results/diagnostics.json) 中 D07 在第七行拒交，D11 由应用明确拒绝零上限。未授权 stdin、文件、网络、进程和模型都无法执行。超预算、类型不符、未定义名、重复输入字段、溢出均拒交 |
| 预算 | 最小双倍函数在深度 2、7 步、1 字节输入、2 字节输出及精确源码大小时通过。逐项减一均失败。失败无 stdout。profile 只用于确定边界 |
| 兼容 | [基线和最终日常结果](results/daily.json) 均通过 266 项 Rust 和 204 项宿主检查。另用[跨版本回放](results/compat.json)确认基线创建的等待任务删除临时原件后可恢复。重复答复不会重写，冲突被拒绝，旧版可读回已提交答案 |

## 实际执行命令

在有依赖缓存的检出目录中运行。最后一条单独构建基线，需要本地 Git 历史。原有日常集合按名称选择，因此新测试另行运行。

```sh
export CARGO_NET_OFFLINE=true CARGO_BUILD_JOBS=4 RUST_TEST_THREADS=4
sh scripts/verify.sh source
cargo build --offline --locked --release -p mica-runtime --lib --no-default-features
cargo build --offline --locked --release --example control
python3 tests/apps/e2e.py
python3 tests/apps/check.py run -- python3 tests/apps/adapter.py
python3 tests/apps/check.py run -- python3 tests/apps/reference.py
python3 tests/apps/replay.py
python3 tests/apps/score_test.py
python3 tests/apps/score.py
python3 tests/apps/compat.py
```

全部通过。端到端脚本包含 7 组测试，计量脚本另有 2 组离线算术自测。未运行扩展套件、第三方语言横评、真实模型、付费服务或真实业务负载。

## 时间与未测项

每个公开用例启动新进程。首次采集 23 项合计 Mica 162.94 ms、Python 705.88 ms。[另一次回放](results/replay.json) 为 232.00 和 1,097.47 ms。两次结果均计入请求编码、进程启动、执行和核验，排除构建、编写、工具学习、人工修正和模型等待。两种语言的解释器与启动路径不同，样本太少，不能用来预测完整变更成本。真实 Agent 的首次正确率、修复率、读写 Token、费用、介入次数与交付总时间均[未测](results/agent.json)。

## 独立请求的失败与修复

[两次独立请求](results/independent.json) 对同一房间和时段都返回 booked。普通批量程序每次从空状态开始，继续保留这个行为。现在可以选择[本地事务宿主](README.zh-CN.md#跨进程共用一个预约簿)。[新入口](../../examples/transactions/main.mica)复用同一套预约规则和状态函数。原来的两次应用变更、合并版清单和 Rust 工具链没有改动。

运行 `python3 tests/apps/e2e.py` 可复核 28 组应用检查、10 组部署、输入诊断与初始配置检查、21 组事务检查、13 组预约序号和核验检查、28 组部署切换与迁移检查。交错测试在选定步骤启动另一个独立进程，等其提交后继续。使用实际 Mica 结果和两个独立数据库连接。

全量检查可选 `python3 tests/apps/e2e.py --parallel`。三个进程各先运行一项耗时较长的检查，剩余项目按发现顺序轮流分配，本次分别为 34、33、33 项。单项内部的进程重启、交错步骤和临时数据库保持独立。与串行逐项核对测试名和结果，100 项无缺漏或重复。下列计时和反例采集时是 57 项，每个进程 19 项。用当时的测试检查 `e0023b0` 的预约应用，保留了两条缺少冲突详情的错误和一条应用测试名单不符的失败，整组非零退出。

用已构建的工作树交替执行两对。整轮从日常 `verify.sh source` 开始，接着运行端到端检查和 `replay.py`，包括核对结果的时间。没有计入打包、干净重建、手册和远端核对。

| 同机检查 | 串行 1 | 并行 1 | 并行 2 | 串行 2 |
| --- | ---: | ---: | ---: | ---: |
| 整轮墙钟，秒 | 34.76 | 18.01 | 17.96 | 34.61 |
| 端到端检查墙钟，秒 | 27.67 | 10.88 | 10.86 | 27.64 |
| 端到端检查 CPU，秒 | 26.36 | 28.91 | 28.71 | 26.62 |

The optional `--parallel` run saved about 16.7 seconds per local verification cycle in these two pairs. It used more CPU. The end-to-end command's single peak RSS reading from `wait4` was 40–41 MiB in each run. Combined memory across workers was not measured. The default serial command and individual test selectors are unchanged.

| 场景 | 核对结果 |
| --- | --- |
| 同房间同一时段 | 两个初始判断都是 booked。先提交的一笔生效，另一笔重算为 conflict，状态版本为 1 |
| 不同房间 | 后提交的一笔重算后仍为 booked，保留两笔预约，状态版本为 2 |
| 同号请求先提交 | 相同输入返回原答复，后到连接没有写入。不同输入被拒绝，首笔不变 |
| 取消与重试 | 取消后新请求可重订。重放旧成功或旧冲突均返回原答复，当前状态和回执原样保留 |
| 配置与拒绝 | 保留最短间隔。无效区间只留拒绝回执。未知操作、重复字段和部署变化均未改变状态或回执 |
| 跨应用 | 另一份 Mica 程序用同一宿主累计整数。9,007,199,254,740,993 原样保存，溢出无提交，原请求号可用于随后有效输入 |

另用没有 CLI 和应用源码的独立目录运行只读 `receipt` 查询。取消后能按原请求号和字节读回预约时的答复，未知号或不同字节被拒绝，数据库内容逐字节不变。跨构建复核中，`submit` 仍拒绝不同部署，`receipt` 返回原结果。这一步只读回历史决定。

The [local host](README.md#one-booking-across-processes) keeps state and a byte-exact receipt in one SQLite transaction. The 100 end-to-end groups include 28 application checks, 10 deployment, input diagnostic and initialization checks, 21 transaction and receipt checks, 13 booking ticket and review checks and 28 deployment and migration checks. Controlled interleavings cover stale writes and retries. Load, interruption during a write, remote services and delivery to third parties remain untested.

## 保留状态的部署切换 / State-preserving upgrades

两笔相邻预约在间隔为零时都能订到。间隔改为 15 分钟后，单独查询两笔仍会返回 present。[新版入口](../../examples/transactions/checked/main.mica)用候选规则重放有效预约。一笔冲突就拒绝整个切换。宿主还会拒绝缺失记录、改写记录、错误的返回标记和过期核准。独立核对 4 个间隔、5 种时间差、同房与不同房、先早与先晚的组合，共 64 组可保留，16 组发生冲突。结果与 Python 参考和直接比较时间差一致。这些合成数据没有衡量 Agent 的生成效果。

`python3 tests/apps/e2e.py Upgrades` 覆盖以下情况。

- 两个预约相邻、间隔恰好足够、缩短营业时间、空状态和新旧配置。改动目标模块、数据库路径或检查请求会使旧核准失效。
- 在核准检查和写入之间产生一条只读查询回执，旧核准也会失效。在旧部署求值后切换程序或只改间隔，不沿用旧判断。若新程序先提交同号结果，旧程序不能据此放行。
- 立即回退恢复前一部署，版本号向前推进。重放先前请求不写入。即使只新增一条冲突回执也会拒绝回退。

The [walkthrough](README.md#change-a-policy-without-losing-bookings) uses one live store. Preview and application both validate the candidate against the current state. Deployment changes advance the revision without changing any booking or original receipt. The previous snapshot supports a single immediate rollback. Incompatible records require a separate decision by the host.

## 切换答复丢失 / Lost change responses

在 `c3de13b` 上，整份替换配置或只设置间隔都能得到相同的目标字节。分别让两份核准先提交，数据库各表内容完全相同。两份核准重试都报告部署已生效，无法区分谁提交成功。[变更回执](README.zh-CN.md#找回升级或回退的答复)将原答复和生效的核准值一起保存。过期、未提交或只预览的操作没有回执。

16 种组合共核对 64 项，覆盖两种宿主上下文、两种提交顺序、不同检查原文或不同配置操作，以及新应用请求是否已阻止回退。另用旧宿主和新宿主交替写入、重放和回退，8 项核对均通过。没有推断旧核准是否生效。

已有 Python 进程内交替测量 8 对升级、立即回退和核对原预约回执的完整流程，包含两次预览和两次提交。保存变更回执后有 3 对更快，配对中位墙钟多 0.159 ms，CPU 多 0.109 ms。每个新建样例库多占 4 KiB。另测只读开库查询并核对原升级答复，中位 0.100 ms。未测长期增长和真实部署负载。

The [change receipt](README.md#recover-a-lost-upgrade-or-rollback-response) identifies the approved transition even after a later rollback. The tests distinguish concurrent approvals for identical target bytes, confirm the original response across a migration and isolate application request IDs from approvals. Older hosts leave gaps in this history.

## 迟到的取消请求 / Delayed cancellations

第 1 版订下预约。另一方在第 2 版取消，第 3 版用同一 ID 订了不同房间。原取消请求首次到达时，或在第 1 版求值后自动重算时，都能删除新预约。请求号去重只覆盖已有回执。

[指定已查看的版本](README.zh-CN.md#只修改刚刚查看的版本)后，两种交错均保留第 3 版，旧请求不写回执。使用当前版本核准取消后，即使 ID 再次被复用，用相同条件重试仍返回原答复。并发提交两份第 0 版的同号同内容请求，只有一份落库。省略或替换已提交的版本条件会失败。

[Conditional submission](README.md#act-on-the-revision-you-reviewed) checks the whole store revision before evaluating a new request. Matching retries return the original receipt. A write elsewhere in the same store can require another review.

## 区分两次相同的预约 / Distinguishing identical bookings

第 1 版查到 A 的预约后，分别执行两种操作。第一种订下 B 再取消 B。第二种取消 A，再用完全相同的内容重订 A。原入口两次都到第 3 版，状态字节和查询答复相同。按版本拦截会要求两者都重新确认，按 ID 取消则会误删第二种情况的新预约。

[按笔发号](README.zh-CN.md#只取消核对过的那笔预约)只改变 Mica 应用。有效预约和已发最大序号一起保存，最后一笔取消后仍保留序号。发到 9,007,199,254,740,991 后拒绝新预约。宿主、引擎和原有入口不变。独立 Python 对照在 3 种间隔下逐次核对 84 次操作的状态、版本和回执，包含 15 次过期或不匹配的序号和 9 次重放。

两批各 6 对合成工作流，第二批反转顺序。每轮用一个 Python 进程，从首次预约到最终状态核对，逐次打开连接、核验部署并调用 CLI。记录配对耗时差的中位数，正值表示按笔发号较慢。建库和人的确认时间另计，未测。无关变更后，版本方案用独立预期模拟重新确认，再次查询并提交。只看到 `present` 不能自动批准。

| 场景 | 提交次数，版本 → 序号 | 第一批 | 第二批 |
| --- | --- | --- | --- |
| 无干扰 | 3 → 3 | +0.58 ms | +1.25 ms |
| 其他房间订后取消 | 7 → 5 | −11.49 ms | −10.44 ms |
| 原样重订，拒绝旧取消 | 5 → 5 | +6.59 ms | +4.55 ms |

The [ticket example](README.md#cancel-the-booking-you-reviewed) saves two calls after unrelated changes. It also stores more data. In the three cases above, request and response bytes in receipts grew by 181, 257 and 259 bytes respectively. The whole-store check can reject a stale request before starting Mica. Tickets require application evaluation. The example assumes one continuous store with fixed rules. It does not migrate existing calendars or provide access control.

## 核对取消时的规则 / Reviewing the active policy

最短间隔从 5 分钟改为 10 分钟后，原预约和序号都能保留。只带序号的旧取消仍可能生效。[新入口](README.zh-CN.md#更换规则后重新核对预约)要求取消时带上核对过的程序和配置摘要。原回执仍能重放。新的查询会给出当前摘要。预约逻辑已抽到共享模块，早期两文件入口的计时只描述当时的实现。

- 用 `77a6af3` 的宿主和两份原程序建库。切到可核验入口后，旧回执字节不变。回退后原宿主再次读取，随后重新切换。旧取消、过期核准和普通请求伪装的核验均被拒绝。
- 70 组独立检查中 45 组保留状态，16 组时间冲突，另 9 组含非法序号、重复 ID、错误记录或无效配置。更换模块或只改变配置空白也会要求重新核对。恢复相同部署和配置会恢复原摘要。
- 固定部署时，比较两个共用预约模块的入口。无干扰、无关房间变动和原样重订各测 6 对，带核验入口从首次预约到最终状态核对的配对中位分别慢 0.49、0.71 和 0.46 ms。三种情形的回执请求和答复分别多 312、546、390 字节。未测真实负载、人的确认时间和模型成本。

The [checked ticket entry](README.md#review-tickets-under-a-new-policy) requires a fresh decision after a change of rules. The host separates a normal reply, including the literal text `"compatible"`, from a review with no replies. A successful review still needs an independently approved transition. The plain entry keeps the existing request and response format.

## 核验时定位预约序号 / Conflicting tickets

在 `e0023b0` 上，第 4 号预约分别与第 1、2、3 号冲突，三次都只报告 `conflict`。新增查询会让立即回退失效。[核验入口](README.zh-CN.md#预览时找到冲突的预约序号)复用现有 `fail` 详情和 `conflicts`，仅在拒绝时查找第一对冲突序号。宿主和引擎保持不变。

64 组独立预期包含 32 组冲突、24 组兼容和 8 组其他拒绝。覆盖同一预约与多笔冲突、取消后序号不连续和最大允许序号。三种旧库都能核准切换、原样重放、拒绝旧摘要并立即回退。2、8、16 笔兼容预约的执行步数和调用深度保持不变。加载源码增加 503 字节。已有 Python 进程每次选取模块并预览 8 笔，兼容和冲突各交替 8 对，各有 4 对更快，配对中位分别少 17.5 微秒和多 29.5 微秒。

The [ticket review](README.md#identify-conflicting-tickets-during-review) identifies one pair in the reviewed snapshot. It exposes only two ticket numbers. The original unticketed example still reports positions. The change requires a new application approval. The timings do not establish a speedup.

## 选错预约簿 / Cancelling in the wrong store

两个库运行相同规则，版本号、预约 ID 和序号都相同。在 `ea24e8d` 查看第一个库的 A 房间后，误投到第二个库的请求可以取消 B 房间。只核对路径仍会误取消原路径新建的预约。新上下文同时核对路径和库内标识。旧版库经预览、核准、回退再切换，原状态和回执字节保持一致。普通入口没有增加表。

相同的 18 对合成流程中，新上下文每个库多占 4 KiB，回执长度相同。从首次预约到验毕，三类配对中位分别为 −0.04、+0.05、+1.17 ms。计入 Python 启动和建库分别为 +0.70、+0.42、+0.63 ms。样本不足以外推。用旧备份重新发号的反例仍能在原路径误取消，在[新路径恢复](README.zh-CN.md#搬移或恢复带序号的预约簿)时旧取消被拒绝。

The checked entry refused a cancellation in another store, in a moved copy and in a new database at a reused path. A backup can reproduce both the stored identity and prior ticket numbers. [Use a fresh recovery path](README.md#move-or-restore-a-ticket-store) and reconcile outstanding requests before resuming writes.

## 缺失回执 / Missing receipts

原库中 B 房间已有人预约，第二笔请求得到 `conflict`。恢复到两笔预约之前的副本后，同一请求会得到 `booked`。原请求与恢复库恰好都在第 3 版，版本条件也能通过。只读查询能指出回执缺失，不能推断原决定。

[恢复时指定新标识](README.zh-CN.md#备份里查不到回执时)后，旧请求没有当前摘要就会在预约前停止。只有核验入口的 Mica 应用和相应测试需要改变。宿主、引擎和数据库结构沿用原版。用 `05b88a3` 的原程序建库，在旧请求求值后切换，未提交的旧提案不能跨过切换。已提交的回执仍可重放。核准回退、重新启用和使用新摘要预约均通过。

独立复核 72 组成功、冲突、缺失回执和字节变化的组合。12 组重放，42 组请求不匹配，6 组版本不符，4 组摘要过期，2 组缺少必要摘要，6 组正常新建。Mica 的分组统计与逐项复算一致。

同一个 Python 进程核对 8 对缺失回执，只读查询中位 0.11 ms，提交后被应用拒绝中位 7.57 ms。另测 6 对工作流，每组 6 笔独立获准的新预约，所有房间不同。若决定只依赖相同部署和规则，复用一次查询返回的摘要可少 5 次查询，从首次查询到核对最终状态的配对中位节省 44.11 ms。依赖当前状态的决定仍须单独核对。没有计入人工确认和恢复历史的时间。

The [recovery example](README.md#when-the-backup-has-no-receipt) demonstrates a lost decision with a closed synthetic store. A fresh recovery ID changes the configuration digest and requires a matching contract for bookings. It cannot establish which decisions are missing or guarantee delivery to another system. Keep the original receipts and reconcile before resuming writes.

## 只修改一个配置字段 / Change one setting

恢复后只想调整间隔，整份替换成 `{"gap":10}` 会漏掉恢复标识，让先前被拒的无摘要预约成功。把构建审核接到同一宿主上也复现了问题。只提交新的最小字节数会让复核上限从 2 退回 1，两项命中从复核变成拆分。[单字段更新](README.zh-CN.md#只改预约间隔)保留了两种独立约束。整份替换仍可经核准主动移除字段。

独立核对 52 组，其中 12 组保留恢复标识、12 组精确回退、8 组拒绝无效值、4 组没有实际变化、4 组新增字段、12 组构建审核。已有 Python 进程中交替预览相同目标配置，单字段更新在 9 对中有 4 对更快，配对中位耗时多 56 微秒。未测人工核对成本。

The [field update](README.md#change-just-the-gap) preserves the recovery ID when changing the gap and the review limit when changing a build threshold. The tests also cover escaped keys, a nested integer above 2⁵³, a mutable input buffer and stale approval. Re-encoding the record would turn `-0` into `0`. Passing the value token through to Mica preserves its input error.

## 显式状态迁移 / Explicit state migration

[给旧预约补上人数](README.zh-CN.md#给旧预约补上人数)会改变序列化后的记录。默认升级继续拒绝这种变化。`--migrate-state` 要求宿主独立指定完整旧状态和完整目标的 SHA-256。审批绑定两者。仅在迁移升级时，预览和提交各多做一次 Mica 核验，验证应用能原样读回新状态。程序、配置、状态和回退点在同一事务内变更。现有表结构保持不变。

四组检查覆盖补充默认人数、精确回退、新回执阻止过期操作、重复转换错误和核验期间发生的独立取消。取消提交后，原提案不能覆盖空出的时段。历史重试保留原答复。原请求号改带新字段会被拒绝。超宽整数追加程序第一次输出符合预期，第二次重复追加，宿主拒绝提交。

The [migration example](README.md#add-a-seat-count-to-existing-bookings) requires a reviewed pair of digests and a separate approval. The old application can resume with its original state only before a new application receipt. The host retains one return point. A migration that needs an external write, multiple databases or an application unable to decode the original state is outside this example.

## 复用输入缓冲区 / Reused buffers

常驻 Python 调用者可能把同一块缓冲区用于下一条消息。原宿主可能按预约请求求值，却将随后写入缓冲区的取消请求与预约成功的答复一起保存。配置也可能在检查后改变。四个回归检查覆盖提交、历史回执查询、初始化以及升级时的配置和检查请求。每项操作在交接前固定原字节，不通过重新编码 JSON 来判等。

The [Python example](README.md#use-an-existing-python-process) shares one interpreter across six requests. Each call rechecks the deployment and uses its own connection. A mutable buffer reused while a call is running cannot change the bytes already captured for that call.

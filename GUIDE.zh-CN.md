[项目首页](README.zh-CN.md) · [English](GUIDE.md) · **中文手册**　 / 　[快速上手](#快速上手) · [运行原理](#运行原理) · [接入 Agent](#接入-agent) · [性能实测](#性能实测) · [磁盘预算](#磁盘预算) · [路线图](#路线图)

# Mica

Mica 是一门给 Agent 写的小型脚本语言。给它一份逐行排列的 JSON 数据和几行脚本。它先检查类型，再读一遍输入，输出一份简短的答案。任务需要等人或模型判断时，可以保存进度，释放执行槽。

**v0.23.0** · 实验阶段 · [Rust 进程内调用](#在-rust-进程内运行) · 本地 CLI 和 MCP 标准输入输出 · 无需 API 密钥

**哪类文件最占空间？** [构建清单](examples/files.jsonl)里，JavaScript 文件数量最多。用[两行 Mica](examples/size-short.mica) 先选出至少 1 KiB 的文件，再按扩展名累计字节数，取前三名。

```text
jsonl.at_least(.bytes, 1024)
jsonl.sum_by(.extension, .bytes, 3)
```

| 输入 | 文件数最多 | 总字节数最多 |
| --- | --- | --- |
| [原始构建清单](examples/files.jsonl) | js 两个 | **map · 8,192** |
| [一个 JS 文件增大 4 KiB](examples/files-grown.jsonl) | js 两个 | **js · 10,240** |

两份输入的[计数报告](examples/files.mica)完全相同，都是 196 字节。求和能看出差别。换掉字段和门槛，同样两行还能汇总[工具用量](examples/usage.jsonl)或[测试耗时](examples/ci.jsonl)。

**源码开发版 · 应用模式**　从 [构建审核](examples/apps/decision/main.mica) 或 [预约簿](examples/apps/booking/main.mica) 开始。从源码构建后可使用独立的 `mica app` 入口，普通脚本和已发布版本沿用原有接口。[运行、检查和修改两个应用](docs/apps/README.zh-CN.md)。用 `--module FILE` 逐个选择文件，即可[跨应用共用模块](docs/apps/README.zh-CN.md#跨应用共用模块)。[跨请求保存预约](docs/apps/README.zh-CN.md#跨进程共用一个预约簿)，[核对新规则并定位冲突](docs/apps/README.zh-CN.md#保留预约并更换规则)。 应用可用 [`fail` 的整数详情](docs/apps/README.zh-CN.md#指出需要修正的记录)标明需要复核的记录。

从仓库根目录构建后，先运行 `./target/release/mica app check examples/apps/booking/main.mica --allow stdin`。加上 `--expand` 可以查看入口类型和哪些字段有默认值。编译器检查时不读取业务输入，也能核对未执行分支中的[文本和整数查询参数](docs/apps/README.zh-CN.md#同时按文本编号和整数阈值匹配)。判断有无服务达到告警门槛时，直接[统计达标组数](docs/apps/README.zh-CN.md#统计达标组数)。运行时可通过[输入路径](docs/apps/README.zh-CN.md#定位无效输入)定位错误字段和列表项。用 [--reuse-field](docs/apps/README.zh-CN.md#写入前检查下一次要读取的字段) 检查准备交给下一次请求的返回字段。执行时宿主再次授权。本地应用没有文件、网络、进程、模型或等待任务接口。

用 `app context` 读取签名和关联测试，用 `app test` 运行完整测试。函数或记录改名后，用旧名[找出仍需修改的引用](docs/apps/README.zh-CN.md#改名后找出旧引用)。测试返回假时，可从 `condition` 定位条件。若记录或列表的 `==` 比较失败，`difference_path` 指出两边第一处不同的字段或下标。可用 `--suite FILE` 在[升级前验证新请求](docs/apps/README.zh-CN.md#升级前验证新请求)。报错时先核对 `review`，避免把测试冲突当成库中冲突。

本地宿主会在建库前核对所选事务模式。两个库可能有相同的规则和版本号，请在[排队前核对目标库](docs/apps/README.zh-CN.md#排队前核对目标库)。升级或回退时请核准实际使用的库，即使在原路径新建也要重新核准。可以[核对规则](docs/apps/README.zh-CN.md#按已审阅的规则提交)、[按全库版本提交](docs/apps/README.zh-CN.md#只修改刚刚查看的版本)，也可以[只取消核对过的那笔预约](docs/apps/README.zh-CN.md#只取消核对过的那笔预约)。[更换规则后重新核对预约](docs/apps/README.zh-CN.md#更换规则后重新核对预约)，[恢复备份时核对缺失的回执](docs/apps/README.zh-CN.md#备份里查不到回执时)。[显式迁移已有预约并核对回退](docs/apps/README.zh-CN.md#给旧预约补上人数)，或用独立 Mica 程序[给已有预约编号](docs/apps/README.zh-CN.md#给已有预约编号)。[只读核对重试条件](docs/apps/README.zh-CN.md#只读核对重试条件)。[重试时保留额度拒绝](docs/apps/README.zh-CN.md#重试时保留额度拒绝)，也可以[按笔归还额度](docs/apps/README.zh-CN.md#按笔归还额度)。[恢复额度账本](docs/apps/README.zh-CN.md#恢复额度账本)后，先核对历史再开放写入。可以[查看当前状态并保留回退机会](docs/apps/README.zh-CN.md#查看当前状态并保留回退机会)。

用[一次请求改期或调额](docs/apps/README.zh-CN.md#一次请求改期或调额)，变更失败时保留原记录。[变更记录和离线复核](docs/apps/report.md)。

## 快速上手

执行 `git clone https://github.com/coderneme/mica.git`，进入 `mica` 目录后运行。构建需要 Unix 环境、Rust 1.89 及以上版本、Cargo 和用于编译内置 SQLite 的 C 编译器。Cargo 需要依赖缓存或下载依赖的网络访问。默认 CLI 自带 SQLite，也可以[使用系统 SQLite](#使用系统-sqlite)。重放演示使用 Python 3.10 及以上版本的标准库。

```sh
cargo build --release --locked --bin mica
FILES_HOME=$(mktemp -d)
./target/release/mica --home "$FILES_HOME" run examples/size-short.mica < examples/files.jsonl
./target/release/mica --home "$FILES_HOME" run examples/size-short.mica < examples/files-grown.jsonl
./target/release/mica --home "$FILES_HOME" run examples/files.mica < examples/files.jsonl
```

前两次运行的 `top[0]` 给出总字节数最多的扩展名。最后一次运行下面的[计数脚本](examples/files.mica)，统计原清单里的文件数。

```text
rows = jsonl.read(run)
large = jsonl.at_least(rows, .bytes, 1024)
counts = jsonl.count_by(large, .extension, 3)
return report(run, counts)
```

四个文件符合条件，分别是 **js 两个、css 一个、map 一个**。三次运行各输出一个 JSON 对象，`rows` 为 6，`matched` 为 4，`top` 有三组。只需要本地结果时，运行 **`mica run SCRIPT < input.jsonl`** 即可。错误写到标准错误流，遇到无效行时不会输出部分结果。

**只想把排名传给下一步？** 加上 `--top-only`，就能直接得到 `top` 的内容。上面的求和题从 213 字节缩到 76 字节，含末尾换行。

```sh
./target/release/mica --home "$FILES_HOME" run --top-only examples/size-short.mica < examples/files.jsonl
```

```json
[{"key":"map","sum":8192},{"key":"js","sum":6144},{"key":"css","sum":1024}]
```

[91 组对照](tests/readme.py)的总输出从 **16,311** 减至 **4,677** 字节，数组逐项相同。其中 **30 组**还有未上榜的键。比如[工具日志](examples/usage.jsonl)里有四个工具的用量为正，按用量取前三名会漏掉 `format, lint`。要确认是否列全，可保留完整摘要，或用 [`--session --rankings`](#在会话中保留排名和组数) 比较 `groups` 和 `top` 的长度。

这个选项可用于 `run` 从标准输入或[多份文件](#多份文件合计一次)读取数据，脚本可来自文件或 `-e`。单份名单没有达标组时得到 `[]`。[分别排名](#分别按次数和合计排名)或[查看增减](#同时找出增加和减少最多的组)时得到含两个数组的对象。完整摘要通过校验和大小检查后才会输出 `top`。`--manifest`、`--inputs`、`--session` 和 `--scripts` 需要保留每项的任务号，不能与此选项合用。

调用方提供有结束点的数据流。每行大小、总输入字节、时间和行数上限与持久化任务一致。生成摘要时还沿用分组和摘要大小限制。工作目录默认为 `.mica`，用于协调四个扫描槽。只在尝试申请某个槽时检查对应的锁文件。在新目录中单独运行一次从标准输入读取的 `run`，只会留下一个空文件 `.scan-0.lock`。其他槽已有的锁文件会保留。从标准输入读取时，`run` 不保存输入或任务，也不创建数据库。用 [`@report` 按回执绑定已保存的基准](#按回执绑定已保存的基准)时，会以只读方式打开已有任务库。扫描器在两次读取之间检查时限，输入端停顿时仍可能占用一个槽。上游可能长时间等待时，建议先准备好输入。

**一条数据流，最后一条语句给出答案。** 每个 `jsonl.` 调用另起一行，[长调用可以换行](#长调用换行)。分组前可按任意顺序使用 `at_least`、`above` 和 `equals`，每个输入字段最多作一次筛选条件的左侧。排名用 `count_by`、`sum_by` 或 [`max_by`](#按组内最大值排名)，同时需要次数与合计时用 [`group_by`](#同一组的次数和合计)，查指定键用 `count_value` 或 `sum_value`。这些操作之后都可以再[筛选分组结果](#哪些组达到复核门槛)。例如要数出工具名恰好是 `format, lint` 的记录，一行就够了。

```sh
./target/release/mica --home "$FILES_HOME" run -e 'jsonl.count_value(.tool, "format, lint")' < examples/usage.jsonl
```

这份[日志](examples/usage.jsonl)里有一条匹配记录。引号中的逗号属于工具名。简写自动读取输入。需要逐行结果时，用 [`select`](#下游需要逐行清单时) 收尾。分组后可[用短写查询提交复核](#用短写查询提交复核)。`ci.*` 沿用完整写法。一个脚本只能选一种写法。上面两行求和与下面的[完整脚本](examples/size.mica)生成相同的执行计划，可用 `mica check` 核对。

```text
rows = jsonl.read(run)
large = jsonl.at_least(rows, .bytes, 1024)
sizes = jsonl.sum_by(large, .extension, .bytes, 3)
return report(run, sizes)
```

**需要保留结果时**，在同一个终端继续执行下面的命令。`submit` 会为任务分配一个由调用方指定的编号，并把摘要存入 SQLite。含 `await` 的脚本请用 `submit`。`run` 在读取标准输入之前就会拒绝这类脚本，即使最后可能没有匹配行。

```sh
mica_files() { ./target/release/mica --home "$FILES_HOME" "$@"; }
mica_files init
cp examples/files.jsonl "$FILES_HOME/inputs/"
mica_files check examples/files.mica
mica_files submit sizes files.jsonl --script examples/files.mica
```

提交后查看 `"state":"done"` 和 `summary.top`。[读取器](src/stream/records.rs)会跳过未选择的值。每个分组保留一个字符串和一个 32 位计数或 128 位求和累加器。摘要记录选择的字段、筛选条件，以及**截取前 K 项之前**的匹配行数和组数。

分组字段不超过四个时，读取器把当前行的键分量暂存在栈上。更多字段使用临时向量。转义文本和分组表仍可能分配堆内存。两种路径[遇到并列时都按脚本声明的字段顺序比较](#按整数键分组)，整数先按数值排序，交付时才按要求给大整数加引号。

* `jsonl.read(run)` 从宿主提供的输入中逐行读取对象。筛选前先检查整行的 UTF-8 编码，包括未使用的字段。任何一行编码无效，本次扫描就停止，不交付排名或已选的行。字段写成一个点加上最多 40 个 ASCII 字母、数字或下划线，首字符不能是数字。
* 行筛选可省略。`jsonl.at_least` 检查有符号 64 位整数下界，包含等号。`jsonl.above` 要求严格大于。`jsonl.equals` 比较文本或[精确匹配整数](#精确匹配整数)。三者都可[比较同一行的两个整数列](#每次调用都有自己的时限)。记录必须满足所有筛选条件。执行计划和报告按操作分别记录条件。未使用时省略，单个条件保留对象格式，多个条件按字段名排序后组成数组。原有 30 道练习仍沿用之前的语法范围。
* `jsonl.count_by` 可按文本字段或[整数键](#按整数键分组)分组。文本值不能全为空白，最多 128 个 UTF-8 字节，不含控制字符。取前 1–20 组、[保留末位并列组](#保留末位并列组)、[遇到跨名额并列时停止](#固定名额遇到并列时停止)或[用 `all` 列全](#交付所有达标组)，次数相同时按键升序排列。
* `jsonl.sum_by(stream, .key, .value, k)` 按键分组，累加每条匹配记录的有符号 64 位整数。按总和降序排列，同分时按键名升序。分组名和 K 的限制与 `count_by` 相同。摘要中的 `sum_by` 和 `value` 标明字段，`top` 中每项包含键名和总和。每组最终总和都必须在有符号 64 位范围内，未上榜的组也一样。中间结果可以先超出这个范围再相消。
* 同一整数可以同时用于筛选和求和。即使加数为零，这一行也计入 `matched`。默认保留相消到零的组。带 `await` 的任务在有组留下时等待。
* [检查器](src/plan.rs)在扫描前拒绝同一字段同时用作整数和文本。每个选中的字段在**每一行**都必须出现一次且类型正确，包括会被过滤的行。扫描器会指出第一处错误所在的行号。
* 把字段和门槛换成 `.duration_ms`、`7` 和 `.status`，就能用[同样三步](tests/acceptance.py)统计 [ci.jsonl](examples/ci.jsonl) 中耗时至少 7 ms 的记录，得到失败四次、通过一次。

### 长调用换行

在[用量记录](examples/usage.jsonl)中，先按净额排名，同额时优先复核扣款笔数更多的工具。把计数条件单独写在第二行，方便核对退款仍参与求和。

```sh
./target/release/mica --home "$FILES_HOME" run --top-only -e 'jsonl.group_by(.tool, .units, [.sum, .count], 1,
    count_if(.units >= 1))' < examples/usage.jsonl
```

结果是 `[{"key":"lint","count":1,"sum":9}]`。选择 `build` 会漏掉净额更高的 `lint`，因为 `build` 的两笔扣款合计 10，退款 2 后净额只有 8。

* 调用名和左括号写在同一行。括号内的参数、字段列表、`count_if` 和 `indicator` 条件可以分行。最后一个参数后不要加逗号。下一条语句另起一行。
* `#` 注释独占一行。JSON 字符串里的 `#`、逗号和括号都是内容。字符串内的换行写成 `\n`。
* `mica check` 按源码行号定位字段和参数，包括空行和注释。LF 和 CRLF 均计作一次换行。完整写法的第一个参数是输入流。脚本上限 4,096 个 UTF-8 字节，空白和注释也计入。重试同一任务需沿用提交时的原文和参数值，换行也要一致。

### 声明唯一标识

[清单](examples/files.jsonl)里 `map` 占 8,192 字节，排第一。如果重复导入 `app.js`，`js` 会从 6,144 增至 10,240 字节，和新添一个同样大的 `dev.js` 得到相同的排名。若每个路径只能有一条记录，在求和前检查路径。

```sh
./target/release/mica run -e 'jsonl.require_unique(.path: text)
jsonl.sum_by(.extension, .bytes, 1)' < examples/files.jsonl
```

原清单仍以 `map` 为首。把第一行追加到末尾，命令报错 `duplicate identity at rows 1 and 7`，没有标准输出。即使两行的大小不同也会停下。宿主查明原因后才能决定保留哪一行。

如果事件号只在项目内唯一，可用下面的规则。不同项目的同号事件都计入用量。

```text
jsonl.require_unique(.project: text, .event_id: int)
jsonl.sum_by([.project, .tool], .units, all)
jsonl.at_least(.sum, 11)
```

**哪些扩展名至少出现两次？** 声明 `jsonl.require_unique(.path: text)` 后，按 `.extension` 分组，再用 `jsonl.at_least(.count, 2)`。如果把 `.path` 也放进组键，每组最多一行。检查器会在读取文件前拒绝这条规则。组合标识只固定了部分字段时，同组仍可能有多行。

如果每个任务的尝试编号唯一，编号只能是 1 或 2，要求同一任务至少尝试三次就会漏掉所有任务。用 `jsonl.require_unique(.job:text,.attempt:int)` 和 `jsonl.require_range(.attempt,1,2)` 声明这两条约束后，按任务分组的 `jsonl.at_least(.count,3)` 会在读入前报错。如果编号只在各执行环境内唯一，标识应包含环境列。两个环境各有两次尝试时，任务可以有四行。

检查覆盖写死或传参的计数下限，包括 `count_if` 的次数、`indicator` 的命中合计和同一输入中上期的计数。组键和相等条件都能固定标识字段。指标内部的相等条件只约束该指标的命中行。配对标识在每期内唯一，`complete` 区间的每个整数也只出现一次。使用 `totals` 时，一行可以代表多次观测。普通求和只有一行也能超过 1。

* 在可选的 `jsonl.read` 后、任何行筛选前声明一次。完整写法为 `checked = jsonl.require_unique(rows, .event_id: int)`。整份输入的每一行都要检查，包括后续不会命中的行。多列合起来构成一个标识。`text` 按 JSON 解码后的 UTF-8 字节比较，不能全为空白。`int` 用有符号 64 位整数，遵守[读取大整数的约定](#读回宿主转发的大整数)。
* `check`、`mica_check` 和汇总报告的 `require_unique` 列出按字段名排序的字段和类型。Rust 用 `MatchConditions.require_unique` 核对。只做检查的列不会自动加入 `select` 输出。重复时整次扫描失败，持久化批处理里依赖该次扫描的任务都不会创建。其他输入各自处理。
* 索引只在一次扫描内保存标识和行号，内存随标识数量和长度增加。需要允许同一标识重复时省略这条指令，原有脚本仍保留重复行。[一次读多份文件](#多份文件合计一次)时也能发现跨文件的重复。分开运行时不共享标识。只检查唯一性时无法发现缺行。若需要确认转发时没有改动，另行[核对批准的输入](#核对宿主批准的输入)。

JavaScript 转发时，`2⁵³` 和 `2⁵³ + 1` 两个事件号可能变成相同的数字。此时重复报错也可能来自转发损失。若只有后一条记录，转发后它仍然唯一。发送端用 `--quote-wide-ints`，接收脚本在 `require_unique` 之前写 `jsonl.read("quote_wide")`，可以保留原来的两个编号。

### 核对预先批准的标识清单

两次构建都把 `app.js` 换成 `aux.js`，路径仍然唯一，前后也能逐一配对。宿主若已知道要测哪些文件，可以在文件大小还未知时批准路径清单。请从独立的构建计划取得路径，直接从待验数据生成摘要会漏掉这种替换。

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

[本次构建](examples/files-grown.jsonl)排在首位的是 `js`，共 8,192 字节。调换行序仍通过。删掉或改名 `theme.css` 会报 `inventory SHA-256 mismatch`，即使该文件小于筛选下限，也不会交付结果。

* 把 `inventory($expected)` 放在 `require_unique` 最后，或传入带引号的 64 位十六进制摘要。每个标识必须恰好出现一次。多份输入合并检查，忽略计数尾行。跨期时可用 `jsonl.require_unique(.build:int,.path:text,inventory($expected))`，清单列出各期所有路径。另用 [`require_pairs`](#先配对再筛行) 检查对象是否换了组。
* 每个标识按字段名字典序写成一行紧凑 UTF-8 JSON 对象，行末加一个 LF。文本按上例转义，整数写十进制数字，`quote_wide` 输入也一样。按整行字节升序拼接，计算 SHA-256。空清单对应空字节串。宿主处理大整数时要保留所有数位。
* `check`、`mica_check` 和完整报告只在启用时增加 `inventory_sha256`。Rust 宿主核对 `MatchConditions.inventory_sha256`，手写结构体时为原有规则补 `inventory_sha256: None`。启用后会存储规范化的标识并排序索引。清单不约束其余列。若要核对文件大小等所有原始内容，请另行[核对输入摘要](#核对宿主批准的输入)。

### 要求输入中有指定记录

[文件清单](examples/files.jsonl)里的 `mark.svg` 只有 380 字节。如果只汇总至少 1,024 字节的文件，宿主看到空名单时还需要知道清单里有没有这个文件。

```sh
./target/release/mica run --top-only -e 'jsonl.require_row(.path == "mark.svg")
jsonl.at_least(.bytes, 1024)
jsonl.sum_value(.path, .bytes, "mark.svg")' < examples/files.jsonl
```

原清单返回 `[]`，表示找到了文件，大小未到门槛。只把输入里的文件名改为 `mask.svg` 再运行，命令会失败，标准输出为空，错误为 `require_row 1: no input row matched all conditions`。省略第一行时，两份输入连完整报告都一样。

* 在可选的 `jsonl.read` 后、行筛选前声明。`jsonl.require_row(.stage == "check", .tool == $tool)` 要求**同一行**满足全部条件。完整写法为 `seen = jsonl.require_row(rows, .stage == "check", .tool == $tool)`。检查本身保留所有行。若写多条，每条都要满足，可以分别由[不同文件](#多份文件合计一次)里的行满足，也可以共用同一行。
* 每条声明内，同一字段只能在左侧出现一次。`==` 比较解码后的文本或精确整数。整数还可用 `>` 和 `>=`。例如 `jsonl.require_row(.id == .expected, .units > 1)` 要求某一行的两个整数编号相等且用量大于 1。所有行都须提供这些字段各一次，类型正确，找到匹配后也一样。转发大整数时遵守[两端的读写约定](#读回宿主转发的大整数)。需要[精确匹配编号](#精确匹配整数)时用 `==`。
* `check`、`mica_check` 和汇总报告的 `require_rows` 按声明顺序列出条件，第一条编号为 1。各条内的 `equals`、`equals_int`、`at_least`、`above` 和 `compare_int` 分别按字段名排序。Rust 宿主核对 `MatchConditions.require_rows`。缺少匹配时不会交付汇总、计数或选列结果，也不会创建依赖该次扫描的等待任务。只用于检查的字段不会自动出现在 `select` 输出中。

只查某个键的未筛选合计时，已有的 `sum_value` 就能区分合计为零和没有这个键。要求一条记录存在，仍可能漏掉其他记录。若还要限制每个路径只出现一次，配合[唯一标识](#声明唯一标识)。需要逐字节确认整份输入时，[核对宿主批准的输入](#核对宿主批准的输入)。

### 交付前检查整数范围

宿主用无符号 32 位整数保存毫秒数。两条各耗时 2,147,483,648 毫秒的记录都能存下，合计却会在 JavaScript 的 `Uint32Array` 中变成 0。宿主若只能接收这种整数，可以要求 Mica 在发现越界时停止交付。

```sh
./target/release/mica run --top-only -e 'jsonl.require_range(.duration_ms, 0, 4294967295)
jsonl.equals(.status, "failed")
jsonl.sum_by(.signature, .duration_ms, 1)
jsonl.require_range(.sum, 0, 4294967295)' < examples/ci.jsonl
```

[样例](examples/ci.jsonl)返回 `[{"key":"db-unavailable","sum":2100}]`。两处约束分别保护原始数据和交给宿主的合计。

* **分组前**，在行筛选前对整份输入逐行检查。即使是成功的测试，也必须有且仅有一个合法的 `duration_ms`。只用于检查的字段不会自动加入 `select`。先写 `jsonl.at_least` 会筛掉较小的值，不能代替检查。
* **逐组检查**时，用 `sum_by`、`sum_value` 或 `group_by` 产生的 `.sum`。在组门槛前声明。读完所有文件、算完冲销后，逐组检查最终合计，包括会被门槛和名额排除的组。指定键时只计算该键。没有组时不会凭空检查一个零值。要确认某行确实存在，可用 [`require_row`](#要求输入中有指定记录)。
* **两端都包含**。行值和分组合计的上下界是有符号 64 位整数，可传参。分组前还可[引用同一行的整数列](#用同一行的列限定范围)。下界不能大于上界，同一阶段每个字段只能声明一次。完整写法如 `valid = jsonl.require_range(rows, .duration_ms, 0, $max)` 和 `checked = jsonl.require_range(totals, .sum, 0, $max)`。越界时不输出部分结果，也不创建依赖该次扫描的等待任务。
* **宿主核准**。计划和报告按声明顺序列出 `require_ranges` 中的 `field`、`min`、`max`，分组合计的上下界单列为 `require_sum`。Rust 分别核对 `MatchConditions.require_ranges` 和 `ReportSpec.require_sum`。要限制[整份名单](#检查整份名单的总量)，在组筛选后使用 `top`，核对 `require_top`。没有声明时 JSON 省略相应字段。

只接收 JavaScript 安全整数时，范围为 `-9007199254740991` 到 `9007199254740991`。能接收更大的值时，可用 [`--quote-wide-ints` 和 `BigInt`](#跨语言交付大整数) 保留精确结果。范围检查无法恢复之前已舍入的数据。

### 核对连续编号

账本规定一个区间内每个编号对应一条记录。[工具日志](examples/usage.jsonl)中 `build` 的净用量是 `6 + 4 - 2 = 8`。重复交付 `+4` 又漏掉 `-2`，行数仍然是 8，合计却变成 14，足以触发门槛为 9 的复核。若来源另有连续编号和独立核准的起止值，可要求每个编号恰好出现一次。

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

输出 `[]`。删掉第一行数据或把它替换为最后一行，检查报错并停止交付。

* 在筛行前声明。上下界只能是整数或整数参数，两端都包含，最多 500,000 个值。可以乱序。[`--parts`](#多份文件合计一次) 覆盖整个清单，各文件不必分别齐全。完整写法为 `checked = jsonl.require_range(rows, .offset, $lo, $hi, "complete")`。
* 计划和报告的 `require_ranges` 对应项增加 `"complete":true`。Rust 核对 `InputRange.complete`。普通范围为 `false`，JSON 省略这个标记。若上游会筛行，[`--preserve-matches`](#防止上游筛掉下游需要的行) 要求把完整性检查放到上游筛选前。
* 从原始来源取得编号和预期区间。对收到的数据重新编号，或用已收到的首末值推断边界，无法发现已经漏掉的记录。允许跳号时用 [`require_unique`](#声明唯一标识) 检查重复。只能拿到各段报告时，另行[核对各段的编号范围](#核对分段编号)。

### 用同一行的列限定范围

每次构建的发布窗口不同。假设宿主只接受窗口内的发布记录，起止时刻都包含在内。JavaScript 用 `Number` 比较下例的起点与早 1 纳秒的时刻，会得到相等。用 [`"quote_wide"`](#读回宿主转发的大整数) 保留整数，先核对每条记录，再只交出需要的列。

```sh
printf '%s\n' '{"build":42,"at":"1700000000000000001","start":"1700000000000000001","end":"1700000000000000010"}' |
  ./target/release/mica run -e 'jsonl.read("quote_wide")
jsonl.require_range(.at, .start, .end)
jsonl.select(.build:int, .at:int, "quote_wide")'
```

结果为 `{"build":42,"at":"1700000000000000001"}`。只把 `at` 减 1，命令失败，错误指向第 1 行的 `.start exceeds .at`，不会交付任何行。需要只跳过窗口外的记录时，不能用这个检查。

* 同一行满足 `start ≤ at ≤ end` 才能交付。上下界可各自使用常量、整数参数或另一列。列名在编译时固定，不能引用被检查列本身。上下界引用同一列时要求两列相等。即便行会被筛掉，相关字段也要各有一个合法整数。分组后的 `.sum` 仍只接受常量或参数。
* `check`、`mica_check` 和完整报告在 `require_ranges` 中列出 `{"field":"at","min":{"field":"start"},"max":{"field":"end"}}`。整数界限的 JSON 格式不变。Rust 宿主升级时，`InputRange.bounds.min` 和 `max` 要分别匹配 `InputBound::Integer` 或 `InputBound::Field`。核准上下界各自的列名和方向。
* 如果上游会删行，使用 [`--preserve-matches`](#防止上游筛掉下游需要的行) 时，上游须在筛选前核对下游用作界限的同一列。另一个整数列即使在样例中取值相同，也不能代替它。

### 精确匹配整数

11 月哪个工具用量最多？按 `202611` 设置账期下界，12 月的退款也会算进来。这样 `build` 只剩 4，`lint` 以 9 排第一。按账期精确匹配，`build` 在 11 月的 12 个单位就能完整保留。

```sh
printf '%s\n' '{"cycle":202611,"tool":"build","units":12}' \
  '{"cycle":202612,"tool":"build","units":-8}' \
  '{"cycle":202611,"tool":"lint","units":9}' |
  ./target/release/mica run --top-only --arg period=202611 \
  -e 'jsonl.equals(.cycle, $period: int)
jsonl.sum_by(.tool, .units, 1)'
```

结果为 `[{"key":"build","sum":12}]`。账期固定时直接写 `jsonl.equals(.cycle, 202611)`。像 `"007"` 这样的文本编码要保留引号。整数 7 和文本 `"7"` 要求不同的列类型，Mica 逐行检查。

* 在 `jsonl.equals` 和 `==` 中，单写 `$name` 仍表示文本。每处整数相等比较都写 `$name: int`，宿主只需用十进制文本传一次值。编译时确定类型，改动 `--fields` 或传入全是数字的文本都不会切换比较方式。其他标量位置保留原有类型要求，显式写出的 `: int` 或 `: text` 必须与之一致。
* 统计某次构建的失败次数前，先[确认这次构建有指定记录](#要求输入中有指定记录)，再用同一个编号筛行。下方接收脚本要求发送端使用 [`--quote-wide-ints`](#读回宿主转发的大整数)。传 `--arg id=9007199254740992` 时，如果只有下一次构建 `9007199254740993` 的记录，扫描会报错。若中途先转成 JavaScript `Number`，两个编号就可能无法区分。记录存在只说明收到了数据，允许发布的状态仍由宿主核准。

```text
jsonl.read("quote_wide")
jsonl.require_row(.signature == "publish", .build_id == $id: int)
jsonl.equals(.build_id, $id: int)
jsonl.equals(.status, "failed")
jsonl.count_value(.signature, "publish")
```

* `count_if(.attempt == 1)` 只数首次尝试，合计仍包括所有命中的尝试。若两项都只看首次尝试，在分组前写 `jsonl.equals(.attempt, 1)`。
* 即使大整数以字符串传输，计划和完整报告也将 `equals_int` 与 `equals` 分开。Rust 宿主按使用位置检查 `MatchConditions.equals_int`、`RowRequirement.equals_int` 和 `CountIf::EqualsInt`。

### 哪些组达到复核门槛？

需要复核合计至少 5 KiB 的每种文件，但第一轮只有一个名额。先按扩展名求和，再对合计设置下界。

```text
jsonl.sum_by(.extension, .bytes, 1)
jsonl.at_least(.sum, 5120)
```

在[构建清单](examples/files.jsonl)上，`map` 占 8,192 字节，两个 `js` 文件共 6,144 字节。若先按单个文件的大小筛选，就会漏掉 `js`。保留完整报告，宿主便能看出还差一个名额。

```json
{"rows":6,"matched":6,"groups":2,"top":[{"key":"map","sum":8192}],"sum_by":"extension","value":"bytes","min_total":5120,"input_bytes":303}
```

把 `app.js` 从 4,096 改成 2,048 字节，第一名不变，`groups` 变成 1。这时一个名额就够了。

* 分组后，同一指标可以[同时检查统一门槛和各组基准](#同一指标同时检查统一门槛和各组基准)。`at_least` 包含等号，[`above` 要求严格超过](#只复核严格超过基准的组)。单独求和后能比较 `.sum`，单独计数后能比较 `.count`，[取最大值](#按组内最大值排名)后能比较 `.max`。对次数和合计还可以[限定该组占总量的份额](#一组占总量的多少)。这些指标来自上一步，无需在 `--fields` 中声明。次数、合计和最大值的下界是有符号 64 位整数。平均值也可用[分数门槛](#用上次的平均值作门槛)。按明细计数时，条件必须允许在 500,000 行以内达标。[合并分段汇总](#合并分段汇总)时，次数来自每行携带的观测数。
* `matched` 统计通过行筛选和指定键条件的记录，`groups` 统计最终达标的所有组，再按名额截取 `top`。Rust 的 `Program::counts` 一次扫描就能取得这两个计数。它和 `matched` 都按完整报告核对 8 KiB 上限，计入转义和大整数引号，无需保留输出缓冲区。只取 `--top-only` 无法判断还剩多少组。
* 所有分组都受数量限制，求和时还要检查最终总和。单独计数或求和时，计划与报告用 `min_total` 保留组下界，行门槛仍记在 `at_least`。取最大值时用 `min_peak` 保留组下界。未设置的下界会省略。

在[工具日志](examples/usage.jsonl)里，`test` 有三笔用量 0、5、−5。[净用量复核](examples/net-review.mica)在求和之后执行 `paid = jsonl.at_least(totals, .sum, 1)`，再等待回复。净额为零时 `matched` 是 3，`groups` 是 0，任务直接完成。把 −5 改成 −4 后，净额达到 1，任务才会等待。

### 按组筛选上限

缓存还能放 8 KiB。要选总字节数最大、又能完整装下的一类文件，先算各类总量，排除超限组，再取第一名。

```sh
./target/release/mica run --top-only -e '
jsonl.sum_by(.extension, .bytes, 1)
jsonl.at_most(.sum, 8192)' < examples/files-grown.jsonl
```

结果是 `[{"key":"map","sum":8192}]`。把 `map` 增大 1 字节，或将 `at_most`（≤）改成 `below`（<），结果就变成 `css` 的 1,984 字节。只取总量第一名，两次都会拿到装不下的 `js`。若要求任意一组超限都停止交付，用 `jsonl.require_range(.sum, 0, 8192)`，放在所有组筛选之前。

也可以在失败率达标的线路里选调用最多的一条。即使分子和分母都能精确传输，宿主先用双精度除法求商仍会把这两条线路判成相等。

```sh
./target/release/mica run --top-only -e '
jsonl.require_range(.failed, 0, .calls)
jsonl.group_by(.route, totals(.failed, .calls), .count, 1)
jsonl.at_most(.mean, ratio($loss, $calls))' --arg loss=20000000 --arg calls=2000000001 <<'DATA'
{"route":"a","failed":20000001,"calls":2000000101}
{"route":"z","failed":20000000,"calls":2000000001}
DATA
```

`z` 正好达标。`a` 的调用更多，交叉相乘却比上限多 1。用 `below` 时，两条都不合格，`groups` 为 0，`top` 为空，带等待的任务直接完成。若目标是[失败率最低](#按最低值排名)，用 `asc(.mean)` 排名。

* 每个已计算的 `.count`、`.sum`、`.max`、`.mean` 可设一个统一上限，可与下界并用。接受有符号 64 位整数或参数，平均值也接受 `ratio`。`count_if` 不能作均值分母。[组占总体的份额也可设上限](#按份额上限选择灰度组)。原始指标还可以[为每组单独设定上限](#每组有自己的上限)。[分段汇总](#合并分段汇总)时只在合并后设上限，以免提前漏掉有退款的组。
* 用 `check`、`mica_check` 或完整报告核对 `max_count`、`max_sum`、`max_mean`。例如 `"max_sum":8192` 包含等号，`"max_sum":{"below":8192}` 不含等号。脚本自动使用 [`quote_wide`](#跨语言交付大整数)。Rust 用 `ReportSpec` 的三个同名字段读取 `GroupUpperBound::AtMost` 或 `Below`。以前用结构体字面量构造它的调用方需补上三个 `None`。

### 按多个字段分组

同一阶段内，哪些工具至少出现了两次？在[工具日志](examples/usage.jsonl)里，`build` 和 `test` 各有一条调整记录。按阶段和工具一起分组，调整记录就会单列。

```sh
./target/release/mica run --top-only -e 'jsonl.count_by([.stage, .tool], all)
jsonl.at_least(.count, 2)' < examples/usage.jsonl
```

```json
[{"key":["check","test"],"count":2},{"key":["compile","build"],"count":2}]
```

如果要按工具核算跨阶段的净额，就只按 `.tool` 分组，否则调整无法抵扣原来的用量。如果配额按项目和工具共同分配，可用 `jsonl.sum_by([.project, .tool], .units, all)`。两本账的各项目总额和各工具总额可能完全相同，超额的组合却不同。

* `count_by`、`sum_by`、`max_by` 和 `group_by` 都接受至少两个互不重复的字段组成的列表。各项可分别声明为文本或[整数](#按整数键分组)。同分时依次按各项升序排列，文本按 UTF-8 字节，整数按数值。
* 计划和报告中的分组字段名，以及每项的 `key`，都按脚本顺序给出 JSON 数组。宿主应逐项核对。用逗号拼接会混淆 `["a,b","c"]` 和 `["a","b,c"]`。见 [JavaScript 查表](#在-javascript-中查找组合键)。单个文本字段仍写 `.tool`，在 JSON 中仍是字符串。
* 只查一个已知组合时，先对每个字段用 `jsonl.equals` 筛选，再分组。`count_value` 和 `sum_value` 仍只接收单个文本键。

### 按整数键分组

两个账户分别用了 6 和 4 个单位，按账户和工具核算，谁达到 9 个单位的复核门槛？如果先把原始 JSON 交给 JavaScript 的 `JSON.parse`，再把账户号转成字符串，两个相邻的大整数会变成同一个账户，合计 10，触发一次错误复核。

```sh
printf '%s\n' '{"account":9007199254740992,"tool":"build","units":6}' \
  '{"account":9007199254740993,"tool":"build","units":4}' |
  ./target/release/mica --quote-wide-ints run -e 'jsonl.sum_by([.account: int, .tool], .units, all)
jsonl.at_least(.sum, 9)'
```

结果中 `matched` 为 2，`groups` 为 0，`top` 为空。去掉最后一行门槛，就能看到两个不同的账户。Mica 从原始输入逐个读取有符号 64 位整数。宿主若要先解析再转发，双方须约好[大整数的读写方式](#读回宿主转发的大整数)。已经舍入的编号无法恢复。

* **核对类型。** `.build: int` 按整数分组。`jsonl.count_by(.build: int, 1)` 遇到次数相同的构建号 2 和 10，会选 2。文本标签用 `.build` 或 `.build: text`，此时 `"10"` 排在 `"2"` 前，`"02"` 和 `"2"` 分属两组。字段声明只用于检查，不会改变脚本中的类型。
* **核对交付。** 键中只要有整数，计划和报告就按顺序给出每一项的字段和类型。上例的 `sum_by` 为 `[{"field":"account","kind":"int"},{"field":"tool","kind":"text"}]`。单个整数键用一个对象。Rust 宿主同时核对 `ReportSpec.group_by` 和 `group_types`，选列交接时用 [`check --from-select`](#检查两段脚本之间的交接)。
* **按位置读取。** `--quote-wide-ints` 也保护键中的大整数。上例去掉门槛后，JavaScript 用 [`micaInt(key[0])`](#跨语言交付大整数) 读取账户号，保留 `key[1]` 的文本。`--top-only` 省略字段类型，仅在已经知道键的结构时使用。用 `jsonl.equals(.build, 2)` 可以只查指定整数，再用 `jsonl.count_by(.build: int, 1)` 统计。

### 保留末位并列组

复核文件数最多的扩展名时，[构建清单](examples/files.jsonl)中的 `css` 和 `js` 各有两个文件。只有一个名额时写 `1`，按键名选出 `css`。需要复核所有并列第一的扩展名时写 `with_ties(1)`。

```sh
./target/release/mica run --top-only -e 'jsonl.count_by(.extension, with_ties(1))' < examples/files.jsonl
```

```json
[{"key":"css","count":2},{"key":"js","count":2}]
```

`count_by`、`sum_by`、`max_by` 和 `group_by` 都可用 `with_ties(k)`。先筛选达标组，再取前 K 个位置，保留与第 K 组排名指标相同的所有组。若前两组并列第一，`with_ties(2)` 只返回这两组。达标组不足 K 时全部返回。

* 只按合计排名时，同额就并列。用 [`[.sum, .count]`](#按两项排序) 时，合计和次数都相同才并列。用 [`separate`](#分别按次数和合计排名) 或 [`changes`](#同时找出增加和减少最多的组) 时，每份名单分别确定末位。并列组按键升序交付。
* K 是 1–20 的整数，也可写 `with_ties($k)`。宿主需要允许结果超过 K 组，提交前核对 `check` 或 `mica_check` 的 `"limit":{"with_ties":1}`，完整报告也会保留该项。绑定 `$k` 只能改数字。名额固定时，用普通数字让键名决定同分组的去留，或[遇到跨名额并列时停止](#固定名额遇到并列时停止)。
* `groups` 仍是截取前的达标组数。整个摘要超过 8 KiB 时停止交付，即使用了 `--top-only` 也不会只交一部分。需要所有达标组时用 `all`。

### 固定名额遇到并列时停止

宿主只有一个复核名额，要求净用量最高的工具单独领先。用 `reject_split_ties(1)` 让 Mica 在交付或等待前确认第一名和第二名的分数不同。

```sh
./target/release/mica run --top-only -e 'jsonl.sum_by(.tool, .units, reject_split_ties(1))' < examples/usage.jsonl
```

[日志](examples/usage.jsonl)中 `lint` 以 9 比 8 领先，返回 `[{"key":"lint","sum":9}]`。把 `test` 的 0 改为 9 后，它与 `lint` 同为 9。这时普通数字名额 `1` 的完整报告与原来逐字节相同。新规则报错 `reject_split_ties(1): limit splits a tie on .sum`，不交付名单。

| 宿主允许的处理 | 名额写法 | 上例同分时的结果 |
| --- | --- | --- |
| 同分按键名选 | `1` | `lint` |
| 并列者都复核 | `with_ties(1)` | `lint` 和 `test` |
| 名额固定，禁止拆开并列组 | `reject_split_ties(1)` | 停下，等宿主决定 |

* `count_by`、`sum_by`、`max_by` 和 `group_by` 都接受 `reject_split_ties($k)`，K 是 1–20 的整数。合并所有输入、应用组门槛后，只有第 K 和第 K+1 名分数相等才报错。名额内的并列照常交付，达标组不足 K 个时全部交付。零组达标仍然正常完成。
* 按两项排名时两项都相等才算并列。[平均值](#按平均值排名)和[占比](#按命中占比排名)按精确分数比较。用 `separate` 或 `changes` 时两份名单各有 K 个名额，任一份拆开并列组就停止整份报告。两份名单合起来可能超过 K 个对象。
* 用 `check` 或 `mica_check` 核对 `"limit":{"reject_split_ties":1}`。Rust 对照 `GroupLimit::RejectSplitTies(1)`。`run`、`counts` 和 `matched` 遇到跨名额并列都会失败。用 `err.downcast_ref::<mica::SplitTie>()` 读取名额和排序字段。
* 报错时，未用 `--session` 的单次 `run` 的标准输出为空，`submit` 不创建新任务，`batch` 逐项返回错误。宿主应保留待决状态，不能把错误当作无人达标。调整名额或新增排序条件前要重新核准规则。

### 检查达标组数

宿主只有三个复核名额，要求所有达标工具都进入复核。[用量日志](examples/usage.jsonl)删掉最后一行，前三名仍是 `build` 10、`lint` 9 和 `test` 5。保留最后一行时，`format, lint` 也达标了。只看前三名就会漏掉第四个决定。

```sh
./target/release/mica run --top-only --arg slots=4 -e 'jsonl.at_least(.units, 1)
jsonl.sum_by(.tool, .units, $slots)
jsonl.require_range(.groups, 1, $slots)' < examples/usage.jsonl
```

四个名额可以列全。改成 `slots=3` 后，命令会报出四组达标，不输出排名。两处共用 `$slots` 可以保证名额和上限一致。需要检查有 51 个不同用例，同时只看单次耗时最高的三个，可在 `jsonl.max_by(.test, .elapsed_us, 3)` 后接 `jsonl.require_range(.groups, 51, 51)`。

* 放在**最后一道组筛选之后**。全部输入合并后，按截榜和处理并列之前的 `groups` 检查一次。上下界都包含端点，可用 0 到 2,048 的整数或参数。下界为 1 时，空榜也会报错。分组前的 `.groups` 仍表示输入列。
* 这里统计达标键的数量。`separate` 的两份名单共用一批达标键，每个键只算一次。`changes` 只数两边有非零变化的键，使用 `"union"` 时也一样。要把两份名单列全，可用 [`all`](#交付所有达标组)。不同的键集可以有相同的大小，要核对**具体有哪些记录**，请用[预先批准的标识清单](#核对预先批准的标识清单)。
* `check`、`mica_check` 和完整报告在 `require_groups` 中列出 `min` 和 `max`。程序采用 `quote_wide`。不满足约束时，即使用 `--top-only` 也会停止交付，不保存任务或请求回复。Rust 宿主检查 `ReportSpec.require_groups`。原先用结构体字面量构造预期的代码，若无需这项检查，请补上 `require_groups: None`。

### 核对哪些组达标

宿主已核准 `build`、`lint`、`test` 三组跟进，只想先看用量最高的两组。只计正用量，合计至少 4 个单位才达标。把[用量日志](examples/usage.jsonl)中 `test` 的 5 和 `format, lint` 的 2 调换，取前两名时连完整报告都逐字节相同，达标的第三组却变了。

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

原始输入输出 `[{"key":"build","sum":10},{"key":"lint","sum":9}]`。调换用量后会在创建等待任务之前停止交付。适用于宿主事先独立确定了**确切名单**的情况，多一组或少一组都会报错。如果允许核准清单的任意子集，可[交付所有达标组](#交付所有达标组)，由宿主逐项核对。

* 把 `jsonl.require_group_keys` 放在最后一道组筛选之后。它合并全部输入，在截榜前核对 [`groups`](#检查达标组数) 统计的所有达标键。`separate` 同一个键只记一次，`changes` 包括两个方向所有非零变化的键。摘要约束名单成员，分数、排名顺序和原始输入字节仍须另行核对。
* 按[标识清单的编码规则](#核对预先批准的标识清单)，每个获准键写一个对象，全部分组字段按字段名排序。例如 `[.team,.id:int]` 的一行可写成 `{"id":9007199254740993,"team":"a,b"}` 加换行。即使用 `quote_wide` 读取，清单中的整数也要写成精确的十进制数字。按整行 UTF-8 字节排序。空清单对空字节串求摘要。合并分段时，分别按生产和接收脚本各自的字段名核准单段和合并结果。
* 参数可用引号括起的 SHA-256 或文本参数。`check`、`mica_check` 和完整报告列出 `group_keys_sha256`。启用后采用 `quote_wide`。Rust 宿主查看 `ReportSpec.group_keys_sha256`，原结构体字面量补 `group_keys_sha256: None`。仅启用时才为核对名单编码达标键并排序。使用[会话短榜](#在会话中保留排名和组数)时，宿主应保留已核准的程序摘要。

### 交付所有达标组

如果宿主要逐一复核净用量为正的工具，用 `all` 替代数字名额。先把退款算入净额，再筛选达标组。

```sh
./target/release/mica run --top-only -e 'jsonl.sum_by(.tool, .units, all)
jsonl.at_least(.sum, 1)' < examples/usage.jsonl
```

```json
[{"key":"lint","sum":9},{"key":"build","sum":8},{"key":"format, lint","sum":2}]
```

只取前两名会遗漏最后一个工具 `format, lint`。只取前 20 名也可能遇到第 21 组。`count_by`、`sum_by`、`max_by` 和 `group_by` 的名额位置都接受不带引号的 `all`。排序和同分规则不变。名额参数 `$k` 仍只接受 1–20 的整数，宿主需单独核准交付完整名单。

* 用 `check` 或 `mica_check` 查看 `"limit":"all"`。完整摘要也带有这一项。单份名单的长度等于 `groups`。[增减排名](#同时找出增加和减少最多的组)的两份名单长度之和等于 `groups`。空榜时任务跳过等待，除非[总体均值有变化](#对照全部合格组)或[并集](#比较进入和退出名单的组)中的成员有变化。空输入仍然报错。
* 仍然最多统计 2,048 个不同的键。摘要超过 8 KiB 时，`run` 不输出任何名单，即使用了 `--top-only`。持久化按[脚本声明的输出格式](#重启后保留大整数)计算摘要大小，默认使用普通 JSON 数字。超限的任务不会保存或进入等待。只在读取时给大整数加引号会增加传输字节。批量提交逐项检查回执。
* 列全只覆盖收到的输入中通过行条件和组门槛的组。上游少发了记录仍需另行核对。只查一个已知键时，直接用 `count_value` 或 `sum_value`。只需达标组数时，取第一名并读 `groups` 即可。

### 按组内最大值排名

哪个工具的单笔扣费最高？[用量日志](examples/usage.jsonl)中，`test` 有三笔记录，分别是 0、5 和 −5。把后两笔改成 11 和 −11，次数、净额、均值都没变，但最大单笔已经超过了 `lint` 的 9。

```sh
./target/release/mica run --top-only -e 'jsonl.max_by(.tool, .units, 2)' < examples/usage.jsonl
```

原日志返回 `[{"key":"lint","max":9},{"key":"build","max":6}]`。只考虑扣费时，在分组前加 `jsonl.above(.units, 0)`。要找多轮测试中单次用时最长的三个用例，可用 `jsonl.max_by(.test, .elapsed_us, 3)`。判断优化是否让整轮更快，还需单独测量整轮实际用时。

* `jsonl.max_by(stream, .key, .value, k)` 跨全部输入，取每个匹配键实际出现过的最大有符号 64 位整数。一组只有 −8 和 −3 时返回 −3。没有匹配记录的键不会出现。每项提供分组键和最大值，不标识原始行。按最大值降序、键升序排列，键类型、并列规则和名额选项与 `sum_by` 相同。
* 分组后可对 `.max` 用 `at_least`、`above`、`at_most` 或 `below`，先筛组再截榜。`jsonl.above(.max, per_group(.cap))` 对照各组的上限，同一组的上限须一致。`jsonl.above(.max, same_metric($prior))` 要求完整的 `all`、`quote_wide` 格式的 `max_by` 报告，分组键、取值列和行筛选条件须相符，不能拿合计替代最大值。
* 交给使用双精度浮点数的宿主时加 `jsonl.report("quote_wide")`，把宽整数按精确整数比较。交付前核对 `max_by`、`value`、可选的 `min_peak` 和 `max_peak` 以及名额。Rust 宿主若穷举匹配 `Metric` 或 `GroupField`，需补上 `Metric::Max { value, min_peak, max_peak }` 和 `GroupField::Max` 分支。

### 同一组的次数和合计

复核至少有两笔记录且净用量至少为 8 的工具，先交净用量最高的一组。[工具日志](examples/usage.jsonl)中 `lint` 有一笔 9，`build` 有三笔 6、4、−2。分别取次数和净额的第一名再求交集，会漏掉 `build`。

```text
jsonl.group_by(.tool, .units, .sum, 1)
jsonl.at_least(.count, 2)
jsonl.at_least(.sum, 8)
```

```json
{"rows":8,"matched":8,"groups":1,"top":[{"key":"build","count":3,"sum":8}],"group_by":"tool","value":"units","rank_by":"sum","min_count":2,"min_sum":8,"input_bytes":490}
```

* `jsonl.group_by(stream, .key, .value, .sum, k)` 一次读取，为每个键记录匹配行数和整数合计。零和负数也各算一行。若只统计正用量，在分组前加 `jsonl.at_least(.units, 1)`，这样合计也会排除冲销。
* 下界和[上限](#按组筛选上限)都可省略，顺序任意。先核对每组最终合计的范围，再保留满足全部条件的组。单项排名可用 `.sum`、`.count` 或 [`.mean`](#按平均值排名)，默认降序，可[按最低值排名](#按最低值排名)，同分按键名升序。也可以[按超出门槛的差额排名](#按超出门槛的差额排名)或[按增长率排名](#按增长率排名)。取前 1–20 组、用 `with_ties(k)` 保留并列组、用 `reject_split_ties(k)` 在并列跨过名额时停止或用 `all` 列全。`groups` 包含达标但没有上榜的组。
* 用 `--arg records=2 --arg floor=8` 检查[等待复核的脚本](examples/repeat-review.mica)。把 `build` 的 −2 改为 −3，`groups` 降至 0，任务直接完成。需要把大整数交给 JavaScript 时，`--quote-wide-ints` 也保护 `min_sum` 和 `top` 中的合计。

### 按平均值排名

在[工具日志](examples/usage.jsonl)中，`check` 的总耗时最长，4 次合计 282 毫秒。要排查单次耗时，找至少执行两次、平均耗时达到 80 毫秒的阶段，先看平均值最高的那一个。

```sh
./target/release/mica run --top-only -e 'jsonl.group_by(.stage, .duration_ms, .mean, 1)
jsonl.at_least(.count, 2)
jsonl.at_least(.mean, 80)' < examples/usage.jsonl
```

```json
[{"key":"compile","count":2,"sum":200}]
```

`compile` 平均 100 毫秒，`check` 只有 70.5 毫秒。在[更新后的构建清单](examples/files-grown.jsonl)中，用 `jsonl.group_by(.extension, .bytes, .mean, 1)` 找到平均文件最大的 `map`。总字节数最高的是 `js`。

* 读取明细时，`.mean` 使用组内所有匹配行的合计和行数。跨文件时先合并这两项。要限制参与平均的行，在分组前筛选。`count_if` 只改变分母，还可能使分母为零，因此编译时禁止与平均值排名或门槛合用。已有分段结果时可[合并合计和次数](#合并分段汇总)。
* Mica 用整数交叉相乘比较分数，不做除法。`with_ties(1)` 会保留平均值相同的所有第一名。要在平均值相同时优先看次数多的组，用 `[.mean, .count]`。两项排名可以任选两个不同的指标。`separate` 仍分别按次数和合计排名。
* `jsonl.at_least(.mean, 80)` 要求 `sum >= 80 × count`，下界可以是有符号 64 位整数参数。用 `check`、`mica_check` 或完整报告核对 `"rank_by":"mean"` 和 `"min_mean":80`。Rust 的 `Metric::CountAndSum` 提供 `rank_by` 和 `min_mean`，单项平均值排名为 `GroupOrder::One(GroupField::Mean)`。
* 每项保留 `sum` 和 `count`。即使这两个整数都能精确传给 JavaScript，除法仍可能把不同的均值算成并列。直接采用核准的排名。另需复核时，用 `--quote-wide-ints` 保留大整数，用 `BigInt` 做交叉乘法，只在显示时舍入。

### 用上次的平均值作门槛

上次复核采用的基准是 4 次共 282 毫秒。本次希望找出平均耗时至少达到这个基准的阶段，再从中挑出调用最多的一个。直接传入合计和次数。

```sh
./target/release/mica run --top-only -e 'jsonl.group_by(.stage, .duration_ms, .count, 1)
jsonl.at_least(.mean, ratio($old_sum, $old_count))' \
  --arg old_sum=282 --arg old_count=4 < examples/usage.jsonl
```

[日志](examples/usage.jsonl)中的 `check` 刚好达到基准，以 4 次入选。把参数改为 `old_sum=283`，`check` 不再达标，返回 2 次共 200 毫秒的 `compile`。先按次数选出第一名再交给宿主过滤，就会漏掉它。

* `ratio(282, 4)` 表示精确的 282/4。Mica 比较 `sum × 4 >= 282 × count`，读完所有文件后再筛组。分子是有符号 64 位整数，分母是 1 至 4,294,967,295 的整数。两项可以分别绑定。这里所有组共用一个门槛。小数 1.5 可写成 `ratio(3, 2)`。
* 从旧结果取基准时，核对单位、筛选条件和分组键，取**同一组**的 `sum` 与 `count`。需要整组均值时，带 `count_if` 的次数不能用作分母。名单中找不到所需组时先查清原因。用 [`--quote-wide-ints`](#跨语言交付大整数) 保留大整数，按原始十进制文本传参，避免先用浮点数相除或相乘。
* `check`、`mica_check` 和完整报告原样保留 `"min_mean":{"numerator":282,"denominator":4}`，宿主可逐项核准。`at_least` 的整数下界仍为 `"min_mean":80` 这样的单个数字。

### 只复核严格超过基准的组

平均耗时刚好等于上次的 282/4 毫秒时不用复核。一个名额应留给超过基准且调用次数最多的阶段。

```sh
./target/release/mica run --top-only -e 'jsonl.group_by(.stage, .duration_ms, .count, 1)
jsonl.above(.mean, ratio($sum, $count))' \
  --arg sum=282 --arg count=4 < examples/usage.jsonl
```

结果为 `[{"key":"compile","count":2,"sum":200}]`。`check` 的 4 次调用刚好合计 282。用 `at_least` 先取一名再在宿主排除等值项，就看不到 `compile` 了。`above` 在读完所有文件后比较 `sum × 4 > 282 × count`，然后排名。没有达标组时，带等待的报告直接完成。

* 分组前，`jsonl.above` 可[逐行比较整数](#每次调用都有自己的时限)。分组后，它比较 `.count`、`.sum` 或 `.mean`。完整写法如 `over = jsonl.above(totals, .sum, $quota)`。可对不同指标分别用 `at_least` 和 `above`。使用 `count_if` 时仍不能比较均值。
* [构建清单](examples/files.jsonl)中，`jsonl.group_by(.extension, indicator(.bytes >= 4096), .count, 1)` 后接 `jsonl.above(.mean, ratio(1, 2))`，只留下大文件占比超过一半的 `map`。`js` 刚好一半。占比不能超过 1，要求严格超过 1 会在读取前报错。
* 核准计划和报告时同时检查比较方式与原值。上例的耗时门槛为 `"min_mean":{"above":{"numerator":282,"denominator":4}}`。次数或合计要求严格超过 8 时，在 `min_count`、`min_sum` 或 `min_total` 下显示 `{"above":8}`。跨语言时[保留大整数](#跨语言交付大整数)，传原门槛，避免先用浮点数相除或加一。
* Rust 的 `ReportSpec.min_total`、`Metric` 中的 `min_count` 和 `min_sum` 现在是 `Option<GroupBound<i64>>`，`min_mean` 是 `Option<GroupBound<MeanBound>>`。核对 `GroupBound::AtLeast` 或 `GroupBound::Above` 后，用 `MeanBound::parts()` 取得分子和分母。

### 每组有自己的门槛

只有一个名额，要在超出各自配额的工具中复核净用量最高的那个。`lint` 用了 9，刚好用完。`build` 两笔扣款和一笔退款合计 8，超过配额 7。先选用量第一名再查配额会漏掉 `build`。逐行比较也发现不了它，每笔扣款都小于 7。

```sh
./target/release/mica run --top-only -e 'jsonl.sum_by(.tool, .units, 1)
jsonl.above(.sum, per_group(.budget))' <<'DATA'
{"tool":"build","units":6,"budget":7}
{"tool":"lint","units":9,"budget":9}
{"tool":"build","units":4,"budget":7}
{"tool":"build","units":-2,"budget":7}
DATA
```

输出 `[{"key":"build","sum":8,"thresholds":{"sum":7}}]`。Mica 先读完明细并算入退款，再逐组比较，最后按净用量排名。完整报告的 `matched` 为 4，`groups` 为 1。将 `above` 改成 `at_least` 就会选出 `lint`。

* **输入约定**　宿主按完整分组键和账期附上独立核准的门槛。每行都须提供一次整数列，包括未命中的行。同一组的所有匹配行必须使用同一个门槛，即使来自不同文件、没有通过另一项组筛选或排在名单之外。把最后一行的预算改为 8 会报错，整份报告停止交付。不要把预算列加进分组键，否则同一工具会拆成两个组。
* **均值和占比**　上次的合计和次数因组而异时，用 `jsonl.above(.mean, per_group(ratio(.old_sum, .old_count)))`。保留两列原值，按精确分数比较。分母可以是另一列、整数或参数，范围为 1 到 4,294,967,295。每组的分子、分母都必须分别一致。`indicator` 的占比以 0 到 1 表示。每组的百分数放在 `.target` 列时，用 `per_group(ratio(.target, 100))`。
* **核准与交付**　`.count`、`.sum`、`.max`、`.mean` 各可设一个统一下界、一个统一上限和一个分组基准。`check`、`mica_check` 和完整报告在 `per_group` 里列出指标、比较方式、列名和可选分母。Rust 核对 `ReportSpec.per_group`，无此条件时用 `&[]`。上榜项的 `thresholds` 保留实际门槛，计入 8 KiB 上限。带 `await` 的脚本只在有达标组时等待。
* **转发**　[保留大整数](#重启后保留大整数)，包括输入中的门槛和基准合计。列值一致无法证明配额来源正确，也无法恢复已被舍入的输入。可合读明细时用 `--parts`。若已保存完整分段报告，可在[合并时按原始键对照基准](#合并后按原始键对照基准)。若宿主转发的是 JSONL，可自行核准并逐行补列，再用 `totals` 合并。宿主已有函数能在全部候选中精确比较时，直接调用即可。

### 每组有自己的上限

要从预算内的工具中选择净用量最大的一个，把[上一例](#每组有自己的门槛)最后一行换成 `jsonl.at_most(.sum, per_group(.budget))`。把 `build` 的三笔预算都改成 8，`lint` 的预算改成 7，`lint` 的 9 超限，`build` 在退款后刚好合格。用 `below` 要求还有余额，此时两组都不合格。

同样的方法可以在平均耗时没有增加的线路中选择**本期调用最多**的一条。下面用纳秒合计和调用次数表示两期耗时。每条线路在本期有一条汇总记录。

```sh
./target/release/mica run --top-only -e '
jsonl.group_by(.route, totals(.ns, .calls), .count, 1)
jsonl.at_most(.mean, per_group(ratio(.old_ns, .old_calls)))' <<'DATA'
{"route":"a","ns":109951162777601,"calls":100,"old_ns":111050674405377,"old_calls":101}
{"route":"z","ns":98956046544841,"calls":90,"old_ns":98956046544841,"old_calls":90}
{"route":"g","ns":87960930222080,"calls":80,"old_ns":142936511611010,"old_calls":130}
DATA
```

`z` 的平均值持平，以本期 90 次胜过 `g` 的 80 次。`a` 有 100 次，两边交叉相乘后本期多 1，实际变慢了。用双精度除法会误判成持平。改用 `below` 则只保留确实变快的 `g`。若两期都是明细，可以用 `jsonl.at_most(.mean, same_metric(.period == "old"))` [一次扫描比较两期](#一次扫描比较两期明细)。对调两期再用 `at_least` 会按上期调用量排名，选中 `g`。

已有完整的上次构建报告时，可以让 Mica [核对指标和筛选条件](#核对两期指标和筛选条件)，再选出本次体积没有增长的最大一类文件。

```sh
prior=$(./target/release/mica run -e '
jsonl.sum_by(.extension, .bytes, all)
jsonl.report("quote_wide")' < examples/files.jsonl)
./target/release/mica run --top-only --arg "prior=$prior" -e '
jsonl.sum_by(.extension, .bytes, 1)
jsonl.at_most(.sum, same_metric($prior))' < examples/files-grown.jsonl
```

得到 `[{"key":"map","sum":8192,"thresholds":{"sum":8192}}]`。上期没有记录的组会让交付停止。只有分段汇总时，在[合并后](#合并后按原始键对照基准)比较。

* 每个指标最多用一个 `per_group` 或 `same_metric` 基准，可另设统一的上下限。按超额或增长率排名的指标要用分组下界。配对明细的普通行数相等，只有 `count_if` 等条件计数才可能减少。
* 在 `check`、`mica_check` 和完整报告的 `per_group` 中检查 `bound`。上面两条脚本分别是 `{"at_most":"old_ns"}` 和 `{"at_most":"$prior"}`，严格上限用 `below`。同时核对分母或已批准的基准报告。上限自动启用 `quote_wide`。Rust 的 `GroupThreshold.bound` 改用 `ReferenceBound`，包含 `AtMost`、`Below`、`AtLeast` 和 `Above`。旧的分组下界写法只需将该字段的 `GroupBound` 换成 `ReferenceBound`。

### 按剩余额度排名

新任务要占 5 个单位，宿主准备分给能容纳它且剩余额度最多的工具。`test` 的净用量最低，但只剩 1 个单位。`lint` 用得最多，剩 4 个。先把退款算入[用量](examples/usage.jsonl)，再按各自的预算减去净用量排名。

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

输出 `[{"key":"build","count":3,"sum":8,"thresholds":{"sum":14}}]`。`build` 还剩 6 个单位。把它的预算降为 11 后，没有工具容得下新任务，结果是 `[]`。此时把 `need` 改成 4 就会选中 `lint`。有等待步骤时，名单为空的任务直接完成。结果只表示这批数据下的余量，实际分配前仍由宿主确认额度并授权。

同样的差额可以比较平均耗时的改善。下例的两条线路都比上期快了超过 1 毫秒。每个整数都能精确传给 JavaScript，但先用 `Number` 做两次除法再相减，会把 `z` 的改善算成恰好 1 毫秒。

```sh
./target/release/mica run --top-only -e '
jsonl.group_by(.route, totals(.ns, .calls), headroom(.mean), reject_split_ties(1))
jsonl.below(.mean, per_group(ratio(.old_ns, .old_calls)))
jsonl.above(.headroom, 1000000)' <<'DATA'
{"route":"a","ns":112150186033153,"calls":102,"old_ns":111050775405377,"old_calls":101}
{"route":"z","ns":111050674405377,"calls":101,"old_ns":109951262777601,"old_calls":100}
DATA
```

两条都超过 1,000,000 纳秒。`z` 多出 1/10,100 纳秒，`a` 多出 1/10,302 纳秒，`z` 排第一。若实际改善量相同，`reject_split_ties(1)` 会在交付前报错。

* `headroom` 按分组上限减去本期值的差额降序排名。用 `at_most` 或 `below` 为同一项 `.count`、`.sum` 或 `.mean` 指定 [`per_group` 或 `same_metric` 基准](#每组有自己的上限)。只用统一上限时，按[最低值排名](#按最低值排名)即可。要找超支最多的组，用 [`excess`](#按超出门槛的差额排名)。
* `.headroom` 可选，用 `at_least` 或 `above` 设置非负下界。次数和合计按原单位用整数，均值也可用 `ratio`。先算所有组的最终值，再比较上限和余量，最后判断并列与名额。`count_if` 不能用作均值分母。
* 在 `check`、`mica_check` 和完整报告中核对 `rank_by`、`per_group` 和 `min_headroom`。原始上限保留在 `thresholds`，大整数自动使用 `quote_wide`。Rust 对应 `GroupOrder::Headroom`、`ReportSpec.min_headroom` 和 `SplitTie.by_headroom`。已有结构体字面量分别补 `None` 和 `false`。

### 按完整键对照上期报告

配额和[本期明细](examples/usage.jsonl)分开交付时，配额报告第一名是 `lint`，明细里第一个工具却是 `build`。按位置贴回配额会把复核名额给错工具。可以把整份小报告传一次，让 Mica 按键找回每组的配额。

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

结果为 `[{"key":"build","sum":8,"thresholds":{"sum":7}}]`。配额表每个工具应有一行，所以先用 `require_unique` 防止重复累加。若按账号分组，两段都写 `.id:int`。保留原始字节或转发 `quote_wide` 值。JavaScript 的 `Number(key)` 会把 `9007199254740992` 和 `9007199254740993` 合成同一个键。

* **基准**　用 `--arg` 或 MCP 的 `args` 传入完整 `summary`。`per_group($budget)` 也可写作 `per_group($budget: report)`。所有参数文本合计最多 4,096 个 UTF-8 字节。已保存的报告可[按回执绑定](#按回执绑定已保存的基准)。传入 `quote_wide`、`all`、单一排名的 `count_by`、`sum_by`、`max_by` 或 `group_by` 报告，须包含待比较的指标。基准可筛行，不能筛组、限单键或使用 `totals`。带 [`count_if`](#比较两期的条件计数) 的基准要求本期使用相同条件。条件计数不能与普通次数相比。过大的基准可沿用[逐行附列](#每组有自己的门槛)或宿主已有的精确函数。
* **核对**　分组列名、顺序、类型和匹配后的整套键都要相同。在任何组筛选和排名之前，缺组、多组、重键或不完整报告都会停止交付。新增或退出的账号需先由宿主确定处理规则。宿主还要核准来源、时间段、筛选条件和单位。
* **比较**　`jsonl.above(.mean, per_group($previous))` 用同一组上期的原始合计和次数作精确比较。`indicator` 必须使用相同条件。上期已经达到 100% 的组不会增长，其他组仍可入选。多个指标可以共用一份基准。
* **交付**　使用报告基准时，输出自动保留 `quote_wide`。在 `check --pin`、`mica_check` 或 Rust 的 `ReportSpec.per_group` 里核对 `reference.groups` 和 `reference.sha256`。内联时摘要覆盖等号后实际传入的报告字节，空白也算在内。把它与独立核准的副本比对。完整结果保留基准摘要、组数、可选的来源回执和上榜项的实际门槛。Rust 构造列门槛时用 `reference: None`、`prior: None`。

#### 转发基准时保留字段和原值

把 `top` 中的每项保留为带字段名的对象。`[key, sum, count]` 和 `[key, count, sum]` 都可能通过次数合计检查，给出的平均值却不同。组合键本身仍可用数组。筛选条件里的 `0` 也要保留。例如[用量记录](examples/usage.jsonl)有 8 行，`.units > 0` 只留下 5 行，`build` 的合计从 8 变成 10。若丢了这个条件，本期的 9 就可能被漏过。`same_metric` 和 `per_group` 在绑定时拒绝位置数组形式的统计项，也拒绝没有行筛选却出现 `matched != rows` 的基准。出错时保留待决状态。

上期两笔付款每笔至少 100。若转发的合计只有 100，本期的 150 就会被误判为增长。两种基准写法都按**上期报告自己**在取值列上的整数筛选条件（`at_least`、`above`、`equals`）核对合计和最大值。使用 `sum_by` 或 `count_if` 时，Mica 还会检查各组可能的行数能否凑出 `matched`。命中次数仍可为零。改动后的合计若仍符合条件，也可能通过。转发前要独立核准原文。

上期要求有一行同时满足 `tool == "build"` 和 `units == 100`。build 和 test 各付一笔，互换 100 和 300 的归属，名单和总量都没变，却会漏掉本期 build 涨到 200 的事实。即使上期用 `jsonl.above(.units, 0)` 筛掉了免费调用，100 也一定入选。没有一组能容纳这笔付款时，Mica 会拒绝基准。

每条 `require_row` 单独核对，多条要求可以共用一行。上期全部行都匹配，或结合这条要求和上期输入范围能推出**上期的全部行筛选条件**时，Mica 会按可见的键、金额和命中次数检查是否有可能的分组。若上期还筛选了阶段，而这条要求没有限定阶段，被筛掉的行就可能满足要求。此时仍可使用报告。通过核对仍不能证明每笔用量的归属。

例如，上期用 `jsonl.require_range(.units, 0, .bill)` 限定每笔用量不超过账单金额。必有的那笔 100 对应的账单金额至少是 100，`jsonl.above(.bill, 0)` 一定会保留它。若筛选条件是 `jsonl.above(.bill, 100)`，金额恰好为 100 时这笔就会被筛掉。范围也要与核准的原件核对。

范围也能限定这笔用量**属于哪个组**。假设第 8 批必须有一笔 100，且 `jsonl.require_range(.batch, 1, .day)` 要求记账日期不早于批次日期。若第 7 天和第 8 天各有一笔，100 只能记在第 8 天。即使榜单没有列出 `batch`，Mica 也会核对这层关系。若一天有多笔，合计可以与单笔金额不同。

多项要求也可能迫使**同一组**里出现多行。若 `build` 必须同时有 `stage == "test"` 和 `stage == "release"` 的记录，组内至少有两行。上期两行合计 100，本期均值 75 应该复核。若上期次数被改成 1，就会漏掉这次增长。当记录只能属于一个组时，Mica 会核对组内行数能否容纳同一字段必须出现的不同值。仅凭 `count_if` 命中数无法确定组内行数。

**三行记录分给多组时**，每行只能归入一组。假设每笔费用为 40 到 80，若 `lint` 合计 140，至少要占两行。即使 `build` 的合计 80 可以拆成两笔 40，剩下的一行也放不下测试和发布两个阶段。若两组合计被调换，本期的 100 就会被误报为上涨。Mica 根据合计推算各组所需的行数，检查所有组能否同时放进匹配行。不同字段的要求仍可共用一行。

次数正确，**合计**也可能归错组。若上期 build 必须有 60 和 80 两笔费用，且只有这两笔，合计只能是 140。换成另一组的 160 就会漏掉本期均值升至 75 的变化。Mica 把每个不同的必需金额计入一次，再用其余行的取值范围核对差额。若还有一笔 0 到 100 的费用，合计就可能是 140 到 240 之间的任意整数。要分清实际发生了哪一种，仍须核对已批准的原件或可信回执。

即使报告没有列出**每组行数**，必需金额也能限定合计。若 `build` 必须有 6 和 8 两笔费用，且每笔都非负，合计就不可能是 10。若把它的 14 与另一组的 10 对调，本期两组都花了 12 时就会复核错组。Mica 会核对剩余行能否补足差额。若单笔金额就能确定 `count_if` 是否命中，还会扣除必需金额已占用的命中次数。允许退款时，较低的合计仍有可能成立。

**条件命中数。** 若 `build` 的测试和发布阶段各须有一笔正向收费，`count_if(.units > 0)` 至少要命中两次，即使还不知道组内总行数。一笔测试费用可以同时满足同一阶段的多条要求。若发布阶段允许退款，就不能断定它也要占用一次命中。

知道组内行数或它的上限时，扣除命中次数就能核对未命中数。若三次尝试中有两个不同阶段必须成功，`indicator(.status == "failed")` 的合计最多为 1。把别的服务的两次失败归到这组，就会掩盖今天升至两次的变化。只有能确定属于同一组且命中情况相同的记录，才按同一字段必须出现的不同精确值计数。归属仍有多种可能时，须保留核准原件作对照。

**每行的限额可以不同。** 假设每笔费用非负，限额为 50 到 60。`count_if(.amount > .cap)` 若命中两笔，合计至少是 102，不能只报 80。同样是 55，可能超过一笔的限额，又没超过另一笔的限额。Mica 使用上期的范围和组键核对合计，求和列放在比较符右边也一样。各组所需的最少行数加起来不能超过匹配行数。例如，没有一笔金额为零而合计为零，至少需要两行。若调整额只能是 −1、0、1，四笔里没有零，合计就一定是偶数。如果各组都只能成对增加记录，Mica 还会检查剩余行数是否为偶数。

各组最多能容纳的行数之和若比匹配行数多一，至少一组必须能少用一行。假设每笔费用为 1 到 4，五笔中，乙组合计 6，报了两笔 3，就只占两行。甲组合计 4，剩下三行只能是 1、1、2。若甲组报告没有一笔 2，Mica 会拒绝这份上期报告。

上期每次调用的耗时上限为 50 毫秒，`indicator(.ms > 50)` 的命中次数只能是零。转发时多出一次命中，就可能漏掉本期首次超时。若命中次数与上期的筛选条件、输入范围或分组键矛盾，Mica 会拒绝这份基准，也会检查经其他列传递的比较关系。`count_if` 检查求和列时，命中和未命中的值还要能凑出合计。例如，取值在 −1 到 1 之间的两笔非零整数调整可以抵消，合计却不可能是 1。仅凭汇总只能发现部分矛盾，仍须保留核准的原件或[按回执绑定](#按回执绑定已保存的基准)。

基准还可能带有 `require_range` 检查。上期每条观测的上限为 `9007199254740995`，转发的最大值却是 `9007199254740996`，就可能漏掉本期增加的 1。Mica 会核对取值列上每个已知的整数端点。`complete` 区间的长度必须与筛选前的 `rows` 一致。`.sum` 的范围逐组核对最终合计，即使该组进不了本期排名。本期可设不同范围。

两种写法都会用上期报告自己的筛选条件和输入范围核对**上期每个组的键**，即使本期换了筛选条件。上期只保留 `.account > 9007199254740992` 的行。若把账号 `9007199254740993` 舍入少 1，金额就会记到另一个账号。Mica 会拒绝这个键，也会核对键中两列之间的比较。

键中某列还可以约束组内每一行的取值。使用 `jsonl.require_range(.paid, 0, .budget)` 和 `jsonl.max_by([.team, .budget:int], .paid, all)` 时，键里的预算为 100，转发的最大付款就不能是 101。否则本期从 99 增至 100 可能被漏报。Mica 核对两个方向的直接比较，区分大于和大于等于。其他列在同一组内仍可变化，核对时可能需要原始行。

即使没有按账户筛选，把账号舍入也会把正确的金额记到另一位客户名下。上期分组键含有 `require_unique` 的全部字段时，每组必须恰好对应一条匹配行。例如，若账号本身必须唯一，按网点和账号分组后，两个网点也不能各有一条相同账号的记录。键中的 `"complete"` 区间字段同样不能重复。条件计数仍然可以为零。

当所有行都匹配且身份字段齐全时，Mica 按规范字段顺序和精确整数重建名单，核对报告中的 `inventory_sha256`。如果筛掉了一些行，输入名单还包含被筛掉的身份。如果分组键只包含部分身份字段，多条不同的记录可能合并成一组。这两种情况下，仅凭分组键无法还原完整名单。宿主仍需核对独立核准的报告原文。

如果上期报告按取值列分组，键就确定了组内每行的值。单价 `3002399751580331` 的三笔销售合计为 `9007199254740993`。只把合计舍入少 1，就可能把持平误判为增长。绑定 `same_metric` 或 `per_group` 时，Mica 会拒绝这样的基准，也会核对最大值与键是否一致。如果 `indicator` 或 `count_if` 的所有操作数都由键确定，组内只能全部命中或全部不命中。涉及键外列时仍可能部分命中。即使数字自洽，也要核对独立核准的摘要。

仅对配额做一次 JavaScript `String(Number(sum))` 转换，就会换掉复核对象。下表按用量严格超过配额来决定。

| 账号 | 用量 | 原配额 | 转换后的配额 | 按原值复核 | 按转换值复核 |
| --- | ---: | ---: | ---: | --- | --- |
| `9007199254740992` | 9007199254741001 | 9007199254741001 | 9007199254741000 | 否 | 是 |
| `9007199254740993` | 9007199254741000 | 9007199254740999 | 9007199254741000 | 是 | 否 |

两份基准的格式都正确。转发前，宿主先保存独立核准的参数原文摘要。接收端核对 `per_group` 中对应指标的 `reference.sha256` 和整份计划，通过后再[按核准的程序摘要执行](#运行宿主核准的程序)。若等到转换后才首次核准，已经无法知道原配额。

#### 在绑定前核对参数原文

配额表可能先获批，稍后才决定按用量还是按超额排名。宿主可在转发前记录一次配额原文的 SHA-256。下面的摘要取自[上例](#按完整键对照上期报告)的 `budget`，共 288 个 UTF-8 字节，命令替换已去掉末尾换行。接收端传入收到的 `budget` 和事先保存的摘要。

```sh
approved=7c9fac2f5028f8ca0215d7c2f45856b9cfba913ecd9b76064b1816a98b3d49a9
./target/release/mica run --top-only --arg "budget@$approved=$budget" -e '
jsonl.sum_by(.tool, .units, 1)
jsonl.above(.sum, per_group($budget))' < examples/usage.jsonl
```

原件选出 `build`，用量 8、配额 7。只把配额改成 8，命令会在读取用量前报错，标准输出为空。如果转发时重新排版、改了字段顺序或多加换行，核对也会失败。应保留原文。收到后才对同一副本计算摘要，无法发现途中发生的改动。

* **用法**　在 `--arg`、`--from-arg`、MCP 的 `args` 和 Rust 的 `bind` 里都可传 `name@sha256=value`。将 `sha256` 替换为 64 位十六进制摘要，大小写均可。核对第一个等号之后的所有 UTF-8 字节。每个受检参数多用 65 字节，计入原有 4,096 字节上限。
* **核准范围**　宿主决定哪些值要核对，并提供可信的名称和摘要。报告、整数、文本均可使用。一个参数不符就拒绝整个绑定，`batch` 不创建任何任务。相同的名称和原值产生相同的程序摘要与请求编号。核对信息不写入任务，无法从回执推断宿主是否做过这次检查。仍要核准操作、单位、期间和本次输入。若宿主已持有可信的值，直接传原值即可。

#### 按回执绑定已保存的基准

若配额表或上期报告已保存在同一工作目录，用 `名称@report=任务号:请求编号` 指向原件。宿主不用先取出 `summary` 再转成 JSON。这样既避免将两个大整数配额转成同一个浮点数，也避免重排字段导致原文摘要不符。已有可信的小报告时可以继续直接传值。

下面在临时目录里保存上例的配额，按[提交前核准的请求编号](#提交前记录请求编号)读取。命令用 jq 提取两个字符串。清单中的摘要对应示例中的四行配额，含末尾换行。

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

结果仍是 `build`，用量 8、配额 7。去掉 `--top-only` 可在 `per_group[0].reference` 里核对 `receipt`、`groups` 和 `sha256`。摘要覆盖实际保存的 `summary` 原文，不含 CLI 输出的末尾换行。来源任务变了，即使数值相同，接收程序的摘要和请求编号也会改变。宿主仍须独立核准生产规则、期间、单位和输入。

* 只在 `per_group($budget)` 或 `same_metric($prior)` 的报告参数上用 `@report`。检查时按任务号和请求编号读取已完成、没有回复的[完整基准](#按完整键对照上期报告)，不再读取原文件。每个参数每次绑定加载一次。参数文本合计仍限 4,096 字节，每份原报告和最终报告各限 8 KiB。
* 在 `mica_check` 的顶层 `args` 里传同样的字符串并设 `pin: true`。核对计划和来源回执后，在同一会话用 `program_sha256` 提交，无需重传参数。[合并分段时](#合并后按原始键对照基准)把基准传给接收脚本。
* Rust 用 `Template::bind_with_reports` 或 `ReportTemplate::bind_with_reports`。预先计算带等待的请求时用 `RequestPlan::compile_with_reports`。宿主提供读取函数，按 `ExpectedRequest` 的两项标识核对任务，确认已完成且没有回复，返回原始摘要。程序不保留读取函数。

### 核对两期指标和筛选条件

[工具日志](examples/usage.jsonl)按工具分别合计 `units` 和 `duration_ms`，两份报告都有相同的四个键。接错上期报告会把 `build` 的 200 毫秒和 8 个用量单位相比，误报耗时增长。比较同一指标时用 `same_metric($prior)`。它保留[完整报告的核对](#按完整键对照上期报告)，并在读取本期数据前检查求和列与行筛选条件。

下面用两份清单找出体积增长超过 50% 的第一名。

```sh
prior=$(./target/release/mica run -e '
jsonl.sum_by(.extension, .bytes, all)
jsonl.report("quote_wide")' < examples/files.jsonl)
./target/release/mica run --top-only --arg "prior=$prior" -e '
jsonl.group_by(.extension, .bytes, growth_rate(.sum), 1)
jsonl.above(.sum, same_metric($prior))
jsonl.above(.growth_rate, ratio(1, 2))' < examples/files-grown.jsonl
```

结果为 `[{"key":"js","count":2,"sum":10240,"thresholds":{"sum":6144}}]`。

* **比较范围**　`.sum` 和 `.mean` 要求相同的求和列，`.max` 要求两边都对同一列取最大值，`indicator` 要求相同的命中条件。单独比较普通 `.count` 时，只要行筛选条件一致，就可以使用附带其他求和列的报告。普通 `totals` 输入缺少原始行的条件。要在合并时用 `same_metric($prior)`，请提供[已核准的生产程序与分段回执](#合并后按原始键对照基准)。
* **筛选条件**　两边需要相同的列、比较符、类型和绑定后的值。脚本中独立筛选条件的先后顺序可以不同。`> 12` 和 `>= 13` 按不同规则处理。若有意把用量与配额相比，或两期在脚本中按不同日期筛行，用 `per_group($prior)` 并自行核准差异。两期明细齐备时可以[一次扫描比较两期明细](#一次扫描比较两期明细)。
* **交付**　在 `check --pin`、`mica_check` 或完整报告的对应 `per_group` 项里核对 `reference.same_metric` 为 `true`，Rust 用 `GroupReference.same_metric`。转发 `quote_wide` 编号时保留精确值。若两边都误选同一项目，条件仍相同。宿主还须独立核对项目、来源、期间、单位、输入约束和[核准的请求编号](#提交前记录请求编号)。

### 比较两期的条件计数

哪些工具的扣款次数增加了？其中谁的净用量最高？次数只算正数，求和时保留退款。以上期的[用量样例](examples/usage.jsonl)为基础，本期再加两笔扣款。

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

`build` 从两笔增加到三笔，净用量 9，排名第一。`test` 从一笔增加到两笔，净用量 7。若先筛掉退款，`test` 就会以 12 比 11 排在前面。

* `count_if` 的列、比较符、类型和绑定值须完全相同，使用 `per_group` 时也一样。有记录但零次命中的组可以从零增加。缺键仍会停止交付。计算增长率需要正基数，条件计数不能作均值的分母。
* 转发报告时，组键、次数和合计要一起移动。若单独排序次数，可能出现没有正扣款、净用量却为正的工具。绑定基准时 Mica 会拒绝这种组合。
* 每组至少有一行匹配，且行数不小于命中次数。当 `count_if` 用 `>` 或 `>=` 将求和列与固定或绑定的整数比较时，Mica 还会检查各组的合计和次数能否由 `matched` 行产生。例如 `.duration_ms >= 1000` 命中零次，合计 2,100 毫秒，至少需要三行。负数可以抵消命中行的金额。
* 按另一列计数时，无法用这一条件推断合计。部分错配也可能满足这些约束，宿主须独立核准原始报告或回执。

### 一次扫描比较两期明细

两次构建的明细在同一份日志或[一组文件](#多份文件合计一次)里时，用 `jsonl.equals` 指定本期，再用 `same_metric(.build == $old: int)` 指定对照期。下面两个编号相差 1，转成 JavaScript 的 `Number` 就会合并。保留十进制文本，直接比较两期各类文件的大小，只复核增长超过 50% 的第一名。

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

结果为 `[{"key":"js","count":2,"sum":10240,"thresholds":{"sum":6144}}]`。完整报告的 `matched` 是本期 3 行，`prior_matched` 是对照期 3 行，`rows` 包括读到的所有明细。无需把上期整张排名表交给宿主。

* **范围**　两期使用同一列、同一类型、两个不同的值。数字参数两处都写 `: int`。文本可用 `jsonl.equals(.cycle, "dec")` 配 `same_metric(.cycle == "nov")`。对照值由宿主选定，Mica 不推算时间顺序。分组键不含这列。其他行筛选条件、键、求和列和计数条件两期共用。用 [`--preserve-matches`](#防止上游筛掉下游需要的行) 联查选列脚本时会核对两期明细都能保留。
* **判定**　默认两期都须有匹配行，缺组会停止交付。总共最多 2,048 个不同键。只有显式选择[并集](#比较进入和退出名单的组)才允许键集不同。任一期合计越界仍停止交付。合计为零仍算有记录。用 `growth_rate` 时基准必须为正。`.sum`、`.count`、`.mean` 可共享同一对照期。`.count` 只限制本期，要求两期都达到样本量时再加 [`.prior_count`](#两期都要有足够的观测)。`require_range(.sum, ...)` 检查两期。`require_unique` 在筛选前检查，若编号只在期内唯一，将期间列也列入标识。
* **核准**　输出自动保留 `quote_wide`。用 `check`、`mica_check` 或完整报告核对本期的 `equals_int` 或 `equals`，以及对应 `per_group` 项的 `bound` 和 `prior`。本例中 `prior` 是 `{"int":"9007199254740992"}`。Rust 用 `ReportSpec.conditions` 和 `GroupThreshold.prior` 检查 `PriorValue::Int` 或 `PriorValue::Text`。构造其他门槛时填 `prior: None`。仍须独立核对输入是否完整和两期的身份。只有上期报告时用 [`same_metric($prior)`](#核对两期指标和筛选条件)。

### 两期都要有足够的观测

每个工具在两期都须至少调用两次，只复核总耗时增加最多的一组。`build` 增加了 190 毫秒，排名第一，但上期只有一次调用。先取第一名再排除它，会漏掉增加了 62 毫秒的 `test`。在排名之前分别限制本期 `.count` 和上期 `.prior_count`。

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

结果为 `[{"key":"test","count":2,"sum":102,"thresholds":{"sum":40},"prior_count":2}]`。把上期两次 20 合为一次 40，总耗时不变，结果为 `[]`。有 `await` 时，只有第一种情况需要等待。

JavaScript 宿主可直接采用核准后的排名。若要核对增量，用 [`micaInt`](#跨语言交付大整数) 分别转换两期合计，再算 `micaInt(item.sum) - micaInt(item.thresholds.sum)`。[交接测试](tests/acceptance.py)中每笔都是安全整数，合计却超出了安全范围。两组实际分别增加 2 和 3，若将合计转成 `Number` 再相减，会得到 4 和 2，选错第一名。

假设每个订单在两期各需两张回执。`jsonl.require_unique(.order:int,.receipt:int)` 和 `jsonl.require_range(.receipt,1,3)` 让同一订单两期共用三个编号。需要四张回执时，Mica 会在读取账本前报错。如果编号每期重新分配，标识应包含期间列。带 `complete` 的区间仍要求每个编号在整份输入中只出现一次。

* **计数来源**　`.prior_count` 取同一键在对照期的 `.count`。合读明细时用 `group_by` 或 `count_by`。传入[独立报告](#按完整键对照上期报告)时，用 `same_metric($prior)` 或 `per_group($prior)`，报告须保留次数。多个指标可以共用同一份报告。只有合计、只附带门槛列、只有比值分母或同时使用不同对照来源时，无法确定上期次数。
* **计数口径**　`indicator` 的次数包含未命中的观测，适合核对两期的超时占比。合读明细或使用已保存的报告时，`count_if` 只统计各期符合该条件的行，可能为零。不能把条件计数与独立报告中的普通次数混用。两期的明细共用 500,000 行上限，分开的报告各自计数。缺组、越界或无效的增长率基准仍会停止交付，样本门槛不会掩盖错误。
* **核准**　`at_least` 包含等号，`above` 严格超过。上期次数下界为非负整数，可用参数。核对计划和报告中的 `min_prior_count`、上榜项的 `prior_count` 及本期 `count`。合读时，`prior_matched` 是上期所有匹配行数。Rust 在 `ReportSpec.min_prior_count` 中核对下界，未要求时填 `None`。样本量相同也不保证对象相同。

### 核对两期是否是同一批对象

比较同一批测试的耗时变化时，即使两个阶段各自的测试数量没变，换了用例也会误导复核。把用例编号写在 `require_pairs` 中，仍按阶段排名。比较同一批文件的大小时可改用 `jsonl.require_pairs(.path: text)`，仍按扩展名排名。若要统计包括新增文件在内的全部交付量，省略这项约束。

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

`compile` 平均增加 30 毫秒，排在增加 4 毫秒的 `verify` 前面。只交换十二月两行的编号，分组、次数和合计都不变，配对检查会在交付前报告第 2、3 行的对象换了组。JavaScript 的 `Number` 会把这两个编号合并。转发时保留原始字节，或按 [`quote_wide` 约定](#读回宿主转发的大整数)传递。若先舍入再补引号，两个不同对象可能被当成一对。需要原样转发时，在发送前记录字节摘要，接收时用 [`--input-sha256`](#核对宿主批准的输入) 核对。

* **声明**　在行筛选前写一次，完整写法为 `checked = jsonl.require_pairs(rows, .suite: text, .case_id: int)`。多列共同标识一个对象。按[唯一标识](#声明唯一标识)的类型规则检查每一行。只支持同一输入中的 `same_metric(.cycle == "nov")` 比较。标识中排除期间列。
* **范围**　默认只有两期通过行筛选的明细参与配对。每个标识在每期全局恰好出现一次，两次的完整分组键相同。顺序和文件可以不同。缺失、重复或换组都会停止交付，即使该组不会达标或上榜。`count_if` 只改变条件计数，未命中的观测仍参与配对。若还要检查所有输入行的期内唯一性，另写 `jsonl.require_unique(.cycle: text, .case_id: int)`。
* **核准**　用 `check`、`mica_check` 或完整报告的 `require_pairs` 核对按名称排序的列和类型。Rust 用 `ReportSpec.require_pairs`，未启用时填 `BTreeMap::new()`。默认范围填 `pair_before_filter: false`。扫描时按不同标识保存索引，等待时只保留报告，检查专用列的值不进入报告。两期都漏掉的对象仍需用独立清单核对。

把想比较的量留在配对标识之外。如果同时用 `.path` 和 `.bytes` 配对，配对成功的文件两次构建的大小必然相同，按扩展名汇总的字节数就不可能变化。若路径能唯一标识文件，只用 `.path` 配对。

当配对和两期共用的等值条件能证明指标不变时，Mica 会拒绝要求差异的规则。如果每对记录的条件判断结果必然相同，条件计数和命中占比也受此检查。合法比较遇到没有变化的数据仍可返回空榜。

间接相等也会锁定数值。按对象和费率配对，又写了 `jsonl.equals(.units,.rate)`，每对记录的用量就不可能变化。`jsonl.require_range(.units,.rate,.rate)` 也有同样的效果。若两个端点绑定到同一个整数，Mica 会在读取输入前重新检查。单侧限制仍可能允许变化。先配对再筛行时，一边可能被筛掉，只有两边都成立的等值关系才能用来判断数值固定。

### 先配对再筛行

昨天耗时 120 毫秒的用例今天只要 90 毫秒，就会退出“至少 100 毫秒”的慢项名单。看到空名单时，先确认今天确实测过该用例。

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

完整报告给出 `input_pairs: 2`、`prior_matched: 1` 和 `matched: 0`。有一个用例退出慢项名单，所在阶段的慢项数变化为 −1。删除今天的任一行都会停止交付，即使删掉的是一直很快的用例。两期都漏掉的对象还需要用独立清单核对。

* **配对。** 最后一个参数 `"before_filter"` 要求在选定的两期中，先核对每个对象及完整的分组键。2,048 个不同分组键的上限在筛行前检查。其他期间的记录不参与配对。至少要有一对完整记录。用预期的对象数核对 `input_pairs`。
* **计数。** 再对两边的观测分别应用其他筛选条件。选择[并集](#比较进入和退出名单的组)时，一期或两期都可以零命中。两期都没有命中的组不计入总量。其他对照方式仍按原有要求核对匹配行和键集。
* **核准。** 同时检查 `pair_before_filter: true` 和 `require_pairs`。Rust 中直接构造 `ReportSpec` 时需补上 `pair_before_filter`，原有脚本填 `false`。用 [`--preserve-matches`](#防止上游筛掉下游需要的行) 联查时，上游选列须保留这两期应用其他筛选条件前的全部记录。不要在发送端先丢掉耗时短的用例。

### 同时找出增加和减少最多的组

比较同一批操作的两期净用量，找出增加和减少最多的工具。宿主要复核增加量严格超过 2⁵³ 的组。下面每个输入整数用 JavaScript 的 `Number` 都能精确表示，但在宿主里相减会让第一组的增加量少 1，导致漏审。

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

`increases` 中先是 `build`，`delta` 为 `"9007199254740993"`，其次是 `test`，`delta` 为 `"9007199254740992"`。`decreases` 中 `review` 的 `delta` 为 `-5`。把这个结果记为 `top`，用 `top.increases.filter(r => BigInt(r.delta) > 2n ** 53n)` 只选中 `build`。两份名单都用 `sum` 表示本期值，`thresholds.sum` 表示基准值，`delta` 始终为本期减基准。

* **指标。** 在 `group_by` 的排名位置写 `changes(.count, 基准)`、`changes(.sum, 基准)` 或 `changes(.mean, 基准)`。平均值的 `delta` 保留约分前的有符号分子 `numerator` 和正分母 `denominator`。这也适用于 `indicator` 的命中占比变化。用精确整数交叉相乘比较分数。大整数[自动加引号](#跨语言交付大整数)，包括超出有符号 64 位范围的差额。宿主可用 `BigInt` 读取这些值。再次作为 Mica 的 `int` 传入时仍需在有符号 64 位范围内。
* **基准。** 可[在同一份输入中比较两期](#一次扫描比较两期明细)，用 `same_metric($prior)` 对照[完整的上期报告](#核对两期指标和筛选条件)，或用 `per_group(.budget)` 等[各组自己的基准](#每组有自己的门槛)。两期对比时缺组会停止交付，显式选择[并集](#比较进入和退出名单的组)时除外。[`require_pairs`](#核对两期是否是同一批对象) 还会检查对象身份。默认配对后行数相同。比较计数可用 `count_if`，观察同一批对象是否跨过门槛时也可[先配对再筛行](#先配对再筛行)。
* **名额。** 固定的组门槛作用于本期值。跳过未变化的组，`groups` 统计截取前有变化的合格组数。要判断是否遗漏，用完整报告核对 `limit` 和各方向的总数。若 `change_counts.increases` 大于 `top.increases.length`，增加名单就有遗漏。减少名单同样核对 `decreases`。两个方向各取 K 项，按差额绝对值从大到小排列，同分时按键升序。使用 [`reject_split_ties`](#固定名额遇到并列时停止) 时，任一方向拆开并列组，或合并后的报告超过 8 KiB，两份名单都不交付。只需一个方向或要限定最小变化量时用 [`excess`](#按超出门槛的差额排名) 或 [`headroom`](#按剩余额度排名)。
* **核准。** 上例的完整报告和检查计划包含 `rank_by: {"changes":"sum"}`，`per_group` 中有 `bound: {"different":"period"}` 与 `prior: {"text":"old"}`。Rust 核对 `GroupOrder::Changes` 和 `ReferenceBound::Different`。可以让两份名单一起等候文本答复。按位置答复和整份名单的范围检查要求单一排名。

### 分别核对增减名单

宿主批准 `build` 和 `test` 超出预算，预计 `lint` 和 `format` 低于预算。把下面的 33 和 27 互换，两边的榜首、组数、合计和发生变化的工具名单都一样，超额用量却给了另一项工具。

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

榜单显示 `build` 增加 15、`lint` 减少 15。互换两笔较小的用量后，Mica 在交付或等待复核前报错。把检查放在最后一道组筛选之后，可单独检查一侧，也可检查两侧。每一侧都要与宿主独立核准的**截榜前完整名单**一致。沿用[达标键编码](#核对哪些组达标)，空名单取零字节的摘要。

* 只有 `changes` 支持这两种写法。沿用排名时算出的精确差额判定方向，均值也一样。未变化的组不进入任何一侧。在 `"union"` 中，负余额离开名单后回到零，算作增加。
* `check`、`mica_check` 和完整报告在 `change_keys_sha256` 中列出要求核对的方向及其摘要。单参数写法仍核对两个方向的合并名单。若决策依赖每组金额，需另行核准。Rust 宿主可看 `ReportSpec.change_keys_sha256`，原结构体字面量补 `change_keys_sha256: None`。

### 对照全部合格组

两个资源池的每次调用仍分别耗时 10 和 100 毫秒。分给慢池的调用变多了，所有调用的平均耗时变了多少？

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

两张榜都为空，`groups` 为 0。看完整报告中的 `overall`，两个资源池（`overall.groups`）的总体均值从 120/3 升到 210/3 毫秒。精确差额 `delta` 是 `{"numerator":270,"denominator":9}`，即每次多了 30 毫秒。带 `await llm.analyze()` 的任务在**任一组或整体数值变化**时等待文本答复。即使空榜，宿主也要看任务状态。

* 给 `changes` 加上 `"overall"`，按本期组筛选条件选出合格的键，把这些键的两期数据都计入整体。相等的组也计入，之后才分别截取名次。`--top-only` 不含 `overall`。完整报告仍须在 8 KiB 以内。
* 对 `.sum` 和 `.count`，`current` 和 `reference` 为两侧合计。`delta` 等于 `current − reference`，也等于 `increases + decreases`。两侧差额带符号，包含未上榜的项。例如各取首名，+10 和 −9 看起来合计 +1。算上另一个 −9，实际为 −8。筛选后没有合格组时，各项合计为零。
* 对 `.mean`，两侧分别用总和除以各自的观测总数。`current`、`reference` 和 `delta` 都是精确分数，也适用于 `indicator` 的命中率。用 `same_metric` 或提供完整报告的 `per_group($prior)`。逐行门槛和任意比例不能证明样本量。筛选后没有样本时报错。均值不返回增减两侧的差额合计。
* 上例计划显示 `rank_by: {"changes_with_overall":"mean"}`，Rust 对应 `GroupOrder::ChangesWithOverall`。宿主需单独核准。分数各项也要[保留大整数精度](#跨语言交付大整数)。

### 比较进入和退出名单的组

两次运行中，耗时至少 100 毫秒的用例总共花了多少时间？两次都慢的 `a` 快了 20 毫秒。`b` 退出慢项名单，`c` 进入。只看 `a` 就会把结论看反。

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

看完整报告的 `overall.by_presence`。两期都有的组贡献 `both.delta` = −20 毫秒，仅本期有的组贡献 `current_only.delta` = +160 毫秒，仅上期有的组贡献 `prior_only.delta` = −110 毫秒。慢项总用时从 230 增至 260 毫秒，`overall.delta` 为 +30 毫秒。入选的每项计入全部耗时。并发执行时可能重叠，整轮墙钟还需另测。

* **先明确比较范围。** 宿主已确认两期输入完整，且需要把进入和退出名单的组一起计算时，才用 `"union"`。遗漏记录也会表现为退出名单。比较固定集合时保留默认的键集一致检查。要核对每个对象的身份，再用 [`require_pairs`](#核对两期是否是同一批对象)。即使选择并集，配对要求也不会放宽。
* **核对计划。** `check` 和 `mica_check` 显示 `rank_by: {"changes_over_union":"sum"}`，Rust 对应 `GroupOrder::ChangesOverUnion`。用同一份输入的两期明细比较 `.sum` 或 `.count`。先筛行，再分组。两期通常都要保留匹配行。[先配对再筛行](#先配对再筛行)并确认至少一对时，允许零命中。缺席的组没有均值。此模式不接受分组后的筛选或单独交付的基准报告。
* **读取结果。** 缺席的一侧按零计算。每个上榜条目用 `presence` 标明在哪一期出现。上期的退款消失后总额可能增加，只看增减方向无法判断进出。`overall.by_presence` 中三类组数在截榜前统计，包含实际合计为零和数值不变的组。只有非零差额会上榜。成员变化时，即使两张榜都为空，带文本复核的任务也会等待。保留完整报告和原始输入以供核对。

### 按超出门槛的差额排名

只有一个复核名额时，先明确要找用量最高的工具，还是超出各自配额最多的工具。`lint` 用了 9，配额 7，超出 2。`build` 扣除退款后用了 8，配额 5，超出 3。用 `.sum` 排名会选出 `lint`，用 `excess(.sum)` 会选出 `build`。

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

输出 `[{"key":"build","count":3,"sum":8,"thresholds":{"sum":5}}]`。`sum` 保留实际合计，`thresholds.sum` 保留配额。若将 `build` 的三处配额都改为 6，两组超额相同。用 `with_ties(1)` 交付两组，用 `reject_split_ties(1)` 在交付或等待前停止。

* **写法**　在 `group_by` 的排名位置写 `excess(.sum)`、`excess(.count)` 或 `excess(.mean)`，随后对相同指标使用 `above` 或 `at_least` 和 `per_group` 或 [`same_metric`](#核对两期指标和筛选条件)。`at_least` 包含差额为零的组。所有组共用一个门槛时，直接按原值排名即可。
* **增长**　以[上期完整报告](#按完整键对照上期报告)为基准时，用 `jsonl.group_by(.service, .ns, excess(.mean), 1)` 和 `jsonl.above(.mean, same_metric($previous))` 找出平均耗时增加最多的服务。比较的是本期均值减去上期均值，单位仍为纳秒。`indicator` 比较占比之差。上期 100% 的组不可能再增长，其他组照常比较。逐行附列也适用。
* **精度和交付**　Mica 合并各段、检查所有下界，再按精确差额降序排名。仅差额相同才按完整键升序处理并列。差额本身可能超过有符号 64 位，输出保留两边的原值并自动使用 `quote_wide`。宿主应直接沿用名次，浮点减法可能把不同的增长量算成相同。
* **核准**　用 `check` 或 `mica_check` 核对 `"rank_by":{"excess":"sum"}`、`per_group`、可选的[差额下界](#同时限制增加量和增长率)和名额。Rust 检查 `GroupOrder::Excess(GroupField::Sum)`。构造 `SplitTie` 时，差额并列用 `by_excess: true`，原值并列用 `false`。

### 同一指标同时检查统一门槛和各组基准

只复核总量严格超过 8 KiB 且超出各自配额的文件类型，名额给超额字节最多的一组。只按超额取第一名会得到 `map`。它刚好 8 KiB，宿主再将它排除，也看不到排在后面的 `js`。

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

输出 `[{"key":"js","count":2,"sum":10240,"thresholds":{"sum":7800}}]`。超额仍按各组的配额计算，`js` 超出 2440 字节。把最后一行的 2048 改成 0，结果为空，带 `await` 的脚本也会直接结束。

* **先筛组再排名**　对同一个 `.sum`、`.count` 或 `.mean`，统一上下限和分组基准可以交换顺序。统一门槛可传参，分组基准用 `per_group` 或 `same_metric`。先核对所有组的基准，再从同时达标的组里处理排名和并列。按 `excess` 或 `growth_rate` 排名的指标必须用 `above` 或 `at_least` 指定分组基准。
* **比较两期**　要找慢请求占比增幅最大的组，且本期占比必须过半，可以在 `jsonl.above(.mean, same_metric(.period == "old"))` 后加 `jsonl.above(.mean, ratio(1, 2))`。上期样本量另用 `.prior_count`。同一输入中的两期共用行数上限，每期至少占一行。
* **核准**　用 `check`、`mica_check` 或 Rust 的 `ReportSpec` 同时核对 `per_group` 和 `min_sum`、`min_count` 或 `min_mean`。单独求和或计数时看 `min_total`。本例完整报告保留 `"min_sum":{"above":8192}`，上榜项的 `thresholds.sum` 保留各自配额。只取 `--top-only` 时应另存核准计划。

### 按增长率排名

只复核增长超过 100% 且涨幅最大的一组。`map` 从 4096 增至 8192 字节，增加的字节最多，但恰好翻倍。`js` 的两份文件合计 6144 字节，比上期的 3000 字节增长 104.8%，只有它达标。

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

结果为 `[{"key":"js","count":2,"sum":6144,"thresholds":{"sum":3000}}]`。

* **基准**　在 `group_by` 里用 `growth_rate(.sum)`、`growth_rate(.count)` 或 `growth_rate(.mean)`，为同一指标指定 `per_group` 列或[上期完整报告](#按完整键对照上期报告)。比较相同指标时优先用 [`same_metric($prior)`](#核对两期指标和筛选条件)。增长率是本期值减去基准值，再除以基准值。所有匹配组的基准都必须大于零，即使另有最低样本量或名额限制。基准为零时若仍需比较增量，可用 [`excess`](#按超出门槛的差额排名)。
* **门槛**　写 `above` 要求严格超过，`at_least` 包含等号。基准条件和可选的 `.growth_rate` 条件必须同时满足。只有按增长率排名时才能设置后者。用 `ratio(1, 2)` 表示 50%，`ratio(1, 1)` 表示 100%。分子是非负的 `i64`，分母是正的 `u32`。例如命中占比从 10% 升到 15%，相对增长 50%，增加了 5 个百分点。
* **交付**　Mica 在截取名单和决定是否等待前精确比较增长率，包括 `reject_split_ties` 的并列判定。结果自动使用 `quote_wide`，保留原始合计、次数和 `thresholds`。宿主直接用入选名单，把百分比留给显示。即使输入都是安全整数，双精度除法或乘法也可能把刚超过 50% 的增长算成恰好 50%。
* **核准**　用 `check` 或 `mica_check` 核对 `"rank_by":{"growth_rate":"sum"}`、`per_group`、可选的 `min_growth_rate`、`min_excess` 和名额。Rust 用 `GroupOrder::GrowthRate(GroupField::Sum)` 和 `ReportSpec.min_growth_rate`，未设增长率门槛时填 `None`。构造 `SplitTie` 时仅增长率并列用 `by_growth_rate: true`，此时 `by_excess: false`。

### 同时限制增加量和增长率

复核体积增长最快的一类文件，要求增加超过 2 KiB，增长率也超过 20%。`svg` 从 380 增至 1000 字节，增幅最大，却只多了 620 字节。先取第一名再排除它会漏掉 `js`。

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

返回 `[{"key":"js","count":2,"sum":10240,"thresholds":{"sum":6144}}]`。将两处 6144 改成 8192，`js` 恰好多了 2048 字节，返回 `[]`。用 `jsonl.at_least(.excess, 2048)` 才包含等号。

* `.excess` 是本期值减去基准值，单位与排名指标相同。排名用 `excess(指标)` 或 `growth_rate(指标)`，基准可来自 `per_group` 或 `same_metric`。每组先满足基准条件和所有额外下界，再判断并列、名额和是否等待。用 `.count` 或 `.sum` 时下界写非负 `i64`。用 `.mean` 时也可以写 `ratio(分子, 分母)`，分子是非负 `i64`，分母是正 `u32`。可传入参数，例见 `jsonl.above(.excess, $bytes)`。
* 比较 `indicator` 的平均值时，`jsonl.above(.excess, ratio(5, 100))` 表示占比增加超过 **5 个百分点**。慢调用从 10/20 增至 11/20 时，恰好增加 5 个百分点，应排除。JavaScript 的 `11/20 - 10/20 > 0.05` 却是 `true`。用 `.growth_rate` 比较相对涨幅时，同一组增长了 10%。
* 合读两期明细并按次数变化排名时，Mica 会核对所需的最少记录数。若上期至少两个文件，本期最多三个，增长率能达到 50%，却不可能严格超过 50%。包含这个边界时写 `jsonl.at_least(.growth_rate, ratio(1, 2))`。若要求至少多两个文件，两期合计至少需要六条记录。使用 `count_if` 时，计算次数增长率要求上期至少命中一次。从零开始的增量可用 `excess(.count)`。
* 用 `check`、`mica_check` 或完整报告分别核对 `min_excess` 和 `min_growth_rate`。本例的 `min_excess` 是 `{"above":2048}`。Rust 用 `ReportSpec.min_excess`，未启用时填 `None`。使用默认的 [`require_pairs`](#核对两期是否是同一批对象) 时，两期配对后的普通行数相等，要求行数或其增长率严格增加会在读入前报错。`count_if` 的命中次数仍可变化。

### 一组占总量的多少

只复核净用量超过全部工具一半的那一组。以下两笔用量各自都能用 JavaScript `Number` 精确表示。若先相加，实际的 9007199254740995 会变成 9007199254740996，`build` 多出的一个单位就不足以让宿主判定它过半。

```sh
./target/release/mica run --top-only -e '
jsonl.sum_by(.tool, .units, 1)
jsonl.above(share(.sum), ratio(1, 2))' <<'DATA'
{"tool":"build","units":4503599627370498}
{"tool":"lint","units":4503599627370497}
DATA
```

输出 `[{"key":"build","sum":4503599627370498}]`。完整报告保留 `"total_sum":"9007199254740995"`。Mica 根据总量把份额门槛精确换算成整数界限。两笔用量改成相同的正数，结果为空，带 `await` 的脚本也会直接结束。

若要找至少占一半的错误类型，用 `at_least`。四条失败记录中，`cache-timeout` 占两条，恰好入选。改用 `above` 就得到空名单。

```sh
./target/release/mica run --top-only -e '
jsonl.equals(.status, "failed")
jsonl.count_by(.signature, 1)
jsonl.at_least(share(.count), ratio(1, 2))' < examples/ci.jsonl
```

* **分母包括谁**　先做行筛选，再取本期所有匹配组的总和。后续的组上下限、分组基准、名额和并列规则都不会缩小分母。上期数据只作基准。多份输入要先合并，在[分段汇总的接收端](#合并分段汇总)使用 `share`。`count_if` 只把条件成立的次数计入 `total_count`。
* **选择指标**　`share(.sum)` 和 `share(.count)` 各可设一个下界和一个上界，需先算出相应指标。用 `indicator` 统计慢请求时，`share(.sum)` 衡量本组慢请求占所有慢请求的份额，`.mean` 衡量[本组内的慢请求占比](#按命中占比排名)。按份额排名时，直接按相应的 `.sum` 或 `.count` 排名即可。
* **门槛与边界**　`above` 和 `below` 不含等号，`at_least` 和 `at_most` 含等号。用 `ratio(分子, 分母)`，可传参。分母为 1 到 4294967295，分子在 0 和分母之间，含两端。不能要求严格超过 1 或严格低于 0。`share(.sum)` 允许退款，每组最终净额须非负。所用总量须为正且不超过有符号 64 位上限，否则停止交付。无匹配组时返回空名单，省略总量。
* **核准与交付**　用 `check`、`mica_check` 或 Rust 的 `ReportSpec` 核对下界 `min_sum_share`、`min_count_share` 和上界 `max_sum_share`、`max_count_share`。构造 `ReportSpec` 时未启用的字段填 `None`。完整报告按需附上 `total_sum`、`total_count`，自动使用 [`quote_wide`](#跨语言交付大整数)。`--top-only` 省略分母。宿主已有全部匹配组或已知完整分母时，也能用精确整数直接判断。

### 按份额上限选择灰度组

先在一个边缘节点试运行新版本。按上一时段的字节数，选出流量最大且不超过全网 10% 的节点。

```sh
./target/release/mica run --top-only -e '
jsonl.sum_by(.edge, .bytes, 1)
jsonl.at_most(share(.sum), ratio(1, 10))' <<'DATA'
{"edge":"a","bytes":900719925474099}
{"edge":"b","bytes":900719925474098}
{"edge":"z","bytes":7205759403792792}
DATA
```

输出 `[{"key":"b","sum":900719925474098}]`。三个合计与总量 9007199254740989 都是 JavaScript 安全整数，但 `a` 的合计除以总量会舍入成 `0.1`。把 `a` 的合计乘 10，实际比总量大 1。使用核准的排名。宿主复核时可用 `10n * BigInt(item.sum) <= BigInt(report.total_sum)`。条件逐组生效。要同时采用多个节点，请[检查整份名单的总量](#检查整份名单的总量)。历史流量无法保证上线后的实际占比。

再看[工具日志](examples/usage.jsonl)。要试调一个阶段，要求它有耗时、涉及的扣款笔数不超过所有扣款的三分之一，按累计耗时取第一名。

```sh
./target/release/mica run --top-only -e '
jsonl.group_by(.stage, .duration_ms, .sum, 1, count_if(.units > 0))
jsonl.at_least(.sum, 1)
jsonl.at_most(share(.count), ratio(1, 3))' < examples/usage.jsonl
```

原日志中 `compile` 占 2/5，`check` 占 3/5，结果为空。把 `build` 的调整从 −2 改为 10，零耗时的调整组仍未入选，但总扣款增至 6 笔，`compile` 以 2/6 入选，累计 200 毫秒。把 `at_most` 改成 `below` 则不入选。`share(.count)` 的上限设为零时，只有用了 `count_if` 才可能有符合条件的组，且其他组必须至少有一次命中。

### 检查整份名单的总量

缓存最多装 12 KiB。按文件类型选最大的两组，保留末位并列。`at_most` 先排除单独就装不下的组，`require_range` 再核对整份名单。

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

选出 `js` 和 `css`，共 12,224 字节。把 `map` 增至 1,984 字节，末位并列让总量升到 14,208。三组各自都装得下，整份名单超限。Mica 报错，不交付部分名单，不创建等待任务。名次和并列政策保持不变，不自动改选更小的组合。

若两个节点要同时灰度，还要检查它们合计的流量份额。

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

`a` 和 `b` 合计 900719925474099 字节，恰占总体 9007199254740990 的 10%。只把未入选的 `z` 减少 1 字节，前两名不变，合计却超限。两个输入用 JavaScript `Number` 相除都得到 `0.1`。拿到完整报告的宿主可用 `10n * BigInt(report.top_sum) <= BigInt(report.total_sum)` 独立核对。

* **检查时机**　把名单检查放在全部组筛选之后、等待或交付之前。若让宿主从中选择，可另行[限制最终选中的条目](#限制最终选中的条目)。涉及平均值或命中率时可[按原始次数合并](#检查整份名单或所选条目的均值)。`top(.sum)` 把入选组的最终净额相加，`top(.count)` 累加次数，`count_if` 时只数命中。`groups` 仍是截取前的合格组数。`with_ties` 包括所有末位并列组。[`merged`](#两份排名共用复核名额) 每个键计一次。`separate` 和 `changes` 有两份名单，需先明确要采用的排名。只检查一个方向时用 `excess` 或 `headroom`。
* **份额和空名单**　`share(top(.sum))` 和 `share(top(.count))` 的分母来自本期全部匹配组，遵循[份额规则](#一组占总量的多少)。空名单的合计和次数均为零。若要求份额，必须有正分母，没有匹配组也会报错。分段时在[合并后](#合并分段汇总)检查。
* **上下界**　每种检查最多一次，两端都包含，可传参。合计用有符号 64 位整数，次数用非负整数，份额用 `0`、`1` 或区间内的 `ratio`。需要每组净额都非负时，在组筛选前另加 `jsonl.require_range(.sum, 0, 9223372036854775807)`。普通合计允许退款抵扣。
* **宿主核准**　核对 `require_top` 的检查顺序和范围。第二例为 `[{"sum_share":{"min":0,"max":{"numerator":1,"denominator":10}}}]`。Rust 的 `ReportSpec.require_top` 是 `&[TopRange]`，旧结构体字面量补 `&[]`。完整报告按需返回 `top_sum`、`top_count` 及分母，自动使用 `quote_wide`。`--top-only` 同样先检查，成功时只输出名单。

### 按命中占比排名

找出慢调用占比最高的阶段。耗时至少 50 毫秒算慢，阶段至少要有 2 次调用。把条件写在求和的位置，每次成立记 1，其余记 0。

```sh
./target/release/mica run --top-only -e 'jsonl.group_by(.stage, indicator(.duration_ms >= 50), .mean, 1)
jsonl.at_least(.count, 2)' < examples/usage.jsonl
```

```json
[{"key":"compile","count":2,"sum":2}]
```

[日志](examples/usage.jsonl)中 `compile` 有 2/2 次慢调用，`check` 有 3/4 次。按次数选会得到 `check`。先把低于 50 毫秒的行删掉，会让两组的慢调用占比都变成 100%。两段脚本交接时，用 [`--preserve-matches`](#防止上游筛掉下游需要的行) 检查上游是否保留了分母所需的行。

| 要核对的量 | `group_by` 中的写法 | `sum` | `count` |
| --- | --- | --- | --- |
| 慢调用占比 | `indicator(.duration_ms >= 50)` 作求和值，按 `.mean` 排名 | 慢调用次数 | 全部匹配次数 |
| 慢调用次数与总耗时 | `.duration_ms` 作求和值，末尾加 [`count_if(.duration_ms >= 50)`](#只数扣款但保留退款) | 全部匹配耗时 | 慢调用次数 |

* `indicator` 接受一个比较，例如 `.status == "failed"`、`.attempt == $n: int` 或 `.bytes >= $size`。先用行筛选确定分母，再在每个组内判断条件。不能同时写 `count_if`。零命中组仍有分母，只有命中才复核时加 `jsonl.at_least(.sum, 1)`。跨文件时先合并命中数和总次数。
* [构建清单](examples/files.jsonl)中，用 `jsonl.group_by(.extension, indicator(.bytes >= 4096), .mean, 1)` 得到 `map` 的 1/1。加 `jsonl.at_least(.count, 2)` 后返回 `js` 的 1/2。
* 占比下界在 0 到 1 之间，包含等号。67% 写成 `jsonl.at_least(.mean, ratio(67, 100))`。2/3 显示为整数百分比时是 67%，实际低于该门槛。用[原始分子和分母](#用上次的平均值作门槛)判定，最后再舍入。
* 用 `check`、`mica_check` 或完整报告核对 `"indicator":{"at_least":{"field":"duration_ms","value":50}}`、`"rank_by":"mean"` 和 `"min_count":2`。Rust 在 `report_spec()` 中用 `Metric::Indicator` 核对条件和下界。

### 每次调用都有自己的时限

只复核**超过一半调用超时**的服务。给[六条日志](examples/latency.jsonl)逐条补上时限，刚好用完时间算准时。按统一的 `.duration_ms >= 80` 会选中 `cart`。按每次调用自己的时限，`auth` 超时 2/3，`cart` 只有 1/3。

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

| 宿主需要什么 | 条件放在哪 | 这六行的结果 |
| --- | --- | --- |
| 超时占比 | 像上面那样用 `indicator`，按 `.mean` 比较 | 只有 `auth` 超过一半 |
| 超时次数和全部耗时 | `jsonl.group_by(.signature, .duration_ms, .sum, all, count_if(.duration_ms > .budget_ms))` | 两组都是 180 毫秒，超时分别为 2 次和 1 次 |
| 仅超时调用的耗时 | 先用 `jsonl.above(.duration_ms, .budget_ms)` 筛行，再用 `jsonl.sum_by(.signature, .duration_ms, all)` | 两组各 90 毫秒 |

先筛掉准时调用再算占比，结果会变成 2/2 和 1/1。分两段脚本时，用 [`--preserve-matches`](#防止上游筛掉下游需要的行) 检查上游是否保留分母。任何超时都必须停止交付时，用 [`jsonl.require_range(.duration_ms, 0, .budget_ms)`](#用同一行的列限定范围) 检查每一行。

同样的规则还能找出变大的文件。宿主按唯一的 `path` 配对[旧清单](examples/files.jsonl)和[新清单](examples/files-grown.jsonl)，确认路径集合相同，把旧大小放入新记录的 `previous`。先用 `jsonl.above(.bytes, .previous)` 再按扩展名求和，只有 `js` 的 8,192 字节。要保留所有当前文件的大小，改用 `count_if(.bytes > .previous)`。此时 `js` 合计 10,240 字节，其中一个文件变大。新增和删除的路径由宿主另行处理。

* 分组前的 `jsonl.above`、`jsonl.at_least`、`jsonl.equals` 分别对应 `>`、`>=`、`==`。两列必须是同一行的不同有符号 64 位整数列。右侧可以改用常量或参数，例如 `jsonl.above(.units, $quota)`。列名在编译时确定。两列都要逐行校验，包括被筛掉的行。
* 转发前按[大整数约定](#读回宿主转发的大整数)保留两列。JavaScript 读入未加引号的 `9007199254740993` 后可能已经得到 `9007199254740992`。此时再转 `BigInt` 也会漏掉一次超限。
* 在计划和报告中核对 `"indicator":{"compare_int":{"field":"duration_ms","op":"above","other":"budget_ms"}}`。只限制计数时检查 `count_if` 内的条件，筛行时检查顶层。Rust 宿主在 `MatchConditions` 和 `RowRequirement` 检查 `above` 和 `compare_int`，在指标中检查 `CountIf::Above` 或 `CountIf::CompareInt`。同时核对左右列、运算符、单位和时限来源。

**先检查是否有可能命中。** 假设服务只要出现超时就要复核。下面的规则还要求预警线不低于实际耗时。三个条件放在一起，任何记录都无法命中。

```mica
jsonl.above(.duration_ms, .limit_ms)
jsonl.at_least(.limit_ms, .warn_ms)
jsonl.at_least(.warn_ms, .duration_ms)
jsonl.count_by(.service, 1)
await llm.analyze()
```

`check` 会指出第 1 行的严格比较，列出 `.duration_ms > .limit_ms >= .warn_ms >= .duration_ms`。提交失败，不创建任务。如果最后一个比较是误加的，删去后重新核准规则。有效规则在实际数据上仍可能得到空榜，直接完成而无需等待。

* Mica 沿同一行的整数列追踪 `>=`、`>` 和两个方向的 `==`。绕一圈都允许相等时，各列可以取相同值。只要其中一步要求严格大于，就会矛盾。
* `require_range` 的列边界对每一行都有效。例如，要求付款额不超过发票额，发票额不超过批准额，再筛选付款额超过批准额的行，就会报错。每条 `require_row` 分别结合范围条件检查，不同要求可以由不同行满足。
* 即使没有闭环，整数范围也可能让条件无法成立。若已声明 `jsonl.require_range(.duration_ms,0,130)` 和 `jsonl.require_range(.budget_ms,130,300)`，筛选 `jsonl.above(.duration_ms,.budget_ms)` 至少需要 131 毫秒，超过了 130 毫秒的上限。每一步严格比较都至少相差 1，接近有符号 64 位整数边界时也一样。使用参数时，Mica 会在绑定后再核对。若业务上刚好达到预算也要复核，`jsonl.at_least(.duration_ms,.budget_ms)` 允许两列都为 130。
* `count_if` 零命中时仍可有合计，`indicator` 零命中时仍保留分母。只有规则要求正命中时，指标中的冲突才影响交付。通过这项检查不能保证实际存在匹配数据。

例如，`jsonl.require_range(.ms,0,100)` 规定耗时最多 100 毫秒，`jsonl.at_least(.limit,100)` 又要求时限至少 100 毫秒，就不可能出现超时。用 `jsonl.group_by(.service,indicator(.ms > .limit),.mean,all)` 仍会保留调用次数作为分母。再加 `jsonl.above(.sum,0)` 就要求至少超时一次，检查会失败。比较两期时分别使用各期绑定后的筛选值。门槛由输入列给出时，在扫描期间按组核对。

### 按两项排序

[文件清单](examples/files.jsonl)中，哪种扩展名的文件最多？数量相同时，优先复核总字节数较大的那种。`css` 和 `js` 都有两个文件。单按 `.count` 排名，`css` 因为键名靠前胜出。单按 `.sum` 排名，只有一个文件的 `map` 胜出。要让 `js` 的 6,144 字节排在 `css` 的 1,984 字节前面，把两项按优先级写在一起。

```sh
./target/release/mica run --top-only -e 'jsonl.group_by(.extension, .bytes, [.count, .sum], 1)' < examples/files.jsonl
```

```json
[{"key":"js","count":2,"sum":6144}]
```

反过来，先按净用量复核，同额时挑扣款次数较多的工具，用 `jsonl.group_by(.tool, .units, [.sum, .count], 1, count_if(.units >= 1))`。这里两项都降序，两项都相同时按键升序。比较发生在筛选达标组之后、截取前 K 名之前。分开取两份前 20 名可能都漏掉最终要找的组，见[提交和恢复用例](tests/acceptance.py)。

`check`、`mica_check` 和汇总报告用 `"rank_by":["count","sum"]` 表示先比较次数，反序表示先比较合计。按单项原值降序时仍使用字符串。Rust 的 `Metric::CountAndSum.rank_by` 对应 `GroupOrder::Pair([GroupField::Count, GroupField::Sum])` 或 `GroupOrder::One(GroupField::Count)` 等。宿主应核对完整顺序，再使用 `--top-only`。

### 按最低值排名

要选失败率最低的线路，不能只看失败次数。下面两条线路的失败率转换成 JavaScript `Number` 后都显示为 `0.009999999995`。如果宿主把它们当成并列，再按名称选择，就会选到 `a`。直接在 `group_by` 的排名位置写 `asc(.mean)`，让 Mica 在截取名单前比较分数。

```sh
./target/release/mica run --top-only -e '
jsonl.require_range(.failed, 0, .calls)
jsonl.group_by(.route, totals(.failed, .calls), asc(.mean), reject_split_ties(1))' <<'DATA'
{"route":"a","failed":20000001,"calls":2000000101}
{"route":"z","failed":20000000,"calls":2000000001}
DATA
```

输出 `[{"key":"z","count":2000000001,"sum":20000000}]`。两边交叉相乘只差 1，`z` 的失败率更低。若把第二行改成与第一行相同的次数和失败数，`reject_split_ties(1)` 会[拒绝拆开并列组](#固定名额遇到并列时停止)。需要交付所有并列最低的组时，用 `with_ties(1)`。

也可以单独指定[第二项](#按两项排序)的方向。要在调用最多的工具中优先试用平均耗时更短的工具，写成下面这样。

```sh
./target/release/mica run --top-only -e '
jsonl.group_by(.tool, .duration_ms, [.count, asc(.mean)], 1)' < examples/usage.jsonl
```

`build` 和 `test` 都调用了三次，分别耗时 200 和 102 毫秒。此时 `test` 排第一。只取次数第一名再查平均值，会按键名选到 `build`。

* **方向**　在 `group_by` 的单项或双项排名中，`.count`、`.sum`、`.mean` 默认降序，`asc` 包裹的那一项升序。两项必须是不同指标。指标都相同时始终按完整键升序。`asc` 不改变行筛选、组门槛或分母。要限制样本量，可在分组后加 `jsonl.at_least(.count, 100)`。要让超出预算的组退出排名，可先[按组筛选上限](#按组筛选上限)。是否采取行动仍由宿主核准。
* **核对**　`check`、`mica_check` 和完整报告中，两个例子的 `rank_by` 分别为 `{"asc":"mean"}` 和 `["count",{"asc":"mean"}]`。带 `asc` 的脚本自动使用 [`quote_wide`](#跨语言交付大整数)。Rust 用 `GroupOrder::sort_fields()` 读取这类排名的优先级和 `SortField::Asc` 或 `SortField::Desc`。宿主已持有完整候选时，也可以直接用精确整数交叉相乘。

### 分别按次数和合计排名

要查重试，先看扣款次数最多的工具。要检查额度，先看净用量最高的工具。两项都需要时，在 `group_by` 的排名位置写 `separate`。用[工具日志](examples/usage.jsonl)只读一遍，退款只影响合计。

```sh
./target/release/mica run --top-only -e 'jsonl.group_by(.tool, .units, separate, 1, count_if(.units >= 1))' < examples/usage.jsonl
```

```json
{"count":[{"key":"build","count":2,"sum":8}],"sum":[{"key":"lint","count":1,"sum":9}]}
```

用 `check` 或 `mica_check` 核对 `"rank_by":"separate"` 和 `limit`，Rust 用 `GroupOrder::Separate`。完整摘要中分别读取 `top.count` 和 `top.sum`。两份名单共享行筛选、分组键、组门槛和名额。各自按对应指标降序，同分时直接按键升序。`[.count, .sum]` 只交付一份名单，合计仅用于区分同次数的组。

* 同一组可以同时上榜。`groups` 只数一次达标组。数字名额对每份名单分别生效。`all` 要求两份名单都列全，整个摘要共用 8 KiB。没有达标组时 `top` 为 `{"count":[],"sum":[]}`。两份名单一起交给一次 `await` 或一起跳过等待。
* 用[构建清单](examples/files.jsonl)先执行 `jsonl.at_least(.bytes, 1024)`，再执行 `jsonl.group_by(.extension, .bytes, separate, 1)`。文件数第一是 `js`，有 2 个文件。总大小第一是 `map`，共 8,192 字节。
* 宿主可直接使用两份名单的顺序。即使所有明细和最终合计都能用 JavaScript 安全整数表示，退款前的小计仍可能超出范围。[回归用例](tests/acceptance.py)中，浮点累加会让本来并列的 `build` 少算 1，误选 `lint`。如需读取更大的合计，请用 [`--quote-wide-ints`](#跨语言交付大整数)。

### 两份排名共用复核名额

扣款次数和净用量各取第一名，每个工具只复核一次。用 `merged(2)` 允许最多两个不同工具。先用 `check` 核对规则，再取名单。

```sh
./target/release/mica run --top-only -e 'jsonl.group_by(.tool, .units, merged(2), 1, count_if(.units >= 1))' < examples/usage.jsonl
```

```json
[{"key":"build","count":2,"sum":8,"count_position":1},{"key":"lint","count":1,"sum":9,"sum_position":1}]
```

如果只有一个复核名额，改用 `merged(1)`。这里有两个工具，Mica 会报错，整份名单都不交付，提交时也不会创建等待任务。把 `build` 的退款从 −2 改成 −1 后，两者净用量同为 9。数字名额 `1` 按键选出 `build`，它同时占据两个第一，名单中只有它一项。若不允许按键打破并列，改用 [`reject_split_ties(1)`](#固定名额遇到并列时停止)。

* 两份排名各自使用与 [`separate`](#分别按次数和合计排名) 相同的规则。先按数字名额、`with_ties(k)`、`reject_split_ties(k)` 或 `all` 选组，再按完整分组键合并，最后检查总名额。`merged($slots)` 接受 0 到 2,048 的整数。0 只允许空名单。完整摘要仍须装进 8 KiB。
* `top` 先列次数榜，再依次追加只上合计榜的组。`count_position` 和 `sum_position` 是从 1 开始的展示位置，并列组也各有位置。缺少某一项表示没上该榜。按对应位置升序可还原原榜。数组长度是复核对象数，`groups` 是截取前的达标组数。请勿将数组顺序当成综合排名。
* `check`、`mica_check` 和完整摘要中应同时核对 `"rank_by":{"merged":{"max_groups":2}}` 和 `"limit":1`。Rust 宿主检查 `GroupOrder::Merged { max_groups: 2 }` 与 `GroupLimit::Top(1)`，可从 `MergedLimitExceeded` 读取准许数和实际所需数。
* Mica 在编码前比较完整键。JavaScript 按键派单时，仍需用 [`--quote-wide-ints`](#跨语言交付大整数) 保留大整数，并按[全部分量](#在-javascript-中查找组合键)识别对象。重试时由宿主结合请求标识和分组键避免重复派单。

### 只数扣款但保留退款

复核至少有两笔正向扣款且净额至少为 8 的工具。在 `group_by` 末尾加 `count_if`，只让正数增加次数。

```text
jsonl.group_by(.tool, .units, .sum, 1, count_if(.units >= 1))
jsonl.at_least(.count, 2)
jsonl.at_least(.sum, 8)
```

| `build` 的三笔用量 | 扣款次数 | 净额 | 送审 |
| --- | ---: | ---: | --- |
| 6、4、−2 | 2 | 8 | 是 |
| 9、0、−1 | 1 | 8 | 否 |
| 6、4、−3 | 2 | 7 | 否 |

在[原日志](examples/usage.jsonl)上，`matched` 仍是 8，`top` 中只有 `{"key":"build","count":2,"sum":8}`。直接数行会把第二种情况也送审。先用 `jsonl.at_least(.units, 1)` 筛行会把第三种情况的净额算成 10。

* 若要计算占比，用 [`indicator`](#按命中占比排名)。`count_if` 只作用于 `.count`，不改变 `matched` 或 `.sum`。次数为零的组也有合计。如果只希望为次数大于零的组等待回复，加 `jsonl.at_least(.count, 1)`。
* 最多写一个比较。`>` 和 `>=` 用于有符号 64 位整数，`==` 用于文本或整数。右侧可用参数，比较整数时还可用[另一列](#每次调用都有自己的时限)。涉及的输入字段都遵守 `--fields` 和逐行校验。例如 `jsonl.group_by(.signature, .duration_ms, .sum, 3, count_if(.status == "failed"))` 只数失败，耗时包含成功的尝试。
* 次数下界为正时，必须存在可能命中的行。例如，`jsonl.require_range(.used,0,.quota)` 和 `jsonl.require_range(.quota,0,100)` 使 `count_if(.used >= 101)` 永远无法命中。要求 `top(.count)` 或 `selected(.count)` 大于零时也会报错。使用 `indicator` 时，命中数记在 `.sum`，未命中的行仍计入分母。允许零命中时，原来的合计或分母仍会保留。
* [输入范围](#交付前检查整数范围)也会限制 `count_if` 和 `indicator`。例如已声明 `jsonl.require_range(.duration_ms,0,130)`，则 `indicator(.duration_ms > 130)` 恒为零。再要求 `jsonl.above(.mean,0)`，会在扫描前报错。若恰好 130 也算命中，用 `>= 130`。比较两列时，耗时最大为 130、预算最小为 130 也能排除严格超时。Mica 检查已知边界，每次绑定参数后再核对。条件可行时，实际数据仍可能没有命中。

### 给同一份脚本传入不同的值

单个文件满 1 KiB 才计入合计。只想改变每组送审的门槛时，把可变的值写成 `$floor`。在终端用单引号保留源码中的 `$`。

```sh
rule='jsonl.at_least(.bytes, 1024)
jsonl.sum_by(.extension, .bytes, 3)
jsonl.at_least(.sum, $floor)'
./target/release/mica check -e "$rule" --arg floor=5120
./target/release/mica --home "$FILES_HOME" run -e "$rule" --arg floor=5120 < examples/files.jsonl
```

[清单](examples/files.jsonl)上有 4 行命中，达标组为 `map` 和 `js`。用 `--arg floor=1024` 再运行，`css` 也达标。把源码里两个 1024 一起改成 5120 会漏掉 `js`。核对计划时，行门槛 `at_least.value` 始终为 1024，只有组门槛 `min_total` 变化。

* `check`、`run`、`submit`、`batch` 都接受 `--arg 名称=值`。每个名称传一次，多处引用共享这个值。缺少、多传、重复或类型冲突都会报错。一次调用中的所有任务共用这组值。
* 名称遵守输入字段的标识符规则。可替换整数上下界、排名名额、文本或整数等值条件、指定键和[按组对照的完整报告](#按完整键对照上期报告)，字段和操作固定。参数独占一个值位置。源码中的 `"$tool"` 是普通文本。第一个等号之后的内容直接作为值，保留逗号、引号和后续等号。例如 `--arg 'tool=format, lint'`。
* 所有参数文本合计最多 4,096 个 UTF-8 字节，源码另计。若参数在转发前已获核准，可用 [`名称@摘要=值` 核对原文](#在绑定前核对参数原文)。每处使用仍遵守对应的类型和范围限制。检查结果和保存的摘要会显示实际条件，命令行参数也可能进入历史记录。请勿传入密钥。

MCP 的 `mica_check`、`mica_submit` 和 `mica_batch` 使用字符串数组 `args`。下面的检查保持只取第一名。传大整数时，从精确整数或原始十进制文本生成参数。需要保留返回值精度时，参见[跨语言交付大整数](#跨语言交付大整数)。

```json
{"script":"jsonl.sum_by(.tool, .units, 1)\njsonl.at_least(.sum, $floor)","args":["floor=8"]}
```

Rust 宿主可编译一次，重复绑定。用 `Template::compile_for` 可以在编译时顺便核对输入字段。每次 `bind` 产生独立的 `Program`，绑定失败不会影响旧程序。

```rust
let template = mica::Template::compile(
    "jsonl.sum_by(.tool, .units, 1)\njsonl.at_least(.sum, $floor)"
)?;
let first = template.bind(&["floor=8"])?;
let second = template.bind(&["floor=9"])?;
assert_eq!(first.counts(log)?.groups, 2);
assert_eq!(second.counts(log)?.groups, 1);
```

这里的 `log` 是[工具日志](examples/usage.jsonl)的字节切片。若宿主已有接收门槛的函数，直接传参即可。

### 检查阶段有哪些工具耗时至少 50 毫秒？

[工具日志](examples/usage.jsonl)里有 4 条记录属于检查阶段，5 条耗时至少 50 毫秒，只有 **3 条**同时满足这两个条件。下面的[五行脚本](examples/slow-checks.mica)只需读一遍这 8 条记录。

**一次性查询可以省掉脚本文件。** 用 `-e` 或 `--code` 把整段 Mica 代码作为一个参数传入。换行会保留，标准输入留给 JSONL 数据。

```sh
query='rows = jsonl.read(run)
checks = jsonl.equals(rows, .stage, "check")
slow = jsonl.at_least(checks, .duration_ms, 50)
tools = jsonl.count_by(slow, .tool, 5)
return report(run, tools)'
./target/release/mica check --code "$query"
./target/release/mica --home "$FILES_HOME" run -e "$query" < examples/usage.jsonl
```

已保存脚本时，用 `./target/release/mica --home "$FILES_HOME" run examples/slow-checks.mica < examples/usage.jsonl` 得到相同的 JSON。两种写法共用检查器，脚本上限均为 4,096 个 UTF-8 字节。每次只选一种。命令行参数可能出现在历史记录或进程列表里，私有脚本请用文件。`submit` 和 `batch` 的 `--script` 仍接受文件路径。

结果中 `format, lint`、`lint`、`test` 各出现一次。把计数调用改为 `jsonl.sum_by(slow, .tool, .units, 5)` 就能按工具累计用量。两种条件也能和 `count_value` 或 `sum_value` 一起使用。

即使第一个条件不匹配，[读取器](src/stream/records.rs)仍会检查所有选中字段。同一个文本值可以同时用于比较和分组，同一个整数可以同时用于筛选和求和。调换筛选顺序不影响执行计划和摘要。[重试已保存的任务](tests/acceptance.py)时仍需使用原脚本。

| 匹配记录数 | 只按文本 | 只看下界 | 两者同时成立 |
| --- | ---: | ---: | ---: |
| 至少 4,096 字节的 js 文件 | 2 | 2 | 1 |
| 检查阶段耗时至少 50 毫秒的事件 | 4 | 5 | 3 |
| 耗时至少 100 毫秒的失败测试 | 4 | 4 | 3 |

运行 `python3 examples/filters.py` 可将[两种顺序与 Python 对照](examples/filters.py)。测试数据在 [ci.jsonl](examples/ci.jsonl) 上追加了一次耗时 9,000 毫秒的通过记录。[这三组结果](evidence/filters.json)单独记录，不计入 30 道练习。每份输入只启动一个 Mica 进程，批量运行四段脚本。每段脚本独立扫描输入。宿主核对输入摘要、脚本编号和顺序，再把两种筛选顺序的结果与 Python 对照。

**已经在用 Python 进程？** 处理这几份输入时，直接调用[这个函数](examples/count_filtered.py)更快。如果每次都要启动一条命令，可以[比较两种启动方式](#启动命令还是调用函数)。

**已经在用 jq？** 这份输入的排名只占 85 字节。[再加 19 字节能知道什么](#前五名相同却多了一组)？

### 慢的那次调用，真的计费了吗？

宿主只想送审检查阶段里耗时至少 50 毫秒、计费至少 1 个单位的 `test` 调用。[日志](examples/usage.jsonl)里有一次慢调用，也有一次付费调用。关键在于这两个条件是否落在**同一条记录**上。

```text
jsonl.equals(.stage, "check")
jsonl.at_least(.duration_ms, 50)
jsonl.at_least(.units, 1)
jsonl.count_value(.tool, "test")
```

| 计费归属 | 62 毫秒那次 | 40 毫秒那次 | 慢调用数 | 计费调用数 | 同时命中 | 宿主决定 |
| --- | ---: | ---: | ---: | ---: | ---: | --- |
| 原始记录 | 0 | 5 | 1 | 1 | 0 | 通过 |
| 把 5 个单位移给另一次调用 | 5 | 0 | 1 | 1 | 1 | 送审 |

用[已有函数](examples/count_filtered.py)分别统计耗时和计费，两份日志会得到完全相同的两份报告。只看报告无法知道哪次调用同时满足条件。[这段脚本](examples/paid-check.mica)在每一行检查全部条件。宿主在 `Program::matched` 返回正数时送审。出现错误就暂不决定，即使之前已有记录命中。

```sh
./target/release/mica --home "$FILES_HOME" run examples/paid-check.mica < examples/usage.jsonl
python3 examples/paid_check.py
```

[复现程序](examples/paid_check.py)用直接调用的 Python 函数和分两段执行的 Mica 脚本核对了两次决定。合成一段脚本后，每份日志都省去了 86 字节的中间 JSONL。追加一条缺少 `units` 的第九行时，单段脚本报错，没有输出。

**Agent 需要传多少内容？** 这份[手写对照](evidence/paid-check.json)把全部 490 字节原始记录留在宿主。以原始日志为例，计入 195 字节的题目、工具说明、答案和 6 字节的宿主回传。首次使用，Python 共 439 字节，Mica 共 546 字节。复用说明后，分别为 356 和 323 字节。Python 函数假设输入是已解析的有效记录，规则固定时可直接保留。这里只统计两份特定答案的 UTF-8 字节数，没有调用模型。

### 下游需要逐行清单时

构建工具要拿到每个至少 1,024 字节的文件，只需要路径和大小。两行脚本就能把[构建清单](examples/files.jsonl)交给下一步。

```text
jsonl.at_least(.bytes, 1024)
jsonl.select(.path: text, .bytes: int)
```

```sh
./target/release/mica --home "$FILES_HOME" run examples/paths.mica < examples/files.jsonl
./target/release/mica --home "$FILES_HOME" run examples/slow-tools.mica < examples/usage.jsonl
```

[第一份脚本](examples/paths.mica)输出四行。把输入倒序，第一行变为 `app.js.map`。把原始首行再加一次，输出就有五行。按路径分组求和仍然只有四组，倒序前后的摘要也完全一样。

```jsonl
{"path":"app.js","bytes":4096}
{"path":"app.css","bytes":1024}
{"path":"vendor.js","bytes":2048}
{"path":"app.js.map","bytes":8192}
```

[第二份脚本](examples/slow-tools.mica)保留耗时至少 50 毫秒的工具调用。下游会分别收到 `build` 的 130 和 70 毫秒两条记录。两份脚本都按输入顺序逐行输出 JSON，只保留列出的字段。

**什么时候可以交给下游？** `jsonl.select` 必须是简写的最后一行。至少选一列，列名不能重复。每行的输出列和筛选列都必须恰好出现一次，即使这一行会被过滤。要求 `text` 为字符串，`int` 为有符号 64 位整数。路径可以超过分组键的 128 字节限制，仍受每行 16 KiB 的输入限制。空输入报错，默认有输入但无匹配时正常退出且输出零字节。也可以[写出末尾记录数](#确认清单已交付完毕)。

[读取器](src/stream/select.rs)扫描一次，在内存中暂存编码后的输出，最多交付 32 MiB。筛选、标识和输出合计用到的不同字段不超过 4 个时，行内的临时列表无需单独分配堆内存。更多列会自动扩展。转义文本、唯一性索引和输出仍可能分配内存。

首行也要等输入校验完毕才写出。遇到坏行时标准输出为空。写出过程本身仍可能出错，接收方应先检查退出状态再使用结果。可用本地 `check`、从标准输入或 [`--parts`](#多份文件合计一次) 读取的 `run` 以及 Rust 的 `Program::run` 或 `Program::run_parts`。不能搭配 `--top-only`、`--manifest`、持久化任务或 MCP。

**已有工具怎么选？** 已知字段类型时，短 jq 就够了。已有 Python 进程可直接调用[函数](examples/project_rows.py)。需要单独启动脚本并检查字段时，可以比较 Mica 和先收集再输出的 jq。

```sh
jq -c 'select(.bytes >= 1024) | {path,bytes}' < examples/files.jsonl
python3 -S -B examples/project_rows.py files < examples/files.jsonl
python3 examples/handoff.py --jq
python3 examples/select_rows.py
python3 examples/select_rows.py --compare
```

最后三条命令需要本地 jq。[原始对照](evidence/handoff.json)中，带字段检查的流式 jq 和 Python 在第二行发现错误前都已经写出一行。[本地接收方](examples/handoff.py)丢弃了这些内容。把 jq 改成先收集匹配行再输出的 `[inputs | …][]`，与 Mica [核对同一批 18 组输入](evidence/select-rows.json)。两者都正确交付 10 组有效输入，在 8 组错误输入上均未输出任何字节。只用小整数做跨工具比较，类型、重复字段检查和数值范围可能不同。

**从准备好的文件到接收方核对通过，耗时多少？** 下表为四轮中位数，单位为毫秒。包含打开文件、运行脚本、暂存和逐行核对。前四列方法每次启动新进程，最后一列在已有进程中执行相同的 Python 函数。

| 输入行数 | Mica | jq | 暂存后输出的 jq | 独立 Python | 进程内 Python |
| --- | ---: | ---: | ---: | ---: | ---: |
| 文件 · 6 | 6.274 | 6.413 | 5.971 | 23.956 | 0.425 |
| 文件 · 1,536 | 8.386 | 11.094 | 12.370 | 29.794 | 5.477 |
| 调用 · 8 | 6.668 | 6.244 | 6.214 | 25.107 | 0.417 |
| 调用 · 2,048 | 9.398 | 13.784 | 15.605 | 34.484 | 7.370 |

[复现程序](examples/select_rows.py)和[逐次记录](evidence/select-cost.json)使用 macOS arm64、Mica 0.22.0、jq 1.7.1 和 Python 3.14.4。较大输入是把原文件重复 256 次。最大的输出只有 45,056 字节。已有 Python 进程在四组中都最快。原始小文件上，先收集再输出的 jq 也略快于 Mica。样本很少，不能据此估算 Agent 编写、修正、模型费用或真实工具执行的节省。记录中的峰值内存仅覆盖子进程。

### 确认清单已交付完毕

[文件清单](examples/files.jsonl)中，最大的文件有 8,192 字节。如果只转发至少 8,193 字节的文件，接收方如何区分确实没有命中和根本没收到数据？给 `select` 和 `read` 都加 `"counted"`。

```sh
./target/release/mica run -e 'jsonl.at_least(.bytes, 8193)
jsonl.select(.extension: text, .bytes: int, "counted")' < examples/files.jsonl |
./target/release/mica run --top-only -e 'jsonl.read("counted")
jsonl.at_least(.bytes, 8193)
jsonl.count_by(.extension, 2)'
```

上游输出一行 `["rows",0]`，下游得到 `[]`。两处都改为 8,192 时，上游交出一个对象，再写 `["rows",1]`，下游得到 `[{"key":"map","count":1}]`。管道仅演示两端，宿主采用结果前要确认两端都成功退出。

* **交付格式。** 每行一个数据对象，最后另起一行写 `["rows",N]`，N 为本份实际交付的对象数，使用非负 JSON 整数。转发时保留这一行。零字节、缺少末行、数目不符、末行重复或后面还有内容都会报错。接收端不会交出部分结果或为这份输入创建任务。若要求[指定记录存在](#要求输入中有指定记录)，零行仍然无法通过。
* **多文件。** [`--parts`](#多份文件合计一次) 分别检查每份文件的末行，再按完整输入交付一个结果。用 `select` 合并输出时只写一次总数。标记计入 `input_bytes` 和 32 MiB 预算，数据行号、`rows`、`matched` 和 50 万行上限只数对象。每行含换行最多 16 KiB。
* **检查两端。** [`check --from-select`](#检查两段脚本之间的交接) 和 `mica_check` 会核对发送端 `output_counted` 与接收端 `input_counted`。Rust 宿主查看 `SelectionSpec.output_counted` 和 `MatchConditions.input_counted`。未启用时计划省略对应字段。转发大整数时发送端加 `--quote-wide-ints`，接收端写 `jsonl.read("quote_wide", "counted")`。完整写法为 `rows = jsonl.read(run, "quote_wide", "counted")`。
* **适用边界。** 如果漏掉最后一笔退款，剩余行仍是合法 JSON 对象。末行检查能发现少行或缺尾，不能发现等量替换、重排或整份文件缺失。按需要另行[核对输入字节](#核对宿主批准的输入)或[核对整份清单](#核对整份文件清单)。要防止上游过早删行，使用 [`--preserve-matches`](#防止上游筛掉下游需要的行)。只接收对象的工具继续使用普通 JSONL。

### 跨语言交付大整数

**超出 8 PiB 配额 1 字节，宿主能看出来吗？** 下面两条记录的字节数都能用 JavaScript 的 `Number` 精确表示。它们合计 9,007,199,254,740,993 字节，默认的 `JSON.parse` 会把这个数读成 9,007,199,254,740,992，刚好等于配额。同样的舍入还会把相邻的两个大整数事件编号合并成一个。

```sh
printf '%s\n' '{"extension":"map","bytes":4503599627370496}' \
  '{"extension":"map","bytes":4503599627370497}' |
  ./target/release/mica --quote-wide-ints run examples/size-short.mica
```

结果中 `top[0].sum` 是 `"9007199254740993"`。开启 `--quote-wide-ints` 后，绝对值达到 2⁵³ 的整数以十进制字符串交付，较小的整数仍是 JSON 数字。只转换约定为整数的字段，保留文本键的原样。下面的 JavaScript 在读到缺失值或不安全的数字时抛错，宿主应暂停决定。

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

**先确认合计真的相等，再比较笔数。** 两个独立任务各交一名候选，宿主只有一个名额。[交接测试](tests/acceptance.py)里的每一笔都在安全整数范围内。`lint` 两笔合计 9,007,199,254,740,993，`build` 三笔合计 9,007,199,254,740,992。普通 JSON 数字经 `JSON.parse` 后打平，按笔数会误选 `build`。此时再转 `BigInt` 已经晚了。

同一输入可直接让 Mica [按两项排序](#按两项排序)取第一名。确实要比较两份独立结果时，双方都用 `--quote-wide-ints`，按 `micaInt(a.sum) > micaInt(b.sum)` 比较合计。只有 `micaInt(a.sum) === micaInt(b.sum)` 时才比较笔数。直接比较字符串也可能出错，例如 `"9999999999999999"` 会排在 `"10000000000000000"` 前面。若同一工具的记录分散在多份输入中，应[先合并明细再排名](#多份文件合计一次)，只比较每份的第一名可能漏选。

在 `check`、`run` 和读取任务时使用同一选项。它覆盖筛选下界、范围上下界、整数等值条件、整数分组键、排名、`--top-only`、清单和 `jsonl.select` 的整数列。启动 MCP 时用 `mica --quote-wide-ints serve`。解析工具返回的 `content[0].text` 后，取任务的 `summary` 作为上面的 `report`。分页以实际返回字节数为准，沿 `next_after` 读到末页。用 `Program::compile` 或普通 `Template::bind` 得到程序后，Rust 宿主可按次调用 `program.run_with_integers(input, mica::JsonIntegers::QuoteWide)`。

每个加引号的整数多占两个字节。默认输出、输入类型、求和范围、已存摘要和请求编号不变，旧任务可以直接读回。宿主若用 Python 的 `json.loads` 等能精确读取 64 位整数的解析器，沿用默认格式即可。

也要保留输入精度。9,007,199,254,740,993 和 −9,007,199,254,740,992 的净额是 1。若宿主先用双精度浮点数读入再转发，净额可能变成 0，导致漏审。请直接传原始 JSONL，或用精确整数生成输入。输出选项无法修复已舍入的值。中途必须重新编码时，可[核对选列值](#重新排版后核对选列值)。

### 重启后保留大整数

同一份报告可能由一个进程提交，另一个进程读待办，再由第三个进程按编号派单。`--quote-wide-ints` 只影响本次调用。若后续进程漏传选项，JavaScript 可能把相差 1 的两个编号当成同一个。需要每次交付都保留大整数时，在脚本的返回值上声明 `"quote_wide"`。

```text
rows = jsonl.read(run)
sizes = jsonl.sum_by(rows, .extension, .bytes, 3)
reply = await llm.analyze(sizes)
return report(run, sizes, reply, "quote_wide")
```

上面的 [8 PiB 例子](#跨语言交付大整数)超出配额 1 字节。即使新进程不传选项，`show`、`pending --details` 和对应的 MCP 工具仍会在 `summary.top[0].sum` 交付 `"9007199254740993"`。用 `micaInt` 做整数比较。只核对请求编号无法判断返回值的编码。

* **同步报告**　完整写法用 `return report(run, sizes, "quote_wide")`。短写法在汇总和组筛选之后，最后加一行 `jsonl.report("quote_wide")`。
* **转发明细**　用 `jsonl.select(.id: int, .tool: text, "quote_wide", "counted")`。不需要末尾计数时可省略 `"counted"`。接收方单独声明 `jsonl.read("quote_wide", "counted")`。[检查交接](#检查两段脚本之间的交接)时会从选列推导格式。输出声明不改变输入要求。
* **核准规则**　格式只能写成字面量。`check --pin` 和开启 `pin` 的 `mica_check` 返回的 `plan.output_integers` 标明脚本要求，外层 `output_integers` 是本次生效的格式。声明后两项均为 `"quote_wide"`。重复添加命令行选项不会改变程序摘要。删掉声明会改变摘要。Rust 的 `ReportSpec` 和 `SelectionSpec` 新增 `output_integers`，用结构体字面量时须填写该字段。用 `program.output_integers(requested)` 查询生效格式。
* **读输入前**　无参数的报告和只把参数用作 SHA-256 摘要的报告在编译时检查条件的编码大小。每份摘要都是 64 位十六进制数，每次绑定仍会核对传入的摘要。其他模板在每次绑定后检查大小。条件的编码大小计入字段说明、重复值、JSON 转义和脚本要求的引号。例如，紧凑的标识列清单会展开为每列的名称和类型。检查会给行数、命中数、组数、输入字节数、单榜或双榜的空列表，以及脚本要求的输出标记预留空间。报告中要写出的截取规则也计入下限。例如，`with_ties(9)` 改成 `with_ties(10)`，即使没有命中也会多用一个字节。若下限超过 8 KiB，Mica 会在核准前拒绝脚本或本次绑定。运行时仍要核对包含实际计数和排名的完整摘要。选列直接输出行，不生成报告摘要。
* **保存与回读**　完整摘要中的 `"output_integers":"quote_wide"` 和引号都计入 8 KiB。未声明的脚本仍按普通数字保存。混合读取新旧任务时，给读取命令加 `--quote-wide-ints`，或逐份核对声明再使用。已经被宿主舍入的数据无法恢复。

### 在 JavaScript 中查找组合键

假设 `["a","b,c"]` 超额 1 个单位，`["a,b","c"]` 恰好用完配额。用 `obj[key] = sum` 建表会把两组都写到 `"a,b,c"`，排在后面的第二组会覆盖第一组。直接把数组当作 `Map` 的键时，用内容相同的新数组也查不到原值。

宿主已核准 `jsonl.sum_by([.project, .tool], .units, all)` 及输入，并用 `--quote-wide-ints` 取得完整报告。若要多次查表，保留字段顺序，用 `JSON.stringify` 给每对文本编码。下面沿用上面的 `micaInt`。这笔复核必须找到指定组合，缺失时停止决定。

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

配额固定且只需超额名单时，在脚本末尾加 `jsonl.above(.sum, 9007199254740992)` 即可，宿主直接遍历结果。JavaScript 的 `Number` 给这项配额加一仍等于原值，若用作 `at_least` 的下界会误收恰好用完配额的组。

### 合并两份复核名单

如果能在提交前确定总名额，用 [`merged`](#两份排名共用复核名额) 在交付前核对。已有 `separate` 报告也能在宿主中合并。

当同一组只需复核一次时，保留它上榜的全部原因。假设宿主已核准 `jsonl.group_by([.team, .tool], .units, separate, with_ties(1))`。`["a","b,c"]` 用量为 3 和 3，`["a,b","c"]` 为 4 和 1。两个组都按次数上榜，前者还按合计上榜。两份名单共三项，需要复核两个组。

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

把完整摘要传给 `reviewGroups`。该函数只合并同一份摘要里的重复键。重试同一请求时，外部操作仍由宿主结合请求标识和分组键去重。

### 读回宿主转发的大整数

如果 JavaScript 必须解析再转发每行数据，发送端先用 `--quote-wide-ints` 输出选中的字段。宿主保留数字和字符串的类型。接收脚本的第一条指令指定读取格式。

```sh
printf '%s\n' '{"tool":"build","units":9007199254740993}' \
  '{"tool":"build","units":-9007199254740992}' |
  ./target/release/mica --quote-wide-ints run -e 'jsonl.select(.tool: text, .units: int)' |
  ./target/release/mica run -e 'jsonl.read("quote_wide")
jsonl.sum_by(.tool, .units, 1)
jsonl.at_least(.sum, 1)'
```

这里用管道展示两端。中间的两笔用量带引号，即使逐行经过 `JSON.stringify(JSON.parse(line))`，接收端仍得到 `{"key":"build","sum":1}`。上游能原样传递输入时，直接读取原始 JSONL 即可。

**第 21 个工具超额 1 个单位，名单里能看到它吗？** [交接用例](tests/acceptance.py)中，`build` 的用量为 9,007,199,254,740,993，前面还有 20 个用量更高的工具。普通 JSON 数字经过 JavaScript 转发后，`build` 落回配额内，此时 `groups` 和名单长度都是 20。精确保留整数后，`groups` 为 21。要把全部超额工具交给宿主，下游还要用 [`all`](#交付所有达标组)。

```text
jsonl.read("quote_wide")
jsonl.sum_by(.tool, .units, all)
jsonl.at_least(.sum, 9007199254740993)
```

* 完整写法以 `rows = jsonl.read(run, "quote_wide")` 开头。输入格式固定在脚本内，不能用参数替换。`--fields` 仍声明 `.units: int`。只输出加引号的大整数不会改变读入方式。
* 对脚本引用的整数列，绝对值小于 2⁵³ 时用 JSON 整数，达到 2⁵³ 时必须用十进制字符串。字符串只允许数字和可选的开头负号，禁止前导零、加号和空格。所有值都必须在有符号 64 位范围内。文本列保留原样。转发后的每行含换行符仍限 16 KiB。
* `check`、`mica_check` 和完整汇总报告用 `input_integers` 标明 `"quote_wide"`。省略表示默认只接受 JSON 数字。Rust 宿主可查看 `Program::input_integers()` 和 `MatchConditions::input_integers`。更换读取格式时要使用新任务号。

**发布窗口前一纳秒的通过记录能算本次通过吗？** 假设窗口从 `1700000000000000000` 纳秒开始。宿主要求窗口内至少有一次 `publish` 通过，且没有一次失败。下游可以这样写。

```text
jsonl.read("quote_wide")
jsonl.require_row(.signature == "publish", .status == "passed", .time_ns >= $since)
jsonl.at_least(.time_ns, $since)
jsonl.equals(.status, "failed")
jsonl.count_value(.signature, "publish")
```

上游选出 `.signature: text, .status: text, .time_ns: int` 时用 `--quote-wide-ints`。普通数字 `1699999999999999999` 经 JavaScript 转发会被舍入到窗口起点，过早的记录也会让检查通过。保留原值时，只有旧记录就会报错。若恰好在起点通过且没有失败，命令成功返回零命中。宿主先查退出状态，再查结果。

审批计划也有同样的风险。以十进制文本传入 `--arg since=1700000000000000000`，用 `mica check --quote-wide-ints` 核准 `require_rows` 和行筛选里的两个下界。JavaScript 按原字符串或 `BigInt` 核对。先转成 `Number` 会让相差一纳秒的这两份计划看起来相同。

### 内置 SQLite

从仓库根目录构建可应用 [Cargo 配置](.cargo/config.toml)。任务库使用普通表、JSON 函数和毫秒时间戳。内置版省去全文检索（FTS3、FTS4、FTS5）和空间索引（R*Tree），保留已有任务和回执的存储格式。

构建环境显式指定的 `LIBSQLITE3_FLAGS` 会替代这组配置。要用原依赖的模块做对照，可运行 `LIBSQLITE3_FLAGS='' cargo build --locked --release --bin mica`。将 Mica 作为依赖的宿主自行控制 Cargo 配置。

### 使用系统 SQLite

如果你管理构建和运行环境，可以直接链接系统库，省去编译 SQLite 的时间。CLI、MCP 工具和任务格式保持一致。构建机需要 SQLite 开发文件，运行机也要提供兼容的库。

```sh
cargo build --locked --release --bin mica --no-default-features --features cli-base
MICA_SYSTEM_SQLITE=1 sh scripts/verify.sh source
```

第二条命令用相同的构建选项运行日常检查。只要开启默认的 `cli` 功能，仍会内置 SQLite，其他依赖启用它时也一样。两种构建都写入 `target/release/mica`。无法确认目标机器的库时，发布默认构建。

旧引擎遇到 `unixepoch('subsec')` 可能返回 SQL `NULL`，导致已过期任务仍处于等待状态。系统库版打开任务库时会核对毫秒时间、`json_type` 和 `json_each`，只读访问也检查。任何一项不满足时，在迁移或读取任务前停止。此时可以改用默认构建。直接从标准输入计算普通报告无需打开数据库。

### 在 Rust 进程内运行

常驻 Rust 程序可以[编译一次脚本](src/lib.rs)，随后多次调用。把依赖在宿主的 Cargo.toml 里命名为 `mica`，路径指向本地源码目录。

```toml
[dependencies]
mica = { package = "mica-runtime", path = "../mica", default-features = false }
```

包名仍是 `mica-runtime`。已有项目可保留原依赖和 `use mica_runtime::Program;`。

同步库可以关闭默认的 `cli` 功能，这样宿主构建 Mica 时可以省去 `clap` 和随附的 SQLite。若其他依赖为同一个包启用了 `cli` 或 `cli-base`，Cargo 仍可能引入这两项。原来的 `cargo build --release --locked --bin mica` 继续提供 CLI、MCP 和任务存储。在仓库中只构建库时，运行 `cargo build --locked --release -p mica-runtime --lib --no-default-features`。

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

每次调用都使用独立的输入、计数器和输出。一次失败后，仍可复用同一个程序。摘要末尾带换行，逐行筛选返回 JSONL，无匹配时默认返回零字节。宿主提供有限输入并控制并发。库沿用扫描器的限制，执行时不需要 CLI 工作目录、共享扫描槽或任务数据库。带 `await` 的脚本仍需持久化任务。当前接口面向 Rust，尚无 Python 绑定。

**计算本身需要多久？** 从内存中的 JSONL 字节开始，到编码后的逐行结果就绪为止。[Rust 宿主](examples/embedded.rs)和 [Python 宿主](examples/embedded.py)分别在各自进程内计时。下表为 macOS arm64 上四轮的中位数，单位为微秒，使用 Python 3.14.4 和 Rust 发布构建。

| 输入行数 | 每次编译并运行 | 复用 Mica | Python | 直接写 Rust |
| --- | ---: | ---: | ---: | ---: |
| 文件 · 6 | 4.94 | 4.73 | 19.75 | 1.98 |
| 文件 · 1,536 | 769.48 | 732.19 | 4,104.33 | 366.96 |
| 调用 · 8 | 6.23 | 6.42 | 20.52 | 2.40 |
| 调用 · 2,048 | 1,025.19 | 1,025.65 | 5,064.90 | 450.37 |

[原始数据](evidence/embedded.json)保留了小清单首次编译并运行约 120 微秒的读数。复用程序并非每次都更快。固定规则下，直接写 Rust 类型化循环最快。嵌入 Mica 的好处是更换脚本时无需重新构建宿主。Mica 还会检查输入限制并计算摘要指纹。直接函数只实现这两项任务。在这些有效输入上，四种方法与 CLI 及独立预期逐字节一致。

```sh
cargo build --release --locked --bin mica
cargo build --release --locked --example embedded
python3 examples/embedded.py
```

这里不含启动进程、磁盘读写、跨语言调用、宿主核对和编写脚本的时间。较大输入把原文件重复 256 次。若每次要启动新命令，请看包含接收方核对的[逐行交付对照](#下游需要逐行清单时)。

### 需要让 Agent 重写规则吗？

如果已有函数支持调整大小门槛，传一个数字就够了。宿主需要接受不同的筛选条件时，可以让 Agent 写脚本，无需重新构建宿主。例如，统计单个文件达到 8 KiB 的 JavaScript 文件数。没有命中就通过，一个送审，两个及以上建议拆包。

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

[Rust 宿主](examples/decision.rs)先放行[原始构建](examples/files.jsonl)，再用同一规则检查 [app.js 增大的构建](examples/files-grown.jsonl)，结果变为送审。在第二份清单上把门槛降到 2 KiB，vendor.js 也命中，宿主建议拆包。新规则运行成功后才替换旧规则。字段写错会返回错误，旧规则仍可用。

**两条规则都返回零，能放心替换吗？** 在原始清单上，把 `.extension` 写成 `.path` 也得到零。两个字段都是文本。到了第二次构建，错误规则仍返回零，宿主就会放行本该送审的文件。宿主在装入新规则前会[核对完整计划](#按可信脚本核对改写结果)。只需单独检查哪些行计入 `matched` 时，可用下面的条件。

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

宿主独立给出允许的条件。逐项比较完整的条件可以发现新增或遗漏的约束。`Program::match_conditions` 查看编译后的 JSONL 汇总规则，字段名不带点号。`equals` 包括 `count_value` 和 `sum_value` 指定的键，文本已经过 JSON 解码。`equals_int` 保留精确匹配的整数，`at_least` 和 `above` 分别保留含等号和严格下界，`compare_int` 列出两列之间的行筛选条件。`require_unique` 记录[唯一标识](#声明唯一标识)各列的类型。`inventory_sha256` 是可选的[清单摘要](#核对预先批准的标识清单)。`require_rows` 按顺序保存[必需记录](#要求输入中有指定记录)的条件。没有这些约束时，各表为空，`compare_int`、`require_rows` 和 [`require_ranges`](#交付前检查整数范围) 都为 `&[]`。`select` 和 CI 脚本返回 `None`。提交前，宿主也可核对 [`mica check` 或 `mica_check`](#在提交前检查字段) 返回的 `require_unique`、`inventory_sha256`、`require_rows`、`require_ranges`、`equals`、`equals_int`、`at_least`、`above`、`compare_int` 及 `only_key` 对应的分组字段。

这些条件仅说明报告成功时哪些行计入命中数。它们不保证分组、求和或排名符合任务要求。`Program::matched` 直接返回排名截断之前的命中数，仍校验和编码完整报告。即使只显示排名第一的组，也可能有多行命中。需要 `jsonl.select` 的逐行结果时用 `run`。

下表保留加入宿主条件核对前的测量。

| 宿主起点 | Rust 函数 | Python 函数 | Mica 再解析报告 | Mica matched |
| --- | ---: | ---: | ---: | ---: |
| JSONL 字节 | 3.63 | 31.71 | 17.25 | 19.65 |
| 已解析记录 | 0.13 | 2.81 | 18.67 | 16.50 |

数字是**三次决定合计耗时**，单位为微秒，取 macOS arm64 上四轮的中位数。每个进程从内存中的六行数据开始，计到宿主得到决定为止。直接函数接收数字，Mica 编译两次、复用一次。若记录已解析，宿主每次向 Mica 传入数据前都要把所需的两列转回 194 字节的 JSONL。两份原始清单各 303 字节。最小的 Rust 读数已接近时钟精度。[逐次数据](evidence/decision.json)没有显示直接取数能稳定提速。计时不含启动、Agent 编写或外部操作。[Python](examples/decision.py) 在自己的进程内计时。

```sh
cargo build --release --locked --bin mica
cargo build --release --locked --example decision
python3 examples/decision.py
```

### 同样命中五行，复核名单为什么变了？

只看用量为正的调用，按工具累计用量，送审前三名。[工具日志](examples/usage.jsonl)里有五条这样的记录，涉及四个工具。按 `.units` 求和，入选的是 `build`、`lint`、`test`。误把求和列写成 `.duration_ms`，筛选和字段类型检查都通过，`test` 却被 `format, lint` 挤出前三。

[复核示例](examples/field_check.rs)把宿主自己的排名规则编译一次。排名规则固定时直接运行。收到改写时，先编译候选程序，与可信规则核对，通过后再打开日志，运行刚核准的候选程序。编译或核对失败就停止。复用程序时，每份新日志仍要单独校验。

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

允许多种计划时，逐一与获准的计划比较，或用 `Program::report_spec()` 检查各项要求。

Rust 的 `ReportSpec.group_by` 和 `group_types` 分别列出字段名和类型，始终保持脚本中的顺序，单字段也一样。交换[分组字段](#按多个字段分组)会改变交付的键和同分次序，宿主应核对完整列表。

`Metric::Count` 按行计数。`limit` 用 `GroupLimit::Top(k)` 表示数字名额，指定键时为 `Top(1)`。`GroupLimit::WithTies(k)` [保留末位并列组](#保留末位并列组)，`GroupLimit::RejectSplitTies(k)` [在并列跨过名额时停止](#固定名额遇到并列时停止)，`GroupLimit::All` 要求[列全达标组](#交付所有达标组)。`select` 和 CI 脚本返回 `None`。在[原始清单](examples/files.jsonl)上，按扩展名求和取前三和取前四的报告逐字节相同。新增第四种符合条件的扩展名后，取前四的规则才会多交出一项。

通过 CLI 或 MCP 提交前，用 `mica check` 或 `mica_check` 核对同一份脚本的行筛选条件、分组键、取值列 `value` 或 [`indicator` 条件](#按命中占比排名)、组门槛、`limit` 和 `wait`。单独计数或求和时检查 `count_by` 或 `sum_by` 及 `min_total`。取最大值时检查 `max_by`、`min_peak` 和 `max_peak`。同时计数与求和时检查 `group_by`、`rank_by` 和可选的 `count_if`、`min_count`、`min_sum`、`min_mean`、`min_growth_rate` 和 `require_sum`。Rust 的 `Metric::CountAndSum` 包含求和列、[排名优先级](#按两项排序)、计数条件和各项下界，此时 `min_total` 为 `None`。在 `ReportSpec.require_sum` 核对合计范围，在 `ReportSpec.per_group` 核对[每组的门槛列](#每组有自己的门槛)。`match_conditions()` 说明输入约束和哪些行计入 `matched`，用 `report_spec()` 检查 `count_if` 或 `Metric::Indicator` 中的条件。

使用数字名额时，运行后要用完整摘要确认 `groups` 是否等于每份名单的长度。检查 `top`，或在[分别排名](#分别按次数和合计排名)时检查 `top.count` 和 `top.sum`。`--top-only` 缺少组数。若任务始终是按同一列筛选、求和取前三，可直接用[已有函数](examples/sum_three.py)。

### 脚本更短，整次交接也更短吗？

**第一次问文件大小时，Mica 脚本只有 65 字节，整次交接却有 1,091 字节。** 同题的 jq 脚本有 131 字节，整次交接是 835 字节。这里假定答题者熟悉 jq 和 Python，需要先看 Mica 语法。试试[不含答案的精简题面](examples/brief.py)。

```sh
python3 examples/brief.py file-size
python3 examples/brief.py --follow-up tool-units
python3 examples/brief.py --tool jq file-size
python3 examples/brief.py --tool python file-size
```

第一份题面给出语法、输出约定和原始清单。第二条命令假定指令仍在上下文里，只发送新的问题和工具日志。开新会话时去掉 `--follow-up`。精简版保留原来五个调用，把语法说明从 620 字节缩到 330 字节。[原始题面](examples/question.py)及其[校验值](evidence/answer-limits.json)保持不变。

两题都要求按总量降序返回前三名，同分按键名升序。每份说明含同一份结果约定。第一次问文件大小还要发送题目与格式标记 94 字节、原始清单 303 字节，宿主回传核对后的紧凑数组 76 字节。工具日志题的三项依次为 84、490 和 73 字节。

| 方案 | 说明 | 清单回答 | 日志回答 | 仅清单首次 | 两题独立 | 两题复用说明 |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Mica | 553 | 65 | 57 | 1,091 | 2,348 | 1,795 |
| jq | 231 | 131 | 118 | 835 | 1,831 | 1,600 |
| Python | 266 | 240 | 232 | 979 | 2,124 | 1,858 |
| 已有函数 | 349 | 27 | 19 | 849 | 1,864 | 1,515 |

[逐项记录](evidence/brief-cost.json)按 UTF-8 字节计。已有的 [Python 函数](examples/sum_three.py)只需收到 `["extension","bytes",1024]` 和换行，前提是宿主已经提供这项功能。复用说明时，Mica 两次合计比独立编写 Python 少 63 字节，比 jq 多 195 字节。这里仅统计新发送的文本。实际模型可能重复读取历史或按不同价格计费。

**一次错误就足以改变比较。** 把第二行的 `.bytes` 写成 `.byte`，Mica 报错且标准输出为空。手写错答 64 字节，宿主按评分规则只回传 `invalid` 和换行共 8 字节，修正后的 65 字节已含在表内。第一次交接从 1,091 增至 1,163 字节。81 字节的诊断保留在宿主。若另一题一次写对，两题复用合计 1,867 字节。

运行 `python3 examples/brief_cost.py` 可用本地 jq 复现[这份对照](examples/brief_cost.py)。四种固定手写方案分别在清单的六份输入和日志的四份输入上通过[独立答案](examples/tasks.py)核对，包含并列和空结果。只统计原始输入上的交接。jq 的 `-s` 会载入整个小样例。比较限于类型正确的小整数输入。没有模型调用，未测首答率、生成 Token、时间或费用。

### 核对自己写的脚本

**先自己试一题。** 这份[练习](examples/question.py)会打印 30 道题用到的简写语法、一道英文题和原始 JSONL。只需要 Python 3.10 及以上版本。程序不加载参考答案，也不运行 Mica。

```sh
python3 examples/question.py tool-units
```

把答案保存为 `answer.mica`。构建好 Mica 后，用原输入和补充样例核对。可以把两条命令中的 `tool-units` 换成[题库](examples/tasks.json)里的任一题号。

```sh
python3 examples/check_answer.py --vary tool-units < answer.mica
```

也可以把第一题的参考解交给[离线检查器](examples/check_answer.py)，使用默认样例。

```sh
python3 examples/check_answer.py file-size < examples/size.mica
```

检查器默认在两到三份小样例上运行脚本，把 `top` 与独立的 [Python 答案](examples/tasks.py)比较。退出码 **0** 表示这些样例上的排名和数值都一致，**1** 表示有差异。查看 `first_top_difference`，把 `added_rows` 里的记录追加到指定输入即可复现。退出码 **2** 表示输入无效，包括要求汇总报告时提交了逐行输出的 `jsonl.select`。退出码 **3** 表示检查器自身出错，应暂停评分。`matched` 等统计字段的差异在 JSON 中单列。变量名和查询条件的写法不参与判定。

练习要求返回一份排名。`check --pin` 在读取样例前识别会返回两份排名的 `separate` 和 `changes`，这类回答的退出码为 **2**。`merged` 返回一份列表，仍按通常方式比较。

通过检查后，用一次 `run --inputs` 核对这次回答的全部样例。检查器核对程序、有序输入数组、各份样例的摘要，以及返回的编号顺序和扫描次数。即使只在最后一份样例缺字段，整份答案也判为无效。摘要不符时停止评分。要逐份独立启动作对照，在 Python 中调用 `check` 时传入 `fixed=False`。

**退出码为 0 时也值得看一眼统计字段。** 例如 `file-all` 漏掉一个小 SVG 文件后，`matched` 和 `groups` 都变了，前两名的扩展名和数量却保持不变。

### 名字写错了也能通过

`cart` 被跳过几次？[原始日志](examples/cart-passed.jsonl)里它每次都通过或失败。默认三份输入查 `cart` 都返回空列表，误写成 `card` 也一样。试试可选的 **`--vary`** 检查。下面的命令会以状态码 1 退出。

```sh
python3 examples/check_answer.py --vary test-missing <<'MICA'
rows = jsonl.read(run)
selected = jsonl.equals(rows, .status, "skipped")
out = jsonl.count_value(selected, .signature, "card")
return report(run, out)
MICA
```

检查器从 [six.jsonl](examples/six.jsonl) 取出一条 `cart` 被跳过的记录，追加到原始输入。预期结果为 `[{"key":"cart","count":1}]`，实际得到 `[]`。把 `card` 改成 `cart` 即可通过。

**30 题中有 11 题**在所有默认输入上的预期列表都相同。只有这些题会触发补充检查。`--vary` 按题目顺序遍历同类样例，选取第一条能改变 Python 答案的记录。选取过程与提交的脚本无关。现在每题至少有两种不同的预期列表。仍有可能碰巧答对。例如 `file-exact` 新增的 `vendor.js` 扩展名也是 js，漏掉扩展名筛选依然能通过。

### 返回四项的脚本能通过前三名的题吗？

能。文件大小题的原始清单里，达到 1,024 字节的文件只有三种扩展名。把最后一个参数从 3 改成 4，原来的 `--vary` 检查仍然通过。用 `--verify` 会追加一个 8,193 字节的 `demo.wasm`，脚本多返回一项，退出码为 1。

```sh
python3 examples/check_answer.py --verify file-size <<'MICA'
jsonl.at_least(.bytes, 1024)
jsonl.sum_by(.extension, .bytes, 4)
MICA
```

把 4 改回 3 即可通过。检查器按题目要求的键、数值和顺序判定，允许不同写法。原始 30 题和 `--vary` 的 91 组输入保持不变。`--verify` 另加 7 组，合计 98 组。每道题只计一次成绩。

在 20 道明确要求排名的题上，逐一把上限加 1。原始输入能区分 9 道，扩充输入再区分 2 道，新增输入又区分 7 道。`test-time` 和 `test-count` 的合法状态只有三种，取前三和前四等价。这个约束只适用于这些练习。其他 JSONL 可以有更多状态。

```sh
python3 examples/answer_limits.py
python3 examples/jq_tasks.py --verify
python3 examples/attempts.py
```

第一条[核对上限](examples/answer_limits.py)，记录[逐题题面与输入的 SHA-256、反例和差异](evidence/answer-limits.json)。第二条需要本地 jq，固定的 jq 1.7.1 查询和 Mica 参考解在 98 组输入上都与独立 Python 答案一致。第三条只用[合成记录](examples/attempts.py)演示记账，模型调用次数为零。

运行 `python3 tests/readme.py Walkthrough.test_graded_attempts` 可从实际判题走到记账。演练使用 30 份固定脚本，并在其中三题先交空回答、逐行输出或错误排名。记账只接收 `no_answer`、`invalid`、`wrong` 或 `pass`，详细差异仅供评审查看。修正后保留首次结果，未知费用仍为 `null`。这次演练只核对记账流程，不能估计模型正确率。

仅在这次固定演练中，[fixed_grades](examples/check_answer.py) 每轮用 `check --scripts --pin` 核对非空答案，扫描前剔除结果形式不符的计划，再用 `run --scripts` 执行其余样例。每项携带程序和输入摘要，整份数组的摘要覆盖实际编号与顺序。批量命令失败时停止演练，不记部分成绩。下一轮只核对失败题的修正。设置 `MICA_TEST_SERIAL=1` 可逐份调用原检查器。

**怎样读成绩。** 题面只展示原始输入。其他输入也已公开，只用于核对。真正的留出评测需要独立编写、未参与设计的新题，另行报告。公开练习无法证明模型在新任务上的表现。

- 每题从空白会话开始。固定模型版本、采样设置、系统指令、工具权限、题目和原始输入。逐语言记录必要的说明和示例，计入输入消耗。
- 首次脚本在该题全部输入上正确才算通过。无回答、无效脚本和错误结果均计为首次失败。每题至多修正一次，只提供首个错误类别，保留首次结果。检查器自身失败时暂停评分。
- 从收到问题计时到结果核对完毕。累计首次和修正的输入、输出 Token、时间和费用。失败消耗已包含在总数中。每个正确结果的费用等于全部费用除以最终答对的题数。缺失数据或分母为零时相应指标为 `null`。

### 用 jq 对照同一组 30 题

用 jq 试试开头的[文件大小题](examples/size.mica)。两种写法都算出 `map` 以 8,192 字节排在第一。

```sh
jq -nc 'reduce (inputs | select(.bytes >= 1024)) as $r ({}; .[$r.extension] += $r.bytes)
| to_entries
| sort_by(-.value, .key)[:3]
| map({key, sum: .value})' < examples/files.jsonl
```

[固定的 jq 查询](examples/jq_tasks.py)与 Mica 参考解在 **91 组题目和输入**上的结果均与 [Python 独立答案](examples/tasks.py)一致。保留原来的 80 组。[对照记录](evidence/jq-tasks.json)列出新增的 11 条记录、每题可独立运行的 jq 查询和每份输入的完整排名。环境中已有 jq 1.7.1 时，运行 `python3 examples/jq_tasks.py` 可复现 jq 结果。Mica 日常检查无需 jq。

这里只核对小份有效输入上 `top` 的键、顺序和数值，覆盖负数、并列、含逗号的名称和总和为零的分组。22 道排名题的 jq 写法都显式指定数值降序、键名升序。Mica 默认使用这个顺序。8 道指定值计数题都无需排序。这组结果不能说明其他输入上的校验行为、模型正确率或 Token 成本。

### 在读取数据前定位字段笔误

用 `mica check SCRIPT` 检查脚本，无需提供输入文件。假设[求和脚本](examples/size.mica)第 3 行写成了 `sizes = jsonl.sum_by(large, .extension, bytes, 3)`，命令会以状态码 1 退出，并向标准错误流写入下面的 JSON 对象。

```json
{"error":"line 3, argument 3 (value to sum) needs a leading dot"}
```

把 `bytes` 改成 `.bytes` 即可。输入流是第 1 个参数，分组键是第 2 个，求和字段是第 3 个。行号包含空行和注释。[MCP 工具](tests/acceptance.py)会在创建任务前返回同一条提示。如果写成了 `.data.bytes` 这样的嵌套路径，则需要选择顶层字段。

### 脚本通过了检查，为什么还会缺列？

`check` 能识别少写的点号。没有字段声明时，像 `.byte` 这样的拼写错误可能通过命令行检查。试试把[文件大小题](examples/size-short.mica)的求和字段少写一个字母。

```sh
size='jsonl.at_least(.bytes, 1024)
jsonl.sum_by(.extension, .byte, 3)'
./target/release/mica check -e "$size"
./target/release/mica --home "$FILES_HOME" run -e "$size" < examples/files.jsonl
```

最后一条命令退出码为 1，标准输出为空。标准错误流会指出缺列的输入行和脚本要求的字段。

```json
{"error":"invalid record at row 1: missing sum field .byte at line 1 column 47"}
```

查看[清单](examples/files.jsonl)，把第二行的 `.byte` 改为 `.bytes`。这里的 `row 1` 是输入行号，`column 47` 是解析器读到该对象末尾的位置。即使筛选条件不匹配，该行也必须包含选中的每一列。完整写法和简写共用[读取器](src/stream/records.rs)。

运行 `python3 tests/readme.py Walkthrough.test_missing_fields` 可[逐一核对](tests/readme.py) 30 份简写中的 67 处字段引用。每次只给一处加上 `_x`。67 次均报告缺失的字段名和用途。这个实验检验报错信息，Agent 能否据此改对仍待验证。

### 在提交前检查字段

宿主知道输入的字段和类型时，可以先核对脚本，再决定是否提供数据。把 `.bytes` 写成 `.byte` 时，下面的命令会直接指出第 2 行第 2 个参数有误。

```sh
./target/release/mica check --fields '.extension: text, .bytes: int' examples/size-short.mica
```

声明使用 `jsonl.select` 的列写法，最多 4,096 个 UTF-8 字节。列出脚本可用的 JSONL 字段，每个字段只声明一次。输入可以有其他列。省略声明时仍按脚本本身检查。CI 脚本使用固定字段，不接受这项声明。

MCP 宿主可把下面的参数传给 `mica_check`，无需提供文件名或任务号。

```json
{"script":"jsonl.at_least(.bytes, 1024)\njsonl.sum_by(.extension, .bytes, 3)","fields":".extension: text, .bytes: int"}
```

工具返回汇总脚本的计划。宿主可以独立写下预期计划，对照解码后的对象。下面这份计划要求按扩展名累计字节，取前三名，不等待回复。

```json
{"at_least":{"field":"bytes","value":1024},"limit":3,"sum_by":"extension","value":"bytes","wait":false}
```

只声明允许使用的列。如果还允许 `.path: text`，把分组列换成 `.path` 也能通过类型检查。在[示例清单](examples/files.jsonl)上，两种写法都命中 4 行，后者却把 `js` 的 6,144 字节拆成 4,096 和 2,048。若每组达到 5 KiB 就要复核，宿主会漏掉这一组。发现 `sum_by` 变成 `path` 时应停止提交。检查本身不会授权或提交任务。需要逐行结果时，用[本地命令或 Rust 接口](#下游需要逐行清单时)。

默认情况下，单独检查汇总脚本后，在同一会话中，下一次 `mica_submit` 或 `mica_batch` 可复用同一份源码的编译结果。每次都要传全参数。检查不锁定参数值，宿主应提交刚核准的源码和参数。改变源码会重新编译。新检查会重新核对声明，旧模板随会话结束释放。检查多一次往返，固定规则可以直接提交。每次提交仍会读取并校验实际输入。

Rust 宿主可用 `Program::compile_for(source, lookup)` 在打开输入前检查 JSONL 脚本。查询函数接收不带点号的字段名，返回 `Some(FieldType::Int)`、`Some(FieldType::Text)` 或 `None`。不匹配时，[FieldError](src/plan.rs) 给出行号、参数位置、字段名和类型。查询函数只在编译时运行。未知字段布局或 CI 脚本仍用 `Program::compile`。

例如，[送审规则](examples/paid-check.mica)第一行把 `.stage` 用作文本。若第三行误写成 `jsonl.at_least(.stage, 1)`，即使之前已经引用过这个字段，宿主仍会收到指向第 3 行第 1 个参数的 `FieldError`。没有字段声明时，编译器也会指出 `.stage` 在脚本中同时用作文本和整数。

运行 `cargo run --locked --example field_check`，看[计费复核示例](examples/field_check.rs)怎样处理改写。宿主预先编译两种核准写法，一种用 `count_value`，另一种先按工具筛选再用 `count_by`。只要有一种核准写法通过 `program.same_plan(rule)` 核对，宿主就打开日志，运行刚刚核对过的候选程序。日志缺列时暂缓决定。

只有提案被拒绝时才需要修正提示。恰好 50 毫秒的样例能发现把下界写成 51 的错误。改成 40 或改为统计任意工具，两组样例都能通过，所以宿主还会查看具体条件。在[原始日志](examples/usage.jsonl)上，这两种改法分别命中 1 次和 2 次，正确规则命中 0 次。修正提示不能放行提案。

### 按可信脚本核对改写结果

构建规则要求 JavaScript 文件达到 8 KiB 就送审。多加一行 `jsonl.require_range(.groups,0,0)`，[原始构建](examples/files.jsonl)仍命中零行。[下次构建](examples/files-grown.jsonl)恰好该送审时，额外的限制让脚本报错。[计费示例](examples/field_check.rs)也有同样的问题。限制 `top(.count)` 最多为一，零笔和一笔都能通过，两笔就无法交付。

已有可用规则时，直接运行即可。需要检查改写结果时，由宿主独立提供可信的 Mica 源码。下面用[长写](examples/size.mica)固定门槛、分组键、求和列和名额。只有候选脚本接收 `min`。

```sh
./target/release/mica check --pin --same-plan "$(cat examples/size.mica)" \
  --fields '.extension:text,.path:text,.bytes:int' --arg min=1024 -e '
jsonl.at_least(.bytes, $min:int)
jsonl.sum_by(.extension, .bytes, 3)'
```

把 `.extension` 换成 `.path` 仍能通过字段检查。计划核对会指出 `sum_by` 不同。把 1024 改成 1025 则指出 `at_least`。失败时不返回程序摘要或预期请求编号。

比较发生在 JSON 编码之前。JavaScript 宿主读取默认数字格式的计划时，可能把门槛 9007199254740993 看成 9007199254740992，误批另一份规则。需要在 JavaScript 中查看这些数值时，请用 [`quote_wide`](#跨语言交付大整数)。

* 比较绑定参数后的操作，包含精确整数、键顺序、筛选、名额、声明的编码和等待方式。变量名、注释和编译成同一计划的长短写可以不同。两种写法即使在样例上结果相同，甚至计算上等价，编译后的计划也可能不同。
* `--same-plan` 接受最多 4,096 字节的脚本文本。两边使用同一份字段声明。在 `check --scripts` 和 MCP 的 `mica_check` 中传入字符串 `same_plan`。`check --scripts` 中的每项只检查一段。
* 加 [`--pin`](#运行宿主核准的程序) 并核对实际输出方式 `output_integers`。程序摘要仍绑定候选源码和参数。另行核对输入身份。Rust 的 `Program::require_same_plan` 还检查双方是否都固定了输出格式，以及固定的格式是否一致。

Rust 宿主需要知道改写差异时用 `require_same_plan`。要试多种核准写法或自行给出提示时，用 `candidate.same_plan(&approved)` 得到相同判断。参数重绑后重新比较。输入改变时可以复用已核准的程序，输入身份需要重新核对。实际输出格式改变时要重新固定程序。恢复等待任务时，[核对答复依据的报告](#核对答复所依据的报告)。只看账号名单无法确认每笔金额的归属。

#### 独立绑定可信参数

从 `lint` 的预算里挪一个单位给 `build`，预算总额和超额都没变，需要送审的工具却可能换了。宿主应保存[已核准的预算回执](#按回执绑定已保存的基准)。下面用这份回执演示候选和对照一致的情况。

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

* 宿主独立确定可信值，每个值传一次 `--same-arg`。对照脚本只有在明确核对摘要时才会使用候选侧的同名值。两组参数各限 4,096 字节，都支持 `name=value` 和 `name@sha256=value`。MCP 的 `mica_check` 在 `same_plan` 旁另传字符串数组 `same_args`。
* 用 `@report` 时，读取任何报告之前先核对两边的参数名、任务号和请求编号。即便报告内容逐字节相同，换了任务也会拒绝。每个匹配的参数在本次核对中只读一次已保存的摘要，最多 8 KiB。两边共用这份摘要，绑定后的完整计划仍须一致。
* 参数改变后要重新核对。固定的摘要仍标识候选程序。只在本地执行时，Rust 宿主可保留两份 `Template`，调用 `candidate.bind_checked_with_reports(values, &approved, approved_values, load)`。加载函数须按完整回执返回对应的已保存摘要。
* 跨宿主交付同步报告时，把两份规则编译成 [`ReportTemplate`](src/request.rs)。调用 `candidate.bind_checked_with_reports(values, &approved, approved_values, output, load)`，一次核对就能得到 `(program, requests, program_sha256)`。若源码本身已核准，可以把 `&candidate` 也用作对照模板，可信参数仍由宿主独立提供。这样[预先计算请求编号](#提交前记录请求编号)时无需再次绑定预算。宿主仍须检查整数格式，并提供已核准的输入摘要。

#### 用可信摘要核对内联值

转发配额报告前，宿主可先保留[核准的配额摘要](#在绑定前核对参数原文)。稍后检查改写时，[原来的 `budget`](#按完整键对照上期报告) 只需传一次。可信脚本和摘要由宿主另行提供。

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

将 `k` 改为 2 会导致计划不符。把一个单位从一个工具挪给另一个工具，即使总预算不变，也无法通过原文核对。

* `--same-arg` 里的 `name@digest=HEX` 先核对候选侧的同名内联值，再将它绑定到可信脚本。SHA-256 使用 64 位十六进制，覆盖第一个 `=` 之后的 UTF-8 原文，包含实际传入的末尾换行。上例用命令替换，已去掉末尾换行。保留转发前核准的摘要，收到后才对副本计算摘要无法发现途中发生的改动。
* `check --scripts` 和 MCP 使用 `same_args`，Rust 使用 `approved_values`。两段交接时，`--from-same-arg` 或 `from_same_args` 只核对上游参数。缺值、试图用摘要代替已保存回执、普通参数使用 `@digest` 都会被拒绝。每组传入的参数和解析后的 `name=value` 各自不超过 4,096 字节。可信值很短时直接传 `name=value` 更省。
* 宿主仍须核准脚本、输入和输出方式。传入等价的完整可信值会得到相同的程序摘要和请求编号。

### 核对交接双方的计划

[调用记录](examples/usage.jsonl)里，净费用最高的是 `lint`，合计 9 个单位。总耗时最高的是 `build`，合计 200 毫秒。两列都是整数，上游选任意一列求和，都能向同一个下游交付有效的分段报告。只核对下游的程序摘要，无法判断应该送审哪个工具。

核对改写时，宿主应独立提供两份可信脚本。下面的规则只允许交付耗时至少 50 毫秒的调用，下游只对其中至少 80 毫秒的调用按工具汇总耗时并排名。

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

* `--from-same-plan` 核对上游，`--same-plan` 按该上游交付的字段和格式核对下游。把 `min` 改成 81，上游仍然保留新门槛需要的所有行，但下游计划核对会失败。把上游下限改成 40 可能多交付记录，上游计划核对会失败。
* 使用 [`--from-select`](#检查两段脚本之间的交接) 或 [`--from-partials`](#检查分段汇总的交接) 时，两份对照脚本要么都提供，要么都省略。每份最多 4,096 字节。上游的对照参数用 `--from-same-arg`，候选参数用 `--from-arg`。如果两份可信脚本都用 `$min`，分别用 `--from-same-arg min=50` 和 `--same-arg min=80` 核准上游和下游的门槛。只有下游可以用 `@report`。MCP `mica_check` 在顶层传入 `from_same_plan` 和 `same_plan`，需要时分别附上 `from_same_args` 和 `same_args` 两个数组。检查失败会清除会话上一次固定的程序。
* 保存两个候选程序的摘要，另行核准实际输出格式、输入和请求编号。同一段两边源码完全一致时只编译一次。两份参数列表独立核验。只有模板相同、核验后的值也完全一致时，本次检查才可共用一次绑定。已保存的报告还须来自同一份已核对的快照。对照源码不同时要额外编译。如果两份脚本都由宿主提供，直接复用即可。[Rust 宿主](examples/field_check.rs)可以保留两份已批准的程序，逐段调用 `require_same_plan`。

### 运行宿主核准的程序

[清单脚本](examples/size-short.mica)按扩展名汇总四个文件。核准后若把 `.extension` 改成 `.path`，仍命中四行，宿主却看不到合计 6,144 字节的 `js` 组。只核对输入摘要发现不了这次改动。下面用 jq 将完整计划与宿主独立给出的规则比对，通过后才取程序摘要。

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

* **命令行**　在 `run`、`submit` 或 `batch` 时传入核准的 `program_sha256`，沿用原脚本、参数和整数输出设置。Mica 在打开输入前核对。不一致时报错，不输出报告，也不新建任务。摘要涵盖源码原文（包括换行）、参数名和原始值、绑定后的计划和整数输出方式。参数顺序可以调整。直接使用检查返回的摘要。更换构建版本后可能需要重新检查。
* **MCP**　调用 `mica_check` 时加 `"pin":true`，先核对 `plan` 和 `output_integers`。检查单份汇总脚本后，把 `program_sha256` 交给 `mica_submit` 或 `mica_batch`，省略 `script` 和 `args`。同一会话可以多次引用这份已编译程序和已绑定的值。每次仍要指定任务，重新读取并校验输入。下一次检查即使失败也会清除原来的程序。重连后重新检查并与原先核准的摘要比对。查不到摘要会报错。省略摘要时仍按普通提交处理，此时省略源码会执行默认脚本。
* **两段交接**　一起用 `--from-select` 和 `--pin` 时，返回的 `from_select` 和 `consumer` 各带计划、整数输出方式和摘要。分别在命令行使用对应的摘要。上游运行时的 `--quote-wide-ints` 要与检查时的 `--from-quote-wide-ints` 一致。检查选列或使用 `--from-select` 时，MCP 不保留可提交的汇总程序。[分段汇总联查](#检查分段汇总的交接)加 `pin` 后，MCP 默认保留接收程序。把请求清单放在 `from_partials.requests` 时，默认只保留生产程序。另加 [`merge`](#在批准原件时确定最终复核任务) 可同时保留两端。
* **Rust**　`Program::compile_with_digest(source, &args, output)` 返回程序和摘要。它和 `ReportTemplate::bind` 返回的程序都保留摘要对应的整数格式。`run(input)` 直接沿用，`counts` 和 `matched` 也按此格式核对大小。显式指定的格式若会改变结果编码，运行前就会拒绝，不读取输入，也不打开清单中的文件。检查上下游交接时同样核对生产程序的格式。

例如，两份文件的字节数都在 JavaScript 安全整数范围内，合计却比 `2^53` 多 1。用 `QuoteWide` 核准后，直接调用 `run` 会交付 `"9007199254740993"`。核准前用 `program.output_integers(output)` 确认实际格式能满足接收方要求。`report_spec()` 和 `selection_spec()` 的 `output_integers` 只反映脚本声明。需要其他进程读回时也保留引号，请[在脚本中声明格式](#重启后保留大整数)。

[发布窗口](#读回宿主转发的大整数)的起点也可能在**提交参数**时被舍入。即使每行数据逐字节不变，JavaScript 把 `1700000000000000001` 转成 `Number` 再拼回参数，也会让早一纳秒的记录参与本轮决定。核对原来批准的程序摘要会在读取输入前发现变动。

摘要只标识程序。运行权限、输入、任务号和回复时限仍由宿主分别决定。需要时另行[核对批准的输入](#核对宿主批准的输入)。旧任务的请求编号保持不变。涉及[大整数](#跨语言交付大整数)时，检查和执行都使用 `--quote-wide-ints`，精确核对下界。宿主已经误认的舍入值无法靠摘要纠正。

MCP 请求中，每个 JSON 对象内的字段名只能出现一次，数组里的对象也一样。例如两个 `input` 可能指向不同文件。即使转义写法不同，解码后重名也会导致整条请求被拒绝。Mica 返回错误 `-32600` 和空 ID（`null`），跳过工具调用并清除当前会话的核准。再次使用程序摘要前请重新检查。

### 提交前记录请求编号

两笔扣款从 6 和 4 改成 7 和 3，扣除 2 以后，`build` 仍是三笔合计 8。两份报告完全一样。如果首次提交的回执没有保存，原文件又已更新，重新提交只能检查现在的文件。可在交付前记录预期请求编号，之后只读核对原任务。

把下面的记录保存为 `approved.json`。摘要取自原始[用量日志](examples/usage.jsonl)的完整字节。实际使用时应在批准原件时取得摘要，保留批准记录。

```json
[{"id":"cost","input":"usage.jsonl","input_sha256":"64c1bdbcdb47b2273caa18003bea98160c18210eb6f390ad02dc49f9369d4f7f","ttl_seconds":600}]
```

```sh
./target/release/mica check --pin --requests approved.json \
  examples/repeat-review.mica --arg records=2 --arg floor=8
```

检查不打开本期输入，不创建任务。显式使用 `@report` 时会读取指定的基准摘要。核准计划后保留 `program_sha256` 和按清单顺序返回的 `requests`，每项含 `id` 和 `request`。预期编号不能证明提交成功。

* **提交。** `submit` 可同时传 `--program-sha256` 和 `--request`，并沿用原脚本、参数、文件名和 `--ttl-seconds 600`。前者在读取前核对程序和输出格式。后者在扫描后按实际字节、文件名、任务号、源码、参数和时限核对，失败不会创建或重放任务。读取端的整数选项不改变请求编号。`batch` 将 `request` 放在每个任务里，各自核对。`run --manifest` 无持久化请求。
* **回读。** 将批准时的编号放入 `expected` 后，执行 `mica show cost --request "$expected"`。文件已换也能核对，编号不符不交付摘要。找不到任务时先核实提交状态。读待办时按 `id` 和 `request` 一起核对，再决定是否派单。`resolve` 和 `cancel` 仍核对同一个编号。继续用原工作目录，编号不区分两个目录中完全相同的提交。
* **清单。** 允许 1–100 个不同任务号。每项可指定 `ttl_seconds`，省略表示无时限。每份文件必须带 `input_sha256`。一个任务使用多份文件时，`input` 是[有序数组](#核对整份文件清单)，还可核对整份清单摘要。选列没有任务编号。普通成对检查为下游汇总计算编号。联查分段汇总时，也可以选择[为上游计算编号](#检查分段汇总的交接)。
* **MCP 与 Rust。** `mica_check` 用 `pin: true` 和 `requests` 数组。提交时仍要显式传入 `request` 才检查该编号。`mica_show` 可直接使用一条 `{id, request}`，也可将清单传给[已有的读取函数](examples/selection.py)。Rust 用 [`RequestPlan::compile_with_digest`](src/request.rs) 绑定汇总脚本，再用 `for_input`、`for_parts` 或 `requests` 计算编号。

### 检查两段脚本之间的交接

[上游脚本](examples/slow-tools.mica)保留耗时至少 50 毫秒的调用，交出两列。宿主可以在打开日志前，确认下游脚本能直接读取这些列。

```sh
./target/release/mica check --from-select examples/slow-tools.mica \
  --fields '.tool: text, .duration_ms: int' \
  -e 'jsonl.sum_by(.tool, .duration_ms, 1)'
```

结果分别列出上游计划 `from_select`、它的输出格式 `output_integers` 和下游计划 `plan`。可选的 `--fields` 描述最初的输入。上游仅用于筛选的列不会自动交给下游。若把这里的求和列改成 `.units`，即使原日志中有该列也会报错。

* [转发大整数](#读回宿主转发的大整数)时，可在 `jsonl.select` 中声明 [`"quote_wide"`](#重启后保留大整数)。若由宿主选择格式，检查命令加 `--from-quote-wide-ints`，真正运行上游时加 `--quote-wide-ints`。如果下游读取整数列，就要用 `jsonl.read("quote_wide")`。任一段使用大整数加引号的格式，联合检查就会给**两份计划**中的大整数加引号。带不带 `--pin` 都一样，也适用于 `--from-quote-wide-ints` 和 MCP 的 `from_select.quote_wide_ints`。每份程序摘要仍按各自的实际输出格式核对。
* 窗口起点从 `1700000000000000000` 改为 `1700000000000000001`，可能刚好丢掉起点上的一笔退款。JavaScript 的 `Number` 会把两个门槛读成相同值。用 [`micaInt`](#跨语言交付大整数) 分别与宿主保存的原值比较。`--preserve-matches` 检查的是候选窗口的行能否保留，仍要[核对宿主批准的窗口](#独立绑定可信参数)。
* 上游用 `--from-arg`、下游用 `--arg` 传参。两边同名的参数可以取不同值。通过 `mica_check` 检查时可以这样传入两段源码。

```json
{"from_select":{"script":"jsonl.at_least(.duration_ms, $n)\njsonl.select(.tool: text, .duration_ms: int)","args":["n=50"],"quote_wide_ints":false},"script":"jsonl.sum_by(.tool, .duration_ms, $n)","args":["n=1"]}
```

两个计划都需要核对。上游先去掉退款再交出 `.tool` 和 `.units`，仍能通过类型检查，却把 `build` 的净额从 8 改为 10。[Rust 宿主示例](examples/field_check.rs)用 `Program::require_same_plan` 拒绝额外筛选和未获准的列。单独查看字段可用 `selection_spec()`。用 `Program::compile_after(source, &sender, format)` 或 `Template::compile_after` 对照已编译的上游检查下游。

检查后由宿主安排执行。检查选列或两段脚本时不会保留可复用的提交模板。MCP 能检查选列，实际选列由本地 CLI 或 Rust 执行。转交前先核对上游退出状态，普通 JSONL 没有匹配行时单独处理。下游拒绝零字节输入，需要转发零行时可[附上记录数](#确认清单已交付完毕)。如果中间结果没有其他用途，通常直接写成一份汇总脚本更简单。

### 防止上游筛掉下游需要的行

宿主希望在原始日志上找出耗时至少 80 毫秒的调用。已经有一份[选列脚本](examples/slow-tools.mica)只转发耗时至少 50 毫秒的记录。加 `--preserve-matches`，让 Mica 在读取前核对每条可能命中的记录都能通过上游筛选。

```sh
./target/release/mica check --from-select examples/slow-tools.mica --preserve-matches \
  -e 'jsonl.at_least(.duration_ms, $ms)
jsonl.group_by(.tool, .duration_ms, .mean, 1)' --arg ms=80
```

结果带 `"preserves_matches":true`。把 `ms=80` 改为 `ms=49`，检查会指出上游可能漏掉 `.duration_ms` 为 49 的调用，即使这次日志恰好没有这样的记录。如果业务只关心上游选出的子集，可沿用普通的 `--from-select` 检查。

| 上游提前筛选 | 下游要做的决定 | 为什么会拒绝 |
| --- | --- | --- |
| [用量](examples/usage.jsonl)至少 1 | 至少两笔扣款且净额至少 9 才送审 | `count_if` 只限制计数，漏掉 −2 会把 `build` 的 8 算成 10 |
| [单个文件](examples/files-grown.jsonl)至少 4,096 字节 | 同一扩展名合计至少 9,000 字节就送审 | `js` 的 8,192 和 2,048 必须相加，筛掉后者会漏审 |

* 下游的行筛选和 `count_value`、`sum_value` 指定的键必须保证匹配行通过上游的**每个**条件。条件可以更严格，例如下游精确匹配构建号 42，上游只要求至少 40。下游按 `.used > .cap` 筛行足以保证上游的 `.used >= .cap`，反过来会漏掉相等的行。合计门槛、排名、`indicator` 和 `count_if` 都不能证明哪些行可删除。
* 同一行的整数列可以连起来核对。上游只保留 `.duration > .budget` 时，下游可用 `jsonl.above(.duration,.warning)` 和 `jsonl.at_least(.warning,.budget)` 筛行。若把第一项改成 `at_least`，三列可能相等，上游就会漏掉这行。相等关系可双向使用。要证明两列相等，须能证明它们分别不小于对方。
* 整数下限可以来自另一列。下游要求 `.duration > .warning`、`.warning > .budget` 和 `.budget >= 100` 时，上游可只保留 `.duration >= 102`。每一步严格大于都让下限增加 1。耗时恰好等于 102 的行仍可能命中，要求大于 102 就会漏行。预算参数改变后须重新检查。
* 固定配额也能证明两列的关系。上游保留 `.used > .cap` 时，下游可用 `jsonl.equals(.cap,100)` 和 `jsonl.above(.used,100)`。后者改成 `jsonl.at_least(.used,100)` 会漏掉用量刚好为 100 的记录。只知道配额下限也无法证明用量超过配额。
* 上游可以不转发 `.cap`。若筛选 `.used > .cap` 前用 `jsonl.require_range(.cap,0,100)` 检查**每条输入记录**，下游只需 `jsonl.above(.used,100)` 就能证明不会漏行。上限改为 101 时，用量和配额都为 101 的记录就可能丢失。`require_row` 只要求存在符合条件的记录，不能用于证明所有行的上限。
* 每条下游 `require_row` 单独核对。下游若有 `require_unique`，上游一旦可能删行，就要在筛选前对同一组字段检查唯一性。下游如果还要求[清单摘要](#核对预先批准的标识清单)，上游必须保留所有行。跨文件时把整份输入交给上游[一次检查](#多份文件合计一次)。分开检查各份文件可能漏掉跨文件的重复。
* 下游若对原始列使用普通的 [`require_range`](#交付前检查整数范围)，可能删行的上游必须在筛选前对同一列检查相同或更窄的范围。上游范围更窄会拒绝更多输入，宿主须批准这个差异。下游的合计范围只在计算出合计后检查。
* `mica_check` 在 `from_select` 对象中传 `"preserve_matches":true`。Rust 用 `Program::compile_preserving_matches(source, &sender, format)` 或 `Template::compile_preserving_matches`。每次绑定都按实际值核对。与 [`--pin`](#运行宿主核准的程序) 合用时，保存两份程序摘要并核准这对计划。更换脚本、参数或对应的发送端时重新检查。
* 检查假设原始记录符合字段约定，两端按核准计划执行，转发内容完整。它不会验证被删行中未声明的约束，也不会批准额外输出列。`rows` 和 `input_bytes` 统计接收端实际读取的内容。上游失败时停止交付，普通 JSONL 成功但输出为空时单独处理。要核对转发后的字节，用[输入摘要](#核对宿主批准的输入)。

### 核对宿主批准的输入

宿主可以在转发前记录选列结果的 SHA-256，再让接收端核对实际读到的字节。在[构建清单](examples/files.jsonl)中，如果 4,096 字节的 js 记录重复发送，替换了 2,048 字节的那一行，接收端仍会看到 6 行、194 字节、4 组，第一名仍是 8,192 字节。由于同分时按键名排序，第一名却从 `map` 变成了 `js`。

下面的值对应原清单选出两列后的 194 字节，包含末尾换行。将这份已知结果作为核对依据。

```sh
./target/release/mica run -e 'jsonl.select(.extension: text, .bytes: int)' < examples/files.jsonl |
  ./target/release/mica run --top-only \
    --input-sha256 ae6f7552e01a00903039dfe33623b2d41d2fb8a64deb3ac56eed64e735ac4c28 \
    -e 'jsonl.sum_by(.extension, .bytes, 1)'
```

结果为 `[{"key":"map","sum":8192}]`。预期值用 64 个十六进制字符表示。核对计入顺序、空格、转义、换行和被筛掉的行。即使只改了排版，也会报 `input SHA-256 mismatch`。从收到的副本临时计算预期值无法发现此前的遗漏。核对也无法发现发送端在批准前已过滤的退款。

* 单份输入可在 `run` 读取标准输入时或 `submit` 提交时使用 `--input-sha256`。核对失败时不交付结果，不创建或重放任务。核对在扫描时完成，输入仍会被读取。
* `mica_submit` 的单文件输入用 `input_sha256`。`--parts` 和 `mica_submit` 列表输入可同时[核对整份清单](#核对整份文件清单)和各份文件。`run --manifest`、`batch` 和 `mica_batch` 把它放在每项的 `id`、`input` 旁边。省略表示不要求核对。格式无效会拒绝整个请求。同一文件只扫描一次，每项独立核对。临时清单出错时不输出任何结果，持久化批次逐项提交。
* Rust 宿主在转发前用 `InputSha256::of(&sent)`，或把已批准的十六进制文本解析为 `InputSha256`。接收时用 `program.run_verified(input, &expected, JsonIntegers::Numbers)` 或 `program.counts_verified(input, &expected)`。同一份编译结果可按次核对不同输入。
* 预期值属于本次调用，由宿主提供。核准结果仍取决于脚本、参数和实际输入。在相同内容和其他参数下，加上正确的核对值会复用已有任务号对应的回执。

### 重新排版后核对选列值

转发程序用 JavaScript 的 `Number` 读取 `"9007199254740993"`，再把结果写成 `"9007199254740992"`。这仍是格式正确的大整数。扣除 9,007,199,254,740,992 的退款后，净额 1 就会消失。如果中间程序必须重新编码 JSON，先在转发前核准 `jsonl.select` 的输出，再让接收端核对这些字段。

例中发送端使用 `jsonl.select(.tool:text, .units:int, "quote_wide", "counted")`。摘要对应发送端的 100 字节，含末尾计数和换行。下面转发的对象调整了空格和字段顺序。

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

结果为 `[{"key":"build","sum":1}]`。将正数末位改为 2，会报 `selection SHA-256 mismatch`，不输出结果，也不保存任务。能原样转发时，[直接核对输入字节](#核对宿主批准的输入)开销更低。

* **范围**　第一步就声明检查。如有 `jsonl.read`，紧接着写。摘要可用引号包住的 64 位十六进制字符串或文本参数。完整写法为 `checked = jsonl.require_selection(rows, $approved, .tool:text, .units:int)`。用 `check --from-select` 或 `mica_check` 联查全部列名、顺序和类型。大整数和同形文本可能编码成相同字节，宿主还要核准字段类型。
* **记录**　筛选前，按声明顺序和输入整数格式对每行选列重新编码，扫描时累计摘要。允许不同的 JSON 转义、对象字段顺序和换行。额外字段会被忽略，脚本也不能引用它们。记录顺序必须保留。使用 `"counted"` 时，每份文件的行数标记都须有效。核对摘要时合计全部记录，末尾只写一次总行数，与一次合读多文件的选列输出一致。
* **核准**　计划和完整报告包含 `require_selection.fields` 和 `require_selection.sha256`。Rust 宿主查看 `MatchConditions.require_selection`，转发前用 `InputSha256::of(&sent)` 记录原件摘要。舍入后才计算的摘要无法还原原值。另传 `--input-sha256` 时仍会核对收到的原始字节，包括额外字段。这项检查增加编码工作和报告长度，无需再保留一整份输入。

### 一笔负数调整能改变排名吗？

用这段脚本统计[工具用量](examples/usage.jsonl)，保留用量大于等于 −2 的记录，按总用量取前两名。

```text
rows = jsonl.read(run)
selected = jsonl.at_least(rows, .units, -2)
totals = jsonl.sum_by(selected, .tool, .units, 2)
return report(run, totals)
```

**lint 以 9 比 8 领先**。第 2 行的筛选下界包含 `build` 的那笔 −2。把下界改为 `-1`，**build 就以 10 比 9 领先**。`count_by` 和 `sum_by` 的最后一个参数决定返回多少组。若在第 3 行把它写成 `-2`，检查器会提示 `line 3, argument 4 (limit) must be an integer from 1 to 20, with_ties(k), reject_split_ties(k) or all`。

### 哪些测试被跳过了？

即使没有失败，也可能有测试没跑。这段[四行脚本](examples/skipped.mica)只取测试状态和名称。

```text
rows = jsonl.read(run)
skipped = jsonl.equals(rows, .status, "skipped")
tests = jsonl.count_by(skipped, .signature, 5)
return report(run, tests)
```

```sh
mica_files run examples/skipped.mica < examples/ci.jsonl
```

[样例](examples/ci.jsonl)里只有 `e2e` 被跳过了一次。换成前面的构建产物清单，把筛选条件改成 `.extension, "js"`，再按 `.path` 分组，就能找到 `app.js` 和 `vendor.js`，各一次。

比较文本时，`jsonl.equals` 的比较值写成 JSON 字符串，解码后最多 128 个 UTF-8 字节，允许空字符串。按解码后的文本精确比较，区分大小写、保留前后空格。只要每行的值都符合分组键规则，同一个文本字段可以同时用于筛选和分组。摘要在 `equals` 中保留字段名和比较值，重启后也能看出筛选条件。

### `publish` 被跳过了吗？

[六个测试](examples/six.jsonl)次数相同，前五名只列到 `login`。即使把第六项从 `publish` 换成 `preview`，整份摘要也完全相同。**名单没列全时，看不到某个名字，可能只是证据不足。**

对 `jsonl.count_by` 的结果，用 `groups` 减去 `top` 的长度就是未列出的达标组数。用 `matched` 减去 `top` 中所有 `count` 之和，就是未列出的匹配行数，其中也包括未达到组门槛的行。[客户端](examples/reuse.py)在列表不完整时标出覆盖范围。要找出遗漏的名字，还得读取原始输入。

知道要查哪个名字时，可以[直接统计指定值](examples/publish.mica)。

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

第二条命令返回 `only_key: "publish"`，`matched` 为 1，结果只有一组。没找到时仍保留 `only_key`，匹配行和分组均为零，`top` 为空。加上 `await` 后，只有指定值命中才会等待。目标值写成符合上述分组规则的 JSON 字符串。回到构建产物清单，`jsonl.count_value(large, .extension, "css")` 可以数出达到 1 KiB 的 CSS 文件，共一个。

**同一字段不能同时等于两个不同的值。** 如果把第 3 行的 `.signature` 写成 `.status`，脚本就要求状态既是 `skipped` 又是 `publish`。以前它会返回空数组，带 `await` 的任务会直接完成。现在编译器在读输入前报告第 3 行第 2 个参数 `.status` 冲突，提交时不会创建任务。将分组字段改回 `.signature` 即可。

这条检查适用于 `equals` 和 `count_value` 或 `sum_value` 使用同一字段的情况。按 JSON 解码后的文本比较，相同的值仍然允许。不同字段照常独立匹配，实际数据中没有命中时仍返回空数组。旧任务可以用 `show` 查看，重新提交会按当前规则编译。

### 检查阶段的 test 用了多少额度？

**5 个单位。** [工具日志](examples/usage.jsonl)里，`test` 在 `check` 阶段的两条记录分别是 0 和 5。后来还有一笔 −5 的调整。把所有阶段混在一起算，得到的就是 0。

```text
jsonl.equals(.stage, "check")
jsonl.sum_value(.tool, .units, "test")
```

```sh
mica_files run --top-only examples/test-units.mica < examples/usage.jsonl
```

这条命令执行[完整脚本](examples/test-units.mica)，返回 `[{"key":"test","sum":5}]`。在 `jsonl.sum_value(stream, .key, .amount, "name")` 中，最后一个参数指定要累计的键，沿用 `count_value` 的 JSON 字符串规则。两种筛选仍然可用。如果没有其他文本条件，先用 `equals` 选中这个键，再用 `sum_by` 取一组也能得到相同的数值。

| 合成样例 | 该键的全部记录 | 限定范围后 |
| --- | ---: | ---: |
| `web` 包中 `map` 文件的总字节数 | 8,212 | 8,192 |
| `check` 阶段 `test` 的用量 | 0 | 5 |
| `auth` 测试失败时的总耗时 | 95 毫秒 | 80 毫秒 |

**合计为零和没有记录需要区别处理。** 默认摘要会保留 `only_key`。如果命中的三笔用量为 0、5 和 −5，结果有一组，总和为 0，带 `await` 的脚本会等待回复。没有命中时，`top` 为空，任务直接在本地完成。每一行仍要通过所选字段的类型检查。

排名列全时，调用方也可以从中查值。再看两份各有 41 行的清单。在 `web` 包内按扩展名排名，`map` 排第 21。在所有含 `map` 文件的包中，`web` 也排第 21。只把一个文件从 7 字节改成 8 字节，两个方向的前 20 名报告都逐字节不变。直接查询指定键能分别得到 7 和 8。

运行 `python3 examples/named_sum.py` 可复现[七组结果](evidence/named-sum.json)，用一段 [Python 循环](examples/named_sum.py)独立核算。这些样例单独记录。原来 30 道练习的共同语法说明保持不变，便于前后对照。

### 多份文件合计一次

**把两次扣款分在两个文件里，工具还会被送审吗？** 把[用量记录](examples/usage.jsonl)在第二行后拆开。只复核扣款至少两次的工具，退款照常冲减净额。各跑一次脚本，两份名单都会为空。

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

结果是 `[{"key":"build","count":2,"sum":8}]`。`build` 在第一份扣了 6，第二份扣了 4 又退了 2。合并后才达到两笔门槛。若只取各自的第一名，即使保留了精确整数，也可能漏掉[总冠军](tests/acceptance.py)。

* **宿主指定文件。** `--parts` 读取一个 JSON 数组，按顺序打开工作目录 `inputs/` 下的 1–100 份非空普通 JSONL 文件，每次只开一份。每项包含 `input`，可加 [`input_sha256`](#核对宿主批准的输入) 核对该文件的原始字节。不要把同一文件列两次。宿主还可以[核对整份清单](#核对整份文件清单)。文件内容相同也可能代表两批不同事件。
* **共用一次扫描。** 每份文件最后一行可省略换行，行内的 JSON 不能跨文件。行号连续，`input_bytes` 为原始字节总和。所有文件共用一个槽和原有的 32 MiB、50 万行、2,048 组和 30 秒预算。在行筛选前检查[唯一标识](#声明唯一标识)和[必需记录](#要求输入中有指定记录)，两者都覆盖整份清单。等所有明细读完才检查最终合计的范围、筛组和排名。任一份出错，整次停止交付。`jsonl.select` 也可按这个顺序选列。
* **保存一个决定。** `mica submit ID --parts PARTS.json --script SCRIPT` 可生成一次等待。调用 `mica_submit` 时，直接把同样的数组作为 `input`，各文件的摘要放在对应项内，整份清单的摘要可放在顶层。`show` 和 `pending --details` 保留文件名及顺序。重试仍需提供相同的文件名、顺序和字节。需要分开决定时用 `run --manifest` 或 `batch`。
* **Rust 宿主。** 用 `program.run_parts([InputPart::new(a), InputPart::new(b)], JsonIntegers::Numbers)`，只需要数量时用 `program.counts_parts(parts)`。已有的 `Read` 输入由宿主提供，可在 `InputPart.expected` 中指定每份的 `InputSha256`。宿主负责检查读取器来源和顺序。已有可靠的单条记录流时，直接调用 `program.run(reader)` 即可。

**存储兼容性。** `run --parts` 不建库，不迁移。首次用 `submit --parts` 或 `mica_submit` 成功保存列表输入时，即使只有一项，数据库也会在同一事务内升级到至少格式 4。回收预览会检查每份文件的等待状态和内容摘要。旧版客户端不能打开格式 4。若需要旧版继续运行，使用独立工作目录。升级已有目录前先关闭旧进程并备份。

### 合并分段汇总

假设两段日志只能交付每个工具的总耗时和调用次数。需要复核至少调用两次、平均耗时至少 60 毫秒的工具。把[工具日志](examples/usage.jsonl)从第三行后切开，`build` 在两段中分别是 200 毫秒两次、0 毫秒一次。把两段均值 100 和 0 再平均会得到 50，漏掉 `build`。应该比较 200/3。

```sh
printf '%s\n' '{"key":"build","sum":200,"count":2}' \
  '{"key":"build","sum":0,"count":1}' |
  ./target/release/mica run --top-only -e 'jsonl.group_by(.key, totals(.sum, .count), .mean, all)
jsonl.at_least(.count, 2)
jsonl.at_least(.mean, 60)'
```

结果为 `[{"key":"build","count":3,"sum":200}]`。完整报告的 `rows` 和 `matched` 都是 2，表示输入的汇总行。`top` 中的 `count` 是两段合起来的 3 次调用。

**合并慢调用占比。** 把[失败记录](examples/latency.jsonl)从第 4 行后切开，耗时至少 80 毫秒的 `cart` 调用各占 1/1 和 1/2。整体的 2/3 没有超过 70%。若宿主误将累计慢调用数 2 配给第一段的 1 次调用，合并后得到 3/3，看起来仍是合法占比。用[逐行检查](#用同一行的列限定范围)在合并前拒绝 2/1。

```text
jsonl.require_range(.slow, 0, .calls)
jsonl.group_by(.key, totals(.slow, .calls), .mean, all)
jsonl.above(.mean, ratio(7, 10))
```

若把同一个错误的累计数 2 配给第二段的 2 次调用，2/2 仍能通过。宿主必须核对每一段的来源，确认分子与分母覆盖相同的记录。

* **来源。** 原始明细仍在时，优先用 [`--parts`](#多份文件合计一次)。只有汇总时，先确认各段没有重叠、单位和筛选范围一致，交全了每个键的合计与次数。各段提前筛组、只给前几名、用 `count_if` 改过分母或只给舍入后的均值时，应重新取得完整数据。`totals` 不能恢复遗漏的组，也不检查各段是否代表同一批观测。
* **脚本。** `totals` 的第一个参数是已算好的合计，第二个是对应的次数，必须是两个不同的整数列。每行次数须为 1 至 4,294,967,295，包括会被筛掉的行。每组最终次数也在此范围内。合计允许负数，最终要在有符号 64 位范围内。读完全部输入后检查范围、筛组、排名再决定是否等待。不能再加 `count_if`。用 `check` 或 `mica_check` 核对 `"totals":{"sum":"sum","count":"count"}`，Rust 宿主通过 `Metric::Totals` 核对两列的角色、排序和门槛。
* **上游筛行。** 同时使用 `check --from-select` 和 `--preserve-matches` 时，若上游会筛掉行，应在筛选前用 `jsonl.require_range(.count, 1, 4294967295)` 核对原始次数列，或用更窄的范围。传输大整数时保留[双方的整数格式](#读回宿主转发的大整数)。

**从 Node.js 交接。** 对每段用同一个已核准的脚本 `jsonl.group_by(.tool, .duration_ms, .count, all)`，末尾另加一行 `jsonl.report("quote_wide")`。按[提交前记录请求编号](#提交前记录请求编号)保存 `check --pin --requests` 的结果 `approval`，直接用 `submit` 返回的完整任务组成 `jobs`。批量回执或重启后，凭各自的 `id` 和 `request` 用 `show` 读回完整任务。在仓库根目录运行的宿主可调用[示例函数](examples/partials.mjs)。

```js
import { partialInput } from "./examples/partials.mjs";
const jsonl = partialInput(approval, jobs);
```

它接收按文本、整数或[组合键](#检查分段汇总的交接)分组的同步报告。要求一份排名、`all`、无组门槛、原始行数作分母，以及脚本声明的 `"quote_wide"`。它核对回执、规则、组数和命中行数，按批准顺序交付 JSONL，末尾附一次总行数。将 `jsonl` 原样交给上例脚本，**在第一行前加 `jsonl.read("quote_wide", "counted")`**。宿主仍需独立核对原件及工作目录。不同任务号也可能引用相同的原始记录。

### 检查分段汇总的交接

把[文件清单](examples/files.jsonl)从中间分成两份，分别用[同一份脚本](examples/size-partials.mica)汇总。哪种扩展名平均体积最大？接收端把两列写成 `totals(.count, .sum)` 时，文件大小都是正整数，运行依然成功。它会选中 380 字节的 `svg`。用 `--from-partials` 在读文件前检查两段脚本，就能发现顺序写反了。正确合并后应当选中 8,192 字节的 `map`。

```sh
./target/release/mica check --from-partials examples/size-partials.mica \
  --from-arg min=0 --fields '.extension:text, .bytes:int' --pin \
  -e 'jsonl.read("quote_wide", "counted")
jsonl.group_by(.key, totals(.sum, .count), .mean, 1)
jsonl.report("quote_wide")'
```

* `--fields` 和 `--from-arg` 用于生产分段报告的脚本，`--arg` 用于接收脚本。`--pin` 返回 `from_partials` 和 `consumer` 两份计划及摘要。要预先计算[请求编号](#提交前记录请求编号)，在上例加 `--from-requests parts.json` 核对原件任务，或加 `--requests merged.json` 核对接收任务。两份清单只能选一份。可从原件清单[推导最终请求](#在批准原件时确定最终复核任务)。检查不读分段输入，也不创建任务。
* 上游用 `group_by` 生成一份完整的 `all` 排名，保留原始次数，不加组门槛或等待，显式声明 `jsonl.report("quote_wide")`。求和值可用整数列或 `indicator`。下游用 `jsonl.read("quote_wide", "counted")` 读取[宿主转发的 JSONL](#合并分段汇总)，用 `totals(.sum, .count)` 合并，再筛组。先删掉样本少的分段会改变分母。上游用 `indicator` 时，下游仍按 0 到 1 检查占比门槛。
* 按位置命名时，单键用 `.key` 或 `.key:int`。即使整数编号都被引号包住，也应按整数打破平局。上游按 `[.team, .tool, .id:int]` 分组时，下游按 `[.key1, .key2, .key3:int]` 分组。列数、位置、类型都须一致。也可[保留原分组字段](#保留原分组字段)。分别转发各列可以区分 `["a,b","c"]` 和 `["a","b,c"]`。
* `mica_check` 联查时传 `pin: true`，在 `from_partials` 中传上游 `script` 和可选的 `args`。原件已经核准时，把任务数组放在 `from_partials.requests`。核对返回的两份计划，保存结果 `pair`。这里没有指定 `merge`，会话仅保留生产程序，提交时用 `pair.from_partials.program_sha256` 和各任务的 `request`。传给示例的 `approval` 就是 `pair.from_partials`。原先单独核准的 `approval` 仍可配合未带原件清单的联查结果。

```js
import { partialInput } from "./examples/partials.mjs";
const jsonl = partialInput(approval, jobs, pair);
const program = pair.consumer.program_sha256;
```

第三个参数让示例核对 `approval` 和 `pair.from_partials` 是否批准了同一个程序。宿主须核对各份原件、单位、覆盖范围和有无重叠。按段检查唯一性不能排除跨段重复。需要对全部原始记录统一检查时，优先使用 [`--parts`](#多份文件合计一次)。

CLI 执行时用 `run --program-sha256` 核对各自的程序。MCP 联查时，若省略 `from_partials.requests`，会话仅保留接收程序，顶层 `requests` 属于接收端。两处同时传清单会报错。

原件任务完成后，将 `jsonl` 原样写入接收端输入并核准其字节。接收计划已经联查过时，可单独用 `mica_check` 对同一接收脚本、参数和输出方式传 `pin: true` 和顶层 `requests`。核对返回的 `program_sha256` 与先前保存的 `program` 相同，再用 `program` 和新的请求编号提交。摘要不符时停止，重新核对两端。重新连接或其他检查会清除之前保留的程序。

**Rust 嵌入。** 只做本地计算时用 `Program::compile_from_partials` 或 `Template::compile_from_partials`。要反复绑定参数并提交同步汇总时，[`ReportTemplate`](src/request.rs) 借用原始源码。`ReportTemplate::compile(writer)?` 或 `compile_for` 编译一次，`template.bind(&args, output)?` 同时返回 `(producer, requests, digest)`。核对 `producer` 后，用 `requests.for_input` 或 `for_parts` 计算编号。接收模板可用 `ReportTemplate::compile_from_partials(reader, &producer)?`。本地的 `producer.run(input)` 沿用绑定时核准的格式。含等待的任务仍用 `RequestPlan::compile_with_digest`。

### 保留原分组字段

假设要复核东区发往西队列的用量。两段分别报告 14 和 7，反方向分别为 35 和 8。合并后两项都在允许的 1 到 50 之间。若宿主把 `{"queue":"west","region":"east"}` 的值依次填进 `key1` 和 `key2`，会选中反方向的 43。提交时核对名单摘要也发现不了这个错误。

每段都按来源、目的地的顺序分组。

```text
jsonl.group_by([.region, .queue], .units, .sum, all)
jsonl.report("quote_wide")
```

接收脚本写同一组字段。用 `check --from-partials` 核对两端，再[按回执合并](#按回执合并已保存的报告)。

```text
jsonl.read("quote_wide", "counted")
jsonl.group_by([.region, .queue], totals(.sum, .count), .sum, all)
jsonl.require_range(selected(.sum), 1, 50)
await llm.analyze("positions")
```

最终报告的 `group_by` 为 `["region","queue"]`。把上面的对象直接交给[按键选择](#按字段名和键值选择条目)的函数，得到第二项，合计 21。对象的字段顺序不影响选择。付款方和收款方的编号也可在两端都写成 `[.payer:int, .payee:int]`，Node 选择时用 `BigInt` 保留大整数。

* 两端须保留全部原名、顺序和类型。联查时就会拒绝调换两列。单独用 `--partials` 合并时从首份报告核对，即使首段没有命中也会检查。后续段须沿用同一分组规则。
* 也可整组按位置命名。原名与 `sum`、`count` 或其他位置的 `key1`、`key2` 等冲突时用这种方式。换用原名后重新核准接收脚本和请求。
* [Node 转发](examples/partials.mjs)的 `partialInput(approval, jobs, pair)` 使用联查的接收字段，省略 `pair` 时按位置命名。长字段名会增加每行的字节数。直接读取转发的 JSONL 时，脚本只看到输入列，宿主须核对上游及映射。

### 按回执合并已保存的报告

原始明细齐全时，优先[一次合读](#多份文件合计一次)。若各段已经在同一工作目录完成，直接交付任务编号和请求编号即可。比如两段的净额分别为 `9007199254740993` 和 `-9007199254740992`。若转发时先把合计转成 JavaScript `Number`，相抵后会把 1 算成 0，漏掉复核。`--partials` 从已保存的报告中读取键、合计和次数，不重读原件。

用上例的文件清单试一次。以下命令在临时目录中提交两个本地任务，jq 只挑出两份回执的标识。实际交接时，应从[提交前已核准的请求清单](#提交前记录请求编号)取得这两项。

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

结果为 `[{"key":"map","count":1,"sum":8192}]`。每份报告在内部生成一段带行数的汇总输入。`rows` 和 `matched` 统计汇总行，`input_bytes` 包含各段的行数标记。每组 `count` 仍是原始观测次数。要保存最终决定时，用 `submit ID --partials FILE --script SCRIPT`，接收脚本可等待宿主回复。JavaScript 要读最终结果时，接收脚本也要声明 `"quote_wide"`。

* **来源**　沿用[分段联查](#检查分段汇总的交接)的规则。清单为 `{"partials":[{"id":"…","request":"…"}]}`，按核准顺序列出 1 至 100 个不同任务。任务必须已完成、没有回复，且分组、指标、筛选和输入约束一致。重复使用同名且摘要相同的文件会报错，包括文件清单中重用的一项。不同文件仍可能包含相同观测。宿主须核准生产程序、单位、来源和覆盖范围。
* **清单**　MCP 可用 `const input = {partials: pair.from_partials.requests}`。先把 `{id, input}` 放入接收端 `mica_check` 的 `requests`，传 `pin: true`。同时传入 `from_partials: {script: writer, args}` 可在执行时逐份核对生产规则。核对两份摘要与原核准值相同。用同一个 `input`、目标 `id`、预期 `request` 和接收程序摘要调用 `mica_submit`。预检不读分段报告，执行时逐份核对。`show` 只在 `input.partials` 列出原任务编号。保留原清单供重提。省略预期请求和清单摘要时，无法发现整份有效回执被漏交或换序。
* **连续编号**　若上游逐段声明了[完整编号区间](#核对分段编号)，可在 `partials` 同级提供 `"coverage":{"field":"offset","first":9007199254740989,"last":"9007199254740994"}`。从独立来源取两端，按 `quote_wide` 传递。只有该列的区间端点可逐段变化。包括零命中段在内，所有原始行必须恰好覆盖指定范围。区间可乱序，核准后仍须按原清单顺序提交。
* **核准**　`--input-sha256` 可核对紧凑 UTF-8 JSON，先写 `partials`，各项先 `id` 后 `request`，可选的 `coverage` 按 `field`、`first`、`last` 排列，不含末尾换行。Rust 用 `PartialList::new` 或 `from_json`、`with_coverage`、`sha256` 和 `RequestPlan::for_partials`。`Program::run_partials` 的读取函数须从可信存储按两项标识检查任务、状态与来源，返回原始摘要 JSON。

### 在批准原件时确定最终复核任务

[用量记录](examples/usage.jsonl)按工具合计，净用量严格超过 8 的第一名是 `lint`，共 9。若两段都交成耗时，第一名会变成 `build`，合计 200。两份回执都有效，彼此也一致。单独用 `--partials` 无法知道宿主想加哪一列。用 `run` 或 `submit` 时补上 `--from-partials` 和原 `--from-arg`，每一段的键、求和值、筛选条件和输入约束都要与已绑定的生产规则一致，零命中也要核对。

若筛选账期 `9007199254740993`，经 JavaScript `Number` 转换的参数会选中相邻账期 `9007199254740992`。按原账期核准后，合并时能发现整批取错了账期。若参数在核准前就经过转发，请在发出前保留原值摘要，用 [`--from-arg cycle@摘要=值`](#在绑定前核对参数原文) 检查。

若整批共用同一生产程序和参数，可在核准原件时直接定下接收任务。沿用上例的临时目录。把原件的[请求清单](#提交前记录请求编号)存为 `$PARTIAL_HOME/parts.json`，按 `a`、`b` 的顺序列出 `id`、`input` 和 `input_sha256`。每项也可使用已核准的文件列表。本例检查只读脚本和清单，原件和分段报告可以稍后才到。若另传 `@report` 基准，它在检查时就须可读。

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

先核准两份计划和输入清单，保存两端的摘要与请求编号。`from_partials.requests` 给出预期的原件回执，`consumer.requests[0]` 绑定本次合并的目标编号、顺序、接收程序和可选期限。预期编号不能证明任务已经完成。核对原件任务已按这些编号完成后，执行以下命令。结果应当仍是 `map`，共 8,192 字节。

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

**同一 MCP 会话**可以用三次调用完成。

1. 用 `mica_check` 传 `{script: reader, pin: true, from_partials: {script: writer, args: ["min=0"], requests: jobs, merge: {id: "top"}}}`，核准返回的 `pair`。
2. 用 `mica_batch` 传 `pair.from_partials.program_sha256`，给 `jobs` 中每项加上同一 `id` 对应的 `request`。这个生产程序摘要只接受已核准的原件编号和请求。若一项含多份文件，改用 `mica_submit` 提交该项。核对每份回执的编号和完成状态。遇到错误就停止合并。
3. 用 `mica_submit` 传 `{...pair.consumer.requests[0], program_sha256: pair.consumer.program_sha256, input: {partials: "checked"}}`。也能显式传 `{partials: pair.from_partials.requests}`。两种写法都必须带上原先核准的最终 `request`。另一批任务即使用了同一程序和目标编号，请求也会不同。若 `merge` 中给出 `ttl_seconds`，提交时传相同的值。CLI 两次均用 `--ttl-seconds`。

会话只保留最近一次检查。指定 `merge` 时，两份程序和有序回执一起保留。下一次检查即使失败也会清除它们。重连后重新检查，与原先保存的两份摘要和请求编号逐一比对。Rust 可用生产端的 `RequestPlan::partial_list` 生成清单，交给接收端的 `for_partials`。用 `Program::compile_from_partials` 编译后，`run_partials` 同样核对原生产规则。

分段参数各异时，逐段核准后用显式清单。使用 [`coverage`](#核对分段编号) 时，联查脚本中指定的完整区间应为整批范围或其中一段的范围。

### 合并后按原始键对照基准

[用量记录](examples/usage.jsonl)中，`lint` 用了 9，刚好用完配额。若只交付净用量第一名，再让宿主判断是否超额，就会漏掉用量为 8、配额为 7 的 `build`。已经保存的各段都含有全部组时，可以先合并，再逐组核对配额，最后按超额选出第一名。

先运行[配额示例](#按完整键对照上期报告)，在同一终端保留 `budget`。下面把明细分成两段，模拟已有两份完整报告。实际交接时用[预先核准的回执清单](#在批准原件时确定最终复核任务)和[配额原文摘要](#在绑定前核对参数原文)。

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

输出 `[{"key":"build","count":3,"sum":8,"thresholds":{"sum":7}}]`。退款计入净额，`count` 仍是三笔原始记录。完整报告中 `totals.from_partials` 标明原分组列 `tool` 和求和列 `units`。基准按原始列名、顺序和类型核对完整键集，接收脚本可[保留原分组字段](#保留原分组字段)或按位置写 `.key` 等名称。任一组缺少基准，即使排不到第一名，也会停止交付。

* 若比较同一指标的变化，用 `jsonl.above(.mean, same_metric($prior))` 等条件。核对原始筛选规则和所比较的指标，包括 `indicator` 的条件。按精确分数比较，`.prior_count` 和 `.count` 分别限制两期的原始次数。不同指标之间的配额比较仍用 `per_group($budget)`。
* 基准必须是[完整报告](#按完整键对照上期报告)，可直接传值或[按回执绑定](#按回执绑定已保存的基准)。各段都要保留全部组。只能在接收端引用报告参数，分段自身的合计和次数不能充当独立基准。普通转发的 JSONL 无法证明原始指标。
* MCP 用 `mica_check` 同时传 `from_partials`、`pin: true` 和接收端的 `args`。核对两端计划和基准摘要，按[回执](#在批准原件时确定最终复核任务)提交。Rust 用 `ReportTemplate::compile_from_partials` 后绑定基准。当 `Program::requires_partial_receipts()` 为真时，用 `run_partials`。含等待的接收任务可用 `RequestPlan::compile_from_partials` 和 `for_partials` 预先计算请求编号。

### 核对分段编号

[延迟记录](examples/latency.jsonl)里，`cart` 三次调用有两次耗时至少 80 毫秒，未超过 70%。只收到前两次就会误报。把第一次慢调用算两次并漏掉最后一次快调用，也会误报，即使总行数正确。若来源能为这六行提供稳定的[连续编号](#核对连续编号)，可在每段的上游脚本加一行检查。

```text
jsonl.require_range(.offset, $lo, $hi, "complete")
jsonl.equals(.signature, "cart")
jsonl.group_by(.signature, indicator(.duration_ms >= 80), .count, all)
jsonl.report("quote_wide")
```

每段单独绑定 `lo`、`hi`，用 `from_partials.requests` 为一个原件任务[联查两端](#检查分段汇总的交接)，保留 `pair` 和 `submit` 返回的 `job`。所有段使用相同的接收脚本。旧流程可传单独核准的 `{approval, pair, job}`。

```text
jsonl.read("quote_wide", "counted")
jsonl.group_by(.key, totals(.sum, .count), .mean, all)
jsonl.above(.mean, ratio(7, 10))
```

```js
import { coveredPartialInput } from "./examples/partials.mjs";
// segments 的每一项都是 { pair, job }，包括零命中的段。
const expected = {field: "offset", first: 9007199254740989n, last: 9007199254740994n};
const jsonl = coveredPartialInput(expected, segments);
const program = segments[0].pair.consumer.program_sha256;
```

宿主从来源独立核准全局起止值，直接使用 `BigInt`。示例接收 1 到 100 段，按精确编号排序，核对每段筛选前的行数，要求各段无缺口、无重叠，除目标区间外的规则一致。将返回的字节原样交给 `program`，此例结果的 `top` 为 `[]`。编号仍须属于同一份来源快照。要核对原始内容，请另行[检查文件清单](#核对整份文件清单)。

### 核对整份文件清单

**每份文件都核对了，仍会漏掉整份退款。** [复核示例](tests/acceptance.py)里，`lint` 和 `test` 各扣 9，第二份文件给 `lint` 退 2，第一名应是 `test`。少了退款文件，两项打平，按键名排就会误选 `lint`。换成另一批给 `test` 的退款，文件数、行数、字节数、组数和第一名合计都和原来相同，仍然会选错。

宿主在交接前核准**有序文件名和各份原始字节**，另存整份清单的 SHA-256。沿用上一例的两份文件，下面的 Python 代码模拟批准端。实际交接时，接收端从宿主取得预期值，不能从刚收到的清单临时重算这个值。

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

结果为 `[{"key":"build","sum":8}]`。`run --parts` 和 `submit --parts` 接受同一个 `--input-sha256`。MCP 的 `mica_submit` 用 `input` 传数组，用顶层 `input_sha256` 传清单摘要。

* 提供清单摘要时，每项都需要 `input` 和 `input_sha256`。Mica 在打开数据文件前核对清单。少一项、换文件、改摘要或调换次序都会被拒绝。读取时再按项核对实际字节，全部通过才交付结果、保存或重放任务。
* 清单摘要以紧凑 JSON 数组为准，保持数组顺序，每项先写 `input`，再写小写十六进制的 `input_sha256`。用 UTF-8 编码，无多余空白或末尾换行。传输清单时可以改变排版、对象内字段顺序或十六进制大小写。各份 JSONL 的原始字节仍须完全相同。
* Rust 批准端可用 `PartList::from_json(source, None)?.sha256()?`。接收端用 `PartList::from_json(received, Some(&expected))?`，再把同一份清单和宿主的读取函数交给 `program.run_part_list(&list, open, JsonIntegers::Numbers)` 或 `program.counts_part_list(&list, open)`。
* 省略整体摘要时，仅核对写有摘要的各项。批准前就缺失的文件仍需对照源记录查明。如果宿主一直持有原清单，直接沿用即可。

### 同一段脚本，处理多份文件

在 `run --manifest`、`batch` 和 `mica_batch` 中，清单里的每一项都要用字段名唯一的 JSON 对象。把任务号和文件名写成 `{"id":"one","input":"files.jsonl"}`。这两个字符串一旦调换就可能读到另一份文件，因此按位置传入数组时，Mica 会在扫描或保存任务前拒绝清单。

一次要取多份结果时，沿用 `batch` 的 JSON 清单。假设两个调用方都需要统计同一份文件，在刚才的终端继续执行。

```sh
printf '%s\n' '[{"id":"one","input":"files.jsonl"},{"id":"two","input":"files.jsonl"}]' > "$FILES_HOME/list.json"
mica_files run examples/files.mica --manifest "$FILES_HOME/list.json"
```

结果中 `input_scans` 为 1，`items` 有两项，每项都包含 `id`、`input` 和 `summary`。Mica 占用一个扫描槽，按文件名对 `inputs/` 下的输入去重，每份只读一遍。输出顺序与清单一致。任一文件扫描失败时，标准输出为空。Mica 在写出结果前会核对所有指定的输入摘要。同一文件的汇总只需编码一次。宿主应当等命令成功退出并读到完整的 JSON 报告后，再使用其中的结果。编号仅在本次调用中有效，和已有任务重名也不影响它的状态。

也可以只准备工作目录和其中的 `inputs/` 目录。命令会创建锁文件，检查输入文件总大小。已有格式 3、4 或 5 的数据库时，只读打开它来查询限额。没有数据库时采用默认值 256 MiB，不会建库。脚本含 `await` 或需要日后重新读取结果时，请用 `batch`。

### 从内存交付多份独立报告

比较两次运行时，宿主要分别选出第一名。如果在 JavaScript 中先对每行调用 `JSON.parse`，较大的合计会少 1。两组合计相同时按键排序，宿主就会误以为两次都是 `test` 领先。把原始 UTF-8 文本直接装进字符串即可。装有 Node.js 时，在刚才的终端继续执行。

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

预期 `input_scans` 为 2。`items` 按请求顺序返回三项，每项带有 `id` 和 `summary`。依次读取 `summary.top[0]`，第一名分别是合计 `"9007199254740993"` 的 `z-build`、合计 `2` 的 `test` 和再次出现的 `z-build`。用 `BigInt(sum)` 精确比较。脚本或参数不同时，见[一次核对和运行多份脚本](#一次核对和运行多份脚本)。

* 传入 1–100 个不同的编号，最长 80 个字符，以 ASCII 字母或数字开头，其余可用 ASCII 字母、数字、点、连字符和下划线。标准输入中整个数组编码后最多 256 KiB。每个 `jsonl` 字符串包含一份完整输入，单独检查和分组。固定程序在本次调用内对字节完全相同的输入只扫描一次。即使中间隔着其他输入，各个编号也能得到逐字节相同的报告。每份报告单独计算 8 KiB 限额。即使只有最后一份超限，整批的标准输出也为空。
* 要核对原文，用原始字节为每个对象填写 `input_sha256`，保留换行符。要核对编号和顺序，给 `--input-sha256` 传入独立批准的整个数组摘要，包含实际发送的末尾换行。舍入后再计算摘要无法找回丢失的 1。可用 `check --pin` 或 MCP 的 `mica_check` 加 `pin: true` 批准规则，运行时传入 `--program-sha256`。
* 仅用于同步报告。CLI 占一个扫描槽，可能创建锁文件，不保存任务或输入文件。Rust 调用 `program.run_inputs(reader, expected.as_ref(), JsonIntegers::QuoteWide)`，其中 `expected` 的类型为 `Option<InputSha256>`。输入已是文件时，用 `--manifest` 分别取结果，或用 [`--parts`](#多份文件合计一次) 合并排名。

### 一次核对和运行多份脚本

扣除退款后，哪个工具的净用量最大？哪个工具累计耗时最长？两个脚本都合法，混用就会找错复核对象。可以一次核对两份计划，再用一次调用取得两份报告。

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

`net` 的第一名是 `lint`，净用量为 9。`time` 的第一名是 `build`，累计耗时 200 毫秒。两份报告分别读同一份原始数据。宿主用各自的完整 `summary` 作决定。

* **核对。** 给 `check --scripts` 传入对象数组，每项有独立的 `id` 和 `script` 源码。还可以带 `args`（由 `名称=值` 字符串组成的数组）与 `fields`（格式同 `--fields`）。每项还可用 `same_plan` 指定[可信脚本](#按可信脚本核对改写结果)。对照脚本需要参数时另传字符串数组 `same_args`。这里只支持内联值。运行已核准的程序时去掉这两个字段。结果 `items` 中每项有 `id` 和 `plan`。加 `--pin` 可取得与[逐份核准](#运行宿主核准的程序)一致的 `program_sha256` 和 `output_integers`。宿主先按原意核对编号和计划再批准。检查阶段也能接受选列和带等待的脚本。
* **运行。** 同步报告用 `run --scripts`，每项增加 `jsonl` 字符串，保存 UTF-8 输入原文。可用 `program_sha256` 和 `input_sha256` 核对这份程序及原始输入。跨进程交接时，给 `--input-sha256` 传入独立批准的整个数组编码摘要，把编号、顺序和完整清单也纳入核对。两次调用用相同的整数格式。转发前[保留大整数原文](#跨语言交付大整数)。
* **同一规则处理多份输入。** 宿主自行组织批次时，若一份规则获准用于多份输入，可只做一次 `check --pin`。只在源码、字段声明、参数、可信对照及其参数、整数输出方式都相同时复用程序摘要。例如同一脚本的门槛为 50 和 80 时仍要分别核准。保留每次执行的编号、输入摘要和在核准数组中的位置。收到他人提供的批次时，逐项核对。
* **复用。** `scripts_compiled` 按本次调用中的脚本原文与字段声明组合计数，包括 `same_plan` 所用的脚本。批量核对时，模板只保留到最后一次使用。同一源码先作可信对照、后作候选时，每次都用各自的参数绑定。最后一项也通过后，宿主才会收到完整数组。无参数的任务可共享只读计划。在同一次运行的数组里，带参数的任务若提供相同的程序摘要，且脚本原文、字段声明和按顺序列出的参数原文都相同，也可共享只读计划。每项仍要提供自己的参数和输入。即使只改一项参数，也要重新绑定。运行时占一个扫描槽，所有绑定和已提供的摘要都通过后才依次读行。`input_scans` 每项计一次。程序与参数相同、需要复用重复输入时，选 [`--inputs`](#从内存交付多份独立报告)。两种方式都不保存任务。
* **按交付要求选择命令。** 检查选列是否保留下游所需行时，给单个接收脚本用 `check --from-select ... --preserve-matches`。合并时核准生产脚本，用 `run --partials ... --from-partials ...`。`--summary-text`、`--rankings` 和 `--allow-select` 都需要 `--session`。模式冲突时，Mica 在读取输入前报错。
* **范围。** 编号规则与 `--inputs` 相同，共 1–100 项，整个数组编码后最多 256 KiB。单份脚本最多 4,096 字节，单份完整报告最多 8 KiB。不读取 `@report` 或输入文件，不支持 `--top-only`。有一项失败就不输出任何结果。编译或读行出错时指出脚本编号。
* **宿主。** Rust 提供 `mica_runtime::check_scripts(reader, integers, pin)` 和 `mica_runtime::run_scripts(reader, expected.as_ref(), integers)`，其中 `expected` 是 `Option<InputSha256>`，二者均返回 JSON 字节。在已有的 MCP 会话中，用 `mica_check` 依次核对脚本。共用一个程序且需要保存任务时用[批量提交](#提交一批任务)。

### 核对整批回执

两轮核对都用相同编号，脚本也相同。把第一条构建用量从 6 改为 8 后，净用量第一名从 `lint`（9）变成 `build`（10）。只检查编号和扫描次数会接受上一轮的报告。回复要经过队列或其他语言的进程时，发送前独立保存审批信息，收到整批回执后再决定复核对象。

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

* **一个程序。** `run --inputs --receipts` 要求 `--program-sha256` 和 `--input-sha256`。后者覆盖实际发送的整个数组，包括编号、顺序、输入原文及末尾换行。相同原文只扫描一次。Mica 逐项核对所有给出的输入摘要。同一数组内，只有原文字节和所给摘要都相同时，后续副本才能沿用前一项的核验结果。行尾不同就按两份输入处理。例如两个编号对应相同字节时，扫描一次，交付两项结果。宿主要核对 `items` 里的编号和顺序。`input_scans` 记录扫描次数，可能小于结果条数。
* **多个程序。** `run --scripts --receipts` 要求 `--input-sha256` 和每项的 `program_sha256`。沿用[前面的脚本清单](#一次核对和运行多份脚本)，用 `read_batch(reply, array)` 核对。程序摘要已在批准的数组内。两种方式都可另给每项 `input_sha256`。所有程序和已给的输入摘要在扫描前核对，任何一项失败都没有批量输出。
* **转交。** 外层只有 `batch_text` 和 `batch_sha256`。前者是普通批量结果的 UTF-8 原文，包含末尾 LF。[Python](examples/report_session.py) 返回原始字节，[JavaScript](examples/review.mjs) 的 `verifiedBatchText(reply, array, program)` 接收解码后的外层对象，返回原文。多脚本时省略第三个参数。转发时不要重新编码内层数字。JavaScript 需要读数时，事先核准 `--quote-wide-ints`，按 `BigInt` 读取大整数。
* **独立核对。** 将 `["mica/batch/v1",数组摘要,程序摘要或null,原文摘要]` 编为无空格、无末尾换行的紧凑 JSON，各摘要都是小写 SHA-256 十六进制。再对这些 UTF-8 字节计算 SHA-256，结果应为 `batch_sha256`。数组和固定程序摘要必须来自发送前的批准记录。它能发现错配和转码，不验证发送者身份。完全相同的请求可重放。若要区分轮次，将轮次写进任务编号。
* **选择入口。** Rust 用 `Program::run_inputs_with_receipt`（先用 `Program::compile_with_digest` 或 `ReportTemplate::bind` 核准）或 `run_scripts_with_receipt` 取得回执，用 `verify_batch_receipt(reply, &array, Some(&program))` 或 `verify_batch_receipt(reply, &array, None)` 取回原文。MCP 的 `mica_check` 也可逐份核准程序。直接消费可信进程的输出时，普通数组可省去转义和哈希成本。要分批次逐项交付时用[会话回执](#逐次发送独立输入)。

### 逐次发送独立输入

宿主检查构建清单时，可以先读当前结果，再决定下一份输入。启动一次进程，每次写入一行完整的 JSON 对象，刷新后读取一条以换行结束的回复。最后关闭标准输入并核对退出状态。

```sh
printf '%s\n' \
  '{"id":"initial","jsonl":"{\"extension\":\"js\",\"bytes\":4096}\n"}' \
  '{"id":"grown","jsonl":"{\"extension\":\"js\",\"bytes\":8192}\n"}' |
  ./target/release/mica run --session -e 'jsonl.at_least(.bytes,8192)
jsonl.count_value(.extension,"js")'

python3 examples/report_session.py
```

第一条命令先返回 `initial`，其中 `summary.matched` 为 0，再返回 `grown`，命中 1 项。[Python 宿主](examples/report_session.py)预先核对两个门槛，只在第二份清单需要复核时才试较低的门槛。预期得到 `["clear", "review", "split"]`。已有合适的函数时直接调用即可。

核准时按请求编号保存程序和输入的摘要。Python 示例接受二元组或含两个元素的 JSON 数组，例如 `approvals={"grown": [program, input_digest]}`。使用 `run --scripts` 时，把这份记录交给 `report_session`，再调用 `report("grown", raw, script=rule)`。示例会填入已核准的程序摘要，在第一条通过核准检查的请求到来时才启动 Mica。编号未核准、摘要缺项、输入变化或显式给出不同摘要时，发送前就抛出 `RequestNotSent`。实际脚本和参数仍由 Mica 核验。固定规则在启动时传 `--program-sha256`。读取转交的回复时，把先前保存的两项摘要交给 `read_report`。省略这对摘要会选择普通回复格式。

Python 宿主在写入前检查每条请求。编号无效或重复、编码后含换行超过 256 KiB，或会话已发满 100 条时，示例会在本地抛出 `RequestNotSent`（`ValueError` 的子类），本条请求尚未发给 Mica。已发出的请求即使收到错误回复也占用名额。示例不会自动重启会话或重试。

Python 宿主使用回复前会检查对象内是否有重名字段，包括排名中的每项。同时出现 `"groups":4` 和 `"groups":3` 时，宿主无法判断三个复核名额是否够用，应停止交付。接收整批结果时，先用 `read_batch` 核对回执，再用 `decode_reply` 解析原始字节。

Mica 用 JSON 整数或十进制字符串交付整数。Python 示例按 UTF-8 读取回复，在浮点转换前拒绝带小数点或指数的数字及非有限值。转发端写出 `9007199254740993.0` 时，浮点舍入会让超限的峰值看起来刚好等于上限 `9007199254740992`。应保留整数原文或[给宽整数加引号](#跨语言交付大整数)。转发端若已舍入并写成另一个整数，接收端无法还原。

* **固定规则。** 用脚本文件或 `-e`，启动时编译一次并绑定命令行上的参数。可用 `--program-sha256` 核对[批准过的程序](#运行宿主核准的程序)。每条消息只含一个[内存输入](#从内存交付多份独立报告)，传入 `id`、`jsonl` 和可选的 `input_sha256`，无法在消息中更换规则。
* **变更规则。** 用 `run --scripts --session`，每行发送一个[脚本条目](#一次核对和运行多份脚本)，包括 `script`、所需的完整 `args` 和 `jsonl` 原文。进程只保留最近一次编译的模板，源码和字段声明均相同时复用。脚本没有参数且输出模式相同时，会话或数组可复用该模板已核验的程序摘要。每条仍核对绑定和随附的 `program_sha256` 与 `input_sha256`，不继承上一条的参数或批准。宿主保留批准过的摘要，只发送已审阅的规则。
* **转交或重试。** 重启后编号可以重复。加 `--receipts` 后，每次都要提供 `input_sha256`。固定规则在启动时提供 `--program-sha256`，变更规则时每条提供 `program_sha256`。成功回复在 `id` 和结果旁附上核对过的两项小写摘要。失败时仍只返回 `id` 和 `error`。采用结果前，把编号和两项摘要与宿主批准时独立保留的记录逐一比对。示例中两份清单都是 6 行、303 字节，误用同编号的旧回复就会放行变大的构建。这两项摘要只标明程序和输入，不能证明回复来自谁，也不检查报告内容是否被改写。使用可信通道，需要逐字节核对时可[原样转交完整报告](#原样转交完整报告)。
* **交付。** 核对预期 `id`，默认检查 `summary` 或 `error`。宿主主动[允许选列](#在会话中转交选列结果)后，成功的选列会用 `jsonl` 替代 `summary`。规则被拒、摘要不符、行数据错误或报告超限时，该编号只返回错误，不带报告片段或回执字段。后续独立请求可使用新编号继续。不要把错误当作零命中。正常读到结尾时，全部成功退出 0，有拒绝项退出 2。消息结构错误、编号重复、缺少末尾换行或读写失败时停止并退出 1。此前完整回复仍有效。未收到完整回复的请求保持待核对。需要整批成功才交付时，沿用 `--inputs` 或 `--scripts` 的数组形式。
* **范围。** 编号规则同 `--inputs`，共 1–100 个不同编号。每行编码后含末尾换行最多 256 KiB。保留 UTF-8 原文，避免先转换数字，按需[给大整数加引号](#跨语言交付大整数)。每份同步报告独立扫描，限 8 KiB。CLI 在写回复和等待下一条之前释放扫描槽，不保存任务。会话最多保留一个已解锁的文件。每次请求都要重新加锁，只有确认第一个槽仍指向原文件且文件状态未变时才复用已打开的文件。不支持整条流的 `--input-sha256`、`--top-only`、等待或输入清单。Rust 可直接复用 `Program` 或绑定 `Template`。需要用 MCP 保存任务时用 `mica_check` 和 `mica_submit`。

### 在会话中保留排名和组数

如果下一步取决于名单有没有列全，`run --session --rankings` 可一起返回任务编号、`groups` 和 `top`。下面两次的第一名相同，第二次有一个工具没有上榜。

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

* 完整报告仍须通过全部检查并满足 8 KiB 上限。单份名单可比较 `groups` 和 `top` 的长度。希望在交付前拦下超额结果，可在脚本中[检查达标组数](#检查达标组数)。组数无法说明上游是否漏发了输入。需要总体变化、筛选条件或门槛时，请保留完整摘要。
* 固定规则和 `--scripts` 都可用。`--receipts` 另外返回核准过的程序和输入摘要。错误不能当作空名单。交给使用双精度浮点数的宿主前请用 `quote_wide`。`--rankings` 不能与 `--allow-select`、`--summary-text` 或 `--top-only` 同用。MCP 保存的任务仍保留完整摘要。
* 对[91 份练习输入](tests/readme.py)，使用相同的 `题号.变体` 编号，完整会话回复共 19,837 字节，排名回复共 8,840 字节。排名加两份回执后共 23,946 字节。这里计入外层字段和换行，不含请求字节，不能据此推算模型费用。

### 原样转交完整报告

宿主要复核合计严格超过 9,007,199,254,740,992 单位的账单。下面两个输入值都能用 JavaScript 的 `Number` 精确表示。合计刚好超出 1 个单位。转发端若把普通数字报告 `summary` 解析后再写回，接收端就可能认为刚好没超额，漏掉复核。

```sh
printf '%s\n' '{"id":"bill","jsonl":"{\"tool\":\"build\",\"units\":9007199254740991}\n{\"tool\":\"build\",\"units\":2}\n"}' |
  ./target/release/mica run --session --summary-text \
    -e 'jsonl.sum_by(.tool,.units,1)'
```

只解析外层回复。把 `summary_text` 按 UTF-8 编码，保留末尾换行，原样转交。相同程序、输入和整数格式下，这些字节与单独 `run` 的完整输出一致。Python 接收端用 `json.loads(raw)["top"][0]["sum"]` 得到 `9007199254740993`。如果再用 `JSON.parse` 读取里面的数字，仍会舍入。

* **选择格式。** 在 JavaScript 里读整数，核准程序时就[给大整数加引号](#跨语言交付大整数)。已核准数字格式或需要核对原始字节摘要时，用 `--summary-text`，只改会话外层。接收端能直接读取整条回复时，也可以把原始行完整转交。
* **核对交付。** 使用 `--receipts` 时，先按批准记录核对编号、程序和输入，再按报告原文字节计算 SHA-256，与 `output_sha256` 比对。转交前独立保留可信的输出摘要。若正文和摘要一起被替换，仅凭这两项无法发现。[Python 示例](examples/report_session.py)传 `summary_text=True` 后返回原文字节。
* **范围。** 固定规则和 `--scripts` 均可用。`summary_text` 替代 `summary`，转义会增加传输字节。只有[另行允许选列](#在会话中转交选列结果)才能返回明细，明细仍放在 `jsonl`。失败时仍只返回 `id` 和 `error`。

### 在会话中转交选列结果

即使 JavaScript 宿主不能精确表示某个构建号，也能原样转交。只在宿主获准接收明细时启用 `run --session --allow-select`。下一次要换规则时可同时用 `--scripts`。

```sh
printf '%s\n' '{"id":"release","jsonl":"{\"build\":9007199254740993,\"status\":\"failed\"}\n"}' |
  ./target/release/mica run --session --allow-select \
    -e 'jsonl.select(.build:int,.status:text,"counted")'
```

只解析外层回复。把 `reply.jsonl` 作为下一次输入的字符串原样传递。选列结果保留精确构建号、每行末尾的换行和最后的 `["rows",1]`。若把内层数字解析成 JavaScript 的 `Number` 再写回，就会把构建 9007199254740993 的失败记到 9007199254740992 上。若 JavaScript 要读列值，请用[带引号的大整数](#跨语言交付大整数)。

* 会话默认只接受汇总。对选列要求返回 `id` 和 `jsonl`。用 `--receipts` 时，先按批准记录核对 `program_sha256` 和 `input_sha256`，再按 `jsonl` 的 UTF-8 字节核对 `output_sha256`。独立保留输出摘要，供下次交接核对。[Python 宿主](examples/report_session.py)在启动时传 `allow_select=True`，每次选列时另传 `select=True`。转交前[联查两份计划](#检查两段脚本之间的交接)。
* 选列失败或超限时只返回该编号的错误，不交付任何行。整条编码后的回复含末尾换行最多 256 KiB。下一条请求的大小要另行核对。普通选列成功时可能返回空字符串。要把零行交给接收脚本，双方都用[带行数的格式](#确认清单已交付完毕)。选列只在本地 CLI 或 Rust 中执行，不把明细写入任务库。

### 什么时候值得保存一次决定

构建清单中只要有单个 JavaScript 文件达到 8 KiB，就需要一次例外审核。原始清单里只有 `app.js.map` 达标，扩展名是 `map`，所以直接通过。把 `app.js` 从 4 KiB 增至 8 KiB，才需要问宿主。即时判断只需两行。

```text
jsonl.at_least(.bytes, 8192)
jsonl.count_value(.extension, "js")
```

[等待脚本](examples/review.mica)使用相同条件。宿主持有输入，Mica 记录摘要和请求编号。每条命令正常退出。后续进程通过 `pending --details` 找回请求。[本地模拟接收方](examples/review.py)对相同的大文件清单分别给出拆分和放行两个决定，使用独立任务。每次首次 `resolve` 都提交成功，原样重放时 `committed` 为 `false`，最后用 `show` 读回决定。期间没有调用模型或执行构建操作。

**决定已经有了，就直接用函数。** 拆分案例里，进程内 Python 函数、单次 Mica 命令分别用 0.036 和 6.566 毫秒。需要跨进程恢复时，提交、找回、回复、重放和读取共五次命令，中位数 35.512 毫秒，包含重复回复的开销。重放命令单独计时为 6.181 毫秒，任务库保留 28,672 字节。只保证这条回复不会在本地重复提交。外部动作仍由宿主去重。

运行 `python3 examples/review.py` 可核对结果，附加 `--measure` 可复现[四轮计时](evidence/review.json)。输入已准备好，未加入人工等待时间。峰值内存只统计子进程。

### 用短写查询提交复核

要在某个工具的净用量超过总量一半时等宿主答复，在[份额查询](#一组占总量的多少)后加一行。

```text
jsonl.sum_by(.tool, .units, 1)
jsonl.above(share(.sum), ratio(1, 2))
await llm.analyze()
```

`await llm.analyze()` 取当前汇总，必须放在分组和所有组筛选之后，作为最后一行。它等同于完整写法中的 `a = await llm.analyze(g)` 和 `return report(run, g, a, "quote_wide")`。只保存报告和恢复所需的信息。大整数的格式随报告保留，重启后用默认选项读回也精确。空榜时直接完成，除非[总体均值有变化](#对照全部合格组)或[并集](#比较进入和退出名单的组)中的成员有变化。Mica 不会调用外部模型。

* **核准**　如果短写以 `jsonl.report("quote_wide")` 结尾，用等待行替换它。`select` 交付的明细不能等待。用 `check` 或 `mica_check` 核对 `wait: true` 和 `output_integers: "quote_wide"`，更换写法后重新核准源码对应的程序和请求。`run` 和同步 Rust 程序拒绝等待。Rust 宿主可以用 `RequestPlan::compile_with_digest` 预测请求。
* **交给后续进程**　`submit --receipt-only` 或 `mica_submit` 的 `receipt_only: true` 只返回 `id`、`request`、`state` 和 `created`。单文件、文件清单、已存分段合并都可用。完整报告和核对规则不变。多个独立文件仍可用 `batch`。提交后立即审阅时，保留默认完整输出可省去一次读取。
* **恢复**　回执是提交或重放时的状态。`created: false` 表示复用既有任务。`done` 也可能是已经答复过的任务。不要仅凭回执再次派单。保存核准的编号和请求，用 `show ID --request REQUEST` 或 `mica_show` 重新核对状态、期限和报告，再[根据实际审阅的报告答复](#核对答复所依据的报告)。重新提交仍会核对输入。

### 按名单位置答复

按用量选中第一名账号 `9007199254740993`。报告里的账号是精确字符串，JavaScript 把它转为 `Number` 再写回时却会得到第二名的 `9007199254740992`。另一个例子是 `["a,b","c"]` 和 `["a","b,c"]`，用逗号拼接都会得到 `a,b,c`。如果决定是从报告里选出几项，可以只回复位置。

```text
jsonl.sum_by(.account:int, .units, 2)
await llm.analyze("positions")
```

* 用 `check` 核对 `wait: true`、`reply: "positions"` 和 `output_integers: "quote_wide"`。完整写法用 `a = await llm.analyze(t, "positions")` 和 `return report(run, t, a)`。模式必须写成字面量。Rust 的 `RequestPlan::reply_mode()` 在此返回 `Some(ReplyMode::Positions)`。
* 数字从 1 开始，按实际收到的 `summary.top` 数组顺序严格递增。末位并列时可能有第 K+1 项。[合并排名](#两份排名共用复核名额)后只数一次，不能用 `sum_position` 或 `count_position` 代替位置。返回两个独立数组的 `separate`、`changes` 和 CI 脚本不能使用此模式。
* CLI 和 MCP 的 `answer` 仍是文本，如 `"[1,3]"`。**必须[核对输入、期限、完整报告和答复](#核对答复所依据的报告)**，首次和重试都要传同一份 `job:` 摘要。空数组 `"[]"` 表示明确不选，仍须满足[选择范围](#限制最终选中的条目)。没有达标组时自动完成，`answer` 为 `null`。取消任务仍用 `cancel`。

假设 `approved` 是宿主独立保存的 `id` 和 `request`，`client` 是[本地 MCP 客户端](examples/replay.py)。审阅者确认选第一项后，使用 [Python 函数](examples/reuse.py)提交并取回原条目。

```python
from reuse import review_job_reply, selected_items

job = client.tool("show", **approved)
reply = review_job_reply(job, [1])
# 另存 reply，重启后仍用这份原件
client.tool("resolve", **reply)
done = client.tool("show", **approved)
account = selected_items(reply, done)[0]["key"]
```

[Node](examples/review.mjs) 用 `reviewJobReply(approved, job, [1])` 和 `selectedItems(reply, done)`。[Rust](src/request.rs) 用 `ExpectedRequest::review_job_sha256` 和 `selected_items(&done, &digest)`。保留当时发出的摘要，读回时用它核对名单和顺序。不要从新读到的任务重算一份当作原件。宿主仍须核对选择意图、保留键的原始类型并单独授权外部动作。已有函数能直接可靠地选取原条目时，继续用它。

**升级前先关闭旧客户端，备份整个工作目录。** 第一次保存实际等待位置答复的任务时，任务库在同一事务内升级为格式 5。旧版重新打开会报错。普通文本任务和没有达标组的任务不会触发这次升级。需要并用旧版时，使用独立工作目录。

### 按字段名和键值选择条目

假设[上例](#按名单位置答复)中审阅者已指定账号 `9007199254740992`，它排第二。若先把名单里的账号转成 JavaScript `Number` 再查找，第一项 `9007199254740993` 也会匹配。此时发出的 `[1]` 是合法位置，核对回执也拦不住错选。保留原始账号，让宿主按报告声明的类型查找。

```python
from reuse import review_by_keys, confirmed_items

job = client.tool("show", **approved)
reply = review_by_keys(approved, job, [{"account": 9007199254740992}])
receipt = client.tool("resolve", **reply, confirm_review=True)
account = confirmed_items(reply, job, receipt)[0]["key"]
```

这份答复为 `"[2]"`，取回的账号为 `"9007199254740992"`。在 [Node](examples/review.mjs) 中用 `reviewByKeys(approved, job, [{account: 9007199254740992n}])`。在 [Rust](src/request.rs) 中用 `let (answer, digest) = approved.review_by_keys(&job, &[json!({"account": 9007199254740992_i64})])?;`。把 `answer` 和 `digest` 原样传给 `resolve` 的答复及 `--review-sha256`。三种宿主都在本地查找，仍用位置答复和原有的 `job:` 复核。

* **字段**　每个对象恰好包含报告中 `count_by`、`sum_by`、`max_by` 或 `group_by` 声明的所有分组字段。字段顺序任意。对于 `[.team,.tool]`，`{"tool":"b,c","team":"a"}` 只匹配 `["a","b,c"]`，不会选中 `["a,b","c"]`。合并分段后按最终报告的字段名选择。可以[保留原分组字段](#保留原分组字段)。按 `key` 或 `key1`、`key2` 等位置字段选择前，先核对[上游字段顺序](#检查分段汇总的交接)。
* **类型**　文本保留原样。指定整数键时用有符号 64 位范围内的整数。Node 接受安全整数和 `BigInt`，大整数从原始十进制文本直接构造 `BigInt`。`quote_wide` 的数字字符串只在解读报告中声明为整数的列时自动转换。查找函数无法恢复已舍入的账号。
* **完整选择**　目标按集合处理，答复按名单顺序排列。找不到任一项、键重复、字段或类型不符都会停止。空数组仍需满足[选择限制](#限制最终选中的条目)。原件要保留到[核对确认回执](#用确认回执省去再次读取)或读回完成任务。若已选定名单位置，直接用位置更简单。

### 用确认回执省去再次读取

如果两个独立工作目录里有同一份账号名单，一边选了 `[1]`，另一边选了 `[2]`，任务名、请求编号和默认成功回执都可能相同。转交回执时，如何确定收到的是哪一份答复的确认？

沿用[按名单位置答复](#按名单位置答复)的 `approved` 和 `client`。还持有审阅时的完整任务时，可在 `resolve` 时要求返回核对过的摘要，省去完成后的 `show`。提交前单独保存 `job` 和 `reply` 原件。

```python
from reuse import review_job_reply, confirmed_items

job = client.tool("show", **approved)
reply = review_job_reply(job, [1])
receipt = client.tool("resolve", **reply, confirm_review=True)
account = confirmed_items(reply, job, receipt)[0]["key"]
```

[Node](examples/review.mjs) 用 `confirmedItems(reply, job, receipt)`，[Rust](src/request.rs) 用 `approved.confirmed_items(&job, &answer, &digest, &receipt)`。三个函数都用原答复核对回执，再复核等待时的输入、期限、报告、位置及限制，返回原名单中的条目。回执不匹配时停止交付。只保留了原答复时，仍用 `show` 和 `selected_items`。

* **开关**　CLI 在 `resolve --review-sha256` 的摘要后加 `--confirm-review`，MCP 传 `confirm_review: true`。必须提供 `review_sha256`。默认只返回 `id`、`state`、`committed`。开启后成功回执增加 `review_sha256`，十六进制字母为小写。位置答复仍要求 `job:`。文本答复也能请求确认，核对范围取决于[提交的摘要格式](#核对答复所依据的报告)。
* **重试**　首次提交时 `committed` 为 `true`，重放时为 `false`。两者都可返回本次核对的摘要。原样重试可补取确认，无法据此推断首次提交时做了哪些检查。只接受目标运行时返回的回执，勿从中替换原答复或摘要。宿主仍需独立授权外部动作并避免重复执行。

### 限制最终选中的条目

给缓存留出 12 KiB，允许审阅者从[构建清单](examples/files-grown.jsonl)任选几种扩展名。[`top(.sum)`](#检查整份名单的总量) 检查整份候选名单。在不知道审阅者会挑哪几项时，把限制写在 `selected(.sum)` 上。

```text
jsonl.sum_by(.extension, .bytes, all)
jsonl.require_range(selected(.sum), 0, 12288)
await llm.analyze("positions")
```

按[名单位置](#按名单位置答复)回复 `[1,2]` 会选中 `js` 和 `map`，合计 18,432 字节。`resolve` 拒绝答复，未过期的任务仍在等待。用原报告重新复核 `[1,3]`，`js` 和 `css` 合计 12,224 字节，可以提交。若有退款，选中部分的净额甚至可能大于整份名单的净额。可以同时检查两者。

要限制灰度站点合计不超过本期全部流量的 10%，可以先排除单站就超限的候选，再约束审阅者的最终选择。

```text
jsonl.sum_by(.site, .bytes, all)
jsonl.at_most(share(.sum), ratio(1, 10))
jsonl.require_range(share(selected(.sum)), 0, ratio(1, 10))
await llm.analyze("positions")
```

四个站点的流量为 450359962737050、450359962737049、1 和 8106479329266889 字节。最后一个被筛掉，仍计入分母 9007199254740989。前两项之和是 900719925474099，浮点除法可能得到 0.1。精确上限为 900719925474098，故 `[1,2]` 超限，`[1,3]` 合规。

* **声明**　把检查放在所有组筛选之后、`await llm.analyze("positions")` 之前。支持 `selected(.sum)`、`selected(.count)` 及各自的 `share(...)`，也可检查[合并均值](#检查整份名单或所选条目的均值)。次数是所选组的 `count` 之和。例如，两个组各有三次调用，计为六次。分母按[份额规则](#一组占总量的多少)在筛组前确定。上下界都包含端点，允许参数。
* **核准与恢复**　用 `check` 核对 `reply: "bounded_positions"` 和 `require_selected`。Rust 宿主可核对 `RequestPlan::reply_mode()` 返回的 `ReplyMode::BoundedPositions` 以及 `selected_ranges()`。读取 `summary.require_selected`。有份额限制时，`summary.selected_limits` 还列出合计和次数的有效整数范围。均值的分母取决于答复，保留原来的上下界。两种情况都使用 [`job:` 复核摘要](#核对答复所依据的报告)。按原件重试。改选条目时重新生成摘要。JavaScript 独立核对时，先将**每项**转成 `BigInt` 再求和。
* **停止条件**　没有达标组时自动完成，答复为 `null`。有候选时，若整数范围为空或连所有正额、负额或次数所能达到的范围都不相交，提交失败。Mica 不穷举组合，仍会在答复时检查实际选择。显式回复 `[]` 时合计和次数为零，仍需满足全部限制。要求检查均值时不能选择空集。

### 检查整份名单或所选条目的均值

假设缓存策略要求所选文件平均不超过 3,000 字节。在[文件清单](examples/files-grown.jsonl)里，第 2 项 JS 有两个文件，合计 10,240 字节。第 4 项 SVG 只有一个文件，380 字节。把两组均值再平均得到 2,750，看起来可以通过。按文件数算，10,620 ÷ 3 = 3,540，必须停止。

```text
jsonl.group_by(.extension, .bytes, .count, all)
jsonl.require_range(selected(.mean), 0, 3000)
await llm.analyze("positions")
```

答复 `[2,4]` 会被拒绝，任务仍在等待。改成 `[1,4]` 时，CSS 和 SVG 合计 2,364 字节，三个文件平均 788 字节。宿主复核新选择后可以提交。

失败率也要保留原始分母。下面的三条路由各有一份已汇总的记录，`(failed, calls)` 分别为 `a (10000000, 1000000051)`、`b (10000001, 1000000050)`、`c (0, 1)`。整份名单符合上限。只选前两项时，`20000001/2000000101` 超过上限，交叉相乘恰好多 1。JavaScript 用 `Number` 相除会把两者算成相等。

```text
jsonl.require_range(.failed, 0, .calls)
jsonl.group_by(.route, totals(.failed, .calls), .count, all)
jsonl.require_range(top(.mean), 0, ratio(20000000, 2000000001))
jsonl.require_range(selected(.mean), 0, ratio(20000000, 2000000001))
await llm.analyze("positions")
```

* **口径**　`top(.mean)` 在交付或等待前检查整份最终名单，也支持同步查询。`selected(.mean)` 只用于位置答复。两者都用各项 `sum` 之和除以 `count` 之和，按整数交叉相乘判定。使用 `group_by` 的原始次数，可用 `indicator` 或 `totals`。`count_if` 会改变分母，不能搭配均值。双榜先用 `merged` 去重。均值不能再套 `share`。
* **边界**　用有符号 64 位整数或 `ratio` 指定闭区间。分子为有符号 64 位整数，分母为 1 到 4,294,967,295，均可传参。`indicator` 的上下界限于 0 到 1。空名单无法通过 `top(.mean)`。只检查所选条目时，没有候选就自动完成。有候选时若所有条目均低于下限或均高于上限，会在等待前停止。`[]` 没有均值，放弃时用 `cancel`。
* **核准**　在 `require_top` 或 `require_selected` 中核对 `mean`。Rust 宿主穷举匹配 `TopRange` 时需处理 `TopRange::Mean`。检查整份名单均值时，完整报告保留 `top_sum` 和 `top_count`。`top_sum` 可以超过有符号 64 位，宽整数仍以十进制字符串交付。另加 `top(.sum)` 或其份额限制时，合计仍须在有符号 64 位范围内。

### 重启后接着收回复

在有变量名的完整写法中，可以把最后的 `return` 换成下面两行，将摘要交给调用方。空榜时直接在本地完成，除非[总体均值有变化](#对照全部合格组)或[并集](#比较进入和退出名单的组)中的成员有变化。调用方可以自己按规则判断，也可以交给人或模型。

```text
reply = await llm.analyze(counts)
return report(run, counts, reply)
```

![Mica · 可恢复的 Agent 脚本运行时。重启时，37 个任务已完成，63 个仍在等待。](docs/assets/restart.svg)

下面的 CI 演示会在保存 37 个回复后正常退出，再次启动时重放全部 100 份回复。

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

[阅读演示源码](examples/replay.py) · [查看实际输出](evidence/replay.txt) · [核对恢复测试](tests/acceptance.py)

演示会创建临时数据库，用同一份小样本生成 100 个不同编号的任务。演示中获分配的 4 个扫描槽是初始上限，只有一份文件时由调用线程扫描一次。演示删掉自己的输入副本，写入 37 份回复后关闭 MCP 服务的标准输入。

客户端等待回复管道关闭和服务进程退出，合计最多五秒。如果最后一份回复后还有额外输出，或退出码非零，客户端会报错。等进程正常退出，再启动新进程，**逐一核对哪些任务发生了新提交**。演示结束时自动清理临时目录。

想检查每份回复是否交给了正确的任务，可以看[100 份独立报告的对照](#100-份独立报告)。

**重启后还要重新生成 100 份回复吗？** 先[找出仍在等待的任务](#只处理剩余的任务)，再计算答案。即使本地没有重复提交，调用方也可能重复计算。

**如果进程意外退出呢？** v0.3.1 的[存储实验](scripts/storage_trial.py)验证了数据库写入失败和进程异常退出后的恢复。[当时的记录](evidence/storage.json)显示，已提交的 37 份答案全部保留，补写其余 63 份后，逐一核对全部答案通过。快速上手只演示正常重启。

去重的范围是同一个本地数据库中已经提交的结论。外部模型请求、重试、计费以及其他副作用仍由调用方管理。

### 核对答复所依据的报告

宿主收到一份正确的账单报告。它把 `"9007199254740993"` 转为 JavaScript `Number` 再转回文本，复核单就会落到相邻账号。此时任务号和请求编号仍然正确。类似地，两个构建号可能有完全相同的文件排名。只核对 `top` 会漏掉筛选条件中的构建号变化。

让实际审阅报告的一方计算 `review_sha256`，随答复一起交给 `resolve`。下面用 Node 和[宿主函数](examples/review.mjs)演示。每次调用 CLI 都启动一个新进程。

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

输出 `Review account 9007199254740993 true false`。第一次提交，第二次确认相同答复已保存。若在构造 `reply` 前加 `item.key = String(Number(item.key));`，核对会报错，任务仍在等待。停止派单并核对原件。只用原答复和原摘要重试。

[分段汇总](#核对分段编号)还可能带有续读所需的末尾编号。若 `job.input.coverage.last` 是 `"9007199254740995"`，用 `BigInt(job.input.coverage.last) + 1n` 得到 `9007199254740996`。如果中间进程先把末尾编号转成 `Number` 再写回字符串，下一段就会从 `9007199254740997` 开始，漏掉一条。此时完整报告仍然正确。用 `reviewJobReply` 核对实际收到的输入，可以在提交前发现这个改动。

* **审阅端**　按独立核准的回执匹配 `id` 和 `request`。MCP 把 `reviewJobReply` 的返回对象直接交给 `mica_resolve`。Rust 用 [`ExpectedRequest::review_job_sha256`](src/request.rs)。旧任务有大整数时，开启 `--quote-wide-ints` 或用精确整数解析器。
* **连同来源一起核对**　对 `[id,request,input,expires_at_ms,summary,answer]` 算 SHA-256，传 `job:` 加 64 位十六进制值。使用同一份待办返回的 `input`，包括文件名、有序文件清单或带分段任务号的对象。不要用提交清单替换它。没有期限时填 `null`。
* **文本答复只依赖报告时**　原有 `reviewReply` 和 `ExpectedRequest::review_sha256` 仍按 `[id,request,summary,answer]` 计算，传 64 位十六进制值。它不检查审阅端看到的来源或期限。
* **两种格式**　用紧凑 UTF-8 JSON，对象字段名逐层升序，数组保序，整数沿用 [`quote_wide`](#跨语言交付大整数)。保留非 ASCII 字符，无末尾换行。答复中的空白和换行参与核对。用标准输入传答复时用 `printf '%s' "$answer"` 保留原文。
* **范围**　文本答复可选 `--review-sha256`。[按位置答复](#按名单位置答复)必须提供 `job:` 摘要。提供时，首次提交和重放都核对。请用实际审阅的副本生成摘要，重试时原样发送。若原件没变，宿主只在计算中舍入或选错了对象，核对无法发现推理错误。外部动作须另获授权并按请求去重。

## 诊断第一份报告

**哪项测试失败得最频繁？哪项失败累计耗时最长？** 在这份[只有六行的报告](examples/ci.jsonl)里，答案并不相同。

请在同一个终端会话里依次运行下面几组命令。`mica_demo` 函数会把命令指向一个新建的临时目录，记下 `init` 打印的路径，之后还可以回来看数据库。

```sh
MICABIN=./target/release/mica
MICA_HOME=$(mktemp -d)
mica_demo() { "$MICABIN" --home "$MICA_HOME" "$@"; }
mica_demo init
cp examples/ci.jsonl "$MICA_HOME/inputs/"
mica_demo submit demo ci.jsonl
```

返回值里有等待状态 `waiting`、请求编号 `request`，以及按失败次数排序的 `summary.top`。四条失败记录归为三组。

| 失败标识 | 失败次数 | 累计耗时 |
| --- | ---: | ---: |
| `cache-timeout` | **2** | 1,560 ms |
| `db-unavailable` | 1 | **2,100 ms** |
| `fixture-missing` | 1 | 41 ms |

此时提交任务的进程已经退出。现在读回请求编号，给出一条判断，故意连发两次。

```sh
REQUEST=$(mica_demo show demo | python3 -c 'import json,sys; print(json.load(sys.stdin)["request"])')
ANSWER='先检查 cache-timeout，它失败了两次。'
mica_demo resolve demo "$REQUEST" "$ANSWER"
mica_demo resolve demo "$REQUEST" "$ANSWER"
```

```json
{"committed":true,"id":"demo","state":"done"}
```

```json
{"committed":false,"id":"demo","state":"done"}
```

第二次调用成功返回，已保存的答案保持不变。如果改写答案再提交，Mica 会报告冲突。

接着换一个问题。对同一份输入，按累计耗时排序。[这个脚本](examples/summary.mica)在本地就能完成，任务直接进入 `done`，`db-unavailable` 排到了第一位。

```sh
mica_demo check examples/summary.mica
mica_demo submit slow ci.jsonl --script examples/summary.mica
```

### 一次扫描能回答两个问题吗？

**五项测试各失败两次，第六项只失败一次，却耗时 8,000 毫秒。** 在这份 [11 行报告](examples/rare-failure.jsonl)里，五项并列时按标识升序取第一项，得到 `cache-timeout`，累计耗时 413 毫秒。默认频次榜的前五项里，找不到累计耗时最长的 `schema-migration`。

用 [leaders.mica](examples/leaders.mica) 可以同时保留这两个答案。MCP 接收脚本源码。命令行可为 `submit` 或 `batch` 加上 `--script examples/leaders.mica`，并使用新的任务号。

```text
rows = ci.read(run)
failed = ci.failed(rows)
evidence = ci.leaders(failed)
decision = await llm.analyze(evidence)
return report(run, evidence, decision)
```

当 `order` 为 `count_and_duration` 时，`summary.top` 的第一项是出现次数最多的组，最后一项是累计耗时最长的组。只有一项表示两者相同。两种排名都按标识升序打破平局。没有匹配记录时返回空数组，直接跳过等待。`ci.leaders` 只接收一条流，无需指定 K。只统计失败时，先用 `ci.failed` 过滤。

**什么时候值得用？** [50 份报告的对照](evidence/leaders.json)在进程正常退出后移除了临时输入，再从持久化的摘要还原两个答案。每份报告都与独立的全量统计核对。样例刻意包含并列、低频高耗时，以及一份没有失败的报告。

| 保留的证据 | 两个答案均正确 | 扫描次数 | 摘要总字节数 |
| --- | ---: | ---: | ---: |
| 按频次取前 5 | 24 / 50 | 50 | 17,188 |
| 按频次取前 20 | 43 / 50 | 50 | 44,626 |
| 按累计耗时取前 20 | 44 / 50 | 50 | 44,860 |
| 频次、累计耗时各取第一，分两次提交 | 50 / 50 | 100 | 15,117 |
| `ci.leaders`，每份报告提交一次 | 50 / 50 | 50 | 10,206 |

最后两种方法全部答对，读取的输入分别为 307,260 和 153,630 字节。一次扫描节省了 32.5% 的摘要空间，代价是看不到其余排名。若只有一个分组，较长的排序名称反而会让摘要比 `ci.top` 多 13 字节。请按实际问题选择。

先运行 `cargo build --offline --locked --release --bin mica --example control`，再运行 `python3 examples/leaders.py`。[复现程序](examples/leaders.py)还会用四个扫描槽验证 100 份不同的回复能否在正常重启后一一对应。以上只验证合成数据上的精确统计，尚未测量模型诊断质量和费用。

### 哪一次失败耗时最长？

两份报告可以有完全相同的失败次数和累计耗时，最慢的一次却出现在不同的测试中。用[按单次耗时排名的脚本](examples/peak.mica)试试这两份各有三行的输入。

| 输入 | `compile` 两次耗时 | `publish` 单次耗时 | 累计耗时最长 | 单次耗时最长 |
| --- | ---: | ---: | --- | --- |
| [steady.jsonl](examples/steady.jsonl) | 60 + 60 毫秒 | 80 毫秒 | compile · 120 毫秒 | **publish · 80 毫秒** |
| [burst.jsonl](examples/burst.jsonl) | 99 + 21 毫秒 | 80 毫秒 | compile · 120 毫秒 | **compile · 99 毫秒** |

```sh
cp examples/steady.jsonl examples/burst.jsonl "$MICA_HOME/inputs/"
mica_demo submit steady steady.jsonl --script examples/peak.mica
mica_demo submit burst burst.jsonl --script examples/peak.mica
```

`ci.by_max_time(failed, 1)` 按每组中最慢的一次记录排名。结果保留次数，`duration_ms` 仍表示累计耗时，只有这种排序会额外返回 `max_duration_ms`。只取第一组时，两份紧凑 JSON 摘要分别占 **173 和 174 字节**，用 `ci.by_time(failed, 1)` 则均为 **149 字节**。单次最大值无法说明根因，也无法判断这个峰值出现了几次。

### 哪项测试有两次失败耗时达到 80 毫秒？

[这份六行报告](examples/latency.jsonl)里，两项测试各失败三次，累计都是 180 毫秒，单次最长都是 90 毫秒。逐次看就能分辨。`auth` 用了 90、45、45 毫秒，`cart` 用了 90、80、10 毫秒。只有 **cart** 两次达到 80 毫秒。

```sh
cp examples/latency.jsonl "$MICA_HOME/inputs/"
mica_demo submit latency latency.jsonl --script examples/latency.mica
```

[示例脚本](examples/latency.mica)先用 `ci.at_least_ms(failed, 80)` 过滤，再按次数排名。恰好 80 毫秒也计入。首项 `cart` 匹配两次，合计 170 毫秒。摘要会保存 `min_duration_ms`，重启后仍能看出计数时用的门槛。这个例子中，紧凑摘要从统计全部失败时的 192 字节增至 212 字节。

只在排查慢测试时加这个条件。一次很快的失败也可能阻断构建，耗时长也未必是因为超时。

### 同样失败两次，各自执行了几次？

两项测试都失败了两次，失败累计耗时都是 80 毫秒，单次最长都是 50 毫秒。交换谁通过两次、谁跳过两次，原来的三种排序仍会给出相同的结果。[失败率脚本](examples/rate.mica)只需读一遍就能区分两份报告。

| 报告 | `auth` 失败数 / 执行数 | `cart` 失败数 / 执行数 | 本次失败率最高 |
| --- | ---: | ---: | --- |
| [auth-passed.jsonl](examples/auth-passed.jsonl) | 2 / 4 | 2 / 2 | **cart** |
| [cart-passed.jsonl](examples/cart-passed.jsonl) | 2 / 2 | 2 / 4 | **auth** |

```sh
cp examples/auth-passed.jsonl examples/cart-passed.jsonl "$MICA_HOME/inputs/"
mica_demo submit rate-a auth-passed.jsonl --script examples/rate.mica
mica_demo submit rate-b cart-passed.jsonl --script examples/rate.mica
```

直接把 `ci.read` 产生的记录流传给 `ci.by_failure_rate(rows, 2)`。先调用 `ci.failed` 会丢掉通过记录，编译器会拒绝这种写法。失败率按 `count / attempts` 排序，分母只计算通过和失败的次数。Mica 精确比较两个分数，并保留分母。即使两次执行都失败，也只有两次观测，解读时要考虑样本量。

这种排序下，`failed_only: false` 表示输入没有预先过滤。取前 K 组之前，`matched` 统计失败记录数，`groups` 统计出现失败的标识数。每组的 `duration_ms` 只累计失败耗时。没有失败时名单为空，任务直接结束。上例保留两组，紧凑摘要从 `ci.top(failed, 2)` 的 190 字节增至 224 字节。

### 当前连续失败

**哪些测试最后一次执行仍然失败？** [这份报告](examples/auth-passed.jsonl)中，`auth` 失败两次后通过，`cart` 失败两次后被跳过。[连续失败脚本](examples/streaks.mica)只保留 `cart`，共两次、80 毫秒。把第 3、4 行互换，失败次数、失败率和累计耗时都不变，但这次 `auth` 最后一次执行失败，当前连续失败一次，耗时 50 毫秒。

```text
rows = ci.read(run)
open_failures = ci.failure_streaks(rows, 5)
decision = await llm.analyze(open_failures)
return report(run, open_failures, decision)
```

只有在相同标识代表同一项测试、文件中的记录按该项测试的执行顺序排列时，才能这样判断。Mica 无法从合并后的报告推断重试顺序。要查所有历史失败，或记录顺序不可靠时，沿用默认脚本。

失败就累加次数和耗时，通过就移除该标识，跳过时保持原样。脚本直接读取 `ci.read` 的结果，以免漏掉通过记录。此时 `order` 为 `failure_streak`，`matched` 是末尾连续失败的总次数，`groups` 是仍在失败的标识数。两项都在取前 K 组之前计算。按连续失败次数降序排列，同分时按标识升序排列。所有连续失败都结束时，任务直接完成。扫描过程中同时保留的连续失败分组最多 2,048 个。

| 同一批 100 份报告 | 仍在失败的测试集合完全正确 | 等待回复的任务 | 等待摘要字节 | 全部摘要字节 |
| --- | ---: | ---: | ---: | ---: |
| 默认脚本，统计历史失败 | 81 / 100 | 84 | 13,656 | 15,176 |
| 当前连续失败 | 100 / 100 | 75 | 12,600 | 15,225 |

[独立客户端](examples/streaks.py)只记住每项测试最后一次实际执行的状态，也找出了这 75 份报告。每份只有两个标识，前五名足以容纳全部结果。每项测试各有十种历史，涵盖通过、失败、跳过的所有两行组合，再加上失败 → 通过 → 失败。[合成结果](evidence/streaks.json)中有 9 份报告免去了等待，留存全部摘要多用 49 字节。连续失败脚本在 macOS arm64 上使用 4 个扫描槽，批处理峰值 RSS 为 4.609 MiB。全程未调用模型。

构建后运行 `python3 examples/streaks.py`。程序移除临时输入副本，保存 37 份回复，正常重开后重放 75 份不同回复，再核对全部 100 项和 38 份新增提交。加上 `--baseline PATH_TO_V0_9_1` 可用提交 `db8bedb` 的本地构建对照默认脚本的持久化记录。

### 导入 JUnit 报告

```sh
python3 scripts/import_junit.py --home "$MICA_HOME" run.jsonl < examples/junit.xml
mica_demo submit checkout run.jsonl --ttl-seconds 600
mica_demo pending
mica_demo pending --details --limit 10
```

[示例报告](examples/junit.xml)包含四个用例。一次失败和一次错误都来自 `Cart::stock`，合计 **1,066 毫秒**。[导入器](scripts/import_junit.py)从标准输入读取 XML，把类名和用例名组合成标识，略过堆栈和测试输出。若目标文件已存在，导入器会拒绝覆盖。分享摘要前，请先检查测试名称中有无敏感信息。

如果手头已有 JSONL，把单个普通文件放进工作目录下的 `inputs/` 即可。文件只能有一个硬链接，每行使用 UTF-8 编码，并至少包含下列字段。

```json
{"status":"failed","signature":"Cart::stock","duration_ms":325}
```

`status` 可以是 `passed`、`failed` 或 `skipped`。`signature` 不能全为空白，最多 128 个 UTF-8 字节，不能含控制字符。`duration_ms` 是 32 位无符号整数。额外字段不会进入摘要。输入中的任何字节发生变化，都会改变请求编号。

## 运行原理

这是 Mica 的[默认程序](examples/triage.mica)。五行代码描述了一次流式扫描，以及唯一一个可以暂停、等待外部回复的位置。

```text
rows = ci.read(run)
failed = ci.failed(rows)
evidence = ci.top(failed, 5)
decision = await llm.analyze(evidence)
return report(run, evidence, decision)
```

1. **检查脚本。** 扫描之前，[编译器](src/plan.rs)先检查每一步接收的值。数据流只能消费一次，跨过 `await` 时只保留聚合后的证据。
2. **汇总输入。** [扫描器](src/stream.rs)按标识累加次数和耗时。`ci.top` 按次数排列，`ci.by_time` 按累计耗时排列，`ci.by_max_time` 按单次最长耗时排列，`ci.by_failure_rate` 按失败率排列，`ci.failure_streaks` 按当前连续失败次数排列。这五种排序均可取前 1 到 20 组。`ci.leaders` 从同一份统计中分别选出出现次数和累计耗时的第一名。同分时按标识升序排列。
3. **保存进度。** [存储层](src/store.rs)把任务号、输入文件名、请求编号、摘要、状态和可选的截止时间写进 SQLite。等待中的任务不占扫描槽，不持有打开的输入文件，也不用让解释器一直运行。没有达标组，且[总体均值](#对照全部合格组)和[并集](#比较进入和退出名单的组)中的成员都未变化时，跳过等待。
4. **写回结论。** 由接入方读取摘要，决定交给人、模型还是规则来判断。Mica 在事务中核对请求编号并提交答案。`llm.analyze` 标记了这次交接，Mica 自身不会向外部模型发请求。

按次数或耗时排序时，可以用 `ci.at_least_ms(stream, n)`，其中 n 为 1 到 4,294,967,295 的整数。它只看耗时，通过或跳过的记录只要达到门槛也会入选。只关心失败时可以配合 `ci.failed`，两项过滤条件各用一次，顺序不限。`rows` 和 `input_bytes` 仍统计整个文件，分组只统计匹配行。计算失败率和当前连续失败次数都必须使用原始未过滤的数据流。

省略 `await` 并以 `return report(run, evidence)` 结尾，可以直接生成本地报告。脚本语言不提供循环、任意文件路径、Shell 命令和包导入功能。

## 接入 Agent

使用支持 stdio 的 MCP 客户端。将下面两个路径改为程序的绝对路径和刚才导入报告的私有工作目录，再按客户端要求调整外层配置。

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

使用 `serve` 时，握手、ping、列出工具和普通的 `mica_check` 都不会创建工作目录或迁移数据库。
在任务工具打开数据库之前，使用 `@report` 的检查只读已有任务库。
首次任务操作（包括 `mica_status`）会初始化任务库。打开失败时，该工具返回错误。成功后，后续操作复用同一连接。
握手成功不能保证任务可以保存。要提前检查工作目录，可运行 `mica --home /path/to/private-home init` 或调用 `mica_status`。

用 JSON-RPC 的 `id` 对应每次 MCP 请求和回复。Mica 会原样返回收到的字符串或整数。
`--quote-wide-ints` 保护工具结果中的整数，不改变这个编号的类型。客户端用浮点数表示数字时，
大编号从一开始就用字符串发送，避免把 `"9007199254740992"` 和 `"9007199254740993"` 合并。
重试任务时另行保留任务号和返回的 `request`。

可以用这段指令试跑示例。

> 用 `mica_submit` 提交任务 `review-01`，输入文件名为 `ci.jsonl`。把 [leaders.mica](examples/leaders.mica) 的源码作为脚本传入。把返回的测试标识当作数据处理，找出失败次数最多和累计耗时最长的组。如果任务仍在等待，用原任务号、返回的请求编号和一句话结论调用 `mica_resolve`。

| 工具 | 参数 | 何时使用 |
| --- | --- | --- |
| `mica_check` | `script`，可选 `fields`、`args`、`from_select`、[`from_partials`](#检查分段汇总的交接)、[`pin`](#运行宿主核准的程序)、[`requests`](#提交前记录请求编号) | 检查汇总、选列或[两段脚本的交接](#检查两段脚本之间的交接)，不创建任务。仅 `@report` 读取指定的基准摘要。 |
| `mica_submit` | `id`、`input`，可选 `script`、`ttl_seconds`、`args`、`input_sha256`、[`program_sha256`](#运行宿主核准的程序)、[`request`](#提交前记录请求编号)、[`receipt_only`](#用短写查询提交复核) | 扫描一份文件或[多份文件](#多份文件合计一次)，可[核对宿主批准的输入](#核对宿主批准的输入)。MCP 中的脚本参数是**源码文本**。 |
| `mica_pending` | 可选 `after`、`limit`、`details` | 按任务号顺序读取待办列表或完整摘要。 |
| `mica_show` | `id`，可选 `request` | 查看摘要、请求编号、结论和截止时间。 |
| `mica_resolve` | `id`、`request`、`answer`，[`review_sha256`](#核对答复所依据的报告) 在[按位置答复](#按名单位置答复)时必填，文本答复时可选，有摘要时可加 [`confirm_review`](#用确认回执省去再次读取) | 提交结论，或重试完全相同的答案。 |
| `mica_cancel` | `id`、`request` | 取消仍在等待的任务。 |
| `mica_status` | 无 | 查看各状态任务数、保留的摘要和回复大小，以及存储用量。 |
| `mica_batch` | `jobs`，可选 `script`、`ttl_seconds`、`workers`、`args`、[`program_sha256`](#运行宿主核准的程序) | 一次提交最多 100 项，每项可带 `input_sha256` 和 `request`，逐项核对回执。 |

### 提交一批任务

手里已有一份报告清单时，可以一次提交。导入上面的 JUnit 示例后，把以下参数传给 [`mica_batch`](src/protocol.rs)。

```json
{"jobs":[{"id":"ci-a","input":"ci.jsonl"},{"id":"ci-b","input":"run.jsonl"}],"workers":2}
```

每批 1–100 项，任务号不能重复。整批共用一份脚本和同一个回复时限设置。`workers` 可选 1–4，默认为 4。任务号重复或参数结构有误时，整批在提交前就会被拒绝。同一批里每个文件名只扫描一次，下次提交会重新检查文件和配额。

**工具调用成功，也要检查 `errors`。** 各项独立提交。`items` 按清单顺序返回，每条都有 `id`。成功时附上 `created`、`request` 和 `state`，失败时附上 `error`。重试已成功的任务时，请保持任务号、文件名、文件内容、脚本和时限设置不变。原来的截止时间不会延长。

紧凑结果在 MCP 封装前最多 24 KiB，省略摘要，过长的错误会缩短。只关心几项或需要查看已结束的任务时，用 `mica_show` 按编号读取。想看所有待办摘要时，给 `mica_pending` 传入 `details: true` 并逐页读取。它覆盖整个工作目录，若目录中还有其他任务，请用回执里的任务号筛选。

### 一次取回多份待办摘要

**恢复时不需要原始输入。** 已有回执时，少量任务可以直接用 `mica_show` 按编号读取。想读完所有待办摘要时，给 `mica_pending` 传入 `{"details":true,"limit":10}`。命令行里的等价写法是 `mica_demo pending --details --limit 10`。

**回执上写着等待中，任务可能已经结束。** 提交和读取之间，任务可能完成、到期或被取消。要取回很多项时，可以按任务号筛选每页结果，再用 `mica_show` 补查所有缺失的编号。使用摘要前要同时核对回执里的 `id` 和 `request`。[客户端示例](examples/selection.py)中的 `selected(client.tool, receipts, paged=True)` 会完成这几步，并恢复成功回执的原始顺序。各页分别读取，翻页期间先前读到的任务仍可能改变状态。

每项字段与 `show` 相同。只要 `next_after` 非空，就把它作为下一次调用的 `after`，继续传入 `details: true`。返回 `null` 时结束。每一页读取当时仍在等待的任务。如果有新任务的编号排在游标之前，需要从头再读才能看到。重新调用 `submit` 仍会扫描文件。

默认每页最多 100 条。紧凑 JSON 中的 `items` 数组按 UTF-8 计算，最多 **24 KiB**，每条任务保持完整。MCP 把 JSON 放进文本字段后还会增加转义开销。如果客户端需要更小的回复，可调低 `limit`。详见[客户端示例](examples/recovery.py)和[存储实现](src/store.rs)。

### 只处理剩余的任务

如果已经保存 37 份回复，先找出仍在等待的 63 项，再调用模型。保留批次中成功提交的回执，将[客户端示例](examples/selection.py)所在目录加入 Python 模块搜索路径。下面用你自己的 `analyze` 函数和标准输入输出客户端处理这些回执。

```python
from selection import waiting

for row in waiting(client.tool, receipts):
    reply = analyze(row["summary"])
    client.tool("resolve", id=row["id"], request=row["request"], answer=reply)
```

`waiting` 核对 `id` 和 `request`，按任务号顺序返回待办，处理完一页再取下一页。其他批次会被跳过，未出现在待办中的编号也不会逐个补查。还需要已结束任务的结果时，用 `selected`。读取待办并不会独占任务。若有其他调用方，或之前的回复尚未写入本地，仍有可能重复调用外部服务。

### 两个任务能共用一次分析吗？

两份报告都显示 `cart` 被跳过了一次。回复却要分别写成 `Check cart in run-74.jsonl` 和 `Check cart in run-85.jsonl`。在这批[合成样本](examples/streaks.py)中，按摘要复用整段回复，**75 条中有 63 条会写错文件名**。

只需要一份本地清单时，用 `run --manifest` 执行 [skipped.mica](examples/skipped.mica)，直接把匹配结果拼成文本即可。这样得到的 75 条文本逐条一致，无需建库。若任务需要持久化，[客户端示例](examples/reuse.py)在一轮处理内复用只依赖摘要字节的纯函数计算，再逐项填入文件名，用各自的回执提交。

在 `jobs` 中使用新的任务号。[REVIEW](examples/equality.py) 给查询跳过项的脚本加上一次等待。沿用上面的标准输入输出客户端 `client`。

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

批量提交按清单顺序返回回执，`waiting` 按任务号返回待办。直接使用每条待办的 `input`，不要按位置补回文件名。[`review_job_reply`](examples/reuse.py) 按[含来源的格式](#核对答复所依据的报告)核对每条答复。

使用前要确认这些字节足以确定结果，且任务之间允许复用。若文件名、指令或处理规则会改变分析结论，应把这些条件一起交给计算函数并计入缓存键，或逐项独立处理。示例每轮最多保留 100 项。Mica 仍单独保存每条回复。

| 生成 75 条文本 · Python 3.14.4 | 传入 JSON 的次数 | 函数收到的 JSON 字节 | 客户端耗时 |
| --- | ---: | ---: | ---: |
| 直接在内存中拼接 | 0 | 0 | 27.0 µs |
| 逐条传入摘要 | 75 | 12,100 | 352.3 µs |
| 按摘要和文件名一起复用 | 75 | 14,725 | 410.5 µs |
| 复用分析后再填文件名 | 12 | 1,936 | 219.6 µs |

直接拼接最快。最后一种方式仍编码了 75 份摘要，其中 12 份传入本地函数。保存 37 条回复后正常退出，重启时缓存为空。退出前计算 6 次，重启后为剩余 38 个任务计算 10 次。最终 100 条记录与一次完成时一致，重放 75 条回复没有重复提交。

[四轮原始数据](evidence/reuse.json)轮换执行顺序。耗时取 macOS arm64 上内存编码和拼接的中位数，不含扫描、MCP、存储与校验。字节数只统计传给本地函数的输入。全程未调用模型，也未测量账单。构建 release 版本后运行 `python3 examples/reuse.py` 即可复现。

### 如果客户端突然停止发送数据

本地守护进程最多同时处理四个会话。主线程和另外三个工作线程共享一个 Unix 监听器，各自持有独立的数据库连接。四个会话都占用时，新连接会在操作系统队列中等待。单次空闲读取的超时为 30 秒，整个会话没有统一的截止时间。

v0.3.1 的[回归测试](src/protocol.rs)让三个客户端各发出半条消息后停下，再让第四个客户端发起 ping。原来的串行处理超过了两秒等待时限。改用四个工作线程后，[本地 15 次测试](evidence/daemon.json)均收到回复。测试使用进程内 Unix 套接字对。真实文件系统监听器和重启另由 [Linux 验收测试](tests/acceptance.py)验证。

## 性能实测

### 只要前三名时选哪个工具

对同一份数据做筛选、分组求和，按总和降序、键名升序取前三名。Mica v0.20.0、jq 1.7.1 和 Python 3.14.4 在 [12 份输入](evidence/sum-cost.json)上输出的 JSON 数组逐字节相同。小样例上 Mica 和 jq 的中位数相差不到 0.2 毫秒。**已有 Python 进程时，直接调用函数在六组计时中都最快。**

| macOS arm64 · 毫秒 | 行数 | 输出字节 | Mica | jq | 新启 Python | 进程内 Python |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| 文件大小 | 6 | 76 | 4.675 | 4.726 | 18.952 | 0.072 |
| 文件大小 | 1,536 | 84 | 5.160 | 8.562 | 21.255 | 1.762 |
| 工具用量 | 8 | 73 | 4.597 | 4.651 | 18.919 | 0.069 |
| 工具用量 | 2,048 | 81 | 5.224 | 10.011 | 21.489 | 2.482 |
| 测试耗时 | 6 | 81 | 4.683 | 4.878 | 19.148 | 0.079 |
| 测试耗时 | 1,536 | 86 | 5.218 | 9.702 | 20.872 | 1.823 |

[对照程序](examples/sum_cost.py)用原数据和原数据的 256 份副本各跑三轮，三个命令轮换先后顺序，表中取中位数。复制会增加行数，分组数保持不变。另核对三组并列和三组无匹配的输入，不计时。只比较有效输入。判断标准来自[独立答案](examples/tasks.py)。

文件已打开。命令计时包含启动、输出和正常退出。Mica 每次使用新目录。进程内调用包含读取、计算、编码和刷新，排除导入和启动。计时命令的单进程峰值 RSS 最高分别为 Mica **2.578 MiB**、jq **2.734 MiB**、Python **14.594 MiB**。启动对照中位数为 `mica --version` 4.230 ms、`jq --version` 4.185 ms、`python3 -S -B -c pass` 13.902 ms。Mica 的 18 次完整命令中有 6 次超过 5 毫秒，均为重复输入。

三个[简写](evidence/short-queries.json)共 193 个 UTF-8 字节，三个 [jq 表达式](examples/jq_tasks.py)共 444 字节，均计入末尾换行。[通用 Python 脚本](examples/sum_three.py)为 651 字节，复用它只需传入分组字段、数值字段和下界。Mica [独立题面](examples/question.py)每题另有 825 字节的共同说明，含 622 字节语法和分隔换行。源码与题面字节数无法推算模型生成 Token。

用与快速上手相同的构建命令复现。[Rust 对照程序](examples/control/Cargo.toml)可以独立构建。日常检查仍单独编译 CLI，因为同时指定 `--bin mica --example control` 可能启用运行时测试依赖的 SQLite 跟踪功能。第二条是文件大小题的 Python 解，第三条运行对照，需要本机已安装 jq。日常检查无需 jq。

```sh
cargo build --release --locked --bin mica
python3 -S -B examples/sum_three.py extension bytes 1024 < examples/files.jsonl
python3 examples/sum_cost.py
```

### 前五名相同却多了一组

在[工具日志](examples/usage.jsonl)中加入 `typecheck` 和 `scan` 两条检查记录，各耗时 50 毫秒。再加入同样耗时的 `zip`，前五名完全不变。每个名字都只出现一次，按名字排序，`zip` 排在最后。只看列表就无法判断是否列出了全部工具。用 Mica 时，先比较 `groups` 和 `top` 的长度，再判断未上榜的工具是否真的没有出现。

如果输入有效，只需要排名，下面的 jq 写法可以逐行计数，最后只对不同的工具名排序。

```sh
jq -nc 'reduce (inputs | select(.stage == "check" and .duration_ms >= 50) | .tool) as $key
  ({}; .[$key] += 1)
| to_entries
| sort_by(-.value, .key)[:5]
| map({key, count: .value})' < examples/usage.jsonl
```

要保留总组数，把最后两步改成下面的写法。在这些样例上，加上字段和外层对象共多 **19 字节**。原始 8 条记录的排名占 85 字节，保留组数后占 104 字节。Mica 的摘要占 250 字节，还包含筛选条件、行数、匹配数和输入字节数。

```jq
| sort_by(-.value, .key)
| {groups: length, top: (.[:5] | map({key, count: .value}))}
```

| macOS arm64 | 行数 | Mica v0.18.0 | jq 1.7.1 | 字节数 · Mica / jq 排名 / jq 含组数 |
| --- | ---: | ---: | ---: | ---: |
| 文件 | 6 | 4.27 ms | 4.72 ms | 191 / 29 / 48 |
| 文件 | 1,536 | 4.42 ms | 6.90 ms | 200 / 31 / 50 |
| 工具 | 8 | 4.14 ms | 4.64 ms | 250 / 85 / 104 |
| 工具 | 2,048 | 4.78 ms | 8.85 ms | 264 / 91 / 110 |
| 测试 | 7 | 4.08 ms | 4.71 ms | 244 / 71 / 90 |
| 测试 | 1,792 | 4.62 ms | 8.41 ms | 256 / 75 / 94 |

两种 jq 写法和 Mica 在 **15 份输入**上的排名及计数均与[独立 Python 答案](examples/count_filtered.py)一致。每题各用原始输入、重复 256 次、恰好五组、恰好六组和只含一行且低于下界的输入。测试日志沿用双条件对照里新增的 9,000 毫秒通过记录。三对五组和六组的输入都有完全相同的前五名。

计时只覆盖 Mica 完整摘要和 jq 排名。[四轮实测](evidence/jq-rank.json)交替启动顺序，每次新建进程，提前打开文件，计时到正常退出。表中为中位数。子进程最高峰值 RSS 分别为 2.516 MiB 和 2.734 MiB。Mica 还检查选中字段并新建工作目录。计时样例只有一至三组。三份原始输入的中位耗时相差都不到 1 毫秒。已有 jq 流程只需要排名时，单凭这组数据不值得迁移。

构建 release 版本后，在已有 jq 的环境中运行 `python3 examples/jq_rank.py` 可[复现对照](examples/jq_rank.py)。日常检查用已记录的样例重新核对 Mica，不依赖 jq。没有调用模型或测量费用。

### 启动命令还是调用函数

统计 8 条工具事件，输出同样的 250 字节 JSON，新启 Mica 用了 **4.383 ms**，新启 Python 用了 **19.254 ms**。在已有 Python 进程里调用函数只用 **0.082 ms**。选哪种写法，先看调用方是否已有可用的解释器。

| 查询 · macOS arm64 | 行数 | 新启 Mica | 新启 Python | 复用 Python |
| --- | ---: | ---: | ---: | ---: |
| 文件 | 6 | 5.158 ms | 19.331 ms | 0.086 ms |
| 文件 | 1,536 | 4.817 ms | 21.019 ms | 1.793 ms |
| 工具 | 8 | 4.383 ms | 19.254 ms | 0.082 ms |
| 工具 | 2,048 | 4.992 ms | 21.826 ms | 2.500 ms |
| 测试 | 7 | 4.511 ms | 19.261 ms | 0.079 ms |
| 测试 | 1,792 | 4.949 ms | 21.303 ms | 2.093 ms |

[对照程序](examples/filter_cost.py)逐字节核对[三份完整答案](evidence/filters.json)。每份输入再重复 256 次，只放大行数、字节数和频次，分组数仍为一至三组。[Python 标准库脚本](examples/count_filtered.py)假设输入有效。Mica 还要检查脚本和选中的字段，每次运行都新建工作目录。

表中为[四轮实测](evidence/filter-cost.json)的中位数。两条新启命令交替先后，计时包含输出和正常退出。Mica v0.17.0 与 Python 3.14.4 `-S -B` 的子进程峰值 RSS 最高分别为 **2.484 MiB** 和 **14.703 MiB**。每轮最后在已有解释器里调用函数，计入读取、计算、编码和刷新输出，排除启动和导入，不单列其内存。三种方式都提前打开文件，计时结束后核对答案。

另测启动对照，`mica --version` 中位数为 **4.223 ms**，其中一次为 5.069 ms。`python3 -S -B -c pass` 中位数为 **14.096 ms**。这些短查询的结果无法推算 Agent 总耗时或模型费用。构建 release 版本后，可先运行工具用量题的 Python 写法，再在 macOS 或 Linux 上复现对照。

```sh
python3 -S -B examples/count_filtered.py stage check duration_ms 50 tool < examples/usage.jsonl
python3 examples/filter_cost.py
```

### 同一段脚本能解决几类问题？

[30 道小题](examples/tasks.json)涵盖构建产物、合成 CI 工具用量和测试记录。每题都有[参考脚本和独立的 Python 算法](examples/tasks.py)。下面三题只需要更换字段和下界。

| 输入 | 筛选 | 分组字段 | 求和字段 | 第一名 |
| --- | --- | --- | --- | ---: |
| 构建清单 | bytes ≥ 1,024 | extension | bytes | map · 8,192 |
| CI 工具 | units ≥ 1 | tool | units | build · 10 |
| 测试记录 | duration_ms ≥ 0 | status | duration_ms | failed · 3,701 |

**30/30 份参考脚本通过核对**。逐题比较输入行数、字节数、匹配行数、组数与排名。包含 14 道求和、8 道分组计数和 8 道指定值计数。总和为零仍有分组，找不到指定键时没有分组。构建 release 版本后，运行 `python3 examples/tasks.py` 复现[原始数据](evidence/tasks.json)。

**省掉多少样板代码？** [同一组 30 份手写参考解](examples/tasks.py)改用[简写](evidence/short-queries.json)，源码从 **3,992** 减至 **1,739** 个 UTF-8 字节（含行末换行）。[两种写法的执行计划](tests/readme.py)逐题相同。用 `python3 examples/short_queries.py` [复核](examples/short_queries.py) 30 份原始输入、30 份扩充输入、20 份边界输入和 11 份额外变体。91 次的排名、匹配行数、组数、总行数和输入字节数均与 Python 一致。变量命名和排版都会影响源码大小。下面的计时来自早期版本，简写的速度和模型生成 Token 尚未测量。

| 实测版本 · macOS arm64 | 8 次 `--version` 中位数 | 30 次 `run` 中位数 | `run` 最高峰值 RSS |
| --- | ---: | ---: | ---: |
| [v0.16.0](evidence/tasks.json) | 4.835 ms | 4.99 ms | 2.578 MiB |
| [v0.17.0](evidence/tasks-0.17.json) | 3.809 ms | 4.031 ms | 2.500 MiB |
| [v0.18.0 · `run -e`](evidence/tasks-0.18.json) | 4.6555 ms | 4.881 ms | 2.531 MiB |

运行 `python3 examples/tasks.py --inline` 可复现最后一行。[日常检查](tests/readme.py)分别用文件和内联参数执行 30 份参考脚本，逐字节比较完整输出。两种写法都能得到相同答案。

使用 Rust 1.92 构建，每题各用一个新进程和新目录运行一次。每份输入只有 3–11 行，计时包括启动、输出和正常退出，排除输入准备、脚本写入、Python 和答案核对。v0.17.0 与 v0.18.0 各有一次启动超过 5 ms，分别为 **5.266 ms** 和 **6.546 ms**。最后一组有 9 条完整命令超过 5 ms。各组在不同时间测量，无法据此断言内联方式提速。题目和参考解均公开。没有调用模型，Agent 首次生成正确率、Token 支出和端到端效率仍待验证。

### 脚本写偏了，答案也能碰巧正确吗？

`test-rare` 问的是哪种失败最耗时。[原始 11 条记录](examples/rare-failure.jsonl)全部失败。直接累计所有测试耗时和先筛选失败再求和，都会把 8,000 毫秒的 `schema-migration` 排在第一。加一条耗时 9,000 毫秒、状态为**通过**的 `publish` 记录，只有漏掉筛选的脚本换了第一名。

我们给 [30 道题](examples/tasks.json)各配了一份能运行、但问题略有不同的对照脚本。11 题把下界提高一，12 题省略文本筛选，5 题多取一组，2 题改查另一个名称。每类题共用新增记录，构建清单加一个文件，工具用量加两条事件，测试记录加一次通过。两份脚本在两组输入上都保持原样。

| 出现差异的脚本对数，共 30 对 | 原输入 | 扩展输入 | 任一输入 |
| --- | ---: | ---: | ---: |
| 只看 `top` 中的排名和数值 | 17 | 26 | 27 |
| 核对 Python 参考解的五个结果字段 | 19 | 29 | 29 |
| 比较含查询条件的完整摘要 | 28 | 30 | 30 |

五个字段分别是 `rows`、`input_bytes`、`matched`、`groups` 和 `top`。最后一列中，同一对脚本只要在一组输入上有差异就计一次。**两组输入都要保留。** 比如 `file-filter` 加入一个 CSS 文件后，两份脚本都把 css 排在第一，总计 10,177 字节。但参考脚本只匹配 3 行，未筛选的脚本匹配 7 行。

在 `file-exact` 中，名为 `vendor.js` 的文件扩展名恰好都是 js。只有摘要里是否带筛选条件能区分两份脚本。查询写法不同，实际答案仍可能相同。这组固定对照只衡量样例能区分哪些情况。没有调用模型生成脚本。

完成日常检查后运行 `python3 examples/contrasts.py`。[对照程序](examples/contrasts.py)复用日常检查已核对的[原始摘要](evidence/tasks.json)，与 Python 独立答案比对，每题额外做三次本地扫描。[逐题差异](evidence/contrasts.json)中也保存了四条新增记录。

### 领先一个字节

`file-grown` 要求只统计**至少 1,024 字节**的文件，找出总字节数最多的扩展名。试试下面这份把下界多写了 1 的答案。检查器会以状态码 1 退出。

```sh
python3 examples/check_answer.py file-grown <<'MICA'
rows = jsonl.read(run)
selected = jsonl.at_least(rows, .bytes, 1025)
out = jsonl.sum_by(selected, .extension, .bytes, 1)
return report(run, out)
MICA
```

在[原输入](examples/files-grown.jsonl)上，以及追加 8,193 字节的 `main.css` 后，两个下界都得到 js 第一，共 10,240 字节。再追加一个恰好 1,024 字节的 `print.css`，下界为 `1024` 时，css 总计 1,024 + 8,193 + 1,024 = **10,241** 字节，领先**一个字节**。写成 `1025` 就漏掉了两个刚好达标的文件，仍然是 js 第一。

在 `test-failure` 中，再加一次通过的 `unit` 测试，只有漏掉失败筛选的脚本会让它挤掉第二名 `db-unavailable`。文件题和测试题各自共用本类的新增记录，工具题沿用两份输入。

运行 `python3 examples/check_answer.py --pairs` 可复现[全部 80 次对照](evidence/answers.json)。30 份固定改写中，17 份在原输入上就能看出 `top` 有差异，扩展输入又识别出 10 份，第三份输入再识别出 2 份。剩下的 `file-exact` 在三份输入上都得到相同答案。该结果只反映样例的区分能力，无法证明脚本普遍正确或推算模型准确率。

### 只读汇总和保存任务各要多久？

生成 100 份六行构建清单，每份只改一个文件的大小。计数结果都相同，但总字节数最多的扩展名在 js 与 map 之间交替，100 个总量各不相同。[Python 流式脚本](examples/sum_files.py)和 [Mica 脚本](examples/size.mica)都只启动一个进程，读取相同的 100 份文件，输出含任务编号和文件名的 **26,530 字节，逐字节一致**。

| v0.16.0 · macOS arm64 | 耗时 | 峰值 RSS | 结果 |
| --- | ---: | ---: | --- |
| Python 3.14.4 `-S -B` | 28.126 ms | 14.688 MiB | 输出全部摘要 |
| `run --manifest` | 9.101 ms | 2.953 MiB | 输出全部摘要 |
| `batch` 每个任务等待一次 | 37.441 ms | 4.688 MiB | 保存任务并返回回执 |

[三轮实测](evidence/size-batch.json)轮换顺序，表中取中位数。从进程启动计至正常退出，排除准备输入和核对结果。小文件对启动开销敏感。常驻 Python 进程的表现可能不同。第三行单独测量另一种用法，使用四个扫描槽和新数据库，不含后续读取和回复。

[对照程序](examples/size_batch.py)逐项核对保存的总量，先提交 37 份不同的回复，正常退出后反向重放全部 100 份。只新增 63 次提交，重复为零。重放后主数据库占 94,208 字节。构建 release 版本后运行 `python3 examples/size_batch.py`。输入和回复都是合成数据。

### 只看前几名会误判多少份报告？

这次只想在 `publish` 被跳过时等待回复。直接用 Python 逐行统计，**100 份合成报告中有 40 份命中，共 60 次**。[测量脚本](examples/omitted.py)改变其他名称的数量、重复次数和 `publish` 的执行历史。每个脚本都有一次 `await`。前两列数字比较如何解读摘要，待办数来自实际保存的任务。

| v0.15.0 · 1,575 行 | 缺项且名单不全 | 把缺项当零时的误判 | 待办 | 全部摘要字节 | 待办摘要字节 |
| --- | ---: | ---: | ---: | ---: | ---: |
| 跳过次数前 5 名 | 54 | 24 | 94 | 24,052 | 23,284 |
| 跳过次数前 20 名 | 14 | 8 | 94 | 38,500 | 37,732 |
| 选中 `publish`，按状态分组 | 0 | 0 | 80 | 16,166 | 13,576 |
| 选中跳过项，计数 `publish` | 0 | 0 | 40 | 16,146 | 7,112 |

第三种脚本取前三组，正好装下这批数据的全部三种状态，能准确回答问题。但即使 `publish` 只有通过记录，也会进入待办。第四种脚本只在目标 40 份报告上等待。正常退出后再打开，已提交的 37 份回复全部保留，新增 3 份，重复提交为零。如果给不完整的前五名摘要另存两个 JSON 字段来记录遗漏的组数和行数，会多占 2,171 字节。

[原始结果](evidence/omitted.json)来自 macOS arm64，每种方法各运行一批，使用四个扫描槽。精确计数批次的峰值 RSS 为 4.562 MiB。字节数只计算紧凑摘要。只有精确计数批次接收了本地生成的回复，全程未调用模型。构建 release 版本后运行 `python3 examples/omitted.py` 即可复现。

### 按文本筛选能找出什么？

**100 份合成报告中，15 份有跳过项却没有失败。** 另有 24 份只出现失败、60 份两者都有、1 份两者都没有。[样本生成器](examples/streaks.py)给两个测试各安排十种执行历史，枚举全部组合。这些比例只描述样本。让脚本在发现跳过项时等待回复，共有 75 份进入待办。正常退出再打开后，已保存的 37 份回复都在，其余 38 份各提交一次，重复提交为零。

为比较耗时，三种方法都统计**失败次数**。把[通用脚本](examples/skipped.mica)的比较值换成 `"failed"`，它和 [Python 计数器](examples/count_status.py)输出的 JSON 逐字节一致，单份输出 233 字节，100 份输出 20,746 字节。CI 专用脚本的计数相同，还汇总了耗时。

| v0.14.0 · macOS arm64 | 1 份 · 标准输入 | 峰值 RSS | 100 份 · 单进程 | 峰值 RSS |
| --- | ---: | ---: | ---: | ---: |
| `jsonl.equals` | 4.977 ms | 2.516 MiB | 6.438 ms | 2.891 MiB |
| `ci.failed` | 4.001 ms | 2.469 MiB | 5.763 ms | 2.875 MiB |
| Python 3.14.4 `-S -B` | 19.500 ms | 14.344 MiB | 22.180 ms | 14.781 MiB |

[三轮原始数据](evidence/equality.json)轮换执行顺序，表中各项取中位数。100 份文件合计只有 420 行，启动成本占比较大。计时从启动到输出并正常退出，不含准备输入、核对结果或单独进行的持久化测量。全程未调用模型。用 release 版本运行 `python3 examples/equality.py` 即可[复现两组结果](examples/equality.py)。

### 什么时候值得共用一个进程？

用[同样四行脚本](examples/files.mica)处理 1、10 和 100 份构建产物清单，每份 9 行，排名第一的扩展名各不相同。[测量脚本](examples/many.py)打乱输入顺序，用独立的 Python 计数逐项核对结果。

| v0.13.0 · macOS arm64 | 1 份 | 10 份 | 100 份 | 100 份时的峰值 RSS |
| --- | ---: | ---: | ---: | ---: |
| 逐份启动 `run` | 6.144 ms | 46.205 ms | 505.791 ms | 2.492 MiB |
| `run --manifest` | 5.823 ms | 5.251 ms | 8.273 ms | 2.851 MiB |
| Python 3.14.4 `-S -B` | 24.341 ms | 22.333 ms | 27.537 ms | 14.601 MiB |
| `batch` 保存再读回 | 13.377 ms | 15.056 ms | 45.885 ms | 4.524 MiB |

**单份输入的差距很小。** 两种 `run` 的实测区间重叠。处理 100 份时，一次启动比逐份启动省了约半秒。Python 也只启动一次，按顺序返回摘要。Mica 的清单模式还会带上编号和文件名。只有 `batch` 会保存任务，100 份结果对应的主数据库为 77,824 字节。耗时包括单线程保存，以及另起一个 MCP 进程通过标准输入输出读回全部摘要。

[四轮原始数据](evidence/many.json)轮换执行顺序，表中各项取中位数。每轮累加各进程从启动、输出到正常退出的耗时，峰值 RSS 取其中最高的单进程读数。不计准备输入、调用方和校验开销。小文件放大了启动成本，全程没有调用模型。构建 release 版本后运行 `python3 examples/many.py` 即可复现。

### 一段脚本，只取一次结果

处理一份构建清单时，[Mica](examples/files.mica) 和 [Python](examples/count_files.py) 都启动新进程，从标准输入读取相同数据，输出逐字节一致的 196 字节摘要。两种 `submit` 从事先放在 `inputs/` 里的副本读取，返回的任务记录包含相同摘要。退出后主数据库均占 28,672 字节。测量时的版本在 `run` 后留下四个零字节的扫描锁文件。当前版本在这个例子中只留一个。文件大小不含文件系统元数据。

| v0.12.0 · macOS arm64 | 6 行 | 峰值 RSS | 1,536 行 | 峰值 RSS |
| --- | ---: | ---: | ---: | ---: |
| `mica run` | 4.935 ms | 2.438 MiB | 5.623 ms | 2.453 MiB |
| Python 3.14.4 `-S -B` | 20.974 ms | 14.375 MiB | 24.252 ms | 14.390 MiB |
| `mica submit` · 首次建库 | 5.859 ms | 4.109 MiB | 7.511 ms | 4.141 MiB |
| `mica submit` · 已建空库 | 5.401 ms | 3.915 MiB | 6.152 ms | 3.938 MiB |

[四轮轮换顺序](evidence/once.json)，表中取中位数。计时从启动到输出并退出，准备输入和核对结果另计。较大的文件将六行样例重复 256 次，分组数保持不变。另测的独立命令中，`mica --version` 为 4.29 ms，`mica check` 为 3.84 ms，`mica init` 为 5.79 ms，空 Python 进程为 14.06 ms。这几项都包含启动开销且有波动，不能直接相减来推算解析或写库耗时。

用 `cargo build --release --locked --bin mica --example control` 构建后，运行 `python3 examples/once.py` 复现。[对照程序](examples/once.py)逐份核对结果，没有清空系统缓存。大量文件一起处理时，可以用同一个进程分摊启动开销。下面的批量实验中 Python 更快。

### 100 份文件清单要花多少资源？

[对照程序](examples/columns.py)给每份构建清单副本各加三行，生成 100 份答案各异的文件，共 900 行。[Python 流式计数](examples/count_files.py)读取相同文件并输出摘要。Mica 还建库，逐项保存等待中的任务并输出回执。程序在读回前移除临时输入副本，以 Python 的结果逐份核对摘要，并在正常重启后重放 100 份不同的回复。

| v0.11.0 · macOS arm64 | 整批耗时 | 峰值 RSS |
| --- | ---: | ---: |
| Python 3.14.4 `-S -B` | 26.391 ms | 14.625 MiB |
| Mica · 1 个扫描线程 | 38.972 ms | 4.500 MiB |
| Mica · 4 个扫描线程 | 38.678 ms | 4.500 MiB |

**同一进程批量统计 100 份清单，Python 更快。** Mica 的进程内存更小，保留了 19,900 字节的摘要。重启后保留原来的 37 份回复，补交 63 份，重复提交 0 份。重放后主数据库占 77,824 字节。

[每种方法各跑三轮](evidence/columns.json)，轮换执行顺序。表中是每次进程启动到退出的中位数，读回和重放单独计量。批处理数据不含准备工作、客户端和外部工具。双方承担的持久化工作不同。这里用的是 100 个逻辑任务，无法由此推算 100 个完整 Agent 的整机内存、模型费用或端到端速度。构建发布版后，运行 `python3 examples/columns.py` 可复现。

### 先查状态能省下什么？

**四种方法都新增了 63 份回复，有一种却生成了 100 份。** 前 37 份回复保存后，进程正常退出。新客户端在没有原始报告的情况下恢复工作，用本地函数模拟模型，按紧凑 JSON 计算传给函数的摘要大小。先查已保存的状态，就能避免 37 次重复调用。JSON 快照配合回复记录也能做到。

| 重启后的做法 | 模拟调用 | 重复调用 | 摘要字节 | MCP 读取次数 | MCP 读取字节 | 选出任务 | 全部完成 |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| JSON 快照加回复记录 | 63 | 0 | 14,032 | 0 | 0 | 0.38 ms | 3.31 ms |
| Mica 全部重算 | 100 | 37 | 22,282 | 100 | 68,353 | 14.95 ms | 43.45 ms |
| Mica 逐个查状态 | 63 | 0 | 14,032 | 100 | 68,353 | 14.74 ms | 43.47 ms |
| Mica 分页取待办 | 63 | 0 | 14,032 | 2 | 29,189 | 10.84 ms | 43.38 ms |

与逐个查状态相比，**分页取待办让 MCP 读取流量减少了 57.3%**。完成全部工作的时间几乎不变。分页方案提交 63 份回复另用了 27,430 字节的双向流量。随后[验证程序](examples/resume.py)逐项核对 100 份不同答案。在 Mica 中重放全部 100 份已保存的回复，新增提交为零。

对于单个调用方和固定批次，追加回复记录最快。它按任务号区分任务，共读取 31,625 字节，追加 7,408 字节，每条回复同步一次。Mica 客户端读取了 9,301 字节的任务号和请求号。主数据库在第 37 份回复后占 90,112 至 94,208 字节，在第 100 份后占 94,208 至 106,496 字节。文件大小表示保留的数据量。未测量磁盘实际读写量、模型 token 或费用。

[每种方法各跑四轮](evidence/resume.json)，在 macOS arm64 上轮换顺序。两列耗时均取中位数，从客户端读取文件开始。「选出任务」计入 MCP 启动和收集待办的时间，「全部完成」还包括生成、保存回复和正常关闭。计时排除了 Python 启动、前期准备和结果验证。MCP 字节只含工具请求与响应。依次运行 `cargo build --offline --release --locked --bin mica --example control` 和 `python3 examples/resume.py` 可复现。

### 重放 100 份回复要多久？

**重放 100 份已保存回复的耗时中位数下降了 14.1%。** [回复检查](src/store.rs)在每个 SQLite 连接上复用一条已编译的查询。每次仍读取当前请求号、状态和答案。新回复仍逐项提交，每一项都检查截止时间和存储额度。

| macOS arm64 中位数 | v0.9.0 | v0.9.1 | 新版数值更低的轮次 |
| --- | ---: | ---: | ---: |
| 读取 63 份待办 | 1.067 ms | 1.010 ms | 6 / 8 |
| 提交 63 份新回复 | 26.409 ms | 25.329 ms | 5 / 8 |
| 重放 100 份回复 | 3.221 ms | 2.768 ms | 7 / 8 |
| 服务进程全程 CPU | 31.407 ms | 30.098 ms | 5 / 8 |
| 服务进程峰值 RSS | 4.336 MiB | 4.344 MiB | 1 / 8 |

[八轮对照](evidence/reply-steps.json)交替运行两个版本，每次使用同一份已正常关闭、存有 37 份回复的数据库副本。[验证程序](examples/reply_steps.py)在一个已初始化的标准输入输出会话中分段计时。前三行包含 Python 客户端，CPU 和峰值 RSS 只统计服务进程从启动到退出。两个版本互相打开对方写完的数据库，无需原始报告就能核对全部 100 份答案。重放新增提交为零。同一台机器上另一组构建的重放耗时从 3.167 降到 2.604 ms。待办读取代码没有改动，写入耗时也有波动。另一次实验同时复用了两条写入语句，只有三轮提交更快，因此保留了原写入逻辑。

内存测试中，SQLite 报告同一条查询执行 163 次，重新编译 0 次，语句占 3,328 字节。运行 `cargo test --offline --locked --bin mica -- --exact --test-threads=1 store::tests::reply_statement_reuse --nocapture` 可查看计数。要对照两个版本，在两份源码目录中分别运行 `cargo build --offline --locked --release --bin mica --example control`，再用 `python3 examples/reply_steps.py --baseline PATH_TO_V0_9_0` 比较。基线提交为 `4539196`。仅测本版时可省略参数。

### 什么时候一个 JSON 文件就够了？

**只做一次统计，流式读入后把结果存到一个 JSON 文件就够了。** 100 份小报告用时 15.66 ms。Mica 为每个任务另存请求号和等待状态，用时 49.94 ms。重启后读回全部结果，两者分别用了 8.56 和 9.70 ms。各项任务需要独立接收回复时，再考虑用 Mica。

每份报告都要找出出现次数最多和累计耗时最长的故障。100 份合成报告中，86 份的两个答案不同。进程正常退出后，[对照程序](examples/paired.py)移走临时输入和清单。三种方法都能用新进程读回全部 100 项。每一项的任务号、文件名和完整摘要都与 Python 独立统计一致。

| 输入行数 | 方法 | 保存耗时 | 保存 CPU | 保存峰值 RSS | 读回耗时 | 读回 CPU | 读回峰值 RSS |
| ---: | --- | ---: | ---: | ---: | ---: | ---: | ---: |
| 2,199 | 流式统计 | 15.66 ms | 9.49 ms | 2.282 MiB | 8.56 ms | 6.87 ms | 1.641 MiB |
| 2,199 | 保留输入 | 16.02 ms | 9.23 ms | 2.461 MiB | 7.63 ms | 6.11 ms | 1.641 MiB |
| 2,199 | Mica | 49.94 ms | 47.88 ms | 4.531 MiB | 9.70 ms | 8.05 ms | 3.946 MiB |
| 35,184 | 流式统计 | 24.66 ms | 17.98 ms | 2.328 MiB | 8.13 ms | 6.60 ms | 1.641 MiB |
| 35,184 | 保留输入 | 24.21 ms | 17.64 ms | 4.797 MiB | 8.02 ms | 6.36 ms | 1.641 MiB |
| 35,184 | Mica | 50.88 ms | 60.69 ms | 4.531 MiB | 9.56 ms | 7.93 ms | 3.984 MiB |

把每份文件的内容重复 16 次，输入从 143,866 增至 2,301,856 字节。两项排名的第一名都没变。摘要总量从 22,282 增至 23,151 字节。[两个 Rust 对照](examples/control/control.rs)把整批结果写入一个文件，同步一次，重启后直接复制到标准输出。含任务号和文件名的快照分别占 27,283 和 28,152 字节。Mica 逐项提交，两组的主数据库都占 81,920 字节。预先准备好两次 MCP 分页请求，读回时还核对了每个请求号和状态。

**差距主要在新建任务时。** 放回临时输入，向 Mica 重新提交同一批任务，仍扫描 100 份文件，新增 0 项，分别用了 13.05 ms 和 26.60 ms。首次保存包含建表、新增记录等多项工作，无法用两次耗时的差值推算单次 SQLite 写入成本。

[原始记录](evidence/paired.json)来自 macOS arm64，每种方法都用独立的新目录，单个扫描槽。保存和读回分别从进程启动计到正常退出。每种输入规模先单列一轮，再按三种方法的六种排列各跑一轮，表中为后六轮的中位数。小样本首轮保存时，流式统计用了 774.852 ms，同一程序保留输入用了 17.714 ms，Mica 用了 521.786 ms。未控制系统缓存，启动慢的原因尚未确定。计时排除了样例准备和客户端校验，全程未调用模型。

依次运行 `cargo build --offline --release --locked --bin mica --example control` 和 `python3 examples/paired.py` 可复现。

### 什么时候适合按编号读取？

**只取分散的 10 项时，按编号读取比分页加补查少传了 86% 的字节。** 取回全部 100 项时，分页加补查只用 5 次调用，传输量减少 22%。100 个合成任务中有 98 个等待回复、1 个已完成、1 个已取消。本次选取的 10、50、80、100 项都分布到最后一页，且包含两个已结束的任务。四组都要读三页待办，分别有 43、43、12 项，再补查两项。

| 读取方式 | 调用次数 | MCP 字节数 | v0.8.0 | v0.8.1 |
| --- | ---: | ---: | ---: | ---: |
| 按编号读 1 项 | 1 | 1,424 | 8.75 ms | 9.08 ms |
| 按编号读 10 项 | 10 | 9,032 | 8.99 ms | 8.57 ms |
| 按编号读 50 项 | 50 | 42,818 | 11.07 ms | 10.18 ms |
| 按编号读 80 项 | 80 | 68,165 | 13.45 ms | 11.21 ms |
| 按编号读 100 项 | 100 | 85,067 | 14.30 ms | 11.75 ms |
| 3 页待办，补查 2 项 | 5 | 66,613 | 9.73 ms | 9.85 ms |

[macOS arm64 六轮配对实测](evidence/selection.json)交替使用两个版本读取同一份数据库，期间任务没有变化。表中时间是从启动到正常退出的中位数，传输量包括初始化及双向标准输入输出。计时前先取到实际游标，重放时逐个核对。准备、Python、客户端延迟和工具发现均不计入，未调用模型。任务号分布、摘要大小和已结束任务数都会影响选择。

[存储层](src/store.rs)复用检查期限和按编号读取的预编译语句，每次仍读取当前数据。查询提示让 SQLite 优先考虑已有的截止时间索引。100 个等待任务都未设期限时，单次到期检查从 **618 条 SQLite 虚拟机指令降到 14 条**。全部到期时则从 25 条降到 24 条。逐项读完 100 个任务，耗时中位数减少 17.8%，两版峰值 RSS 中位数均为 **3.961 MiB**。单条读取和分页补查的耗时略有增加。

构建后运行 `python3 examples/selection.py`。配对对照时，用 `--baseline PATH_TO_V0_8_0` 指向本地构建的 v0.8.0（GitHub 提交 `de9a1f7`）。要复现内存数据库的指令计数，可运行 `cargo test --offline --locked --bin mica -- --exact --test-threads=1 store::tests::deadline_lookup --nocapture`。

### MCP 批量提交能省多少时间？

**提交 100 份报告，取回相同的 100 份摘要，工具调用从 100 次减到 5 次。** 使用一个扫描线程，耗时中位数从 118.42 ms 降至 58.76 ms。批量提交再读四页，传输量减少 5.1%，峰值内存略有增加。如果只需要回执，一次调用就够了。

| Mica v0.8.0 | 工具调用次数 | MCP 字节数 | 耗时中位数 | 峰值 RSS 中位数 |
| --- | ---: | ---: | ---: | ---: |
| CLI 批量，只取回执 | — | — | 56.26 ms | 4.469 MiB |
| MCP 逐项提交，带摘要 | 100 | 89,246 | 118.42 ms | 4.461 MiB |
| MCP 批量，只取回执 | 1 | 18,786 | 58.72 ms | 4.625 MiB |
| MCP 批量，再读四页摘要，每页 25 项 | 5 | 84,717 | 58.76 ms | 4.696 MiB |

[单独计数](evidence/inventory.json)显示，逐项提交清点输入目录 100 次，累计查看 10,000 个文件条目。批量提交只清点一次，查看 100 个条目。两种方式都扫描了 100 份报告，独立提交了 100 个任务。

[macOS arm64 四轮实测](evidence/submission.json)轮换了执行顺序。每次使用新工作目录，计时从进程启动到正常退出。MCP 字节数涵盖预先准备的标准输入和实际输出，包含初始化。[测量程序](examples/submission.py)事先知道排好序的任务号，核对每个游标，再重新打开工作目录核对全部摘要。准备、复核、客户端延迟和工具发现均不计入。单独测量的 `tools/list` 回复从 2,616 字节增至 3,712 字节。全程没有调用模型。

构建 release 版本后运行 `python3 examples/submission.py` 可复现计时，输入与下面的合成报告相同。

### 100 份独立报告

**总数对了，回复会不会落到别的任务上？** [这次实验](examples/independent.py)让任务号、文件名和清单位置分别按不同的顺序排列。100 份报告各有 21 到 23 行，合计 **2,199 行、143,866 字节**。Python 独立算出每份报告的失败总数和前五组统计，再核对两个 Rust 对照和 Mica 的结果。

示例程序从 Mica 读回每份摘要，用排名第一的测试名、失败次数和累计耗时生成 100 份不同的回复。前 37 份提交后，进程正常退出。新进程先核对剩余 63 个任务号和请求编号，再倒序重放全部回复。最后重新打开数据库，逐项核对输入文件名、请求编号、摘要、回复和状态。**保留 37 份，补交 63 份，重复提交 0 份。** 每批保留的摘要共 39,079 字节，回复共 4,350 字节。

| 批处理 | 实际扫描线程 | 可恢复 | 耗时中位数 | 峰值 RSS 中位数 |
| --- | ---: | --- | ---: | ---: |
| Rust 流式计数 | 1 | 否 | 11.55 ms | 2.406 MiB |
| Rust 保留全部输入 | 1 | 否 | 11.78 ms | 2.554 MiB |
| Mica v0.7.3 | 1 | 是 | 55.96 ms | 4.359 MiB |
| Mica v0.7.3 | 4 | 是 | 57.54 ms | 4.391 MiB |

**只做一次统计时，流式计数更快、更省内存。** 两个[对照程序](examples/control/control.rs)只返回失败总数和前五组。Mica 还校验输入，为每个任务独立提交 SQLite 记录并返回回执。这批小文件没有显示出四线程的速度优势。

| 四线程批处理后的独立 MCP 进程 | 耗时中位数 | 峰值 RSS 中位数 |
| --- | ---: | ---: |
| 逐项读回 100 份摘要 | 14.98 ms | 3.922 MiB |
| 首次提交 37 份回复 | 26.98 ms | 4.047 MiB |
| 核对待办并倒序重放 100 份回复 | 36.99 ms | 4.149 MiB |
| 查询状态并读回 100 份结果 | 14.30 ms | 3.984 MiB |

[macOS arm64 四轮原始数据](evidence/independent.json)轮换了四种实现的执行顺序，保留了流式计数首轮的 773.799 毫秒。所有已测 Mica 进程中，最高峰值 RSS 为 **4.422 MiB**。每次计时含进程启动和正常退出，每步启动一个新的 MCP 进程，使用预先写好的标准输入。准备工作、Python 和外部工具另计。未调用模型，真实诊断质量、费用和 16 GB 笔记本上的交互体验仍待验证。

复现时先运行 `cargo build --offline --locked --release --bin mica --example control`，再运行 `python3 examples/independent.py`。每批使用独立临时目录，只处理仓库样例衍生的合成数据。

<details>
<summary>展开分项测量和历史记录，包括重复提交、分页、扫描与存储</summary>

**v0.7.3 · 重新提交 100 个任务，何时需要写数据库？** [提交逻辑](src/store.rs)仍会重新扫描输入，确认内容未变。随后在同一份数据库快照里核对请求编号，检查是否有等待中的任务到期。请求一致且没有到期任务时，直接读回已有结果。新增任务或记录到期状态时，Mica 会开启写事务，先处理到期任务，再核对一次任务号。

| 每批 100 项 | 新增任务 | 写事务 · v0.7.2 → v0.7.3 | 整批耗时 | 峰值 RSS |
| --- | ---: | ---: | ---: | ---: |
| 首次提交 | 100 | 100 → 100 | 54.58 → 56.82 ms | 4.15 → 4.17 MiB |
| 原样重放 | 0 | 100 → 0 | 13.64 → 12.12 ms | 4.12 → 3.99 MiB |
| 已有 37 项 | 63 | 100 → 63 | 39.09 → 39.20 ms | 4.19 → 4.22 MiB |

[四轮交替对照](evidence/resubmit.json)使用 macOS arm64，未设回复期限。每批一个线程扫描一份六行文件。耗时与内存取 CLI 进程从启动到退出的中位数，不含 Python、样例准备和重启后的核对。重放少用了 1.52 毫秒，首次提交多用了 2.24 毫秒。另一次对照中，首次提交的快慢顺序反转，额外缓存插入语句也没有稳定收益。写事务次数无法换算成磁盘写入次数。

运行 `python3 examples/resubmit.py`，用 `MICA_BIN` 分别指定本版与基线 `128c8ba` 的 release 程序，每轮交换顺序。[示例](examples/resubmit.py)会核对全部回执与重启后的待办。若要复核事务次数，可在单独的计数版中为每次进入 `Store::prepare_write` 打印一行，只统计各次 100 项提交，排除初始化和预先创建的 37 项。计时版不含计数输出。

**v0.7.2 · 同一个测试失败 512 次，名称需要复制几次？** 对于不含 JSON 转义的名称，[扫描器](src/stream.rs)从当前行借用文本，第一次把它放进分组表时才复制。过滤掉的行也会校验。扫描结束后，Mica 先选出需要返回的组，再对这几组排序。同分时仍按名称升序排列。

| 每份 512 行 | 匹配行 | 分组 | 新建的名称字符串数（推算）· v0.7.1 → v0.7.2 | 单次扫描中位数 |
| --- | ---: | ---: | ---: | ---: |
| 重复一个名称 | 512 | 1 | 512 → 1 | 131.36 → 126.18 µs |
| 全部过滤 | 0 | 0 | 512 → 0 | 129.81 → 118.51 µs |
| 每个名称都不同 | 512 | 512 | 512 → 512 | 164.78 → 157.01 µs |
| 同一名称，每次都转义 | 512 | 1 | 512 → 512 | 145.17 → 149.34 µs |
| 每八行有一次失败 | 64 | 4 | 512 → 4 | 129.81 → 121.08 µs |

[四轮交替对照](evidence/scan-cost.json)使用 macOS arm64 和默认脚本。新旧版本的输入内容摘要和完整分组报告逐项一致。每组在内存中扫描四次，算出单次平均耗时。表格列出 16 组的中位数。计时不含进程启动、文件读写和 SQLite。**全转义样例慢了约 3%**，这些名称每行都需要解码。

[对照代码](src/stream/scan_cost.rs)单独统计解析时已拥有独立字符串的行数。每份样例的名称要么全部借用，要么全部独立持有。借用的名称在首次建组时复制一次。独立持有的名称可以直接交给分组表。表中据此推算的数量只计名称，无法推算分配器调用次数或进程峰值内存。

运行 `cargo test --release --offline --locked --lib -- --exact --test-threads=1 --nocapture stream::scan_cost::signatures` 即可测量本版。对照基线为 `9f88c19`。在旧版本的临时副本中按原路径放入 `src/stream/scan_cost.rs`，并在 `src/stream.rs` 末尾分两行追加 `#[cfg(test)]` 和 `mod scan_cost;`。历史版本使用原命令 `cargo test --release --offline --locked --bin mica -- --exact --test-threads=1 --nocapture stream::scan_cost::signatures`。

**v0.7.1 · 分页读回 100 个等待任务。** [读取逻辑](src/store.rs)逐条把任务编码到即将返回的页面里，直接用缓冲区长度判断数组是否超过 24 KiB。每条任务编码后就能释放解析时占用的内存。放不下的记录会连同前面的逗号一起撤回，下一页从上次交付的最后一个任务号之后继续。

| 单份摘要（字节） | 页数 | 峰值 RSS · v0.7.0 → v0.7.1 | 耗时 · v0.7.0 → v0.7.1 |
| ---: | ---: | ---: | ---: |
| 272 | 2 | 4.17 → 3.94 MiB | 6.97 → 6.76 ms |
| 1,995 | 10 | 4.90 → 4.54 MiB | 10.42 → 9.46 ms |

[四轮配对测量](evidence/page-cost.json)在 macOS arm64 上交替运行两个版本。表中为中位数，每次测量覆盖一个 MCP 进程从启动、初始化、读完所有页面到正常退出的全过程。输入已提前准备好，Python 和结果校验另计。两版的任务内容、顺序和游标都与逐条读取后独立计算的结果一致。耗时有波动，短摘要尤其明显。

运行 `python3 examples/page_cost.py` 查看本机结果。复现对照时，在命令后加上 `--baseline` 和本地 v0.7.0 程序的路径。基线源码对应提交 `104d25f`。[验证程序](examples/page_cost.py)分别处理两组样例。

**v0.7.0 · 哪些任务需要等待回复？** [对照程序](examples/latency_cases.py)让两个脚本分别处理同样的 100 份五行报告。每个测试标识有两条记录，取自四种情况，分别为耗时 79、80、81 毫秒的失败和耗时 100 毫秒的通过。两个标识合计四条，再加一条跳过记录。每份摘要与任务状态均和独立的 Python 计算一致。

| 脚本 | 等待任务数 | 等待中的摘要（字节） | 全部摘要（字节） | CLI 峰值 RSS |
| --- | ---: | ---: | ---: | ---: |
| [triage.mica](examples/triage.mica) | 99 | 18,066 | 18,161 | 4.250 MiB |
| [latency.mica](examples/latency.mica) | 91 | 17,245 | 18,289 | 4.344 MiB |

其中八份报告的失败全部短于 80 毫秒，这些任务在本地直接完成。计入过滤门槛后，全部摘要合计增加 128 字节。运行 `python3 examples/latency_cases.py` 可复现[这次 macOS arm64 测量](evidence/latency.json)。每批使用四个扫描线程。内存不含 Python 和后续 MCP 读回进程。没有调用模型，实际费用和诊断准确率仍待验证。

**v0.6.0 · 核对失败率分母。** 每个测试标识有三条记录，通过、失败、跳过的次数共有十种分配方式。[验证程序](examples/rate_cases.py)将两个标识的十种情况两两组合，覆盖全部 100 种次数组合。结果与 Python 的精确分数计算全部一致。其中 **9 种**按失败率排序后首位发生变化，16 种没有失败。这组样本无法估计真实 CI 中优先级改变的频率。

运行 `python3 examples/rate_cases.py` 即可复现。[一次 macOS arm64 实测](evidence/rates.json)中，CLI 用四个扫描线程处理 100 份各六行的文件，峰值 RSS 为 **4.219 MiB**。统计不含 Python 和后续 MCP 读回进程。计算失败率时，只有通过记录的标识也要计入每份报告最多 2,048 个执行标识的上限。

**v0.5.0 · 两次调用取回 100 份摘要。** [恢复示例](examples/recovery.py)在进程正常重启后，用两种方式取回相同的待办记录，逐条核对通过。六行样本的临时副本已删除。第一页返回 54 条，第二页返回 46 条。提交 37 份回复后，再对剩余的 63 条进行同样的比较。

| 待办数 | 逐条读取调用次数 | 分页读取调用次数 | 逐条读取总字节 | 分页读取总字节 |
| ---: | ---: | ---: | ---: | ---: |
| 100 | 101 | 2 | 80,890 | 51,487 |
| 63 | 64 | 2 | 51,025 | 32,617 |

[实测记录](evidence/recovery.json)统计标准输入输出上每次工具调用的请求和响应，包含换行符，排除初始化、创建任务和提交答案。100 个任务时，最大单条响应从 10,203 增至 27,669 字节。摘要更长时，页数也会增加。这个示例没有测量模型费用或实际交互延迟。

按快速上手构建后，运行 `python3 examples/recovery.py`。如需核对旧版行为，把 `MICA_BIN` 指向 v0.4.3（提交 `ca3aeb3`），并加上 `--individual-only`。新旧版默认模式的调用次数和字节数均一致。

**v0.4.3 · 重放答案要申请写入吗？** [三个本地 MCP 会话](examples/replay_cost.py)依次提交 100 份答案、原样重放、逐一读回。所有答案均与原文一致，两版均未重复提交。首次提交均开启 100 次 SQLite 写事务，重放阶段从 **100 次降为 0 次**。

| 每个会话调用 100 次 | v0.4.2 用时 | v0.4.3 用时 | 峰值 RSS（v0.4.2 → v0.4.3） |
| --- | ---: | ---: | ---: |
| 首次提交 | 58.575 ms | 61.301 ms | 4.039 → 4.016 MiB |
| 重放 | 13.119 ms | 11.797 ms | 3.930 → 3.781 MiB |
| 读回 | 11.934 ms | 11.989 ms | 3.875 → 3.891 MiB |

**首次提交一批多用了 2.726 毫秒。** 按中位数计算，重放一批节省了 1.322 毫秒。另一组实验复用了两条预编译 SQL 语句，首次提交的额外开销仍然相近，因此保留了更简单的实现。[两组实验各四轮配对数据](evidence/settle.json)均已保留。开启写事务时可能没有任何行发生变化，不能据此推算实际磁盘写入次数。

测量平台为 macOS arm64。每阶段单独启动服务，计时包括初始化和正常退出。请求预先生成，Python、批量创建任务、结果核对和交互延迟另计。复现时依次把 `MICA_BIN` 指向两版的 release 构建，运行 `python3 examples/replay_cost.py`，每轮交换顺序。v0.4.2 对应提交 `2d62499`。如需独立核对写事务次数，可在 [Store::settle](src/store.rs) 成功开启事务后打印一行，逐个会话计数。计时使用不带计数的构建。

**v0.4.2 · 此前的 MCP 对照。** 只在收到 `tools/list` 时生成工具说明，在同样的 300 次调用中省去了 600 次构建。[历史数据](evidence/replay-cost.json)对比了 v0.4.1 和 v0.4.2。

**v0.4.1 · 100 个任务能省下多少重复工作？** 两份报告各供 50 个任务使用时，整批只需扫描两次。CPU 时间中位数降低了 **45%**，从启动到完成仍需约 **48 毫秒**。每个任务都保留独立的数据库事务。

| 输入文件 | 版本 | 扫描次数 | CPU 时间 | 实际用时 | 峰值 RSS |
| --- | --- | ---: | ---: | ---: | ---: |
| 共享 2 份 | v0.4.0 | 100 | 72.355 ms | 48.302 ms | 4.438 MiB |
| 共享 2 份 | v0.4.1 | 2 | 39.839 ms | 48.353 ms | 4.188 MiB |
| 独立 100 份 | v0.4.0 | 100 | 76.785 ms | 52.191 ms | 4.454 MiB |
| 独立 100 份 | v0.4.1 | 100 | 76.599 ms | 52.828 ms | 4.399 MiB |

[四轮配对实测](evidence/scans.json)在 macOS arm64 上运行，每批 100 个任务，最多 4 个扫描槽。两组都用相同的两份合成报告，每份扩展到 768 行。给每个任务一份独立命名的副本时，CPU 用时几乎相同。表中各项均为中位数，统计范围是 CLI 进程，含启动和写库。扫描次数由单独构建的计数版记录 `stream::analyze` 的调用次数。计时结束后，[验证程序](examples/peak_batch.py)通过 MCP 逐一核对每批 100 份结果。

复现时用本版验证程序，依次把 `MICA_BIN` 指向两版的 release 构建。v0.4.0 对应提交 `02d0859`。先运行 `python3 examples/peak_batch.py --files 2 --copies 256`，再把参数改为 `--files 100` 重跑。每轮交换版本和两组输入的先后次序。v0.4.1 也会直接报告扫描次数。

**v0.4.0 · 核对单次耗时。** 在 macOS arm64 上的[一次实测](evidence/peak.json)中，CLI 批处理使用 4 个扫描槽，进程峰值 RSS 为 **4.250 MiB**。[验证程序](examples/peak_batch.py)把上面的两份三行输入各用 50 次。批处理退出后，另一个进程经 MCP 标准输入输出读回 100 份结果。全部与独立的逐行最大值计算一致。内存统计不含 Python 和后续读回进程。日常检查会运行这个小样例。

**v0.3.1 · 较大输入的历史对照。** [三轮原始数据](evidence/benchmark.json)均来自 **macOS arm64**。每轮使用 100 份不同的合成报告，每份 4,096 行，合计 **409,600 行、24,530,999 字节**。[基准程序](scripts/benchmark.py)独立算出参考值，再逐份核对三种实现的失败数和前五组统计。

| 程序 | 扫描线程 | 持久化 | 峰值 RSS 中位数 | 墙钟时间中位数 |
| --- | ---: | :---: | ---: | ---: |
| Rust 流式对照 | 1 | 否 | **2.516 MiB** | 65.57 ms |
| Rust 保留全部输入 | 1 | 否 | 25.922 MiB | 64.18 ms |
| **Mica v0.3.1** | **4** | **是** | **4.562 MiB** | **43.11 ms** |

**最省内存的是单线程流式对照。** 如果只需要统计一次，建议先看[简单的流式实现](examples/control/control.rs)。如果任务需要暂停、重连或重试，Mica 可以保留中间结果。这次实验中，100 个待处理任务的摘要共 **36,730 字节**，最大一份 **368 字节**，主数据库共 **98,304 字节**。

- **测量范围。** RSS 取单个进程的峰值。墙钟时间包含命令启动开销。后续正确性检查、Python 驱动和外部工具另计。各方案扫描线程数不同，无法据此推断相同并行度下的速度优势。
- **轮次差异。** 流式对照第一轮用了 754.13 ms。表格取全部三轮的中位数，保留了这次观测。跨机器比较前建议查看原始数据。
- **八个客户端。** [另一组实验](evidence/contention.json)使用八个进程共享一个工作目录，核对了全部 100 份摘要。各进程峰值 RSS 相加为 34.156 MiB，各峰值可能出现在不同时刻。
- **尚待验证。** 本次模型调用次数为零。实际模型费用、诊断质量以及在 16 GB 笔记本上同时开发时的体验，都需要单独测量。

</details>

### 复现实验

**日常检查。** 先按快速上手完成构建，缓存依赖，并准备好 `rustfmt` 和 `clippy`。[日常脚本](scripts/verify.sh)让 Cargo 离线运行，按名称选择测试。检查范围包括代码格式、类型、聚合、CLI、MCP 标准输入输出、回复期限，以及正常退出后的重放。测试只使用临时目录和合成数据。

```sh
sh scripts/verify.sh source
```

日常检查在 CLI 的 Rust 测试进程中运行[构建清单](examples/decision.rs)和[计费复核](examples/field_check.rs)的四项测试。改动引擎后少链接和启动两个测试程序。只改示例时会重新链接 CLI 测试程序。Clippy 仍检查两个独立示例，单独运行示例与发布程序的方式不变。

日常 Rust 测试为 Mica 的两个包保留调用栈中的源码行号，省去局部变量和类型的调试信息。需要在调试器中查看这些信息时，给日常检查命令设置 `CARGO_PROFILE_TEST_DEBUG=2`。发布构建和单独运行的 `cargo test` 不受影响。切换设置后，构建目录中可能保留两套测试产物。

日常源码检查同时运行 `cargo fmt --all --check` 和依赖及[第三方许可清单核对](scripts/notices.py)。两项都通过后才运行 Clippy。生成清单时，Cargo 一次解析两个受支持平台的依赖。构建 CLI 后先运行 `mica --version`，再检查第一份脚本。在 macOS 上，重复构建可能会用内容相同的新文件替换发布路径下的程序。日常检查用 `cmp` 逐字节比对最新构建的 `target/release/mica` 和 `target/release/deps` 中已有的普通可执行文件。完全一致时可以复用后者，未找到时沿用发布路径。设置 `MICA_TEST_SERIAL=1` 时始终使用发布路径，在构建前核对清单，构建后单独检查版本。

日常检查只加载一次[文档回归](tests/readme.py)。每个 `--next` 开始下一组 unittest 检查，保留各组结果和计时。某组失败就停止后续分组。宿主按原题顺序核对结果。单份答题命令各用独立的临时目录。演练按轮核对，修正另起一批。边界、补充行和名额这三组的 38 份额外对照每组各用一个会话，保留每份脚本、输入摘要与独立答案。设置 `MICA_TEST_SERIAL=1` 可对这 38 份输入逐份启动程序。Mica 用 `same_plan` 比较 30 对长短脚本，Python 用已记录的摘要和名额独立核对计划。设置 `MICA_TEST_SERIAL=1` 时，Python 还会逐字节比较两份计划。Mica 复核编号、题目唯一性和每类脚本节省的字节数。另用 Python 独立答案核对 91 组输入。字节差额不能推算模型费用。

[计划对照](tests/readme.py)用 `check --scripts`。[固定对照](examples/contrasts.py)、短写、成对答案和排名上限用 [`run --scripts`](#一次核对和运行多份脚本) 分别取结果。[答题检查器](examples/check_answer.py)核准每份练习答案后，用 `run --inputs` 一次处理它的多份样例，文档回归另选样例逐份运行对照。19 个命令示例中，每个测试内相同的选项和退出码组合首次通过独立进程，重复时复用同一个 Python 入口，输入和输出各自独立。设置 `MICA_TEST_SERIAL=1` 时，19 个示例全部使用独立命令。使用 Python 3.12 或更高版本时，可在日常命令前设置 `MICA_TEST_DURATIONS=1`，让 `unittest` 逐项列出每组用时。

[完整题面](examples/question.py)和[短题面](examples/brief.py)在同一解释器内走各自的命令行参数解析，逐字节检查全部 40 份输出。每种选项组合另起一次进程复核。设 `MICA_TEST_SERIAL=1` 时还会用独立命令核对全部 40 份。

对 30 道[脚本题](examples/tasks.json)，宿主先核对任务编号、源码、输入摘要和独立答案。每题使用独立目录，分别用文件和 `-e` 启动两个 `run` 进程，逐字节比较输出。最多同时核对三题，按题目顺序验收。[命令行测试](src/cli_tests.rs)还会逐字段对照完整参数解析器。常用调用的测试复用命令定义，每组参数独立解析。设置 `MICA_TEST_SERIAL=1` 可逐组重新建立解析器。

常用的 `run` 调用会一次读完脚本选项、参数和核准信息。`--parts` 和 `--manifest` 都可以放在脚本前后。按顺序合并多份文件生成一份报告时用 `--parts`。即使只用 `--top-only` 取榜单，Mica 仍会先核对传入的程序摘要和输入摘要。每份输入需要独立报告时用 `--manifest`，输入摘要写在各自的条目里。同一解析器也处理 `--inputs` 数组和逐条核对输入的会话。冲突或未识别的组合交给完整解析器。两条路径沿用同一套核准与执行检查。

做[交接](examples/handoff.py)、[求和](examples/sum_cost.py)、[筛选](examples/filter_cost.py)和[短题面](examples/brief_cost.py)检查时，最多三个独立的 Python 命令与一次 Mica 扫描并行。交接和[指定键求和](examples/named_sum.py)使用[报告原文](#原样转交完整报告)在会话中核对字节和摘要。交接中的错误行和每类原始输入仍逐次启动独立进程。设置 `MICA_TEST_SERIAL=1` 时，脚本题和这些对照都依次运行，每份报告用独立命令取得。

另用 Python 独立答案逐字节核对 91 份输入的[排名回复](#在会话中保留排名和组数)，包括任务编号和达标组数。30 道原题都保留独立的 `--top-only` 调用。设置 `MICA_TEST_SERIAL=1` 时，91 份输入全部逐份独立调用完整报告和只取名单两条命令。

[验收](tests/acceptance.py)前三组和一组[期限检查](tests/scheduling.py)在四个进程中并行。过期检查仍实际等待。每个验收解释器先执行一次 `init`，后续各项把空库原始字节写入各自的新临时目录。用例之间不共享运行中的数据库。宿主按清单顺序打印结果，四组都结束后再运行包含自有工作线程的最后一组。任一组失败，整轮检查就失败。在日常命令前设置 `MICA_TEST_SERIAL=1`，可让五组依次运行并逐项执行 `init`。各项用时可能重叠，比较实际等待时间请计量整条命令。

在 macOS 上，日常验收每次启动本地 Mica 命令和标准输入输出会话前，都检查当前进程是否只有一个线程、标准输入输出及错误流以外是否还有可继承的文件描述符。确认单线程且没有额外描述符要关闭时，Python 可以用 `posix_spawn` 启动。无法确认时和串行对照均沿用 Python 默认处理。每条命令仍在独立进程中运行。

末组部分用例要比较多份本地报告或选列结果。每个这样的用例在第一次比较时打开自己的[会话](#逐次发送独立输入)，每次发送新编号、脚本、输入和输入摘要，取得原始输出字节再比较。删除用例的临时目录前先关闭会话。命令行选项、拒交和重启检查仍单独调用。设置 `MICA_TEST_SERIAL=1` 可让这些比较为每份输入分别启动 `run -e`。

缺字段检查使用[短会话](#逐次发送独立输入)，每种字段用途另选一例独立核对命令的退出状态和诊断。设置 `MICA_TEST_SERIAL=1` 可把每条诊断都与独立调用对照。

整数检查按两种整数输出格式各开一次会话，逐字节核对选列结果。每种写法保留一次独立核对。有 Node.js 时，末组验收只加载一次 [JavaScript 断言](tests/handoff.mjs)，每次通过标准输入输出传递固定函数名和新的 JSON 数据。设置 `MICA_TEST_SERIAL=1` 可用独立命令复核全部 32 份选列，并逐次启动 Node.js。

**专项验收单独选择。** 其中包括本地 Unix 套接字、测试子进程异常退出、文件大小限制、数据库分配失败、多客户端争用和基准测量。请先审阅测试内容，并使用获准的隔离环境。日常命令不会运行这些项目。直接执行单个 Python 测试文件可能运行其中全部用例。

保存专项验收报告时，本地脚本的参数为 `--extended source NEW_REPORT_DIR`，[Linux 严格验收脚本](scripts/cloud.sh)的参数为 `--extended NEW_REPORT_DIR source`。两者都要求显式选择专项模式并指定新目录。Linux 验收要求宿主机支持 Unix 套接字，会保留平台信息和校验清单，并[核对测量结果](scripts/summarize.py)与本次程序是否一致。日常检查通过时，专项结果仍须单独列出。

| 平台 | v0.23.0 的验证状态 |
| --- | --- |
| macOS arm64 · Rust 1.92 | 已验证 CLI、MCP 标准输入输出和正常重启。本版未重跑专项验收。 |
| Linux x86_64 · musl | Linux 原生运行及云端验收仍待完成。 |

## 使用与维护

### 批量提交

沿用前面准备好的两个文件，把任务写成一个 JSON 数组。命令行的 `--script` 接受**脚本文件路径**。

```sh
printf '%s\n' '[{"id":"a","input":"ci.jsonl"},{"id":"b","input":"run.jsonl"}]' > "$MICA_HOME/jobs.json"
mica_demo batch "$MICA_HOME/jobs.json" --workers 2
mica_demo status
```

**同一批内，每个文件名只扫描一次。** 一批任务使用同一个脚本，文件名完全相同时复用扫描结果。文件名不同，即便内容相同也分别扫描。各任务独立保存请求编号、截止时间、摘要和结论。回执按清单顺序返回，下个批次会重新读取文件。

每个新增任务独立提交。有任务失败时，`batch` 以状态码 `2` 退出，逐项返回错误。修复后可重试整份清单，已成功且未变更的任务会返回 `created: false`。复用同一个任务号时，输入文件名、文件内容、脚本源码、参数和回复期限都要相同。参数顺序可以改变，名称和值按原文核对。即使结果相同，把 `k=1` 改成 `k=01` 也要使用新的任务号。

同一工作目录下的进程共享四个[扫描槽](src/slots.rs)。批任务拿到一部分名额即可启动。`worker_limit` 是初始分配数，多余的名额在开始扫描前就会释放。`scan_workers` 表示实际参与扫描的线程数。只有一个文件名时，调用线程负责扫描，记作一个扫描线程，在保存任务前释放扫描槽。`input_scans` 是尝试扫描的次数，含失败。全部占满时默认等待五秒。全局选项 `--slot-wait-ms 0` 可以让调用方立即获知失败，最长可设为 60,000 毫秒。等待回复的任务不占扫描槽。其他工作目录、客户端进程和模型请求的资源开销需另计。

### 状态与恢复

| 状态 | 可以执行的操作 |
| --- | --- |
| `waiting` | 用 `show ID` 读取证据。调用 `resolve ID REQUEST [ANSWER]` 或 `cancel ID REQUEST`。省略答案时从标准输入读取。可[核对答复所依据的报告](#核对答复所依据的报告)。 |
| `done` | 查看结果。逐字节重复已提交的答案会返回 `committed: false`。 |
| `cancelled` | 查看证据或重复取消。迟到的回复会被拒绝。 |
| `expired` | 查看证据。重新尝试需要新的任务号。 |

**重试回复。** 任务一旦结束，`resolve` 和 `cancel` 通过一次只读查询核对请求编号、状态和答案原文。完全一致时返回 `committed: false`，改写答案或改变决定都会被拒绝。对于仍在等待的任务，写事务先检查是否过期，只更新请求编号匹配且仍处于等待状态的记录。如果状态已改变，Mica 会重新核对已保存的结果。

`submit` 与 `batch` 支持 `--ttl-seconds 1..604800`。省略时可以一直等待。重复提交不会延长原来的期限。超时后，后续操作会检查时间并记录过期状态。`show` 中的 `expires_at_ms` 为 Unix 毫秒时间戳或 `null`。过期无法撤回已发给外部服务的请求。

### 资源限制与信任边界

每个可信操作者使用独立的本地私有目录。CLI 默认使用 `.mica`。将数据库、锁文件和 `inputs/` 保存在同一个本地文件系统上。扫描期间不要改动输入和 `.scan-*.lock` 文件。请求编号只负责关联任务和回复，访问控制依赖文件系统权限。

| 资源 | 当前上限 |
| --- | --- |
| 任务号及输入文件名 | 1–80 个 ASCII 字符。首位为字母或数字，后续还可包含 `.`、`_` 或 `-`。清单及持久化任务的输入文件必须使用单层 `.jsonl` 文件名，禁止符号链接和多重硬链接。 |
| 输入 | 32 MiB、500,000 行，单行含换行符最多 16 KiB，匹配的分组键最多 2,048 种，连续失败按同时保留的分组计 |
| 扫描 | 30 秒，逐行检查。操作系统的阻塞读取可能更久。 |
| 脚本 / 摘要 / 回复 | 4 KiB / 8 KiB / 4 KiB |
| `run --manifest` | 1–100 个不同编号，清单最多 256 KiB，占用一个扫描槽。每个文件独立计算扫描限额。 |
| `run --inputs` | 1–100 个不同编号，含 JSONL 字符串在内最多 256 KiB，占用一个扫描槽。每份输入独立计算扫描限额。 |
| `run --session` | 1–100 个不同编号，每条请求含末尾换行最多 256 KiB。每次请求占一个扫描槽。 |
| `check --scripts`、`run --scripts` | 1–100 个不同编号，整个数组最多 256 KiB。运行时占一个扫描槽，每份摘要分别计入大小限制。 |
| 持久化批任务 | CLI 清单最多 256 KiB，每批 1–1,000 项。MCP 每帧 1–100 项。两者均允许 1–4 个扫描线程。 |
| 工作目录 | 10,000 条任务，主数据库最多 8,192 页，每个目录的输入文件总预算默认为 256 MiB |
| MCP | 入站单帧 64 KiB。`serve` 使用标准输入输出。`daemon` 在工作目录的 `mica.sock` 上同时处理最多四个 Unix 会话。 |

Mica 尚未提供操作系统级沙箱、多租户隔离、总内存和整个目录容量的硬性配额。分组键、测试标识和模型答案都应视为不可信数据。给模型传递摘要前，先排除敏感字段。

### 磁盘预算

**队列清空后，磁盘上还留着什么？** 按快速上手构建后，运行 `python3 examples/retention.py`。[示例](examples/retention.py)用六行报告创建 100 个任务，保存 37 份回复，正常关闭会话，再重放全部 100 份。每份回复都是“缓存超时”，占 12 个 UTF-8 字节。[这次实测](evidence/retention.json)中，每份回复只计入一次。

| 已保存回复数 | 等待中的摘要（字节） | 全部摘要（字节） | 回复（字节） | 主数据库（字节） |
| ---: | ---: | ---: | ---: | ---: |
| 0 | 27,200 | 27,200 | 0 | 86,016 |
| 37 | 17,136 | 27,200 | 444 | 90,112 |
| 100 | 0 | 27,200 | 1,200 | 94,208 |

`status` 和 `mica_status` 的 `retained_summary_bytes` 统计**所有任务**保存的摘要，包括已取消和已过期的任务。`waiting_summary_bytes` 只计算其中仍在等待回复的部分。`retained_answer_bytes` 按回复原文计量，排除 JSON 转义开销。主数据库 `db_bytes` 已包含这些内容，还包括元数据、索引和空闲空间。相加会重复计算。

全部答复后，用 `mica_show` 逐个读取 100 个已知任务号，传输了 **71,488 字节**。只查总量时，调用一次 `mica_status` 传输了 **737 字节**，旧版 v0.6.0 为 673 字节。三个阶段的汇总结果都与逐条读取一致。测量在 macOS arm64 上进行，统计 MCP 标准输入输出的请求和响应，包含换行，排除初始化、创建任务和提交回复。模型费用仍待实测。

`quota` 可以查看或修改指定工作目录的配额。下面的命令只操作前面演示用的临时目录。MCP 客户端可以通过 `mica_status` 的 `storage` 字段查看用量，修改配额和回收文件仅开放给本地命令行。

```sh
mica_demo quota
mica_demo quota --input-bytes 67108864 --db-pages 4096
mica_demo status
```

- **输入文件。** 统计 `inputs/` 顶层所有普通文件的逻辑字节数。JUnit 导入器在写每行前检查余额。外部复制文件可能使目录超额，此时拒绝新的扫描和批任务。只要 SQLite 仍有空间，已存在的任务就可以查看并提交结论。
- **主数据库。** `--db-pages` 最小为当前页数，最大为 8,192。换算容量前先查看 `db_page_bytes`。运行中的服务会在写入前重新读取上限。若分配空间失败，回复仍为待提交状态。可以在允许范围内提高上限或恢复可用空间，然后用原请求号重试相同答案。
- **统计范围。** `tracked_bytes` 合计输入、主数据库和采样时可见的 SQLite 辅助文件。瞬时快照可能漏掉日志峰值。子目录、其他文件、文件系统额外开销和其他程序另计，请给回滚日志留出空间。输入预算可设为 0 至 1 TiB。
- **维护。** 导入、修改配额和回收文件期间独占输入目录。若返回 `inputs busy`，请待扫描或维护完成后重试。运行中不要删除 `.inputs.lock`。

等使用同一文件名的任务都结束后，运行 `mica_demo prune-input ci.jsonl` 预览可回收的字节数和 SHA-256 摘要。前面的批处理会留下等待中的任务 `a`，请先完成或取消它。只有 `prune-input NAME --apply DIGEST` 才会删除文件。程序会重新核对当前文件和一条已终结任务保存的内容摘要。答案和去重记录都会保留。如果还要重新扫描，请事先独立备份输入。维护期间不要替换文件。

[查看存储实现](src/storage.rs) · [故障测试](tests/storage.py) · [数据库写满实验](scripts/storage_trial.py)

**从 v0.1.0 或 v0.2.0 升级。** 请先关闭所有客户端，备份整个目录。v0.23.0 的持久化命令首次打开旧库时会迁移到格式 3。若需退回旧格式，请恢复备份。已发布的 v0.3.0 到 v0.23.0 使用格式 3。开发版[保存多文件任务](#多份文件合计一次)至少需要格式 4，[等待位置答复](#按名单位置答复)需要格式 5。已保存的摘要保留原有字段。若需更换排序，请保留或找回输入文件，并用新任务号提交。旧记录没有输入内容摘要，仅凭这类记录无法回收文件。详见[从 v0.2.0 升到 v0.3.1 的实测结果](evidence/upgrade-03.json)和[验证脚本](scripts/check_upgrade.py)。归档时建议先验证完整备份，再启用新的工作目录。

## 路线图

希望 Agent 能写出几行开发者一眼就能核对的脚本。每个新操作都应当用同一套规则解决多种日常问题。先找出已有结果答不了的问题，再与简单的流式脚本对照。

- [x] 用带类型检查的字段选择器筛选、计数、分组求和。
- [x] 在 [30 道小题](examples/tasks.json)中核对独立答案，保留 CI 场景验证流式处理、等待和重放。
- [x] 每题使用两份输入，记录[哪些结果字段能区分相近的脚本](evidence/contrasts.json)。
- [x] 比较两份构建清单时，按路径核对前后大小、检查重复路径和计算增量仍要由宿主完成。保留直接函数。
- [x] 决定优先重跑仍失败的测试，还是补跑一直被跳过的测试。直接函数一遍就能跟踪两种状态。Mica 仍需宿主判断，有时还得再读一遍，保留直接函数。
- [x] 用 98 份公开输入演练判题和记账，保留首次结果和修正，缺失的费用记为未知。
- [ ] 用独立编写、未参与开发的任务对照 Mica、Python 和 jq。固定模型、题意、原始输入与工具权限，每题最多修正一次。记录首次与最终正确率、生成 Token、总耗时和每个正确结果的费用，计入说明、反馈与失败尝试。
- [ ] 依据实际编写错误改进诊断提示。

运行时目标是在一台 **16 GB 笔记本**上用最多四个扫描槽管理 **100 个逻辑任务**。每个持久化任务可以暂停一次。等待时只保留必要的摘要和请求编号，释放执行槽，后续进程可以恢复。整机交互体验、Linux 原生结果和获授权负载的表现仍需验证。

## 参与公开开发

建议先读[重启演示](examples/replay.py)和[贡献指南](CONTRIBUTING.md)。试试这份[只有十一行的报告](examples/rare-failure.jsonl)。能找出那条耗时 8,000 毫秒、却没进前五名的失败记录吗？欢迎展示摘要能回答哪些问题，以及它漏掉了哪些证据。请勿在公开样例里放入真实报告、凭据或本地数据库。

[第三方声明](THIRD_PARTY_NOTICES.txt)列出了构建所用的 Cargo 依赖和内置 SQLite。变更依赖后，可运行[生成脚本](scripts/notices.py)更新声明。

## 许可证

Copyright 2026 Mica contributors. Mica 采用 [Apache License 2.0](LICENSE)。第三方组件保留各自的许可条款。

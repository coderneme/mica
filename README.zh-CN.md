[English](README.md) · **简体中文**　 / 　[快速上手](#快速上手) · [Rust](#在-rust-进程内运行) · [MCP](#接入-agent) · [完整手册](GUIDE.zh-CN.md)

# Mica

**Mica 是一门面向 AI Agent 的小型脚本语言。** 交给 Mica 几行带类型检查的脚本和一份逐行排列的 JSON 数据。它先检查脚本，读一遍输入，再返回简短的答案。数据由宿主管理，下一步也由宿主决定。

v0.23.0 · 实验阶段 · Rust 库 · 本地命令行 · MCP 标准输入输出 · [Apache-2.0](LICENSE)

**这次构建里，哪类文件最占空间？** 先保留至少 1 KiB 的文件，再按扩展名累计字节数，取前三名。

```text
jsonl.at_least(.bytes, 1024)
jsonl.sum_by(.extension, .bytes, 3)
```

```json
[{"key":"map","sum":8192},{"key":"js","sum":6144},{"key":"css","sum":1024}]
```

[原始清单](examples/files.jsonl)中，一份源码映射文件就比两份 JavaScript 脚本加起来还大。用[同一段脚本](examples/size-short.mica)试试[下一次构建](examples/files-grown.jsonl)。只有一个文件增大了 4 KiB，各类文件的数量没变，JavaScript 却以 **10,240 字节**排到了第一。

**源码开发版 · 应用模式**　从 [构建审核](examples/apps/decision/main.mica) 或 [预约簿](examples/apps/booking/main.mica) 开始。从源码构建后可使用独立的 `mica app` 入口，普通脚本和已发布版本沿用原有接口。[运行、检查和修改两个应用](docs/apps/README.zh-CN.md)。[跨应用共用模块](docs/apps/README.zh-CN.md#跨应用共用模块)。[跨请求保存预约](docs/apps/README.zh-CN.md#跨进程共用一个预约簿)，[核对新规则并定位冲突](docs/apps/README.zh-CN.md#保留预约并更换规则)。

## 快速上手

需要 Unix 终端、Rust 1.89 或更高版本、Cargo，以及编译内置 SQLite 所需的 C 编译器。首次构建要有依赖缓存或可用网络。宿主已提供 SQLite 时，可[构建更小的 CLI](GUIDE.zh-CN.md#使用系统-sqlite)。运行 Mica 无需 API 密钥。

```sh
git clone https://github.com/coderneme/mica.git
cd mica
cargo build --release --locked --bin mica
./target/release/mica run --top-only examples/size-short.mica < examples/files.jsonl
```

去掉 `--top-only` 可查看完整报告。`matched` 是命中行数，`groups` 减去 `top` 的长度就是没显示的组数。不能漏审时，可[在截榜前检查组数](GUIDE.zh-CN.md#检查达标组数)。多次决策可[在会话中保留排名和组数](GUIDE.zh-CN.md#在会话中保留排名和组数)。遇到格式错误的记录，命令会报错，不会输出部分答案。

## 运行原理

| 需要什么 | 从哪里开始 |
| --- | --- |
| 决策所需的命中数 | 用 `Program::matched` [判断慢调用是否同时产生了费用](examples/paid-check.mica) |
| 达标组数 | [先分组再筛选](GUIDE.zh-CN.md#哪些组达到复核门槛)，读取 `groups` 或 Rust 的 `Program::counts` |
| 组数没变，达标对象换了 | 筛组后[核对全部达标键](GUIDE.zh-CN.md#核对哪些组达标)，包括榜外的组 |
| 工具没变，超预算的对象换了 | 截榜前[分别核对增减名单](GUIDE.zh-CN.md#分别核对增减名单) |
| 按账户号或构建号汇总 | [按整数键分组](GUIDE.zh-CN.md#按整数键分组)，保留相邻大整数并按数值打破平局 |
| 每个项目中各工具的净用量 | [按多个字段分组](GUIDE.zh-CN.md#按多个字段分组)，逐项核对数组中的键值 |
| 全部达标组的名单 | 用 [`all`](GUIDE.zh-CN.md#交付所有达标组) 要求列全。摘要超限时停止交付 |
| 次数和净额都达标的工具 | 用 [`group_by`](GUIDE.zh-CN.md#同一组的次数和合计) 核对两项，用 [`count_if`](GUIDE.zh-CN.md#只数扣款但保留退款) 只数扣款并保留退款 |
| 哪个工具的单笔扣费最高 | 用 [`max_by(.tool, .units, 1)`](GUIDE.zh-CN.md#按组内最大值排名) 保留单笔峰值，即使事后全额退款也能找到它 |
| 单次平均耗时最长的阶段 | 用 [`.mean`](GUIDE.zh-CN.md#按平均值排名) 精确比较平均值，保留合计和次数供复核 |
| 用上次的均值筛组 | 用 [`ratio($sum, $count)`](GUIDE.zh-CN.md#用上次的平均值作门槛) 传入合计和次数。用 [`above`](GUIDE.zh-CN.md#只复核严格超过基准的组) 排除刚好相等的组 |
| 每个工具有自己的配额 | 明细已有配额列时用 [`per_group(.budget)`](GUIDE.zh-CN.md#每组有自己的门槛)。配额单独交付时用 [`per_group($budget)`](GUIDE.zh-CN.md#按完整键对照上期报告) 按键匹配后排名 |
| 上期报告的指标和筛选条件一致吗 | 用 [`same_metric($prior)`](GUIDE.zh-CN.md#核对两期指标和筛选条件) 在读取本期数据前检查。已保存的基准可[按回执绑定](GUIDE.zh-CN.md#按回执绑定已保存的基准) |
| 同一日志里有两次构建 | 用 [`same_metric(.build == $old: int)`](GUIDE.zh-CN.md#一次扫描比较两期明细) 一次扫描比较两期合计 |
| 慢用例都恢复了，还是本次漏报 | [先配对再筛行](GUIDE.zh-CN.md#先配对再筛行)，确认同一批对象后再判断零命中 |
| 比较同一批文件的体积变化 | 用 [`jsonl.require_pairs(.path: text)`](GUIDE.zh-CN.md#核对两期是否是同一批对象) 检查路径，再按扩展名排名 |
| 哪些工具的用量增加或减少最多 | [`changes(.sum, same_metric(.period == "old"))`](GUIDE.zh-CN.md#同时找出增加和减少最多的组) 一次扫描分别排名，返回精确的有符号差额。加上 [`"overall"`](GUIDE.zh-CN.md#对照全部合格组) 可核对截榜前的整体变化 |
| 哪些组进入或退出了名单 | 在 `changes` 中加 [`"union"`](GUIDE.zh-CN.md#比较进入和退出名单的组)，分别看两期都有、仅本期有和仅上期有的组对总变化的贡献 |
| 哪个工具超出配额最多 | 用 [`excess(.sum)`](GUIDE.zh-CN.md#按超出门槛的差额排名) 按净用量减去各自配额的差额排名，可[同时限制本期最低用量](GUIDE.zh-CN.md#同一指标同时检查统一门槛和各组基准) |
| 哪组文件比上期增长最快 | 用 [`growth_rate(.sum)`](GUIDE.zh-CN.md#按增长率排名) 排名，可[同时限制增加量和增长率](GUIDE.zh-CN.md#同时限制增加量和增长率) |
| 有没有工具的净用量占比超过一半 | 用 [`share(.sum)`](GUIDE.zh-CN.md#一组占总量的多少) 在排名前对照全部工具的净用量 |
| 哪个节点的流量最大且不超过全网的 10% | [按份额上限选择灰度组](GUIDE.zh-CN.md#按份额上限选择灰度组)，先用 `at_most(share(.sum), ratio(1, 10))` 筛组 |
| 多个节点同时灰度，合计能否控制在 10% 以内 | 用 [`share(top(.sum))`](GUIDE.zh-CN.md#检查整份名单的总量) 核对最终名单，超限时停止交付 |
| 哪个阶段慢调用占比最高 | 用 `indicator(.duration_ms >= 50)` [按占比排名](GUIDE.zh-CN.md#按命中占比排名)，也可[逐次比较时限](GUIDE.zh-CN.md#每次调用都有自己的时限) |
| 预算内最大的组 | 在截取名单前用 [`at_most` 或 `below`](GUIDE.zh-CN.md#按组筛选上限) 筛选合计、次数或精确均值，也可[按各组预算或上期表现筛选](GUIDE.zh-CN.md#每组有自己的上限) |
| 哪个工具有足够余量接新任务 | 用 [`headroom(.sum)`](GUIDE.zh-CN.md#按剩余额度排名) 按预算减去净用量排名，先排除放不下任务的工具 |
| 失败率最低的线路 | 用 [`asc(.mean)`](GUIDE.zh-CN.md#按最低值排名) 精确比较失败率，也可单独指定第二项的排序方向 |
| 次数相同时优先复核合计更高的组 | 在截取名单前[按两项排序](GUIDE.zh-CN.md#按两项排序)，[长调用可以换行](GUIDE.zh-CN.md#长调用换行) |
| 所有并列第一的组都要复核 | 在名额位置写 [`with_ties(1)`](GUIDE.zh-CN.md#保留末位并列组)，完整交付并列名单 |
| 只有单独领先才送审 | 用 [`reject_split_ties(1)`](GUIDE.zh-CN.md#固定名额遇到并列时停止) 防止按键名决定复核对象 |
| 分别查出扣款最多次和净用量最高的工具 | 用 [`separate`](GUIDE.zh-CN.md#分别按次数和合计排名) 读一次明细，返回两份名单 |
| 两份排名共用名额，每个工具只审一次 | [`merged(2)`](GUIDE.zh-CN.md#两份排名共用复核名额) 最多交付两个不同工具，保留两榜位置 |
| 同一工具的扣款和退款分散在多份文件 | 用 [`run --parts`](GUIDE.zh-CN.md#多份文件合计一次) 读完所有明细再筛组和排名 |
| 比较每次运行的第一名 | 用 [`run --inputs`](GUIDE.zh-CN.md#从内存交付多份独立报告) 传入 JSONL 原文，逐份排名并保留大整数精度 |
| 对照不同脚本或参数 | 用 `--scripts` [一次核对和运行多份脚本](GUIDE.zh-CN.md#一次核对和运行多份脚本)，有一项失败就停止整批交付 |
| 确认转来的整批结果对应原定输入和程序 | 给 `run --inputs` 或 `run --scripts` 加 `--receipts`，[核对整批回执](GUIDE.zh-CN.md#核对整批回执)后再读取各项 |
| 读完结果再决定下一份输入 | 用 `run --session` [复用一个本地进程](GUIDE.zh-CN.md#逐次发送独立输入)。转交时加 `--receipts`，核对编号和摘要。要保留报告原文字节可加 [`--summary-text`](GUIDE.zh-CN.md#原样转交完整报告) |
| 转发选列结果时保留精确构建号 | [在会话中开启选列](GUIDE.zh-CN.md#在会话中转交选列结果)，原样传递 `jsonl` 字符串 |
| 只拿到了各段的完整合计与次数 | [联查两份脚本](GUIDE.zh-CN.md#检查分段汇总的交接)，可[保留原分组字段](GUIDE.zh-CN.md#保留原分组字段)，再用 [`totals(.sum, .count)`](GUIDE.zh-CN.md#合并分段汇总) 计算整体均值或占比 |
| 同一规则换门槛或名称 | [用 `--arg` 传值](GUIDE.zh-CN.md#给同一份脚本传入不同的值)，Rust 可复用 `Template` |
| 保持输入顺序的明细 | 用 `jsonl.select` [选出文件路径和大小](examples/paths.mica) |
| 区分零命中和未收到完整清单 | 在选列和读取时加 [`"counted"`](GUIDE.zh-CN.md#确认清单已交付完毕)，逐份核对末尾记录数 |
| 两段脚本交接记录 | 用 [`check --from-select`](GUIDE.zh-CN.md#检查两段脚本之间的交接) 核对两端，加 [`--preserve-matches`](GUIDE.zh-CN.md#防止上游筛掉下游需要的行) 检查上游是否可能漏掉所需记录 |
| 发现检查后改动的规则或参数 | 用 [`check --pin`](GUIDE.zh-CN.md#运行宿主核准的程序) 取得摘要，执行时核对 |
| 提交回执丢失，原文件又已更新 | [提交前记录请求编号](GUIDE.zh-CN.md#提交前记录请求编号)，用 `show --request` 核对已保存的任务 |
| 转发后发现漏行或漏文件 | 用 [`--input-sha256`](GUIDE.zh-CN.md#核对宿主批准的输入) 核对单份输入或[整份文件清单](GUIDE.zh-CN.md#核对整份文件清单) |
| 文件路径或扣款事件重复时停止 | 在筛选前[声明唯一标识](GUIDE.zh-CN.md#声明唯一标识) |
| 两次构建是否都测了指定文件 | 用[独立清单](GUIDE.zh-CN.md#核对预先批准的标识清单)查出两边一起漏掉或换掉的文件 |
| 只看指定账期或构建编号 | 用 `jsonl.equals` [精确匹配整数](GUIDE.zh-CN.md#精确匹配整数) |
| 区分文件未超限和清单漏报文件 | 在筛选前[要求输入中有指定记录](GUIDE.zh-CN.md#要求输入中有指定记录) |
| 宿主只能接收限定范围的整数 | 用 [`jsonl.require_range`](GUIDE.zh-CN.md#交付前检查整数范围) 检查每行的值或每组的最终合计 |
| 来源编号连续，交付时可能漏记或重记 | [核对每个编号恰好出现一次](GUIDE.zh-CN.md#核对连续编号)，分开汇总时再[核对分段编号](GUIDE.zh-CN.md#核对分段编号) |
| 每段的慢调用数不能超过本段总次数 | 合并前用 [`jsonl.require_range(.slow, 0, .calls)`](GUIDE.zh-CN.md#用同一行的列限定范围) 逐行检查 |
| 和 JavaScript 交换大整数 | 用 [`--quote-wide-ints`](GUIDE.zh-CN.md#跨语言交付大整数) 输出，用 [`jsonl.read("quote_wide")`](GUIDE.zh-CN.md#读回宿主转发的大整数) 读回。转发时可[按原选列核对改写后的值](GUIDE.zh-CN.md#重新排版后核对选列值) |
| 重启后仍要按准确的编号和合计派单 | 在 [`report` 中声明 `"quote_wide"`](GUIDE.zh-CN.md#重启后保留大整数) 让保存的报告保留精度 |
| 批准改写后的规则 | 先用 `check --same-plan` [核对完整计划](GUIDE.zh-CN.md#按可信脚本核对改写结果)，再固定候选程序。用 `--same-arg` [独立绑定可信参数](GUIDE.zh-CN.md#独立绑定可信参数)。两段脚本交接时加 `--from-same-plan` [同时核对上游](GUIDE.zh-CN.md#核对交接双方的计划) |
| 读数据前发现字段错误 | 用 [`check --fields` 或 `mica_check`](GUIDE.zh-CN.md#在提交前检查字段) 核对字段，Rust 用 [`Program::compile_for`](examples/field_check.rs) |
| 稍后才能答复的请求 | 可[给短写查询加一行](GUIDE.zh-CN.md#用短写查询提交复核)，用 `submit` [保存审核请求](examples/review.mica)，用 `resolve` [核对报告和来源](GUIDE.zh-CN.md#核对答复所依据的报告)，也可[用确认回执省去再次读取](GUIDE.zh-CN.md#用确认回执省去再次读取) |
| 避免抄错账号或组合键 | 可[按名单位置答复](GUIDE.zh-CN.md#按名单位置答复)，也可[按字段名和键值选择条目](GUIDE.zh-CN.md#按字段名和键值选择条目)。提交前检查所选条目的[合计、份额](GUIDE.zh-CN.md#限制最终选中的条目)或[合并均值](GUIDE.zh-CN.md#检查整份名单或所选条目的均值)。 |

Agent 需要临时修改数据处理规则时，可以把脚本交给 Mica。如果宿主已有解析好的记录和接受阈值的函数，[直接传参更简单](GUIDE.zh-CN.md#需要让-agent-重写规则吗)。

## 在 Rust 进程内运行

在宿主的 Cargo.toml 中指定本地源码路径。Cargo 包名仍为 `mica-runtime`，已有的 `mica_runtime` 导入继续有效。

```toml
[dependencies]
mica = { package = "mica-runtime", path = "../mica", default-features = false }
```

这样构建库时可以省去命令行解析器和随附的 SQLite。默认构建仍包含 CLI 和 MCP 服务。下面的规则编译一次，先后检查两次构建。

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

[嵌入指南](GUIDE.zh-CN.md#在-rust-进程内运行) · [可运行的 Rust 示例](examples/decision.rs) · [编译器](src/plan.rs)

## 接入 Agent

只需要一次计算时，用 `mica run` 或 Rust 库。需要等人或模型回复时，可以通过 [MCP 标准输入输出](GUIDE.zh-CN.md#接入-agent)提交任务。等待期间释放扫描槽，Mica 保存摘要和请求编号。宿主决定是请人判断、应用规则，还是调用模型。

![正常重启后，37 份已存回复仍在，63 个任务继续等待。](docs/assets/restart.svg)

[本地重放演示](examples/replay.py)中，宿主正常重启后重发全部 100 份回复。Mica 提交了剩余 63 份，[本地重复提交为零](evidence/replay.txt)。外部动作仍由宿主管理。

## 性能实测

[30 道公开练习](examples/tasks.json)有手写答案和[独立核对](tests/readme.py)。Agent 首次写对的比例和模型费用节省尚未实测。[查看与 Python、jq 的对照](GUIDE.zh-CN.md#性能实测)。

## 路线图

同一个 Agent 用 Mica 交付正确答案，成本能比用 Python 或 jq 更低吗？[路线图](GUIDE.zh-CN.md#路线图)列出了独立题目、首次正确率和重试总成本的评测方法。你也可以[贡献一个反例](CONTRIBUTING.md#参与开发)，展示看起来合理的脚本如何给出错误答案。

[语言与运行时手册](GUIDE.zh-CN.md) · [使用边界](GUIDE.zh-CN.md#资源限制与信任边界) · [磁盘预算](GUIDE.zh-CN.md#磁盘预算) · [第三方声明](THIRD_PARTY_NOTICES.txt)

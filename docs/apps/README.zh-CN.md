# 用 Mica 维护一个应用

[English](README.md) · [验证记录](report.md) · [开发取舍](design.md)

此分支基于 0.23.0，应用模式尚未发布。请在本分支的干净检出目录运行，准备 Rust 1.89 以上版本、缓存的 Cargo 依赖、C 编译器和 Python 3.10 以上版本。需要首次下载依赖时，在允许联网的环境先完成依赖准备。下面两次 `run` 分别返回复核决定和预约事件。

```sh
export CARGO_BUILD_JOBS=4 RUST_TEST_THREADS=4 CARGO_NET_OFFLINE=true
cargo build --locked --release --bin mica
m=./target/release/mica
d=examples/apps/decision/main.mica
b=examples/apps/booking/main.mica
$m app check "$d" --allow stdin
printf '%s\n' '{"minimum":8192,"jsonl":"{\"extension\":\"js\",\"bytes\":8192}\n"}' | $m app run "$d" --allow stdin
$m app check "$b" --allow stdin
printf '%s\n' '{"gap":15,"ops":[{"op":"book","room":"A","id":"a","start":60,"end":90},{"op":"book","room":"A","id":"b","start":104,"end":120},{"op":"get","id":"b"}]}' | $m app run "$b" --allow stdin
$m app context "$b" conflicts
$m app context "$b" conflicts --expand
$m app impact "$b" conflicts
$m app test "$b"
$m app test "$d"
```

```json
{"decision":"review"}
```

```json
{"active":["a"],"events":["booked","conflict","missing"]}
```

## 两个可以修改的入口

[构建审核](../../examples/apps/decision/main.mica) 接收一个 JSON 对象。`minimum` 是非负整数，`jsonl` 是逐行 JSON 的原文字符串。应用决定空流放行。非空流由现有同步统计引擎读一次，所有行的字节数必须非负。只数扩展名为 js 且大小至少等于门槛的文件。`review_limit` 是正整数，省略时为 1。零命中放行，命中数在上限内复核，超过才拆分。损坏末行不会交付前面几行的结果。

[预约簿入口](../../examples/apps/booking/main.mica) 每次从空状态开始，顺序执行 `ops`。在 [规则](../../examples/apps/booking/rules.mica) 中修改冲突条件，在 [状态](../../examples/apps/booking/state.mica) 中修改预约、查询和取消。`book` 需要非空 ASCII 房间和 ID，分钟满足 `0 ≤ start < end ≤ 1440`。区间左闭右开。先拒绝无效区间，再核对全局活跃 ID，最后检查同房间冲突。`gap` 为整批非负整数，默认 0，相隔恰好等于下限时允许。`get` 和 `cancel` 仅需操作名和 ID。取消后 ID 和时段均可复用。按操作返回事件，最后按 ID 升序输出活跃名单。非法区间作为一次失败事件继续处理，错误输入类型、空 ID 或未知操作拒绝整个请求。

## 如何修改

- 一份应用以 `main.mica` 为根，同层文件用 `import rules;` 直接引入。模块共享唯一符号名。记录名首字母大写。`record` 声明具名字段，支持标量默认值。`int` 是有溢出检查的有符号 64 位整数，另有 `bool`、`text`、`[T]`。更深集合用记录包装。JSON 记录拒绝多余字段、重复字段及缺少的必填字段。
- `fn` 声明参数和返回类型。`let` 带类型，赋值只更新局部值。`if`、`else` 分支和 `for x in xs` 遍历使用块作用域。遍历使用开始时的列表。运算支持整数加减乘、比较、相等、短路逻辑和取反。`append` 产生新列表，`sorted` 对文本列表升序排列，`ascii` 检查字符范围。`matched` 接收原始文本、字面量查询和整数字段记录。模板在检查期解析，运行期绑定实参、核验每行。`recover(expr, fallback)` 仅捕获 `fail` 的显式拒绝。权限、扫描、预算和溢出错误继续终止。
- `app check` 检查入口、导入模块和可选的 `tests.mica`，不执行业务或读取 stdin。`app run` 只加载入口及其导入。`app test` 在同一个预算内执行所有返回布尔值的 `test`，不读取请求。应用错误非零退出，stdout 为空，stderr 输出一份带错误码、阶段、文件、行列、原因和修正建议的 JSON。命令行参数格式错误仍由 CLI 报告。
- `context` 给出签名、直接依赖、调用者和传递影响的测试。`--expand` 展开所选定义。`impact` 采用同一依赖图。静态类型检查失败时，错误对象带 `impact` 并扩大范围。解析失败或输出截断时按 `incomplete` 提示复核全部。修复后始终跑完整测试。没有按选择性测试结果放行的机制。

## 授权、上限和重放

`needs stdin;` 只作声明。宿主在检查和执行时分别授予 `--allow stdin`。可读取的应用源码由宿主选择，导入只接受同层常规文件。部署时固定并保护源码目录。应用只能计算值，不能读写文件、访问网络、启动进程、调用模型或修改持久任务。旧 CLI、嵌入库、MCP 沿用原入口。显式传入 `--quote-wide-ints` 可将超宽输出整数写成十进制字符串。

| 选项 | 默认 | 硬上限 |
| --- | ---: | ---: |
| `--source-bytes` | 65,536 | 131,072 |
| `--input-bytes` | 1,048,576 | 4,194,304 |
| `--output-bytes` | 65,536 | 1,048,576 |
| `--depth` | 24 | 32 |
| `--steps` | 200,000 | 1,000,000 |

边界包含等号。源码计入全部已载入模块，输入包含空白，成功输出计入末尾换行。诊断单独走 stderr。调用深度包含入口。语句、表达式和每轮遍历消耗步数。`app profile` 与 `run` 一样执行业务，附带实际步数、峰值调用深度和输入、源码字节数。最多 32 个模块，另有解析嵌套、求值栈、值深度和 64 MiB 累计值处理与扫描工作量约束。这些逻辑预算不承诺物理进程内存或墙钟上限。现有 JSONL 引擎仍执行自己的限制。

固定二进制、全部模块、输入字节、授权、编码和限额即可重放。应用没有外部答复或写入，所有状态随调用结束释放。若宿主使用已有答复，只传入核准过的原件。持久化、去重、并发冲突、外部事务及重放时禁止重复写入由宿主负责。当前预约簿适合小型单批计算，每次预约会扫描活跃列表。

## 离线对照与后续

`python3 tests/apps/replay.py` 重放两版 Mica、应用测试和同输入的两版 Python。`python3 tests/apps/e2e.py` 另测权限、错误和预算。`python3 tests/apps/score.py` 显示目前缺失的 Agent 指标。[计量办法](evaluation.md) 单列真实变更总成本。公开用例只做回归。

下一步先让两个独立请求争用同一时段，验证宿主事务和重放，再考虑本地服务、显式授权的包接口、跨模块十次盲改以及不指定语言时的自主选择率。

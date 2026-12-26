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

## 快速上手

需要 Unix 终端、Rust 1.89 或更高版本、Cargo，以及编译内置 SQLite 所需的 C 编译器。首次构建要有依赖缓存或可用网络。运行 Mica 无需 API 密钥。

```sh
git clone https://github.com/coderneme/mica.git
cd mica
cargo build --release --locked --bin mica
./target/release/mica run --top-only examples/size-short.mica < examples/files.jsonl
```

去掉 `--top-only` 可查看完整报告。`matched` 是命中行数，`groups` 减去 `top` 的长度就是没显示的组数。遇到格式错误的记录，命令会报错，不会输出部分答案。

## 运行原理

| 需要什么 | 从哪里开始 |
| --- | --- |
| 决策所需的命中数 | 用 `Program::matched` [判断慢调用是否同时产生了费用](examples/paid-check.mica) |
| 保持输入顺序的明细 | 用 `jsonl.select` [选出文件路径和大小](examples/paths.mica) |
| 打开日志前就发现字段错误 | 用 `Program::compile_for` [对照宿主声明的字段名和类型](examples/field_check.rs) |
| 稍后才能答复的请求 | 用 `submit` [保存审核请求](examples/review.mica)，再用 `resolve` 恢复 |

Agent 需要临时修改数据处理规则时，可以把脚本交给 Mica。如果宿主已有解析好的记录和接受阈值的函数，[直接传参更简单](GUIDE.zh-CN.md#需要让-agent-重写规则吗)。

## 在 Rust 进程内运行

在宿主的 Cargo.toml 中指定本地源码路径。Cargo 包名仍为 `mica-runtime`，已有的 `mica_runtime` 导入继续有效。

```toml
[dependencies]
mica = { package = "mica-runtime", path = "../mica" }
```

编译一次，先后检查两次构建。整个过程无需启动子进程或打开任务数据库。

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

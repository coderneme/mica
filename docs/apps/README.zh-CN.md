# 用 Mica 维护一个应用

[English](README.md) · [验证记录](report.md) · [开发取舍](design.md)

应用模式仅在源码开发版提供，尚未发布。请在干净检出目录运行，准备 Rust 1.89 以上版本、缓存的 Cargo 依赖、C 编译器和 Python 3.10 以上版本。需要首次下载依赖时，在允许联网的环境先完成依赖准备。下面两次 `run` 分别返回复核决定和预约事件。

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

- 一份应用以 `main.mica` 为根，默认情况下，同层文件用 `import rules;` 直接引入。模块共享唯一符号名。记录名首字母大写。`record` 声明具名字段，支持标量默认值。`int` 是有溢出检查的有符号 64 位整数，另有 `bool`、`text`、`[T]`。更深集合用记录包装。JSON 记录拒绝多余字段、重复字段及缺少的必填字段。
- `fn` 声明参数和返回类型。`let` 带类型，赋值只更新局部值。同一列表传给两个参数后，给其中一个重新赋值，另一个参数和调用方的列表都保持原样。`if`、`else` 分支和 `for x in xs` 遍历使用块作用域。遍历使用开始时的列表。运算支持整数加减乘、比较、相等、短路逻辑和取反。`append` 产生新列表，`sorted` 对文本列表升序排列，`ascii` 检查字符范围。`matched` 接收原始文本、字面量查询和包含整数或文本字段的记录。模板在检查期解析，运行期绑定实参、核验每行。`recover(expr, fallback)` 仅捕获 `fail` 的显式拒绝。权限、扫描、预算和溢出错误继续终止。
- `app check` 检查入口、导入模块和可选的 `tests.mica`，不执行业务或读取 stdin。`app run` 只加载入口及其导入。`app test` 在同一个预算内执行所有返回布尔值的 `test`，不读取请求。应用错误非零退出，stdout 为空，stderr 输出一份带错误码、阶段、文件、行列、原因和修正建议的 JSON。命令行参数格式错误仍由 CLI 报告。
- `context` 给出签名、直接依赖、调用者和传递影响的测试。`--expand` 展开所选定义。`impact` 采用同一依赖图。静态类型检查失败时，错误对象带 `impact` 并扩大范围。解析失败或输出截断时按 `incomplete` 提示复核全部。修复后始终跑完整测试。没有按选择性测试结果放行的机制。

签名截止到声明的最后一个词或符号。`--expand` 返回的源码截止到定义的右大括号。范围内的注释原样保留，后面的注释和下一项说明不会并入正文。源码预算和部署摘要仍覆盖整个文件。

### 改名后找出旧引用

在预约示例的副本中，只把 `rules.mica` 的 `fn conflicts(` 改成 `fn overlaps(`。用 `app impact main.mica conflicts` 或 `app context main.mica conflicts` 查询旧名。两条命令仍以 `E_NAME` 失败，诊断位置与 `app check` 一致。`impact.callers` 列出 `adjacent` 和 `admit`，据此同时修改测试和预约规则。

当首个静态错误指出缺少的函数或记录类型恰好是查询的名字时，工具会列出已加载文件内直接引用它的定义。旧定义没有正文可展开。`incomplete` 和 `check_all` 均为真，改完仍要全量检查和测试。查错名字或先遇到其他错误时，可能无法提供引用名单。

## 同时按文本编号和整数阈值匹配

账号 `007` 和 `7` 属于不同账户。编号传文本，最低金额传整数。

```sh
dir=$(mktemp -d)
cat > "$dir/main.mica" <<'MICA'
needs stdin;
record Filter { account: text, minimum: int }
record Request { rows: text, filter: Filter }

fn main(input: Request) -> int {
    return matched(input.rows,
        "jsonl.at_least(.amount,$minimum:int)\njsonl.count_value(.account,$account:text)",
        input.filter);
}
MICA
./target/release/mica app check "$dir/main.mica" --allow stdin
printf '%s' '{"rows":"{\"account\":\"007\",\"amount\":25}\n{\"account\":\"7\",\"amount\":50}\n","filter":{"account":"007","minimum":20}}' |
  ./target/release/mica app run "$dir/main.mica" --allow stdin
```

执行结果为 `1`。把最低金额调到 30，结果变为 `0`，账号 `7` 的较大金额不会计入。

- 查询使用本地报告脚本的字面量。三参数的 `matched` 返回分组筛选和排名之前的命中行数。不能返回投影行、等待答复或绑定报告参数。
- `app check` 检查每处调用，包括空输入可能跳过的分支。每个不同参数名在记录中对应一个 `int` 或 `text` 字段。即使省略类型标注，查询中使用参数的位置也决定了类型。漏绑、多绑或类型不符都会产生静态 `E_SCAN`。旧应用若曾用整数传入文本条件，请把记录字段改为 `text` 并传入原始字符串。数字转换丢掉的前导零无法自动恢复。
- 循环内的调用复用已检查的模板，每轮重新绑定值并扫描本轮输入。文本中的引号和等号都按数据处理。参数值约束、`name=value` 合计 4,096 字节上限和逐行核验仍在运行时执行。

## 统计达标组数

要在同一服务重复报错时告警，给 `matched` 传入第四个参数，字面量 `"groups"`。它返回完整报告的 `groups`，在核对各组总量后、截取排名之前计数。

```sh
dir=$(mktemp -d)
cat > "$dir/main.mica" <<'MICA'
needs stdin;
record Params { minimum: int }
fn main(rows: text) -> int {
    return matched(rows,
        "jsonl.count_by(.service,1)\njsonl.at_least(.count,$minimum)",
        Params { minimum: 2 }, "groups");
}
MICA
printf '%s' '"{\"service\":\"a\"}\n{\"service\":\"b\"}\n"' |
  ./target/release/mica app run "$dir/main.mica" --allow stdin
```

两个服务各报错一次，结果为 `0`。把 `b` 改成 `a`，结果为 `1`。如果两个服务各报错两次，结果为 `2`，即便榜单只显示一个服务。省略第四个参数时统计命中行数，三次结果依次为 `2`、`2` 和 `4`。

计费复核可用 `jsonl.sum_by(.account,.amount,1)\njsonl.at_least(.sum,1)`，参数传空记录。同一账户扣款 25 又退款 25，保留两行求和才会得到零个达标账户。

统计单位必须写成字面量，请求数据不能改变阈值所比较的对象。每次调用扫描一次，完整核验报告。尾行损坏、不允许拆开的并列被截断或未显式处理的空输入仍会报错。分别调用两种形式会扫描两次。

## 跨应用共用模块

[带序号的核验入口](../../examples/transactions/tickets/checked/main.mica)使用上一级目录的日历模块，与批量应用共用[预约规则](../../examples/apps/booking/rules.mica)。在终端选好文件后，就能原地检查入口、查看共享函数和影响范围、运行该入口的全部测试。

```sh
m=./target/release/mica
dir=examples/transactions/tickets
entry="$dir/checked/main.mica"
set -- --module "$dir/calendar.mica" --module examples/apps/booking/rules.mica
"$m" app check "$entry" "$@" --allow stdin
"$m" app context "$entry" conflicts "$@"
"$m" app impact "$entry" conflicts "$@"
"$m" app test "$entry" "$@"
```

检查结果的 `modules` 应包含 `main.mica`、`calendar.mica`、`rules.mica` 和 `tests.mica`。`conflicts` 的位置指向 `rules.mica`，据此找到本次选中的同名文件进行修改。

- 传入一次 `--module FILE`，本次命令就只使用明确指定的导入文件。直接和间接依赖每个文件各传一次，同目录的也要列出。可用绝对路径或相对当前工作目录的路径。遗漏文件时，不会自动补入任一目录的同名旧文件。
- 每个使用 `rules.mica` 中符号的模块都要写 `import rules;`。缺少文件时，`E_MODULE` 会指出导入语句的位置。选中同名文件或未用到的文件会报错。同一模块只计入一次源码字节数和模块数。
- 可选的 `tests.mica` 放在入口旁，由 `check`、`test`、`context` 和 `impact` 自动发现。显式选择文件时，`main.mica` 和 `tests.mica` 是保留文件名，程序不能导入 `tests`。运行 `run` 或 `profile` 时，去掉仅测试使用的文件，并传入 `--allow stdin`。

以上命令无需打开数据库。核对期间请保持所选源码不变。[事务宿主](#跨进程共用一个预约簿)仍会暂存并核对获准部署的文件。更换可执行程序或部署模块仍需预览并核准升级。

`impact` 只跟踪一个入口导入的文件。修改共享规则后，请逐一核对使用它的入口。例如，把 `conflicts` 中一侧的 `< gap` 改成 `<= gap`，可能只在先订晚场时误拒恰好合规的预约。[批量预约](../../examples/apps/booking/tests.mica)、[预约序号](../../examples/transactions/tickets/tests.mica)和[升级核验](../../examples/transactions/tickets/checked/tests.mica)的测试都覆盖了两种顺序。还要用[宿主检查](../../tests/apps/e2e.py)核对跨请求状态和回执。

### 修改后核对事务示例

运行 `python3 tests/apps/e2e.py --parallel` 完成 100 组宿主验收，去掉 `--parallel` 可串行运行。验收现在也运行按笔分配测试。六份选定的事务测试覆盖普通预约、带升级核验的预约、两种带编号的预约、整数额度和分配账本。

在这些入口的 `tests.mica` 中增加用例，无需再到 Python 登记。验收会从所选源码独立读取测试声明，核对实际通过名单。原有必测项和依赖关系仍需保留，更名需要复核。与指定符号无关的测试即使没出现在 `app impact` 里也会执行。新增目录不会自动进入验收。

### 重复核对跨版本恢复

本地具备 Git 历史并已构建当前 release 程序时，运行 `python3 tests/apps/compat.py`。默认在全新临时目录离线构建固定的旧程序。开发中反复核对时，可选择已有的私用目录让 Cargo 复用构建结果。

```sh
build_dir=$(mktemp -d)
python3 tests/apps/compat.py --build-dir "$build_dir"
python3 tests/apps/compat.py --build-dir "$build_dir"
```

请选择可信本地构建目录，同一目录一次只跑一轮。每次复用前将已解包源码与 Git 逐文件核对，再调用 Cargo 按锁定依赖构建，每轮单独创建任务库。源码有差异时换用新目录。比对范围是解包的源码，编译器、Cargo 构建产物及其父目录仍须单独保护。选定的构建目录会一直保留到手动清理。独立干净重建时省略这个选项。请保持 Python 断言开启。

## 升级前验证新请求

已有预约可以全部通过核验，新请求仍可能被错误放行。[原入口的测试](../../examples/transactions/tests.mica)验证拒绝、取消与重新预约。把它交给候选程序，连同[候选程序自己的测试](../../examples/transactions/checked/tests.mica)一起核对相隔五分钟的同一对预约。要求五分钟时允许，改为六分钟时冲突，颠倒预约顺序也一样。

```sh
m=./target/release/mica
dir=examples/transactions
set -- --module examples/apps/booking/rules.mica --module examples/apps/booking/state.mica
"$m" app impact "$dir/checked/main.mica" conflicts "$@" --suite "$dir/tests.mica"
"$m" app test "$dir/checked/main.mica" "$@" --suite "$dir/tests.mica"
```

影响报告应列出三项测试，执行后全部通过。外部文件贡献一项，所以 `suite_passed` 为 1。`check`、`context`、`impact` 和 `test` 都接受 `--suite FILE`，其中只有 `test` 执行测试。外部文件在诊断中显示为 `@suite.mica`，必须自行声明至少一项测试，名称不能重复。它与原程序共用源码、模块和执行预算，只能导入已加载或通过 `--module` 明确选择的模块，不会从任一目录额外寻找文件。`run` 和 `profile` 不接受此选项。

升级时，另选一份可信测试。宿主先核验已有状态，再对暂存的候选程序运行测试，将测试文件的准确字节绑定到本次核准。预览不产生业务回执。直接试订一旦产生新回执，即使结果是冲突，也会失去[立即回退的机会](#保留预约并更换规则)。

```sh
dir=examples/transactions
host="$dir/host.py"
store=$(mktemp -d)/book.sqlite
set -- examples/apps/booking/rules.mica examples/apps/booking/state.mica
python3 "$host" init "$store" "$dir/main.mica" "$@"
printf '%s' '{"op":"book","id":"a","room":"A","start":0,"end":15}' |
  python3 "$host" submit "$store" first "$dir/main.mica" "$@"
set -- "$dir/checked/main.mica" "$@" --check '{"op":"verify","id":"all"}' \
  --config '{"gap":5}' --suite "$dir/checked/tests.mica"
python3 "$host" upgrade "$store" "$@"
```

核对数据库、候选部署、配置和状态。将 `suite_sha256` 与独立审阅的测试文件摘要比对，确认 `suite_passed` 为 2。审阅通过后，把核准值填入 `approval`，沿用同一组参数。

```sh
python3 "$host" upgrade "$store" "$@" --approve "${approval:?}"
```

提交前重新执行测试。更换或省略该文件都会使本次核准失效。测试文件不进入部署，以后的请求无需携带。测试自行设置样例配置，不会读取真实库中的数据，也不能证明所有配置都正确。省略 `--suite` 时仍沿用原核验方式。单把测试文件列入部署源码无法证明它执行过。

测试返回 `false` 时，`E_TEST` 仍指向测试声明。`condition` 给出产生该结果的表达式所在文件、行和列。对于 `a && b`，沿第一个为假的条件定位，包括辅助函数直接返回的结果和 `recover` 实际采用的分支。比较、取反、`||` 和已保存布尔值的读取各有自己的位置。先检查这一处，其他条件可能还没执行。显式拒绝和超限仍保留各自的诊断。

若决定结果的是记录或列表的 `==` 比较，查看与 `condition` 并列的 `difference_path`。例如 `["state",0,"active",0,"ticket"]` 指向第一份账本中第一笔分配的编号。从等号两边的表达式分别查找，即使它们只是部分记录。记录按字段名顺序比较，列表下标从 0 开始。若一份列表是另一份的前缀，路径停在首个缺少的下标。

路径只指出测试样例的一处差异，不附带比较值。修改程序或测试前请核对两边。标量比较、因两边相同而失败的 `!=` 和已保存的布尔值都没有这条路径。

检查或执行指定测试时，如果 Mica 报错，宿主会在 `E_TRANSACTION` 中附上本次测试文件的 `suite_sha256`。Python 可读 `ApplicationError.suite_sha256`。样例冲突与库中冲突的消息和位置可能完全相同。只有错误带有 `review` 且版本、状态摘要仍匹配时，才可用这些位置查找库中记录。两项都没有时，单凭消息无法确定快照。

### 按已审阅的规则提交

预约排队期间，间隔可能从 15 分钟改成 5 分钟。如果其他房间的变化不影响这次决定，可以只核对部署和配置原始字节。

接上例核准后的测试库。核对已提交的变更回执与已审阅的预览。将其中的 `target`、`target_config` 赋给同名终端变量，随原请求保留。重试时不要自动换成新摘要。

```sh
python3 "$host" change-receipt "$store" "${approval:?}"
```

下面会保存一条冲突回执，关闭立即回退的窗口。

```sh
near='{"op":"book","id":"near","room":"A","start":19,"end":30}'
set -- "$dir/checked/main.mica" examples/apps/booking/rules.mica examples/apps/booking/state.mica
printf '%s' "$near" | python3 "$host" submit "$store" queued "$@" --if-policy "${target:?}" "${target_config:?}"
printf '%s' "$near" | python3 "$host" receipt "$store" queued --if-policy "$target" "$target_config"
```

两次都返回第 2 版的 `conflict`，`if_policy` 包含两个摘要。新请求的规则不匹配时，在求值前停止，不留回执。用当前部署重试时，保留原请求号、原字节和全部条件。只读 `receipt` 无需程序，每个指定的条件都单独核对原回执。没有记录规则的旧回执仍可按原方式查询，无法通过这项核对。

恢复相同规则后，条件可再次成立。如果中间的变动也应使决定失效，同时加上 `--if-revision`。仍须使用同一个可信库。不同库可能采用相同规则，摘要不授予操作权限。

Python 的 `host.submit`、`host.replay`、`host.receipt` 可传入 `if_policy=(target, target_config)`。新增证据计入响应上限。无需修改应用源码或数据库结构。

## 只运行核准过的文件

用 `python3 examples/transactions/host.py --help` 查看命令列表，用 `python3 examples/transactions/host.py upgrade -h` 查看单个命令的选项。两者都无需数据库和应用文件。

把 `a.room == b.room` 改成 `a.room != b.room` 后，模块名、源码字节数和静态检查结果完全相同，但同一间房可能被重复订入。如果审核后目录仍会变动，可以让[示例宿主](../../examples/transactions/host.py)标明具体部署。

```sh
host=examples/transactions/host.py
set -- examples/apps/booking/main.mica examples/apps/booking/rules.mica examples/apps/booking/state.mica
python3 "$host" check "$@"
```

对照可信原件逐一核对可执行程序和全部文件。报告列出它们的 SHA-256、上下文模式和静态检查结果。将**独立核准**的 `deployment` 值保存为变量 `approved`。不要自动采纳当前候选返回的摘要。

```sh
printf '%s\n' '{"ops":[{"op":"book","room":"A","id":"a","start":60,"end":90}]}' |
  python3 "$host" run "$@" --deployment "${approved:?}"
```

这条命令向无状态应用授予标准输入，返回 `{"active":["a"],"events":["booked"]}`。宿主暂存一份文件，核对部署后才转交输入，并用同一份文件执行。缺少核准、重复指定或核准过期都不能运行。宿主、可执行程序和暂存目录需要受保护。部署摘要覆盖全部所选文件的名称和内容、可执行程序与上下文模式。请求、配置、目标位置和 `--quote-wide-ints` 等输出选项要另行核准。

[新建预约库](#跨进程共用一个预约簿)时，请单独检查**事务入口**及其依赖，用该部署的核准值给 `init` 增加 `--deployment "$approved"`，两次选择相同的 `--context` 模式。摘要不符就不建库。省略该选项保留原有的可信初始化。已有库在提交时仍会核对部署。

已有 Python 进程可省去每次启动 Python 的时间。在仓库根目录使用下面的函数，传入文件名列表、已核准的摘要和请求 JSON 字节。

```python
from pathlib import Path
from examples.transactions import host

def run_reviewed(paths, approved, request):
    with host.application([Path(p) for p in paths]) as (entry, identity):
        if host.digest(identity) != approved:
            raise ValueError("deployment changed")
        return host.invoke(entry, "run", request)
```

## 定位无效输入

以下示例会在执行预约操作前失败。

```sh
printf '%s\n' '{"ops":[{"op":"get","id":"a"},{"op":"book","id":"b","room":"A","start":false,"end":30}]}' |
  ./target/release/mica app run examples/apps/booking/main.mica --allow stdin
```

从标准错误读取 JSON 诊断。`E_INPUT` 中的 `"input_path":["ops",1,"start"]` 指向第二笔操作的起始时间。字段名来自声明，数组下标从 0 开始。原有的文件、行和列仍指向 Mica 源码。标准输出保持为空。

缺少必填字段时，路径包含该字段名。遇到未知键或重复键时，路径停在所在记录。空路径表示根输入，包括无法解析的情况。修正前仍要核对原始请求，路径无法说明用户想填的值。

[事务宿主](../../examples/transactions/host.py)收到 Mica 的运行期输入错误时，会把路径放进外层 `E_TRANSACTION`。解析一次标准错误里的 JSON 即可读取 `input_path`。例如，初始配置的间隔填成文本会得到 `["config","gap"]`，带序号预约请求的起始时间类型错误会得到 `["request","action","start"]`。路径相对于 Mica 实际核验的整份输入，可能指向待核验的状态。处理前请核对相应快照。空路径和缺少路径含义不同。原有 `message` 和核验时的 `review` 仍保留。Python 中的 `ApplicationError` 和 `ReviewError` 都继承 `ValueError`，其 `input_path` 为列表或 `None`。

## 指出需要修正的记录

原来的 `fail "conflict";` 仍然可用。如果同一错误可能涉及不同记录，在 `fail` 后列出允许交给调用者的整数。例如在模块中声明 `record Pair { prior: int, current: int }`，在函数中写 `fail "conflict", Pair { prior: 2, current: 3 };`。错误码仍为 `E_REJECT`，诊断会多出一个字段。

```json
{"details":{"prior":2,"current":3}}
```

这里展示的是诊断的一部分。必须在拒绝处直接构造非空记录，逐个写明所有字段，包括有默认值的字段。只接受 `int`，不能把变量中的整条记录传进去。字段含义由应用定义。避免输出敏感数值。诊断里的整数也遵守 `--quote-wide-ints`。求值照常计入预算，计算详情时的溢出或超限仍会终止执行。

## 授权、上限和重放

`needs stdin;` 只作声明。宿主在检查和执行时分别授予 `--allow stdin`。可读取的应用源码由宿主选择，导入只接受常规文件，拒绝指向模块的符号链接。部署时固定并保护源码目录。应用只能计算值，不能读写文件、访问网络、启动进程、调用模型或修改持久任务。旧 CLI、嵌入库、MCP 沿用原入口。显式传入 `--quote-wide-ints` 可将超宽输出整数写成十进制字符串。

| 选项 | 默认 | 硬上限 |
| --- | ---: | ---: |
| `--source-bytes` | 65,536 | 131,072 |
| `--input-bytes` | 1,048,576 | 4,194,304 |
| `--output-bytes` | 65,536 | 1,048,576 |
| `--depth` | 24 | 32 |
| `--steps` | 200,000 | 1,000,000 |

边界包含等号。源码计入全部已载入模块，输入包含空白，成功输出计入末尾换行。诊断单独走 stderr。调用深度包含入口。语句、表达式和每轮遍历消耗步数。`app profile` 与 `run` 一样执行业务，附带实际步数、峰值调用深度和输入、源码字节数。最多 32 个模块，另有解析嵌套、求值栈、值深度和 64 MiB 累计值处理与扫描工作量约束。这些逻辑预算不承诺物理进程内存或墙钟上限。现有 JSONL 引擎仍执行自己的限制。

固定二进制、全部模块、输入字节、授权、编码和限额即可重放。应用没有外部答复或写入，所有状态随调用结束释放。若宿主使用已有答复，只传入核准过的原件。持久化、去重、并发冲突、外部事务及重放时禁止重复写入由宿主负责。当前预约簿适合小型单批计算，每次预约会扫描活跃列表。

## 跨进程共用一个预约簿

两次独立运行[批量预约](../../examples/apps/booking/main.mica)都会从空表开始。需要共用同一份状态时，显式选用[本地 SQLite 宿主](../../examples/transactions/host.py)。[事务入口](../../examples/transactions/main.mica)复用原有的 `apply` 和 `conflicts`。只有宿主能打开数据库。准备带 sqlite3 的 Python 3.10 以上版本、私有目录和可信源码。沿用上方的离线构建设置，从仓库根目录在独立终端执行。

```sh
cargo build --offline --locked --release --bin mica
store=$(mktemp -d)/book.sqlite
host=examples/transactions/host.py
set -- examples/transactions/main.mica examples/apps/booking/rules.mica examples/apps/booking/state.mica
python3 "$host" init "$store" "$@" --config '{"gap":15}'
a='{"op":"book","id":"a","room":"A","start":60,"end":90}'
b='{"op":"book","id":"b","room":"A","start":104,"end":120}'
printf '%s' "$a" | python3 "$host" submit "$store" r1 "$@"
printf '%s' "$b" | python3 "$host" submit "$store" r2 "$@"
printf '%s' '{"op":"cancel","id":"a"}' | python3 "$host" submit "$store" r3 "$@"
printf '%s' "$b" | python3 "$host" submit "$store" r4 "$@"
printf '%s' "$b" | python3 "$host" submit "$store" r2 "$@"
```

```jsonl
{"revision":1,"result":"booked"}
{"revision":1,"result":"conflict"}
{"revision":2,"result":"cancelled"}
{"revision":3,"result":"booked"}
{"revision":1,"result":"conflict"}
```

第二次预约离最短间隔还差一分钟。取消第一笔后，用新的请求号可以订到。重试 `r2` 仍返回第 1 版的冲突结果，当前预约簿保持在第 3 版，`b` 仍有效。要查当前状态，另用新请求号传入 `{"op":"get","id":"b"}`。

重建程序后要找回遗失的答复，可以让宿主只读打开原来可信的数据库。提供原请求号和原始输入字节。查询只需 Python 标准库，不加载 Mica 程序或模块。

```sh
printf '%s' "$b" | python3 "$host" receipt "$store" r2
```

这里返回第 1 版的冲突结果。请求号不存在或字节不同均返回错误，标准输出为空。历史答复只说明当时的决定，不能证明当前可用性，也不授权重复外部写入。新提交仍须匹配原部署。

- 建库时记录 CLI 摘要、模块文件名与内容摘要，配置由宿主固定。运行期间保护好源码和程序。重新构建也可能改变摘要。兼容的状态可按下文核准切换。提交到不存在的库会失败。建库时检查程序、事务字段和 JSON 语法，首次执行时由 Mica 检查配置类型和业务约束。
- 每个库内，请求号对应完全相同的输入字节。空白变化也算不同内容。请求号使用 1 至 80 位 ASCII 字母、数字、下划线或短横线。丢失答复时保留原请求号和原始字节。每次成功求值都保存回执，包括冲突等业务拒绝。输入错误和执行失败均不提交。重试直接返回原结果。普通请求只有在状态改变时才增加版本号。
- 宿主送入 `{state, config, request}`，接收 `{state, result}`。状态从空列表开始。先在写事务外求值，取得 SQLite 写锁后重新核对回执和版本。未指定版本条件时，过期提案会重新求值，最多尝试三次，每次等待锁的超时为一秒。状态与回执在同一事务中提交，之后才输出。持续变更或库繁忙时调用方需要重试。
- 只适合小型合成数据。完整输入受应用输入上限约束，返回的状态和结果合计受输出上限约束。数据库保留请求和答复原始字节，不自动清理。读取整数时使用精确解析器。事务只覆盖这个本地库。应用无权访问 HTTP、模型或其他系统，外部操作需要另行授权和去重。

运行 `python3 tests/apps/e2e.py` 覆盖进程重启、确定性交错、回执重放、拒交和另一款整数累计程序。详见[验证记录](report.md)。

### 排队前核对目标库

将本地库的原始路径作为一个参数传入，例如 `"$store"`。宿主负责转义。在 POSIX 上，文件名中的 `%2F`、`#` 和 `?mode=ro` 都按字面处理。读写模式由命令决定。

两个账户的上限和版本号可以相同，余额却不同。独立确认可信库后，把库标识和排队请求一起保存。接上面的预约示例，在确认原库时读取标识。

```sh
reviewed_store=$(python3 "$host" store-id "$store")
```

交付时沿用留存的值。如果临时从目的地重取标识，可能恰好认可了错误的库。下列两条命令都返回第 1 版的原冲突答复。

```sh
printf '%s' "$b" | python3 "$host" submit "$store" r2 "$@" --expect-store "${reviewed_store:?}"
printf '%s' "$b" | python3 "$host" receipt "$store" r2 --expect-store "${reviewed_store:?}"
```

- `store-id` 只读打开数据库，输出路径与持久标识的摘要，无需运行 Mica。没有持久标识的旧库在首次核准升级或回退后才能使用这一选项。已有历史仍可查。
- `submit`、`observe`、`receipt`、`upgrade`、`rollback` 和 `change-receipt` 都可以指定一次 `--expect-store`。不匹配时，操作会在查询回执或改变状态前停止。在 Python 中，先从可信连接取 `host.store_id(db, required=True)`，之后用 `host.connect(path, expected_store=reviewed_store)` 打开，并在同一连接上完成操作。
- 这个选项只核对本次使用的库，不授予权限，不给已保存的回执增加条件。重试时仍需保留原请求和当时的规则、版本条件。原路径新建的库标识不同。备份可能带回相同标识，恢复时请用新路径。

### 查看当前状态并保留回退机会

在刚才的终端里查看预约。

```sh
printf '%s' '{"op":"get","id":"b"}' | python3 "$host" observe "$store" "$@" --expect-store "${reviewed_store:?}"
```

预期返回 `{"revision":3,"observation":"present"}`。先前的冲突回执仍然描述第 1 版。根据需要选择入口。

| 操作 | 宿主交付的内容 | 对立即回退的影响 |
| --- | --- | --- |
| `observe` | 在一份快照上重新求值，不用请求号 | 保留回退机会 |
| `receipt` | 按原请求号和字节取回历史决定 | 保留回退机会 |
| `submit` | 提交决定或重放原回执 | 第一份新回执结束回退机会，查询和业务拒绝也算 |

命令行以只读方式连接，核对部署和已指定的库、规则、版本条件。宿主取完快照就结束读事务，再运行 Mica。只要返回的状态与原件有一个字节不同，宿主就拒绝交付。状态不变时也可能得到业务拒绝。观察结果不生成回执，不预留资源，也不能授权外部操作。

其他请求可能已改变状态。后续写入依赖整份快照时，固定同一个库，把看到的版本交给 `submit --if-revision`。需要上下文的应用带上 `--context`，整数精度有限的客户端用 `--quote-wide-ints`。在 Python 中，用 `host.connect(path, readonly=True, expected_store=selected)` 单独打开连接，再调用 `host.observe(db, app, raw)`。

## 精确交付累计金额

当客户端用双精度浮点数读取 JSON 数字时，超支金额可能被舍入到限额以内。用两笔各自可以精确读取的金额试一下[累计求和](../../examples/transactions/total/main.mica)。

```sh
host=examples/transactions/host.py
entry=examples/transactions/total/main.mica
totals=$(mktemp -d)/totals.sqlite
python3 "$host" init "$totals" "$entry"
printf '%s' 4503599627370496 | python3 "$host" submit "$totals" part1 "$entry" --quote-wide-ints
printf '%s' 4503599627370497 | python3 "$host" submit "$totals" part2 "$entry" --quote-wide-ints
printf '%s' 4503599627370497 | python3 "$host" receipt "$totals" part2 --quote-wide-ints
```

第一笔返回的结果是数字 `4503599627370496`。第二次提交和只读查询均返回 `{"revision":2,"result":"9007199254740993"}`。直接把未加引号的合计读成双精度浮点数会少一。

在 `submit` 和 `receipt` 上都加 `--quote-wide-ints`，或给对应的 Python 函数传入 `quote_wide_ints=True`。响应里任何超出 ±9,007,199,254,740,991 的整数都会写成十进制字符串。按字段类型把它们读成精确整数。文本、布尔值和较小的整数保留原类型。请求仍须使用精确的数字并保留原始字节。

此选项只改变交付格式。省略它就能读到原始数字响应。重试时切换格式不会改写回执或状态。新请求提交前，原始响应和所选格式的响应都须在 65,536 字节以内，包含换行。如果旧回执加引号后超限，可取回原件并用精确整数解析器读取。

### 精确读取拒绝详情中的金额

接收方用双精度浮点数解析 JSON 时，在 `submit` 和 `observe` 上加 `--quote-wide-ints`。如果 Mica 拒绝执行，先解析标准错误中的宿主错误，再把其中的 `message` 解析为 Mica 诊断。以 `E_REJECT` 的 `details` 为例，总额 `"9007199254740993"` 超过限额 `"9007199254740992"` 一个单位。将两者转成精确整数后再比较。行号 `1` 仍是数字。宿主自身的错误消息也可能是普通文本。

在 Python 中传入 `quote_wide_ints=True`，捕获 `ApplicationError` 后读取 `str(error)`。`error.stderr` 保留原始数字诊断，供精确解析器读取。执行失败不写回执。若要让重试保留业务拒绝决定，请像下例一样返回结果。

## 重试时保留额度拒绝

额度已满也需要保存决定。此处若用 `fail`，宿主不会保存回执，释放额度后同一请求就可能成功。[额度应用](../../examples/transactions/total/quota/main.mica)拒绝时返回业务结果并保留原状态。已有累计值不兼容或核验请求无效时才用 `fail`。

用新的测试库运行原整数累计程序。空列表表示零。升级时最多允许一个累计值，且用量必须在零和拟定上限之间，含两个端点。正数占用额度，负数释放额度。应用先检查剩余额度再做加法。

```sh
host=examples/transactions/host.py
totals=examples/transactions/total
ledger=$(mktemp -d)/usage.sqlite
python3 "$host" init "$ledger" "$totals/main.mica"
printf '%s' 10 | python3 "$host" submit "$ledger" start "$totals/main.mica"
./target/release/mica app test "$totals/quota/main.mica"
set -- "$totals/quota/main.mica" --context --check 0 --config '{"limit":10}' --suite "$totals/quota/tests.mica"
python3 "$host" upgrade "$ledger" "$@"
```

应有三项测试通过。核对预览和[测试文件](../../examples/transactions/total/quota/tests.mica)，将已审阅的 `approval`、`target` 和 `target_config` 赋给同名变量。下面会正式使用这个测试库的新规则，第一份新回执会关闭立即回退的窗口。

```sh
python3 "$host" upgrade "$ledger" "$@" --approve "${approval:?}"
set -- "$totals/quota/main.mica" --context --if-policy "${target:?}" "${target_config:?}"
printf '%s' 1  | python3 "$host" submit "$ledger" queued "$@"
printf '%s' -1 | python3 "$host" submit "$ledger" release "$@"
printf '%s' 1  | python3 "$host" submit "$ledger" queued "$@"
printf '%s' 1  | python3 "$host" submit "$ledger" fresh "$@"
```

一起读取 `result.accepted` 和 `result.total`。首次请求返回第 2 版的 `false, 10`。释放一个单位后返回第 3 版的 `true, 9`。重试 `queued` 仍得到第 2 版的拒绝。只有 `fresh` 占用释放的额度，返回第 4 版的 `true, 10`。原请求 `start` 的回执仍以数字表示结果。按每个请求当时审阅的返回类型读取。接收方无法精确表示宽整数时，加上 `--quote-wide-ints`。

### 只读核对重试条件

从收到请求时就保留原始文本编号。Python 的 `host.submit`、`host.receipt` 和 `host.replay` 要求请求号为 1 至 80 位 ASCII 字母、数字、下划线或短横线组成的字符串。即使请求字节和版本相同，`"01"` 与 `"1"` 也可能对应相反的决定。传入数字 `1` 或布尔值 `True` 会抛出 `ValueError`。如果其他程序已把编号转成数字，请先找回原文再查回执。

沿用上例，在同一可信库中核对 `queued` 的原请求号、输入字节和条件。使用原先审阅的策略摘要。

```sh
printf '%s' 1 | python3 "$host" receipt "$ledger" queued --match-retry --if-policy "${target:?}" "${target_config:?}"
```

这会返回第 2 版的拒绝答复。此处省略 `--if-policy` 会失败，标准输出为空。加上 `--match-retry` 后，省略 `--if-policy` 或 `--if-revision` 表示原请求也必须没有相应条件。普通 `receipt` 只按给出的条件筛选历史。`--unguarded` 只核对原请求没有版本条件。

目标库可能变化时请同时用 `--expect-store`。只读查询不执行应用，无法证明当前仍有可用额度。备份中查不到回执也不能证明请求从未提交。

## 按笔归还额度

需要区分额度归属时，使用[分配账本](../../examples/transactions/total/allocations/main.mica)。上限为 8，A 和 B 各占 4。第二次归还 A 时，B 的 4 必须保留。连续两个 `-4` 无法说明归还的是哪一笔。调用方已管理归属时，仍可使用原整数示例。

运行[七项测试](../../examples/transactions/total/allocations/tests.mica)，再用新库验证。调用方先确认 A 已获分配，再取出回执中的分配编号和对应库与规则的 `contract`。

```sh
(
set -e
host=examples/transactions/host.py
rule=examples/transactions/total/allocations/main.mica
./target/release/mica app test "$rule"
store=$(mktemp -d)/units.sqlite
python3 "$host" init "$store" "$rule" --context --config '{"limit":8}' --check '{"op":"verify"}'
selected=$(python3 "$host" store-id "$store")
submit_allocation() {
    printf '%s' "$2" | python3 "$host" submit "$store" "$1" "$rule" --context --expect-store "${selected:?}"
}
first=$(submit_allocation a '{"op":"take","job":"A","units":4}')
printf '%s\n' "$first"
submit_allocation b '{"op":"take","job":"B","units":4}'
release=$(printf '%s' "$first" | python3 -c '
import json, sys
reply = json.load(sys.stdin)
if reply["result"]["event"] != "allocated":
    sys.exit("A was not allocated")
print(json.dumps(dict(op="release", job="A", ticket=reply["result"]["ticket"], contract=reply["contract"])))')
submit_allocation free "$release"
submit_allocation free "$release"
submit_allocation again "$release"
submit_allocation c '{"op":"take","job":"C","units":5}'
submit_allocation check '{"op":"get","job":"B"}'
)
```

一起读取 `result.event` 和 `result.total`。前两次分配后总用量分别是 4 和 8。请求号 `free` 两次都取回第 3 版的同一份 `released` 回执。用新请求号 `again` 再次归还得到 `stale`，C 得到 `denied`，查询 B 仍是 `present`，编号 2，占 4。最后三次各保存一份回执，版本仍为 3。

* `take` 需要非空 ASCII 任务名和正整数用量。每个任务同时只能占一笔，重复申请返回 `duplicate`。`release` 要求任务名、编号和 `contract` 全部匹配，按原记录整笔归还。旧编号不能释放新分配。整数精度不足的客户端请使用 `--quote-wide-ints`。编号最多发到 9,007,199,254,740,991。
* 重试使用原请求号和原请求字节。用 `submit` 取得新决定时，连 `get` 也要换请求号。变更规则后，先核对新查询得到的 `present` 回执再归还。归还时缺少或传错 `contract` 会报错，不记回执。访问授权仍由宿主决定。排队前请固定目标库和规则。
* 建议使用新账本。升级可以保留经核验的空列表。已存的总数即使是 `[0]`，也不能证明归属或历史编号。迁移存量前需有可信明细。保留原回执，恢复备份请用新路径。第一份新回执产生后，不能再直接回退。

### 恢复额度账本

较早的备份可能缺少拒绝某次申请的回执。用原请求号和原字节向副本重新提交，即使规则相同也可能获批。请先核对可信原库或独立保存的回执。缺少回执时，原决定仍然未知。

恢复库开放写入前，在新路径上核验副本。把路径赋给 `restored`，把独立确认的库标识赋给 `selected`。每次恢复选用从未用过的恢复标识，在备份之外保存记录。下方示例值仅用于临时副本。

```sh
host=examples/transactions/host.py
folder=examples/transactions/total/allocations
set -- "$folder/main.mica" --context --expect-store "${selected:?}"
python3 "$host" upgrade "${restored:?}" "$@" --check '{"op":"verify"}' \
    --set-config recovery_id '"copy-1"' --suite "$folder/tests.mica"
```

核对库、当前状态、部署、配置和七项测试结果。决定切换时，把已核准的摘要赋给 `approval`，沿用刚才的参数。

```sh
python3 "$host" upgrade "${restored:?}" "$@" --check '{"op":"verify"}' \
    --set-config recovery_id '"copy-1"' --suite "$folder/tests.mica" --approve "${approval:?}"
```

`recovery_id` 非空时，新 `take` 必须带当前 `contract`。缺失或过期时不写回执，已有回执仍可重放。调整上限时请保留恢复标识。省略或清空标识会重新允许未绑定的申请。

先核清原决定。要查看 A 并保留立即回退机会，沿用上面核准升级时选定的库和程序。

```sh
printf '%s' '{"op":"get","job":"A"}' | python3 "$host" observe "${restored:?}" "$@"
```

做新决定前核对任务、总用量和当前 `contract`，写入时用新请求号。不要给旧重试补上新摘要。这项保护无法重建丢失的回执。

## 一次请求改期或调额

审核规则时，同时核对变更对象和其他有效编号。总额正确时，另一笔额度仍可能被改到错误的编号上。[升级验收](report.md#同时核对替换结果与归属--check-ownership-after-a-replacement)会比对完整保存状态。更换 `--suite` 指定的测试后，须重新预览和核准。

改期发生冲突时，用户要保留原时段。先取消再申请，中间可能被别人占用。第二步即使核对了版本，也不能撤销第一步。

从核对过的分配回执或观察结果中取得当前 `contract` 和编号。两款应用都在 Mica 内完成判断，只向宿主交付一份候选状态和一个决定。

* [额度账本](../../examples/transactions/total/allocations/main.mica)的 `resize` 接收这个任务调整后的**总用量**，必须是正整数。额度不足时保留原分配。任务或编号不匹配时返回 `stale`。
* [带核验的预约簿](../../examples/transactions/tickets/checked/main.mica)的 `move` 为同一 ID 指定完整的新房间和时段。它会核对与其他预约的最短间隔。冲突或目标无效时保留原预约。旧预约编号失效时报错，不写回执。

在仓库根目录运行，两个场景各用一个临时库。最后一次都用原请求号和原字节重试先前遭拒的操作。

```sh
python3 - <<'PY'
from contextlib import closing
from pathlib import Path
from tempfile import TemporaryDirectory
from examples.transactions import host
import json

root = Path("examples/transactions")
tickets = root / "tickets"

def change(files, policy, probe, start, other, proposals):
    with TemporaryDirectory() as tmp, host.application(files, context=True) as app:
        store = Path(tmp) / "demo.sqlite"
        host.initialize(store, app, host.encode(policy), check=host.encode(probe))
        with closing(host.connect(store)) as db:
            def submit(key, data):
                return json.loads(host.submit(db, app, key, host.encode(data)))
            first = submit("start", start)
            second = submit("other", other)
            for reply in (first, second):
                if reply["result"]["event"] not in ("booked", "allocated"):
                    raise ValueError(reply)
            for key, data in proposals:
                request = dict(data, ticket=first["result"]["ticket"], contract=first["contract"])
                reply = submit(key, request)
                print(key, reply["result"]["event"], reply["revision"])

change(
    [root / "total/allocations/main.mica"], {"limit": 8}, {"op": "verify"},
    dict(op="take", job="A", units=4),
    dict(op="take", job="B", units=4),
    [
        ("grow", dict(op="resize", job="A", units=5)),
        ("shrink", dict(op="resize", job="A", units=3)),
        ("grow", dict(op="resize", job="A", units=5)),
    ],
)

def slot(op, name, start):
    return dict(action=dict(op=op, id=name, room="R", start=start, end=start + 15))

change(
    [tickets / "checked/main.mica", tickets / "calendar.mica", root.parent / "apps/booking/rules.mica"],
    {"gap": 5}, {"action": {"op": "verify", "id": "all"}},
    slot("book", "A", 0),
    slot("book", "B", 30),
    [
        ("near", slot("move", "A", 11)),
        ("exact", slot("move", "A", 10)),
        ("near", slot("move", "A", 11)),
    ],
)
PY
```

额度依次返回 `grow denied 2`、`shrink resized 3`、`grow denied 2`。预约依次返回 `near conflict 2`、`exact moved 3`、`near conflict 2`。最后一次取回的都是历史答复。两个库都停在第 3 版。

替换成功后会签发新编号，即使内容相同也会换号。请保存新编号。只有要做新决定时才换请求号。已有库需要重新审阅并核准程序切换。每款应用的事务只覆盖一个库，不能同时提交另一个库或外部写入。

## 写入前检查下一次要读取的字段

订单程序可能要求输入同时有编号和数量，却只保存编号。第一次请求看似成功，下次打开就会失败。可以让 Mica 检查准备再次传入的字段。

```sh
printf '%s' '{"state":[4503599627370496],"config":{},"request":4503599627370497}' |
  ./target/release/mica app run examples/transactions/total/main.mica --allow stdin --reuse-field state
```

默认使用数字，返回 `{"result":9007199254740993,"state":[9007199254740993]}`。给这条命令加上 `--quote-wide-ints`，会在 `["state",0]` 报 `E_OUTPUT`。字符串无法作为整数读回。[事务宿主](../../examples/transactions/host.py)先检查数字状态，再按需给[单独交付的回执](#精确交付累计金额)加引号。

- `--reuse-field` 指定一个顶层字段。`app check` 检查入口的输入、返回记录都声明了这个字段，不执行程序。`app run` 和 `app profile` 还检查按所选方式编码的返回字段能否按相应输入类型读回。执行时需再次指定选项。
- 同类型且按数字编码时省去二次解码。其余情况用原有输入读取逻辑检查这个字段，包括嵌套记录、默认值和列表项。检查计入工作量预算，程序只运行一次，输出保持原样。
- 读不回时不交付结果。查看运行期 `E_OUTPUT` 的 `output_path`。例如 `["state",0,"units"]` 表示待保存的第一笔订单缺少数量，应修正返回的记录。原请求错误仍用 `E_INPUT` 和 `input_path`。

本地宿主在建库和每次求值时都选择 `state`，升级核验也包含在内。失败时外层 `E_TRANSACTION` 直接提供 `output_path`，不写入状态或回执。请使用与宿主配套的程序。旧库需按核准流程切换部署。历史回执仍可独立读取。

检查仅针对当前程序的一个字段。下一次完整请求的预算、业务规则和迁移仍需分别核验。已经存坏的数据不会自动修好。

## 建库前核对初始配置

每次 `init` 都会核对所选模式。即使没有提供核验请求，也能先发现字段不匹配。可以先查看额度应用的声明，不执行程序。

```sh
./target/release/mica app check examples/transactions/total/quota/main.mica --allow stdin --expand
```

报告增加 `input` 和 `output`，各自带有声明的 `type`。记录的 `required` 和 `defaulted` 分别列出必填字段和有默认值的字段，键为字段名，值为类型。嵌套记录只给出类型名，报告不含默认值，仍受输出上限约束。

这里 `input.required.contract` 和 `output.defaulted.review` 都是 `text`。给这个入口选用 `--context`，宿主会在 `state`、`config`、`request` 之外传入 `contract` 和 `reviewing`，并要求返回结果列表和核验文本。两种模式都要求传入和返回状态列表。多出的输入字段可以取默认值。返回记录的字段即使有默认值也会交给宿主。

宿主的 `check` 也用于无状态程序。部署摘要匹配仍可能选错事务模式。这时 `init` 会在创建文件前停止。请一起复核入口和模式，再核准对应摘要。宿主与 CLI 配套使用，已有库切换也需核准。实际取值仍需另行验证。

核准程序后，仍需确认五分钟间隔这类配置是否有效。支持升级核验的应用可以在 `init --check` 时先接收核验请求。以下示例从可信检出目录运行[预约核验入口](../../examples/transactions/checked/main.mica)，在数据库创建前检查配置。

```sh
host=examples/transactions/host.py
set -- examples/transactions/checked/main.mica examples/apps/booking/rules.mica examples/apps/booking/state.mica
new_store=$(mktemp -d)/book.sqlite
probe='{"op":"verify","id":"all"}'
python3 "$host" init "$new_store" "$@" --config '{"gap":5}' --check "$probe"
```

这里的间隔为负数或文本时，操作失败且不会创建数据库。Mica 必须返回 `compatible` 并保留空状态。核验过程中不产生预约、应用回执或有效的操作凭证。成功建库后从第 0 版开始。具体核验条件由应用决定。调用方仍需核准配置，后续请求仍需各自验证。

核验请求与升级时相同。带序号的核验入口需传入 `--context` 和 `--check '{"action":{"op":"verify","id":"all"}}'`。如需同时核对程序，另传与入口和模式对应的独立核准值 `--deployment`。在 Python 中传入 JSON 字节，调用 `host.initialize(path, app, config, check=probe)`。没有核验操作的入口继续省略 `check`。

## 只修改刚刚查看的版本

如果一笔预约取消后有人复用它的 ID，迟到的取消请求可能删掉新预约。需要依据刚刚查看的状态操作时，用新请求号查询同一个可信库，核对结果，然后把看到的 `revision` 作为 `submit --if-revision` 的条件。Python 调用为 `host.submit(db, app, key, raw, if_revision=revision)`。

在上面的第 3 版，用过期的第 1 版尝试取消 `b`。此命令预期非零退出，没有标准输出，不保存回执。后续示例仍从第 3 版继续。

```sh
printf '%s' '{"op":"cancel","id":"b"}' | python3 "$host" submit "$store" late --if-revision 1 "$@"
```

版本条件适用于整个库，包括第 0 版。其他房间的修改或部署变更也会使条件过期。此时重新查看并确认，新的决定使用新请求号。不要自动改用最新版本。省略条件仍按原规则重算。

带条件的回执额外包含 `if_revision`。重试必须保留原请求号、原字节和原条件。宿主先核对已提交的回执，即使成功操作本身推进了版本，也会返回原答复。只读 `receipt` 仍按请求号和原字节取回历史结果。

要确认某次提交，在 `receipt` 上加 `--if-revision N` 核对**原提交的条件**。原来没有版本条件时用 `--unguarded`。例如，依据第 1 版确认的取消可能返回第 2 版。即使库已到第 3 版，确认这次取消仍用 `--if-revision 1`。不匹配时标准输出为空。`submit` 和 `receipt` 都拒绝重复指定条件，即使两个数字相同。

在 Python 中用只读连接调用 `host.replay(db, key, raw, if_revision)`。原提交没有版本条件时传 `None`，指定过 `if_policy` 时须一并提供。匹配返回回执字节，未知请求号返回 `None`，不匹配抛出 `ValueError`。只查历史而不核对条件时用 `host.receipt(db, key, raw)`。两种读法都不能证明当前预约状态。

## 只取消核对过的那笔预约

如果其他房间的变化不影响取消决定，可在**新库**中使用[按笔发号的入口](../../examples/transactions/tickets/main.mica)。它沿用现有宿主和[预约准入规则](../../examples/apps/booking/rules.mica)。构建 CLI 后，在仓库根目录单独运行下面的例子。

```sh
(
  store=$(mktemp -d)/tickets.sqlite
  host=examples/transactions/host.py
  set -- examples/transactions/tickets/main.mica examples/transactions/tickets/calendar.mica examples/apps/booking/rules.mica
  python3 "$host" init "$store" "$@"
  printf '%s' '{"action":{"op":"book","id":"a","room":"A","start":0,"end":15}}' | python3 "$host" submit "$store" r1 "$@"
  printf '%s' '{"action":{"op":"get","id":"a"}}' | python3 "$host" submit "$store" r2 "$@"
  printf '%s' '{"action":{"op":"book","id":"b","room":"B","start":0,"end":15}}' | python3 "$host" submit "$store" r3 "$@"
  printf '%s' '{"action":{"op":"cancel","id":"a"},"ticket":1}' | python3 "$host" submit "$store" r4 "$@"
)
```

第 1 版查询返回 `present`、序号 1、房间 A 和起止分钟 0、15。房间 B 获得序号 2 后，仍可在第 3 版取消 A 的原预约。只有预约成功才发号。即使预约簿一度清空，原样重订也会获得新号。取消时缺号、过期或与预约 ID 不符会失败，不写回执。已提交的取消用原请求号、原字节重试，仍返回原答复。

查询用新请求号。提交时带上实际核对过的 `ticket`，不要猜号或自动换成最新序号。序号只在同一库的连续历史中标识一笔预约，访问权限仍由宿主决定。不可跨库、跨备份恢复或跨规则沿用。此入口有独立状态格式，尚无升级核验。决定依赖整个库时仍应使用[版本条件](#只修改刚刚查看的版本)。运行 `python3 tests/apps/e2e.py BookingTickets` 可连同 [Mica 测试](../../examples/transactions/tickets/tests.mica)一起复核。

### 用两笔有效预约核对取消

同时保留甲乙两笔预约。拿甲的 ID 和乙的编号尝试取消，要求调用失败且不生成回执。再用甲自己的编号取消，核对完整答复、保留的乙和最后发出的编号。如果只试一个未发出的编号，测试就会漏掉仅凭编号删掉乙的实现。

[普通入口](../../examples/transactions/tickets/tests.mica)和[核验入口](../../examples/transactions/tickets/checked/tests.mica)的测试都用了 `!recover(returned(call), false)`。先求出实参，只要正常返回，哪怕结果写着 `stale`，`returned` 都会得到真。只有 Mica 主动拒绝才取备用值。配合一次成功取消，还能发现一律拒绝的实现。升级时若用 `--suite` 选取新版测试，须重新预览核准。

## 更换规则后重新核对预约

如果取消决定同时取决于预约和规则，选择[可核验的序号入口](../../examples/transactions/tickets/checked/main.mica)。两种序号入口共用[预约模块](../../examples/transactions/tickets/calendar.mica)。保留实际部署的全部原件。旧版两文件示例创建的库需要核准升级，回退仍用那两份原件。

在新终端从仓库根目录运行，先预约 A，再预览将最短间隔改为 5 分钟。候选入口会检查序号并按新规则逐笔验证有效预约。

```sh
store=$(mktemp -d)/tickets.sqlite
host=examples/transactions/host.py
dir=examples/transactions/tickets
set -- "$dir/main.mica" "$dir/calendar.mica" examples/apps/booking/rules.mica
python3 "$host" init "$store" "$@"
printf '%s' '{"action":{"op":"book","id":"a","room":"A","start":0,"end":15}}' | python3 "$host" submit "$store" r1 "$@"
set -- "$dir/checked/main.mica" "$dir/calendar.mica" examples/apps/booking/rules.mica
probe='{"action":{"op":"verify","id":"all"}}'
policy='{"gap":5}'
python3 "$host" upgrade "$store" "$@" --context --config "$policy" --check "$probe"
```

核对选中的库、当前和目标程序、配置、状态摘要与版本。将已核准的摘要赋给 `approval`。切换后，下方的 `submit` 查询会留下回执，届时不能再立即回退。要保留回退机会，可以用同样的输入执行 `observe`，去掉请求号。

```sh
python3 "$host" upgrade "$store" "$@" --context --config "$policy" --check "$probe" --approve "$approval"
printf '%s' '{"action":{"op":"get","id":"a"}}' | python3 "$host" submit "$store" lookup --context "$@"
```

确认仍要取消房间 A 从第 0 到第 15 分钟的第 1 号预约。将刚才查询答复里的摘要赋给 `contract`。重试时保留请求号、原字节和使用过的版本条件。

```sh
printf '{"action":{"op":"cancel","id":"a"},"ticket":1,"contract":"%s"}' "$contract" | python3 "$host" submit "$store" cancel --context "$@"
```

- 选择该部署时传 `--context`，直接用新入口建库也一样。Python 调用是 `host.application(paths, context=True)`。该选择计入部署身份。回退时指定**前一部署**的入口和原模式。只读查询 `receipt` 不需要入口和模式。
- 宿主在 `state`、`config` 和 `request` 之外传入 `reviewing` 和 `contract`。应用返回状态、`result` 列表和 `review` 文本。普通请求只能有一个答复和空核验标记。升级核验只能返回空列表和精确的 `"compatible"` 标记。原有状态与核准检查继续执行。
- 新回执附带当前 `contract`，覆盖已打开的数据库路径、库内标识、可执行程序、所选模块、模式和配置原字节。应用要求取消时提供它。升级核验时 `contract` 为空，预览不签发可用摘要。
- 摘要不授予权限。用旧请求号重放查询可能得到旧摘要或没有摘要的原答复。用新请求号重新查看并确认，不要自动替换摘要。同一库内恢复原程序和配置也会恢复原摘要。如果期间任何一次变动都应令决定失效，同时指定 `--if-revision`。

### 预览时找到冲突的预约序号

调大间隔时，核验入口按保存顺序检查有效预约。若第 4 号预约最先被拒绝，且第 3 号是与它冲突的第一笔在先预约，解析标准错误中 `message` 的 JSON 后会看到以下详情。

```json
{"details":{"prior_ticket":3,"current_ticket":4}}
```

取消过预约后，序号可能不连续。请在同一个可信库中核对 `review.revision` 和 `review.state`，按序号查找原记录。不要把序号当成列表下标。预览不生成应用回执，仍可立即回退。额外提交一次 `get` 会关闭这个窗口。诊断不授权取消。更新核验入口的源码也需要预览和核准切换。

### 搬移或恢复带序号的预约簿

无论是否启用 `--context`，宿主都会在建库事务中生成 16 字节随机标识，保存在 `mica_store` 表。回退规则时保留标识。从 `ea24e8d` 的旧上下文协议升级时，用当前核验入口和计划采用的配置执行上面的预览与核准步骤。保留旧宿主和原件供立即回退。历史回执仍可读取。

**恢复备份要使用新路径。** 备份可能带回相同的库标识，并在相同版本再次发出旧序号。恢复到原路径可能让迟到的取消请求重新生效。只选一个权威库，核对缺失的回执和待处理的写入，再用新请求号逐笔复核预约。搬移库后新决定需要新摘要。匹配的历史回执仍按原字节返回。

### 备份里查不到回执时

**缺少回执时，原请求的结果仍然未知。** 原库可能已经接受预约，也可能已经拒绝。用原请求号和原字节核对可信原库或单独保留的回执。原来指定了版本条件，还要核对答复中的 `if_revision`。不要用 `submit` 试探是否执行过。

在新终端运行下面的合成示例。首次预约前复制已经关闭且无人使用的临时库。保留原库供核对，在副本上模拟恢复。

```sh
dir=examples/transactions/tickets
host=examples/transactions/host.py
set -- "$dir/checked/main.mica" "$dir/calendar.mica" examples/apps/booking/rules.mica
demo=$(mktemp -d)
source_db="$demo/original.sqlite"
restored="$demo/restored.sqlite"
python3 "$host" init "$source_db" --context --config '{"gap":5}' "$@"
cp "$source_db" "$restored"
request='{"action":{"op":"book","id":"a","room":"A","start":0,"end":15}}'
printf '%s' "$request" | python3 "$host" submit "$source_db" r1 --context "$@"
printf '%s' "$request" | python3 "$host" receipt "$source_db" r1
```

原库两次返回相同结果。下面的只读查询在较早的副本上非零退出，标准输出为空。

```sh
printf '%s' "$request" | python3 "$host" receipt "$restored" r1
```

恢复库接收新请求之前，先用[核验入口](../../examples/transactions/tickets/checked/main.mica)预览切换。保留计划采用的间隔，指定非空的 `recovery_id`。每次恢复都选这段历史从未用过的标识，在备份之外留存记录。下面的值仅供本例使用。

```sh
probe='{"action":{"op":"verify","id":"all"}}'
policy='{"gap":5,"recovery_id":"restore-1"}'
python3 "$host" upgrade "$restored" "$@" --context --config "$policy" --check "$probe"
```

核对所选文件、前后部署、配置和状态。将核准过的摘要赋给 `recovery_approval`。

```sh
python3 "$host" upgrade "$restored" "$@" --context --config "$policy" --check "$probe" --approve "$recovery_approval"
```

下面的负例只在隔离副本上发送旧预约。预期报 `missing reviewed contract`，不改状态，也不新增回执。

```sh
printf '%s' "$request" | python3 "$host" submit "$restored" r1 --context "$@"
```

- `recovery_id` 非空时，预约和取消都必须带上当前 `contract`。省略或留空会沿用原预约规则。还有未核清的请求时，替换配置要保留这个标识。再次恢复时要换新标识。
- 已存在的匹配回执仍原样重放。此规则无法补回丢失的历史。先核清原决定，再授权新写入。新决定可以用 `observe` 查看，也可用新请求号提交 `get`。只有后者会留下回执，结束立即回退的机会。核对答复后，把返回的 `contract` 放入新的写入请求，另用新请求号。不要给旧重试自动补上新摘要。

运行 `python3 tests/apps/e2e.py BookingTickets` 可复核这些情形和[应用内测试](../../examples/transactions/tickets/checked/tests.mica)。

### 只改预约间隔

在恢复副本上把间隔改为 10 分钟，仍要保留恢复标识。预览时只指定一个字段和它的 JSON 值。

```sh
python3 "$host" upgrade "$restored" "$@" --context --check "$probe" --set-config gap 10
```

确认 `set_config` 是 `gap`，核对 `target_config` 是否等于预期原文 `{"gap":10,"recovery_id":"restore-1"}` 的 SHA-256，末尾不加换行。核准整次切换后，把核准值存入 `setting_approval`。

```sh
python3 "$host" upgrade "$restored" "$@" --context --check "$probe" --set-config gap 10 --approve "$setting_approval"
```

本例只设置一个顶层字段，其余原文保持不变。选中记录时会替换整份记录。文本值要带 JSON 引号，例如 `--set-config recovery_id '"restore-2"'`。在 Python 中给 `host.change` 传入 `set_config=("gap", b"10")`。候选应用仍会核验结果。配置改变后，新预约要重新核对摘要。

`--config` 会整份替换配置。本例使用 `--config '{"gap":10}'` 会移除恢复标识。在两份记录之间切换时，整份替换或回退若移除了顶层字段，预览会在 `removed_config_fields` 中列出字段名。这类操作要重新预览并核准。一次升级只能用一次 `--set-config`，不能与 `--config` 混用。

### 只改嵌套记录中的一项设置

如果应用的配置是 `{"policy":{"gap":5,"recovery_id":"restore-1"}}`，可用 `--set-config policy.gap 10` 只改间隔。Python 中传 `set_config=("policy.gap", b"10")`。核对 `set_config` 的完整路径，再用独立预期原文的摘要核对 `target_config`。前面的预约示例仍用顶层 `gap`。

用点分隔字段名，最多 32 段。每一级父记录都须已经存在，最后的字段可新增。宿主保留其余字节，候选程序仍要核验配置。

若用 `{"gap":10}` 替换整个 `policy`，就会删掉恢复标识。预览和变更回执中的 `"removed_config_members":{"policy":{"recovery_id":true}}` 指出遗漏的字段，不含旧值。这项比较覆盖升级或回退中两边对应的嵌套记录，跳过数组和类型切换。即使改成空字符串，字段也仍存在。请核对完整配置和相关默认值。新出现的遗漏提示会改变核准摘要，应用变更前须重新预览。

## 保留预约并更换规则

在支持相应选项的命令中，`--config`、`--check`、`--approve`、`--migrate-state`、`--set-config` 和 `--deployment` 各只能出现一次。迁移的源和目标摘要算一对。重复指定时，即使内容相同，宿主也会在打开数据库前停止。如果两次预览的预约间隔不同，请选定一份配置，只传入对应的核准值。Python 回退会恢复已保存的配置。调用 `host.change` 时如果没有升级核验请求 `check` 却传入替换配置 `config`，会抛出 `ValueError`。

接上面的例子，第 3 版只剩预约 `b`。两笔相邻预约即使都能查到，也可能违反新的 20 分钟间隔。[带核对的入口](../../examples/transactions/checked/main.mica)在一次 Mica 执行中，用候选规则的 `apply` 逐笔重放所有有效预约。出现无效记录、重复 ID 或冲突就停止，保留原规则和数据。

```sh
set -- examples/transactions/checked/main.mica examples/apps/booking/rules.mica examples/apps/booking/state.mica
probe='{"op":"verify","id":"all"}'
policy='{"gap":20}'
python3 "$host" upgrade "$store" "$@" --check "$probe" --config "$policy"
```

这一步只读打开数据库。`revision` 表示拟生效的下一版。核对可信源码、配置、检查请求和输出摘要。决定采用后，把预览的 `approval` 值原样赋给终端变量 `approval`。宿主切换前会重新检查。

遇到冲突时，命令非零退出，标准输出为空，没有核准值。从标准错误读取 JSON，再解析其中的 `message`，即可得到 Mica 诊断。预约入口只在冲突时查找第一对记录。`details.current` 指第一条被拒绝的预约，`details.prior` 指与它冲突的第一条在先预约。位置从 1 开始，按有效预约的保存顺序计算，计入其他房间。这里只指出一对冲突。

外层错误中的 `review.revision` 和 `review.state` 标明检查时的版本和原状态字节的 SHA-256。在同一个可信库中同时核对两者，再按位置查找预约。取消操作可能改变后续位置。状态变化时重新预览，诊断本身不授权写入。其他错误可能没有位置信息。

```sh
python3 "$host" upgrade "$store" "$@" --check "$probe" --config "$policy" --approve "$approval"
printf '%s' "$b" | python3 "$host" submit "$store" r4 "$@"
```

切换提交为第 4 版。重试 `r4` 仍然返回第 3 版的原答复。新请求改用带核对的入口和相同模块。在生成任何新的应用请求回执之前，可以用原程序和原文件预览回退到紧邻的上一部署。

```sh
set -- examples/transactions/main.mica examples/apps/booking/rules.mica examples/apps/booking/state.mica
python3 "$host" rollback "$store" "$@"
```

复核这份新预览，把本次的核准值赋给 `return_approval`。

```sh
python3 "$host" rollback "$store" "$@" --approve "$return_approval"
```

回退后第 5 版使用原规则和配置。重放旧答复不影响回退。即使新请求仅查询当前状态或遭到业务拒绝，只要新增应用请求回执就不能再回退。下一次切换会替换唯一的回退点。请独立保留原件，只选择一个权威数据库处理提交。

- `upgrade` 需要明确的 JSON 检查请求。省略 `--config` 沿用原配置字节。默认情况下，受信任的应用应返回 `"compatible"` 和完整原状态，宿主对编码后的状态逐字节核对。必须独立审阅业务核验逻辑，简单回传原状态无法证明规则兼容。
- 核准范围涵盖数据库路径和库标识、原部署和候选部署、两份配置、状态、下一版编号、最后一条回执的序号和检查请求原始字节。摘要标识经审阅的切换，操作权限仍由宿主和数据库访问控制决定。保留可信原库，回执只追加。原路径新建的库也要重新核准。备份可能带回原标识，恢复时请使用新路径。
- 没有标识的旧库请弃用仅凭路径识别库的待用核准值，在权威原件上重新预览。首次核准升级或回退前，宿主用本地设备号、文件编号和元数据变化时间参与计算库摘要，文件属性变化可能需要重新预览。打开期间请勿搬移或替换文件。预览保持只读，首次核准的变更会在同一事务中写入持久标识。已提交的历史决定仍可用原核准值查询。
- 写事务开始后再次核对快照。数据库变化就要重新审阅。部署变更也会推进版本号，旧的在途计算随之失效。历史回执保留原请求号和原字节。上述命令不改变原状态，不能自动删除冲突记录或迁移外部操作。

### 找回升级或回退的答复

两份核准可能得到相同配置。提交前先保存预览和完整的 `approval`。若答复丢失，在权威库中按核准值只读查询。接上例，两条命令分别返回第 4 版升级和第 5 版回退的原答复。

```sh
python3 "$host" change-receipt "$store" "$approval"
python3 "$host" change-receipt "$store" "$return_approval"
```

宿主在切换部署的同一事务中记录变更回执。变更回执和应用请求回执分别保存。查询两类回执都不会运行应用、写入数据或影响立即回退。Python 调用 `host.change_receipt(db, approval)` 返回答复原字节，查不到时返回 `None`。

回执只能证明这段历史里发生过这次变更。依据当前状态做决定前仍需重新核实。命令查不到回执时非零退出，标准输出为空。旧宿主没有记录变更回执，备份也可能早于变更。先核清缺失的记录，再决定是否授权新的变更。示例不会自动清理回执。

## 给旧预约补上人数

接上面的回退示例，第 5 版只有预约 `b`。保留旧程序、原文件和独立备份。先复制规则。

```sh
candidate=$(mktemp -d)
cp examples/apps/booking/rules.mica "$candidate/rules.mica"
```

编辑副本 `$candidate/rules.mica`。在 `Op` 记录的最后增加 `, seats: int = 1`，并在 `admit` 函数开头加上 `if entry.seats < 1 { fail "invalid seats"; }`。旧预约按一人处理。宿主无需理解人数。

默认升级仍要求状态字节不变。迁移时，先从可信原件独立确定完整的旧状态和预期新状态。下例直接使用这份合成预约簿的两份精确 JSON，按存储顺序编码，不含末尾换行。不要拿候选程序的输出当作预期。

```sh
set -- examples/transactions/checked/main.mica "$candidate/rules.mica" examples/apps/booking/state.mica
booking_state_digest() {
    python3 -c 'import hashlib, sys
print(hashlib.sha256(sys.argv[1].encode()).hexdigest())' "$1"
}
old_state=$(booking_state_digest '[{"end":120,"id":"b","op":"book","room":"A","start":104}]')
new_state=$(booking_state_digest '[{"end":120,"id":"b","op":"book","room":"A","seats":1,"start":104}]')
python3 "$host" upgrade "$store" "$@" --check "$probe" --migrate-state "$old_state" "$new_state"
```

核对 `state`、`target_state`、部署和配置，审阅通过后把本次 `approval` 填入 `migration_approval`。升级时，候选程序还要用同样的请求重新检查新状态，返回原样和 `"compatible"`。第 6 版生效后，重放 `r4` 仍得到第 3 版的答复。在创建任何新的应用请求回执之前可以反向核对两份摘要，预览回退。

```sh
python3 "$host" upgrade "$store" "$@" --check "$probe" --migrate-state "$old_state" "$new_state" --approve "$migration_approval"
printf '%s' "$b" | python3 "$host" submit "$store" r4 "$@"
set -- examples/transactions/main.mica examples/apps/booking/rules.mica examples/apps/booking/state.mica
python3 "$host" rollback "$store" "$@" --migrate-state "$new_state" "$old_state"
```

确认回退预览后，将它的 `approval` 填入 `restore_approval`。第 7 版恢复第 5 版的状态原件、程序和配置。本例由候选应用直接读入旧状态。摘要和二次检查不能替代对转换规则的独立审核。

```sh
python3 "$host" rollback "$store" "$@" --migrate-state "$new_state" "$old_state" --approve "$restore_approval"
```

## 给已有预约编号

带核验的普通预约保存操作列表，[带编号的应用](../../examples/transactions/tickets/checked/main.mica)需要日历。仅在首次编号时，用[转换程序](../../examples/transactions/tickets/number/main.mica)按保存顺序发号。它无法找回缺失的历史。独立保留原文件、可执行程序和备份。在新的终端中使用下面两笔合成预约。

```sh
host=examples/transactions/host.py
d=examples/transactions
t=$d/tickets
rules=examples/apps/booking/rules.mica
store=$(mktemp -d)/number.sqlite
set -- "$d/checked/main.mica" "$rules" examples/apps/booking/state.mica
python3 "$host" init "$store" "$@" --config '{"gap":5}'
printf '%s' '{"op":"book","id":"A","room":"A","start":30,"end":60}' | python3 "$host" submit "$store" a "$@"
printf '%s' '{"op":"book","id":"B","room":"A","start":70,"end":120}' | python3 "$host" submit "$store" b "$@"
python3 "$host" check "$t/number/main.mica" "$t/calendar.mica" "$rules"
python3 "$host" check "$t/checked/main.mica" "$t/calendar.mica" "$rules" --context
```

独立核对两个程序和原库。此处的预期目标为只含一个日历的列表，`issued` 为 2，`live` 依次保存原预约 A、B 和各自的编号 1、2，预约内容不变。下列摘要按键排序的 UTF-8 JSON 计算，不含额外空格和末尾换行。不要用转换程序的答复作为预期。实际变更中每一笔归属都须有独立依据，仅有总额无法确定各作业的份额。

```sh
old_state=cefc03596bf24f3352b6f3b0c59d119622b7fd97ea84d21d79c68efd1bf4dfb9
new_state=ffbac62bf019b87292538935db39169f8dec3f69492eca0537462b1cfb654dde
set -- "$t/checked/main.mica" "$t/calendar.mica" "$rules" --context \
  --config '{"gap":5,"recovery_id":"numbered-1"}' --check '{"action":{"op":"verify","id":"all"}}' \
  --migrate-state "$old_state" "$new_state" --convert-with "$t/number/main.mica" "$t/calendar.mica" "$rules"
python3 "$host" upgrade "$store" "$@"
```

依次核对 `converter` 和 `target` 与前面两份已审阅的部署摘要。核对目标库、配置、新旧状态摘要和检查请求。使用全新的恢复标识，避免旧操作沿用新编号。核准后，将这次预览的 `approval` 赋给 `number_approval`。

```sh
python3 "$host" upgrade "$store" "$@" --approve "${number_approval:?}"
printf '%s' '{"action":{"op":"get","id":"B"}}' | python3 "$host" observe "$store" \
  "$t/checked/main.mica" "$t/calendar.mica" "$rules" --context
set -- "$d/checked/main.mica" "$rules" examples/apps/booking/state.mica --migrate-state "$new_state" "$old_state"
python3 "$host" rollback "$store" "$@"
```

第 3 版观察结果应为编号 2。观察不写回执。核对回退到原程序的预览后，把单独的回退核准值赋给 `undo_numbering`。

```sh
python3 "$host" rollback "$store" "$@" --approve "${undo_numbering:?}"
```

第 4 版恢复原列表。回退使用原状态字节和反向摘要。新请求一旦写入回执就不能再回退。原有回执仍对应原请求。

只有 `upgrade` 接受 `--convert-with`，须列出转换程序自己的 `main.mica` 和全部导入文件。Python 把路径列表作为 `convert_with` 传给 `host.change`。新旧状态摘要都必填。预览和应用变更时，转换程序各执行一次，只接收原状态。宿主按独立的目标摘要核对输出列表，目标程序还须核验并原样返回该列表。每次调用都受原有应用限额约束。核准包括转换程序的部署摘要。转换程序、快照或最后一条回执发生变化时要重新审阅。状态字节不变时使用普通升级，无需迁移。

### 定位迁移失败

使用 `--convert-with` 时，两份程序都可能在 `main.mica` 的同一行报错。任一次调用中 Mica 报错时，读取宿主 `E_TRANSACTION` 的 `migration` 字段。Python 可读 `ApplicationError.migration`。原始 `message` 及已有的输入或输出路径都会保留。

| `migration.stage` | 用哪个已审阅程序核对 `migration.deployment` | 用哪份状态的摘要核对 `migration.state` |
| --- | --- | --- |
| `converter` | 转换程序及其导入文件 | 作为全部输入的原列表 |
| `target` | 目标程序及其导入文件，沿用所选上下文模式 | 核验输入中 `state` 下的转换结果列表 |

修改前先与对应的 `check` 部署摘要比对。例如，转换程序的 `input_path` 为 `[0]` 时指向原列表首项。目标程序的 `["state",0]` 指向转换后列表的首项。阶段只说明哪次调用失败。仍需核对原数据、配置和规则，再决定修改哪里。宿主发现摘要不符、测试套件失败时均无 `migration` 字段。诊断不能用于核准。

## 在现有 Python 进程中连续提交

处理多次独立请求时，可以复用 Python 解释器。下面仍然**每次**核对程序和选定的模块，分别打开、提交并关闭数据库。每个新的业务决定都由 Mica 做出。重放 `first` 会返回原回执。后续失败不撤销已经提交的请求。

```sh
python3 - <<'PY'
from contextlib import closing
from pathlib import Path
from tempfile import TemporaryDirectory
from examples.transactions import host

sources = [Path("examples/transactions/checked/main.mica"),
           Path("examples/apps/booking/rules.mica"), Path("examples/apps/booking/state.mica")]
a = b'{"op":"book","id":"a","room":"A","start":60,"end":90}'
b = b'{"op":"book","id":"b","room":"A","start":104,"end":120}'
requests = [("first", a), ("second", b), ("first", a),
            ("release", b'{"op":"cancel","id":"a"}'), ("next", b),
            ("lookup", b'{"op":"get","id":"b"}')]

with TemporaryDirectory() as tmp:
    store = Path(tmp) / "book.sqlite"
    with host.application(sources) as app:
        host.initialize(store, app, b'{"gap":15}')
    for key, raw in requests:
        with host.application(sources) as app, closing(host.connect(store)) as db:
            response = host.submit(db, app, key, raw)
        print(response.decode(), end="")
PY
```

顺序应为 `booked, conflict, booked, cancelled, booked, present`，对应版本为 `1, 1, 1, 2, 3, 3`。示例结束后临时库会清理。需要持久保存时使用已有的可信库，仅在首次建库时初始化。单次处理期间保持程序和源码不变。

原始 JSON 可传入 `bytes` 或 `bytearray`。宿主在核验前固定可变输入的内容，配置、升级检查和历史回执查询也遵守相同约定。重试时保留相同字节。无需监听、共享写事务或扩大应用权限。

## 离线对照与后续

`python3 tests/apps/replay.py` 重放两版 Mica、应用测试和同输入的两版 Python。`python3 tests/apps/e2e.py` 另测权限、错误和预算。`python3 tests/apps/score.py` 显示目前缺失的 Agent 指标。[计量办法](evaluation.md) 单列真实变更总成本。公开用例只做回归。

需要缩短全量端到端检查的等待时，可用 `python3 tests/apps/e2e.py --parallel`。最多三个独立进程分组执行，按组依次输出报告。任意一组失败，整个命令就失败。串行运行或指定个别测试时省略该选项。

后续需要评估多次迁移的历史、回执保留、本地服务、显式授权的包接口、跨模块十次盲改以及不指定语言时的自主选择率。

## 在 Rust 进程内连续检查源码

可选特性 `app-check` 在关闭默认特性时也能使用。宿主为每个项目保留一个
`mica_runtime::app_check::Checker`。每次传入以逻辑文件名为键的完整源码，
包括 `main.mica`、可选的 `tests.mica` 和它们导入的全部模块。不能夹带无关文件。
最多 32 个文件，源码共 65,536 个 UTF-8 字节。检查器只做静态检查，不读文件、不执行测试、不授予权限。
每次单独启动 CLI 仍从头编译。下例的路径相对于 `examples/` 中的 Rust 示例文件。

```rust
use mica_runtime::app_check::Checker;
use std::collections::BTreeMap;

fn main() {
    let files = |tests: &str| BTreeMap::from([
        ("main.mica".into(), include_str!("apps/decision/main.mica").to_owned()),
        ("tests.mica".into(), tests.to_owned()),
    ]);
    let tests = include_str!("apps/decision/tests.mica");
    let mut checker = Checker::default();
    assert_eq!(checker.check(files(tests)), Ok(0));
    assert_eq!(checker.check(files(tests)), Ok(2));
    assert_eq!(checker.check(files(&format!("{tests}\n"))), Ok(1));
    let report = checker.impact("main.mica", "classify").unwrap();
    assert_eq!(report["incomplete"], false);
}
```

`Ok(n)` 表示跳过解析的模块数。源码完全相同时沿用上次成功的检查。
在改动的模块中，若声明的字节完全相同，仍从原行的第一列开始，且结束后紧跟换行符，`check` 可以跳过该声明的词法分析和解析。
文件大小改变时，检查器按行定位新的字节偏移。若声明仍与其他入口共享，位置改变后会重新解析。文件大小不变时只尝试原偏移。
其间的源码片段必须能独立解析为完整的顶层语句或声明。若解析失败，由全量检查决定先报告哪个错误。局部复用不计入跳过的模块数。
检查器核对入口及能力声明，再按声明名称顺序重查变动的函数体和测试体。改动模块中保留下来的 `matched()` 调用仍须核对当前参数字段。

每个检查器最多记住一份未绑定的 `matched()` 查询模板，供新解析的调用复用。解码后的查询文本必须逐字相同。
即使整个应用重新检查，也可复用这份模板。每个新调用仍要核对当前参数字段，错误指向本次源码。
查询文本变化时替换模板，当前程序不再引用时清掉这份记录。需要独立重编查询时，新建检查器即可。
CLI 不在两次调用之间保留模板。

文件集合、导入关系或非测试声明的名称、所属模块、签名（含记录字段）变化时完整重编。
例如函数移到另一模块后，未改的调用方可能缺少导入。测试不能被调用，改名不影响其他测试的检查。
复用期间若解析失败，按原导入顺序重查，保留首条诊断的位置。`Err` 返回静态诊断 JSON 并清空会话。

每套入口及模块绑定使用独立检查器。`impact(file, symbol)` 只返回该入口内的静态依赖，`None` 表示指定文件中没有该符号或检查未通过。共享文件的关联范围由宿主逐入口汇总。见[六入口回归](../../tests/app_check.rs)中的绑定和测试名单。

若两个入口绑定同一个模块，宿主可指定复用另一入口上次检查成功的**解析结果**。
仍须分别提供两个入口的完整源码。例如，上述回归的前两个入口可以这样检查。

```rust
booking.check(booking_files)?;
let reused = transactions.check_with(
    transaction_files,
    &[("rules.mica", &booking), ("state.mica", &booking)],
)?;
assert_eq!(reused, 2); // 两个检查器起初都为空。
```

文件名和源码字节都相同时才允许共享。复用成功的类型检查前，接收方还会逐一核对所有直接和间接导入的文件名与完整源码。
例如，字段类型可能来自间接导入的模块。只要依赖不同，接收方就按自己的定义重新检查共享的语法树。
签名变化仍会使调用方的原检查失效。各入口独立计算静态影响。
源码不符、缺少依赖或名称冲突时，回到原解析流程。`main.mica`、`tests.mica` 以及含
`matched()` 的模块不跨入口共享。查询模板需要按当前入口的参数记录校验。
重复指定同名文件时取首项。列表超过 32 项时不共享。复用前仍检查原模块数量与总字节限制。

返回值计入跨入口跳过的解析。调用结束后不保留对另一检查器的引用。
两边可独立更新或释放，最后一个持有者释放时才回收共享声明。
独立全量核对时，用新检查器调用 `check`。
见[测量结果](../../scripts/compile/README.md#checking-edits-in-memory)。

```sh
cargo test --offline --locked -p mica-runtime --no-default-features --features app-check --lib --test app_check -- app_check::tests shared_symbol_across_explicit_entries shared_modules_keep_entry_local_diagnostics
```

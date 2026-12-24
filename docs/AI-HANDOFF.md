# AI 接手手册（LiveMaker 原版运行时还原）

## 目标
还原 LiveMaker **原版引擎**的运行行为，使同一版本制作的游戏自然运行。不是“让某款游戏能跑”。

## 开工顺序（每次新会话）
1. 读 `docs/runtime-matrix-D.md` 第 0、2 节，再读要做的工作项（W-xx）所在的行。
2. 读 `docs/function-matrix-C.md` 中与该工作项相关的函数行（表达式层已基本对齐 CrySirror）。
3. 跑基线：`cd ~/lm-wasm-integration-test && cargo test --release 2>&1 | grep -E "^test result|FAILED"`，记录通过数。
4. 只做一个工作项；改完再跑同一条命令，通过数不得下降。

## 证据规则
- 每个行为结论写明级别 A/B/C/D/E 和来源（文件:行号 或 原版地址 `0x1xxxxx`）。
- 仅来自 CrySirror 无地址依据的，记 D；仅来自脚本推断的，记 E。E/D 级不得写成“已还原”。
- 遇到与 CrySirror 不一致且你的实现有真实语料依据时，**保留你的行为**，在矩阵里记录差异和依据（参考 C 矩阵 D-1…D-12）。

## 禁止事项
- 不得加以游戏名、文件名、页号为条件的分支（游戏特例只能出现在测试输入轨迹里）。
- 不得为了让某个脚本通过而静默吞掉错误；无法实现的行为返回明确的“尚未实现”并计入矩阵。
- 不得凭空设计“看起来合理”的语义；先找依据，找不到就标 E 并写进待验证清单。

## 完成定义（每个改动）
1. 矩阵对应行更新（状态、证据级、来源）。
2. 有可重放测试（同一输入轨迹，两次运行状态一致；优先断言 PC/调用栈/事件顺序/时间）。
3. 全量 `cargo test --release` 通过。
4. 在提交说明中写：改了什么、依据级别、保留了哪些已知差异。

## 语料扫描工具（examples/）
- `scan_arity`：每个函数 ID 的调用次数与参数类型签名。
- `scan_db_seq`：DB 函数的调用序列。
- `scan_div`：`/` 与 `%` 的使用上下文。
- `scan_temp`：搜索某个变量/函数在脚本里的上下文（改动里的字符串即可复用）。
用法：`cargo run --release --example scan_arity > /tmp/usage.txt`。

## 许可证提醒
CrySirror 的 `crysirror-livemaker` 为 GPL-3.0-or-later。移植其行为/代码前确认你的项目许可证兼容，并在文件头注明来源。

## 宿主层规则（2026-12 起）
- “禁止按游戏名/文件名分支”同样适用于 `index.html` 和 `tools/`。
- VM 决定画什么、画在哪（`render_list()`），网页只负责照着画。新画法规则写进 `vm_eval.rs` 并带单测。
- 修 bug 前先说清缺的是哪条引擎规则；找不到依据标 E，并让用户在电脑原版上核对。
- 现状与待办见 `docs/host-compose-matrix.md`。

## 构建与验收
```
python3 tools/prepare.py <游戏 exe>   # 内部的 export_assets 必须带 --frame-files，否则多帧图静止
cargo test --release                  # 全部通过才算（缺 rustdoc 的环境里文档测试会报错）
bash tools/build_wasm.sh && python3 -m http.server 8080
```

# W03 — Wait 全语义（实现记录，待 Termux 验收）

## 行为模型

依据 CrySirror `crysirror-livemaker/src/vm.rs` 中 `TComWait` 的地址注释：begin `0x1983D0`、tick `0x198428`、StopEvent 读取 `0x19849C`。这是 A 级反汇编转述线索；仍须用原版/真实游戏轨迹复核，不把与 CrySirror 一致等同于已经完整还原。

`PendingWait` 保存：

- Calc 的解析树（不在 begin 阶段缓存真假值）；
- 剩余毫秒数、首 tick 跳过标记、上一次 Wait tick 的虚拟时间；
- begin 阶段求值一次的 StopEvent。

每个 VM tick 都重新求值 Calc。Calc 为假时 Wait 完成；没有 Calc 时按 CrySirror 的 `truthy_or(calc, true)` 视为真。正 Time 在首个 tick 不扣时长，之后按两个 Wait tick 之间的虚拟时间扣减。Time=0 不设置超时；负 Time 钳制为 0，因此都持续等待 Calc 变假。

StopEvent 只门控事件派发，不停止虚拟时钟。Timer 到期而 StopEvent=true 时仍留在队列，Wait 结束后再派发。当前非 Timer 宿主事件入口尚未加入统一队列：Wait 正在 StopEvent=true 时，`emit_event` 返回显式错误；W-05 应将其替换为统一排队，而不是静默丢弃。

事件回调在 Wait 期间运行时，原 Wait 放入 `resume_waits`，回调返回后恢复原 PC 后的等待状态，不重新执行 Wait 命令。快照与 W01 Trace 同时保存 active/suspended Wait 的剩余时间、StopEvent 与 Calc 重检查状态。

## 实现位置

- `src/vm_project.rs`: `PendingWait`、`execute_wait`、`step_inner` Waiting 分支、`event_delivery_stopped`、`emit_event` 与快照恢复。
- `src/wasm_api.rs`: W01 Trace 对 active/suspended Wait 的 JSONL 字段。
- `docs/runtime-matrix-D.md`: 0x07 行、第 4 节与 W-03 工作项。

## 新增测试

- `wait_rechecks_non_menu_calc_on_every_tick`
- `wait_with_zero_time_is_indefinite_until_calc_becomes_false`
- `wait_skips_first_tick_before_counting_positive_time`
- `wait_negative_time_is_zero_and_does_not_block_calc_rechecks`
- `stop_event_keeps_due_timer_queued_until_wait_finishes`
- 保留菜单 Wait、事件回调后恢复 Wait、Timer callback 相关回归。

## 验收状态

代码与测试已写入，但当前执行容器无 `cargo`/`rustc`，没有编译或运行测试。必须在目标 Termux 环境运行：

```sh
cd ~/lm-wasm-integration-test
cargo test --release --no-fail-fast
```

事件队列统一化、鼠标事件与 Idle 事件仍属于 W-05，不属于本次已完成范围。

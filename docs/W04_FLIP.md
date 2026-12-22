# W04 — Flip 与 primary/back 屏（实现记录，待 Termux 验收）

## 行为模型

依据 CrySirror `crysirror-livemaker/src/vm.rs` 的原版地址注释：Flip begin `0x19B124`、根对象迁移 `0x19AFF0`、finish `0x19B638`。CrySirror 的 wipe 工厂 `0x165450` 涉及 39 种视觉转场；本工作项只实现屏幕/对象树与虚拟时间状态，不实现 wipe 像素。

- `Wipe` 超出 `0..=0x26` 时归零；`Time` 最小为 1ms；`Wipe=0` 的持续时间为 0，在下一次 VM tick 完成。
- `Act=0`：把当前 primary 屏上未列入 Targets 的根对象移动到 back 屏。
- `Act=1`：只把 Targets 列出的根对象移动到 back 屏。
- Flip 完成时 `from_screen ^ 1` 成为 primary。
- `Delete=true` 时递归删除 outgoing screen 的根对象及其子对象，但保留 SaveCabinet。
- `StopEvent` 控制 Flip 期间的事件派发。StopEvent=false 时允许回调临时占用 VM 调用栈；Flip 进入 `resume_flips`，虚拟时间仍继续推进，回调返回后恢复 Flip。

primary/back 是 `EvalContext` 的两个屏幕身份。对象真实父级由 ObjectMeta 保存；`PR_PARENT` 按当前 primary 动态导出：primary 根为字节空串，back 根为 `0x01`，子对象返回实际父对象名。这样切换 primary 时不用把所有根对象的显式 Parent 属性批量改写。`ListCompo` 和屏幕坐标根判断使用同一派生父级。

Flip 保留 Reverse、Param[2]、Source 等转场参数供之后渲染层使用；Shadow wipe（19）缺失 Source 时明确阻塞。当前不对 Reverse/Param 做像素或动画解释，也不把这部分标记为完成。

## 实现位置

- `src/vm_project.rs`: `PendingFlip`、`execute_flip`、`finish_flip`、Waiting 分支、StopEvent/回调暂挂、虚拟时间与 snapshot/restore。
- `src/vm_eval.rs`: primary/back 屏标识、对象树迁移、动态 PR_PARENT。
- `src/cabinet.rs`: 既有 Cabinet 逻辑沿 back screen 运行；Flip Delete 特意保留 SaveCabinet 对象。
- `src/wasm_api.rs`: W01 Trace 导出 primary/back 与活动/暂挂 Flip 状态；对象 Parent 使用派生值。

## 新增测试

- `flip_moves_non_target_roots_to_back_then_swaps_primary_after_time`
- `flip_act_one_moves_only_listed_roots_to_incoming_screen`
- `flip_delete_removes_outgoing_roots_but_preserves_save_cabinet`
- `flip_wipe_zero_finishes_on_the_next_vm_tick_without_clock_advance`
- `flip_stop_event_blocks_host_event_dispatch_until_flip_finishes`
- `flip_clock_advances_while_an_event_callback_temporarily_owns_the_vm_stack`

## 验收状态与明确限制

代码与测试已写入，但当前执行容器无 `cargo`/`rustc`，没有编译或运行测试。必须在目标 Termux 环境运行：

```sh
cd ~/lm-wasm-integration-test
cargo test --release --no-fail-fast
```

本次没有做 39 种 wipe 的像素绘制、屏幕合成或渲染器切换；这些仍属于 W-10。真实游戏的 Flip 轨迹、Cabinet 与多次连续 Flip 尚待 W01 Trace + Termux E2E 验收。

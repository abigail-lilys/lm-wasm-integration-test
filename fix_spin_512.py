#!/usr/bin/env python3
"""空转阈值 4096 -> 512 (撤销我上次的过度调整)。
证据(来自你的测试输出):
 - tests 的步数预算是 6000(wasm_api_map_advance STEP_BUDGET=6000, wasm_api_smoke 6000)；
 - 3 条指令的等待循环命中 4096 次要 ~12286 步 > 6000，预算先耗尽 -> 返回 max_steps，测试在 5 轮后 "stopped after 5 consecutive max_steps"
   或 "unexpected interactive status: max_steps"，4 个测试变红 (map_outer_world_and_combat_probe / map_walk_probes_rec_no_and_events /
   queue_key_walks_one_cell_per_call / api_interactive_session_reaches_second_dialogue)。
 - 原来的 16 会误判 ■関数 `最大プライオリティを返す` (遍历 ~38 个控件，每个 pc 命中 38 次)。
512 同时满足: 大于 38 次的正常循环；3 条指令循环 512x3=1536 步 < 6000 预算内就能检出。
这仍是启发式阈值，不是正确的等待检测；L4 的通用等待状态做出来后应整个删掉。
用法: cd ~/lm-wasm-integration-test && python3 fix_spin_512.py"""
import sys, shutil, pathlib
p = pathlib.Path('src/wasm_api.rs'); t = p.read_text(encoding='utf-8')
old = "if *c >= 4096 {"
if t.count(old) != 1: sys.exit(f'锚点未唯一命中 count={t.count(old)}')
shutil.copy(p, str(p)+'.bak_spin512'); p.write_text(t.replace(old, "if *c >= 512 {"), encoding='utf-8'); print('OK')

#!/usr/bin/env python3
"""根因修复(回归): 标题要点两次「はじめから」，且之后游戏内菜单(0108)永远不让出 need_choice。
链条(来自你的日志 + 0000003A/0087 脚本):
 1) 标题页 0000003A 的 pc38 `Call ■選択実行(0087)` 返回后，pc44 读「選択値」。以前菜单分派(两段回调)会把 選択値 写好，
    choice_injected 一直为 true，所以 pc44 不会让出。
 2) 我加的复位(0087 pc==110 复位 choice_injected)让 pc44 的旧机制条件 `!choice_injected && 标题页 pc44` 成立 -> 再让出一次 need_choice，要第二次点击。
 3) 第二次 choose() 又把 choice_injected 置 true，之后没人复位 -> 进入游戏后 0108 菜单(pc35)的 `!choice_injected` 永远不满足，退化成 need_action。
改法: 旧机制的让出再加一个条件「選択値 仍为空」。分派已经写好 選択値 就不再让出，也就不会有第二次点击和残留的 true。
用法: cd ~/lm-wasm-integration-test && python3 fix_title_double_click.py"""
import sys, shutil, pathlib
p = pathlib.Path('src/wasm_api.rs'); t = p.read_text(encoding='utf-8')
def sub(t, old, new, name):
    if t.count(old) != 1: sys.exit(f'锚点未唯一命中: {name} (count={t.count(old)})')
    return t.replace(old, new)
t = sub(t, "                    || (Some(page) == s.title_page && pc == 44))",
           "                    || (Some(page) == s.title_page && pc == 44 && selection_empty(&s.rt)))", 'title cond')
t = sub(t, "fn menu_present(rt: &VmProjectRuntime) -> bool {",
           "fn selection_empty(rt: &VmProjectRuntime) -> bool {\n"
           "    match rt.eval_context().get(&enc(\"選択値\")) {\n"
           "        Some(EvalValue::String(b)) => b.is_empty(),\n"
           "        None | Some(EvalValue::Null) => true,\n"
           "        _ => false,\n    }\n}\n\nfn menu_present(rt: &VmProjectRuntime) -> bool {", 'helper')
shutil.copy(p, str(p)+'.bak_title2'); p.write_text(t, encoding='utf-8'); print('OK')

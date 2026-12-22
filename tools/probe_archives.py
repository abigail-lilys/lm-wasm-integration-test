#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-or-later
"""诊断“资源清单里没有”：列出游戏目录里的文件，逐个尝试把 exe/.dat/.ext/.001 当 LiveMaker 归档打开，
统计扩展名与顶层目录，并按名字片段搜索缺失资源。只读，不写任何文件。
用法: python3 tools/probe_archives.py [游戏目录]"""
import collections
import sys
from pathlib import Path

sys.path.insert(0, str(Path.home() / "pylivemaker/src"))
from livemaker.archive import LMArchive

GAME_DIR = Path(sys.argv[1] if len(sys.argv) > 1 else "/storage/emulated/0/0loli/Fairyland Hunter Legend")
MISSING = """グラフィック\\マップチップ\\自宅\\自宅.gal
グラフィック\\ドット\\ドットキャラ\\主人公\\主人公（正面）.gal
グラフィック\\ゲージ\\主人公ゲージ\\主人公ゲージ枠背景.gal
グラフィック\\ゲージ\\主人公ゲージ\\主人公HPゲージ.gal
グラフィック\\文字\\主人公ゲージ\\文字（HP）.gal
グラフィック\\文字\\文字（Lv）.gal
グラフィック\\文字\\文字（Lv数字）.gal
グラフィック\\文字\\主人公ゲージ\\HPメーター用数字（12x18）.gal
グラフィック\\インターフェース\\コマンド枠\\会話背景（ドラクエ風）2.gal""".splitlines()

print(f"== 游戏目录 {GAME_DIR}")
files = sorted(p for p in GAME_DIR.rglob("*") if p.is_file())
for p in files[:80]:
    print(f"  {p.relative_to(GAME_DIR)}\t{p.stat().st_size}")
if len(files) > 80:
    print(f"  ... 共 {len(files)} 个文件")

cands = [p for p in files if p.suffix.lower() in (".exe", ".dat", ".ext") or p.suffix[1:].isdigit()]
print(f"\n== 候选归档: {[p.name for p in cands]}")
for p in cands:
    print(f"\n--- 打开 {p.name} ({p.stat().st_size} 字节)")
    try:
        with LMArchive(str(p)) as arc:
            infos = arc.infolist()
            names = [i.name.replace("\\", "/") for i in infos]
    except Exception as e:
        print(f"  打不开: {type(e).__name__}: {e}")
        continue
    ext = collections.Counter(Path(n).suffix.lower() for n in names)
    top = collections.Counter(n.split("/")[0] for n in names)
    print(f"  条目数 {len(names)}；扩展名 {dict(ext.most_common(8))}")
    print(f"  顶层目录 {dict(top.most_common(12))}")
    for m in MISSING:
        base = m.replace("\\", "/").split("/")[-1]
        exact = [n for n in names if n.lower() == m.replace("\\", "/").lower()]
        part = [n for n in names if base.lower() in n.lower()][:3]
        print(f"  {'命中' if exact else ('同名异路径' if part else '无')}\t{m}" + (f"\t-> {part}" if part and not exact else ""))

#!/usr/bin/env python3
# 用法（在项目根目录）: python3 gen_lpm_index.py
# 扫描 testdata/txt 下所有 .lpm（Shift_JIS 菜单源文件），写出 assets/data/lpm.index.json:
#   {"files": ["グラフィック/タイトル/ボタン.lpm", ...]}   （路径相对 testdata/txt，用 / 分隔）
# 网页宿主按这个清单从 ./testdata/txt/<路径> 取文件，再用 vm.add_file_utf8 注入。
import json, pathlib

root = pathlib.Path("testdata/txt")
if not root.is_dir():
    raise SystemExit("找不到 testdata/txt，请在项目根目录运行")
files = sorted(p.relative_to(root).as_posix() for p in root.rglob("*") if p.is_file() and p.suffix.lower() == ".lpm")
out = pathlib.Path("assets/data/lpm.index.json")
out.parent.mkdir(parents=True, exist_ok=True)
out.write_text(json.dumps({"files": files}, ensure_ascii=False, indent=1), encoding="utf-8")
print(f"{len(files)} 个 .lpm -> {out}")
for f in files:
    print("  ", f)

#!/usr/bin/env python3
"""add_image_sizes.py —— 读每张 PNG 的头部，把单帧宽高写进 assets/manifest.json（width/height）。
多帧条带的宽度 = PNG 宽 / frames。重跑 build_manifest.py 之后要再跑一次本脚本。"""
import json, os, shutil, struct, sys
p = "assets/manifest.json"
m = json.load(open(p, encoding="utf-8"))
if not os.path.exists(p + ".bak_imgsize"): shutil.copy(p, p + ".bak_imgsize")
done = miss = 0
for key, r in m["resources"].items():
    path = r.get("path", "")
    if r.get("type") != "image" or not path.lower().endswith(".png"): continue
    if not os.path.exists(path): miss += 1; continue
    with open(path, "rb") as f: head = f.read(24)
    if head[:8] != b"\x89PNG\r\n\x1a\n": miss += 1; continue
    w, h = struct.unpack(">II", head[16:24])
    n = max(1, int(r.get("frames", 1) or 1))
    r["width"], r["height"] = w // n, h
    done += 1
json.dump(m, open(p, "w", encoding="utf-8"), ensure_ascii=False, indent=1)
print(f"已写入尺寸 {done} 张，缺失/非PNG {miss} 张")

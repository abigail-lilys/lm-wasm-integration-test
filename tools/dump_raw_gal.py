#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-or-later
"""把 frames_report.txt 里帧条生成失败的 GAL 原文件，从 exe 归档里原样导出到 raw_gal/，并打包成 raw_gal.tar.gz。
用法: python3 tools/dump_raw_gal.py            # 每种错误各取最多 2 个样本（体积小）
      python3 tools/dump_raw_gal.py --all-failed   # 导出全部失败项
"""
import sys, tarfile
from pathlib import Path

sys.path.insert(0, str(Path.home() / "pylivemaker/src"))
from livemaker.archive import LMArchive

EXE_PATH = "/storage/emulated/0/0loli/Fairyland Hunter Legend/妖精ハンター伝説.exe"
REPORT = Path("assets/frames_report.txt")
OUT = Path("raw_gal")

rows = []
for line in REPORT.read_text(encoding="utf-8").splitlines():
    parts = line.split("\t")
    if len(parts) >= 4 and parts[3].startswith("STRIP_FAILED"):
        rows.append((parts[3], parts[0]))
if not rows:
    sys.exit("frames_report.txt 里没有 STRIP_FAILED 项")

picked, seen = [], {}
for err, name in rows:
    key = err.split(":")[0] + ":" + err.split(":", 1)[-1][:40]
    if "--all-failed" in sys.argv or seen.get(key, 0) < 2:
        seen[key] = seen.get(key, 0) + 1
        picked.append((err, name))

want = {n[:-4].lower() + ".gal": (e, n) for e, n in picked}      # 报告里是 .png；归档里是 .gal/.galx
OUT.mkdir(exist_ok=True)
index = []
with LMArchive(EXE_PATH) as arc:
    for info in arc.infolist():
        norm = info.name.replace("\\", "/")
        stem = norm.rsplit(".", 1)[0].lower()
        for k, (err, name) in want.items():
            if stem == k[:-4]:
                dest = OUT / norm
                dest.parent.mkdir(parents=True, exist_ok=True)
                dest.write_bytes(arc.read(info))
                index.append(f"{norm}\t{err}")
with open(OUT / "index.txt", "w", encoding="utf-8") as f:
    f.write("\n".join(index) + "\n")
with tarfile.open("raw_gal.tar.gz", "w:gz") as tf:
    tf.add(str(OUT), arcname="raw_gal")
print(f"导出 {len(index)} 个原文件 -> raw_gal.tar.gz")
for l in index: print(" ", l)

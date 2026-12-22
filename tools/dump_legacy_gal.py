#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-or-later
"""把 galx 解不了的 GAL（目前是旧版 Gale1xx 多帧）原样导出到 legacy_gal/ 并打包 legacy_gal.tar.gz，附头部诊断。
用法: python3 tools/dump_legacy_gal.py"""
import struct, sys, tarfile
from pathlib import Path

sys.path.insert(0, str(Path.home() / "pylivemaker/src"))
sys.path.insert(0, str(Path(__file__).resolve().parent))
from livemaker.archive import LMArchive
import galx

EXE_PATH = "/storage/emulated/0/0loli/Fairyland Hunter Legend/妖精ハンター伝説.exe"
OUT = Path("legacy_gal")
OUT.mkdir(exist_ok=True)
rows = []
with LMArchive(EXE_PATH) as arc:
    for info in arc.infolist():
        norm = info.name.replace("\\", "/")
        if not norm.lower().endswith((".gal", ".galx")):
            continue
        raw = arc.read(info)
        try:
            galx.decode(raw)
            continue
        except Exception as e:
            err = f"{type(e).__name__}: {e}"
        dest = OUT / norm
        dest.parent.mkdir(parents=True, exist_ok=True)
        dest.write_bytes(raw)
        hs = struct.unpack_from("<i", raw, 7)[0] if len(raw) > 11 else -1
        hdr = raw[11:11 + hs] if 0 < hs < 200 else b""
        rows.append(f"{norm}\t{len(raw)}\t{raw[:8]!r}\theader_size={hs}\t{hdr.hex()}\t{err}")
(OUT / "index.txt").write_text("\n".join(rows) + "\n", encoding="utf-8")
with tarfile.open("legacy_gal.tar.gz", "w:gz") as tf:
    tf.add(str(OUT), arcname="legacy_gal")
print(f"galx 解不了的 GAL: {len(rows)} 个 -> legacy_gal.tar.gz")
for r in rows:
    print(" ", r)

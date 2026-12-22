#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-or-later
# 临时脚本：从游戏 EXE 归档导出 .txt 数据文件（DBLoadTsvFile / LoadTextFile 使用）。
# 注意：依赖 pylivemaker（GPL-3.0-or-later），与 export_assets.py 同样违反 w.txt #2，
# 待 Rust/原生解包就绪后迁移，不要在此脚本上继续扩展功能。
import sys, json, hashlib
from pathlib import Path
from collections import Counter

sys.path.insert(0, str(Path.home() / "pylivemaker/src"))
from livemaker.archive import LMArchive

EXE = "/storage/emulated/0/0loli/Fairyland Hunter Legend/妖精ハンター伝説.exe"
OUT = Path("testdata/txt")
CAP = 20 * 1024 * 1024
SAMPLES = ["自宅通行設定.txt", "自宅イベント設定.txt", "名前/名前.txt"]


def show_head(label, raw):
    text = raw.decode("cp932", errors="replace")
    lines = text.replace("\r\n", "\n").split("\n")
    print(f"--- {label}: {len(raw)} 字节, {len(lines)} 行, 前 3 行列数 = "
          f"{[len(l.split(chr(9))) for l in lines[:3]]}")
    for n, l in enumerate(lines[:6]):
        print(f"  [{n}] " + l.replace("\t", " ⇥ ")[:160])


def main():
    OUT.mkdir(parents=True, exist_ok=True)
    index, total, samples = {}, 0, {}
    with LMArchive(EXE) as arc:
        infos = arc.infolist()
        txt = [i for i in infos if i.name.lower().endswith(".txt")]
        print(f"归档总文件数 {len(infos)}, 其中 .txt = {len(txt)}")
        dirs = Counter("/".join(i.name.replace("\\", "/").split("/")[:2]) for i in txt)
        for d, c in dirs.most_common(12):
            print(f"  {c:5d}  {d}")
        for i in txt:
            norm = i.name.replace("\\", "/")
            raw = arc.read(i)
            total += len(raw)
            if total > CAP:
                print(f"!! 累计超过 {CAP} 字节，停止导出（已导出 {len(index)} 个）")
                break
            dest = OUT / norm
            dest.parent.mkdir(parents=True, exist_ok=True)
            dest.write_bytes(raw)
            index[norm] = {"bytes": len(raw), "sha256": hashlib.sha256(raw).hexdigest()}
            for s in SAMPLES:
                if norm.endswith(s) and s not in samples:
                    samples[s] = raw
    (OUT / "index.json").write_text(json.dumps(index, ensure_ascii=False, indent=1), encoding="utf-8")
    print(f"导出 {len(index)} 个文件, 共 {total} 字节 -> {OUT}")
    for s in SAMPLES:
        if s in samples:
            show_head(s, samples[s])
        else:
            print(f"--- {s}: 未在归档中找到")


if __name__ == "__main__":
    main()

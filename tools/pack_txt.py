#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-or-later
# 把 testdata/txt 打包成 assets/data/txt.bin + txt.index.json（仅标准库）。
# 索引字段：path / path_cp932_hex（脚本里用的路径，反斜杠分隔）/ offset / bytes / sha256 / type / status
import hashlib, json
from pathlib import Path

SRC = Path("testdata/txt")
OUT = Path("assets/data")


def main():
    files = sorted(p for p in SRC.rglob("*") if p.is_file() and p.name != "index.json")
    OUT.mkdir(parents=True, exist_ok=True)
    blob, entries = bytearray(), []
    for p in files:
        raw = p.read_bytes()
        rel = p.relative_to(SRC).as_posix()
        try:
            hexpath, status = rel.replace("/", "\\").encode("cp932").hex(), "ok"
        except UnicodeEncodeError:
            hexpath, status = None, "encode_failed"
        entries.append({"path": rel, "path_cp932_hex": hexpath, "offset": len(blob),
                        "bytes": len(raw), "sha256": hashlib.sha256(raw).hexdigest(),
                        "type": "text", "status": status})
        blob += raw
    (OUT / "txt.bin").write_bytes(blob)
    index = {"version": 1, "converter": "tools/pack_txt.py", "blob": "txt.bin",
             "blob_bytes": len(blob), "blob_sha256": hashlib.sha256(blob).hexdigest(),
             "count": len(entries), "entries": entries}
    (OUT / "txt.index.json").write_text(json.dumps(index, ensure_ascii=False, separators=(",", ":")),
                                        encoding="utf-8")
    bad = [e["path"] for e in entries if e["status"] != "ok"]
    print(f"packed {len(entries)} files, {len(blob)} bytes, encode_failed={len(bad)}")
    for b in bad[:5]:
        print("  !", b)


if __name__ == "__main__":
    main()

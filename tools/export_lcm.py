#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-or-later
"""把游戏包里的 LiveCinema(.lcm) 时间线转成 assets/<同名>.lcm.json。

用法: python3 tools/export_lcm.py "/路径/游戏.exe"   （prepare.py 经 LM_GAME 传入）
清单登记由随后运行的 tools/build_manifest.py 完成。可重复运行。

格式（逆向，只支持 LiveCinema112）:
  'LiveCinema112' | i32 宽 | i32 高 | ... | i32 @0x26 元素数 | 每元素: 163 字节头 + 字符串
  头: u8 类型(0=图 1=字) | i32 -1 | @5 时长 | @9 图层(大=靠后) | @13 起始时间 | @28/@32 锚点 |
      @36/40/44/48 起止位置 x0,y0,x1,y1 | f64 @70/@78 起始缩放 | f64 @130/@138 结束缩放
  图: 头后接路径(i32 长度+CP932，相对 .lcm 所在目录)
  字: 文本 + 1 字节 + 字体 + 14 字节(字号 u32, .., @9 COLORREF)
"""
import json
import os
import posixpath
import struct
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
MAGIC = b"LiveCinema112"


def parse(data: bytes):
    if data[:13] != MAGIC:
        raise ValueError(f"不支持的版本 {data[:13]!r}")
    width, height = struct.unpack_from("<ii", data, 13)
    count = struct.unpack_from("<i", data, 0x26)[0]
    offset, items = 0x2A, []

    def pascal(at):
        length = struct.unpack_from("<i", data, at)[0]
        if length < 0 or at + 4 + length > len(data):
            raise ValueError(f"字符串长度越界 @{at}")
        return data[at + 4:at + 4 + length], at + 4 + length

    for _ in range(count):
        head = data[offset:offset + 163]
        kind = head[0]
        if kind not in (0, 1):
            raise ValueError(f"未支持的元素类型 {kind}")
        offset += 163
        text, offset = pascal(offset)
        font, tail = None, b""
        if kind == 1:
            font, offset = pascal(offset + 1)
            tail = data[offset:offset + 14]
            offset += 14
        items.append((kind, head, text, font, tail))
    if offset != len(data):
        raise ValueError(f"尾部有多余数据: 解析到 {offset}/{len(data)}")
    return width, height, items


def convert(key: str, data: bytes) -> dict:
    width, height, raw = parse(data)
    base = posixpath.dirname(key)

    def i32(head, at):
        return struct.unpack_from("<i", head, at)[0]

    def f64(head, at):
        return struct.unpack_from("<d", head, at)[0]

    items = []
    for kind, head, value, font, tail in raw:
        item = dict(dur=i32(head, 5), layer=i32(head, 9), start=i32(head, 13),
                    ax=i32(head, 28), ay=i32(head, 32),
                    x0=i32(head, 36), y0=i32(head, 40), x1=i32(head, 44), y1=i32(head, 48),
                    sx0=f64(head, 70), sy0=f64(head, 78), sx1=f64(head, 130), sy1=f64(head, 138))
        text = value.decode("cp932", "replace")
        if kind == 0:
            item["kind"] = "image"
            item["src"] = posixpath.normpath(posixpath.join(base, *text.split("\\")))
        else:
            color = struct.unpack_from("<I", tail, 9)[0]
            item.update(kind="text", text=text,
                        font=font.decode("cp932", "replace").lstrip("@"),
                        size=struct.unpack_from("<I", tail, 0)[0],
                        color="#%02x%02x%02x" % (color & 255, color >> 8 & 255, color >> 16 & 255))
        items.append(item)
    total = max((i["start"] + i["dur"] for i in items), default=0)
    return dict(w=width, h=height, total=total, items=items)


def main() -> None:
    game = sys.argv[1] if len(sys.argv) > 1 else os.environ.get("LM_GAME", "")
    if not Path(game).is_file():
        sys.exit('用法: python3 tools/export_lcm.py "/路径/游戏.exe"')
    sys.path.insert(0, str(Path.home() / "pylivemaker/src"))
    from livemaker.archive import LMArchive

    ok = bad = 0
    with LMArchive(game) as arc:
        for info in arc.infolist():
            key = info.name.replace("\\", "/")
            if not key.lower().endswith(".lcm"):
                continue
            if any(part in ("", ".", "..") or ":" in part for part in key.split("/")):
                sys.exit(f"归档里有不安全的路径: {key!r}")
            try:
                cinema = convert(key, arc.read(info))
            except (ValueError, struct.error, IndexError) as error:
                print("跳过:", key, "->", error)
                bad += 1
                continue
            out = ROOT / "assets" / (key + ".json")
            out.parent.mkdir(parents=True, exist_ok=True)
            out.write_text(json.dumps(cinema, ensure_ascii=False), encoding="utf-8")
            ok += 1
    print(f"Cinema: 导出 {ok} 个，跳过 {bad} 个")


if __name__ == "__main__":
    main()

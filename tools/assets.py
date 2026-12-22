#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-or-later
"""资源排查工具（游戏路径作参数，或用环境变量 LM_GAME）。

  python3 tools/assets.py check "/路径/游戏.exe" [--log 网页日志.txt]
      对照脚本/菜单/Cinema 引用（及网页日志里出现的文件名）与 assets/manifest.json，列出缺失项。
  python3 tools/assets.py find  "/路径/游戏.exe" 关键字
      在归档里按名字搜索（含大小）。
  python3 tools/assets.py dump  "/路径/游戏.exe" 关键字
      把匹配的文件原样导出到 raw_dump/，用于分析转换失败的资源。
"""
import argparse
import json
import os
import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
MEDIA = (".gal", ".galx", ".png", ".jpg", ".bmp", ".wav", ".ogg", ".mp3", ".lcm", ".lpm")
REFERENCE = re.compile(r'[^\x00-\x1f"\'<>|*?:=\[\]{}()\s,][^\x00-\x1f"\'<>|*?:=\[\]{},]*?'
                       r'\.(?:galx?|png|jpe?g|bmp|wav|ogg|mp3|lcm|lpm)(?![A-Za-z0-9])', re.I)


def normalize(name: str) -> str:
    return re.sub(r"/+", "/", name.replace("\\", "/")).strip().lstrip("./").lower()


class Index:
    """按完整路径或任意“目录尾部”匹配（脚本常省略 グラフィック/ 等前缀）。"""

    def __init__(self, names):
        self.suffixes = {}
        for name in names:
            parts = normalize(name).split("/")
            for i in range(len(parts)):
                self.suffixes.setdefault("/".join(parts[i:]), name)

    def get(self, reference: str):
        return self.suffixes.get(normalize(reference))


def references(log: Path | None) -> dict:
    """返回 {引用名: 来源}。只收带扩展名的完整文件名，运行时拼接的名字需靠日志发现。"""
    found = {}

    def scan(text, source):
        for match in REFERENCE.finditer(text):
            found.setdefault(match.group(0), source)

    hv = ROOT / "testdata/host_vars.hex"
    if not hv.is_file():
        sys.exit("缺少 testdata/，先运行 python3 tools/prepare.py")
    for line in hv.read_text().split():
        scan(bytes.fromhex(line).decode("cp932", "replace"), "脚本")
    for menu in (ROOT / "testdata/txt").rglob("*"):
        if menu.is_file() and menu.suffix.lower() == ".lpm":
            for field in re.split(r'[\x00-\x1f",]+', menu.read_bytes().decode("cp932", "replace")):
                scan(field, "菜单 " + menu.name)
    for cinema in (ROOT / "assets").rglob("*.lcm.json"):
        for item in json.loads(cinema.read_text(encoding="utf-8"))["items"]:
            if item.get("src"):
                found.setdefault(item["src"], "Cinema " + cinema.name)
    if log:
        for line in log.read_text(encoding="utf-8", errors="replace").splitlines():
            # 日志行带 “背景: ”“音频[VOICE]: ”“src=” 之类前缀，只取最后的文件名部分。
            scan(re.split(r"src=|[:：|,]\s*", line.strip())[-1], "日志")
    return found


def open_game(path: str):
    if not path or not Path(path).is_file():
        sys.exit("请给出游戏 exe 路径（或设置 LM_GAME）")
    sys.path.insert(0, str(Path.home() / "pylivemaker/src"))
    from livemaker.archive import LMArchive
    return LMArchive(path)


def check(game: str, log: Path | None) -> None:
    manifest = ROOT / "assets/manifest.json"
    if not manifest.is_file():
        sys.exit("缺少 assets/manifest.json，先运行 python3 tools/prepare.py")
    data = json.loads(manifest.read_text(encoding="utf-8"))
    resources = data.get("resources", data)
    exported = []
    for key, entry in resources.items():
        exported.append(key)
        if isinstance(entry, dict):
            exported.extend(entry.get("extra_aliases", []))
    have = Index(exported)
    with open_game(game) as arc:
        archive = Index(i.name for i in arc.infolist() if i.name.lower().endswith(MEDIA))

    not_exported, not_in_game = [], []
    for reference, source in sorted(references(log).items()):
        if have.get(reference) or (reference.lower().endswith(".lpm") and
                                   list((ROOT / "testdata/txt").rglob(Path(normalize(reference)).name))):
            continue
        if normalize(reference).rsplit("/", 1)[-1] in ("__savescr.gal", "__workscr.gal", "screen.gal"):
            continue  # 运行时生成的画面缓冲
        original = archive.get(reference)
        (not_exported if original else not_in_game).append((original or reference, source))

    print(f"在游戏包里但没导出成功: {len(not_exported)}")
    for name, source in not_exported:
        print(f"  {name}    <- {source}")
    print(f"游戏包里也没有（可能是拼接名、原版缺失或外部文件）: {len(not_in_game)}")
    for name, source in not_in_game:
        print(f"  {name}    <- {source}")


def search(game: str, keyword: str, dump: bool) -> None:
    keyword = normalize(keyword)
    out = (ROOT / "raw_dump").resolve()
    count = 0
    with open_game(game) as arc:
        for info in arc.infolist():
            name = info.name.replace("\\", "/")
            if keyword not in name.lower():
                continue
            count += 1
            data = arc.read(info)
            print(f"{len(data):>10}  {name}")
            if dump:
                dest = (out / name).resolve()
                if out not in dest.parents:
                    sys.exit(f"归档里有不安全的路径: {name!r}")
                dest.parent.mkdir(parents=True, exist_ok=True)
                dest.write_bytes(data)
    print(f"匹配 {count} 个" + (f"，已写入 {out}" if dump and count else ""))


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("command", choices=("check", "find", "dump"))
    parser.add_argument("game", help="游戏 exe；传 - 表示用 LM_GAME")
    parser.add_argument("keyword", nargs="?", help="find/dump 的名字关键字")
    parser.add_argument("--log", type=Path, help="网页“复制日志”保存的文本")
    args = parser.parse_args()
    game = os.environ.get("LM_GAME", "") if args.game == "-" else args.game
    if args.command == "check":
        check(game, args.log)
    elif not args.keyword:
        parser.error("find/dump 需要关键字")
    else:
        search(game, args.keyword, args.command == "dump")


if __name__ == "__main__":
    main()

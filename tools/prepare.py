#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-or-later
"""从 LiveMaker 游戏生成本项目需要的全部本地数据。

用法（任意目录执行均可）:
    python3 tools/prepare.py "/路径/游戏目录或游戏.exe"
    python3 tools/prepare.py "/路径/游戏.exe" --skip-media   # 只导出脚本和数据表
"""
import argparse
import json
import os
import re
import shutil
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(Path.home() / "pylivemaker/src"))
try:
    from livemaker.archive import LMArchive
except ImportError:
    sys.exit("缺少 pylivemaker：pip install pylivemaker pillow")


def find_game(path: Path) -> Path:
    """目录时，选第一个归档里含 .lsb 的 exe。"""
    if path.is_file():
        return path
    if not path.is_dir():
        sys.exit(f"路径不存在: {path}")
    for exe in sorted(p for p in path.iterdir() if p.suffix.lower() == ".exe"):
        try:
            with LMArchive(str(exe)) as arc:
                if any(i.name.lower().endswith(".lsb") for i in arc.infolist()):
                    return exe
        except Exception as error:
            print(f"  跳过 {exe.name}: {error}")
    sys.exit(f"{path} 里没有找到 LiveMaker 游戏")


def basename(name: str) -> str:
    return name.replace("\\", "/").rsplit("/", 1)[-1]


def safe_relative(name: str) -> Path:
    """归档里的文件名不可信：拒绝跳出输出目录的路径。"""
    parts = name.replace("\\", "/").split("/")
    if any(p in ("", ".", "..") or ":" in p for p in parts):
        sys.exit(f"归档里有不安全的路径: {name!r}")
    return Path(*parts)


def export_scripts(game: Path) -> None:
    testdata = ROOT / "testdata"
    lsb_dir, txt_dir = testdata / "lsb", testdata / "txt"
    for directory in (lsb_dir, txt_dir):
        shutil.rmtree(directory, ignore_errors=True)  # 只清本脚本生成的目录
        directory.mkdir(parents=True)

    manifest, boot, texts = [], [], 0
    with LMArchive(str(game)) as arc:
        for info in arc.infolist():
            name, low = info.name, info.name.lower()
            if low.endswith(".lsb"):
                index = len(manifest)
                safe_relative(name)
                extracted = f"{index:04d}_{basename(name)}"
                (lsb_dir / extracted).write_bytes(arc.read(info))
                manifest.append({
                    "archive_index": index,
                    "archive_path": name,
                    "path_cp932_hex": name.encode("cp932").hex(),
                    "basename": basename(name),
                    "basename_cp932_hex": basename(name).encode("cp932").hex(),
                    "extracted_filename": extracted,
                })
            elif low.endswith((".txt", ".lpm")):
                dest = txt_dir / safe_relative(name)
                dest.parent.mkdir(parents=True, exist_ok=True)
                dest.write_bytes(arc.read(info))
                texts += 1
            elif low.endswith(".lpb"):
                text = arc.read(info).decode("cp932", "replace")
                boot = re.findall(r"[^\x00-\x1f\ufffd]*\.lsb", text)

    if not manifest:
        sys.exit("归档里没有 .lsb 脚本")
    (testdata / "lsb_manifest.json").write_text(
        json.dumps(manifest, ensure_ascii=False, indent=2), encoding="utf-8")

    # LPB 里先后出现启动页与退出页。
    by_path = {e["archive_path"].lower(): e["extracted_filename"] for e in manifest}
    pages = [by_path.get(p.lower()) for p in boot]
    if not pages or not pages[0]:
        sys.exit(f"没有从 .lpb 读到启动页: {boot}")
    config = {"init": pages[0], "exit": pages[1] if len(pages) > 1 else None}
    (testdata / "game.json").write_text(json.dumps(config, ensure_ascii=False), encoding="utf-8")
    print(f"脚本 {len(manifest)} 个，文本/菜单 {texts} 个，启动页 {config['init']}，退出页 {config['exit']}")


def run(*command: str, env=None) -> None:
    print("$", " ".join(command))
    subprocess.run(command, cwd=ROOT, env=env, check=True)


def host_vars() -> None:
    out = subprocess.run(
        ["cargo", "run", "--release", "--quiet", "--example", "gen_host_vars", "testdata/lsb"],
        cwd=ROOT, check=True, capture_output=True).stdout
    (ROOT / "testdata/host_vars.hex").write_bytes(out)
    print(f"宿主变量候选 {len(out.split())} 个")


def lpm_index() -> None:
    root = ROOT / "testdata/txt"
    files = sorted(p.relative_to(root).as_posix() for p in root.rglob("*")
                   if p.is_file() and p.suffix.lower() == ".lpm")
    out = ROOT / "assets/data/lpm.index.json"
    out.parent.mkdir(parents=True, exist_ok=True)
    out.write_text(json.dumps({"files": files}, ensure_ascii=False), encoding="utf-8")


def export_media(game: Path) -> None:
    env = dict(os.environ, LM_GAME=str(game))
    run(sys.executable, "tools/export_assets.py", "--all", "--audio", env=env)
    converter = ROOT / "tools/export_lcm.py"
    if converter.exists():
        run(sys.executable, str(converter), env=env)
    else:
        print("警告: 没有 tools/export_lcm.py，Cinema(.lcm) 特效不会显示")
    run(sys.executable, "tools/build_manifest.py")


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("game", type=Path, help="游戏目录或 exe")
    parser.add_argument("--skip-media", action="store_true", help="不导出图片和音频")
    args = parser.parse_args()

    game = find_game(args.game.expanduser().resolve())
    print(f"游戏: {game}")
    export_scripts(game)
    host_vars()
    if not args.skip_media:
        export_media(game)
    run(sys.executable, "tools/pack_txt.py")
    lpm_index()
    print("完成。下一步: bash tools/build_wasm.sh")


if __name__ == "__main__":
    main()

#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-or-later
import sys
import os
import io
import json
import hashlib
from pathlib import Path

# 挂载本地 pylivemaker
sys.path.insert(0, str(Path.home() / "pylivemaker/src"))
from livemaker.archive import LMArchive
from livemaker.GalImagePlugin import GalImageFile   # 仅作回退
from PIL import Image
import functools
sys.path.insert(0, str(Path(__file__).resolve().parent))
import galx

EXE_PATH = "/storage/emulated/0/0loli/Fairyland Hunter Legend/妖精ハンター伝説.exe"
ASSETS_DIR = Path("assets")
MANIFEST_PATH = ASSETS_DIR / "manifest.json"
V1_MANIFEST_PATH = ASSETS_DIR / "manifest.v1.json"
SOURCE_META_PATH = ASSETS_DIR / "source_meta.json"
ORIG_AUDIO_DIR = Path("target/orig_audio")
GAL_CONVERTER_VERSION = "gal->png@3 (tools/galx.py)"
FALLBACKS = []   # galx 失败后回退 pylivemaker 的文件
MAX_STRIP_FRAME_PIXELS = 20000  # 单帧面积不超过此值才生成帧条

# 开场前几分钟关键匹配词（包括标题背景、外地图、开场语音、界面按钮）
OPENING_PATTERNS = [
    "ロゴ.gal",
    "A00.wav",
    "外MAP01.gal",
    "btn",
    "ダイアログ画像",
    "極太レーザー",
    "外MAP",
    "タイトル",
]


def load_needed(argv):
    """可选参数 --list FILE：每行一个 PR_SOURCE 路径（反斜杠或斜杠均可），按精确路径追加导出。"""
    if "--list" not in argv:
        return set()
    path = Path(argv[argv.index("--list") + 1]).expanduser()
    return {l.strip().replace("\\", "/").lower() for l in path.read_text(encoding="utf-8").splitlines() if l.strip()}


def load_prev_v2_resources():
    if not MANIFEST_PATH.exists():
        return {}
    try:
        data = json.loads(MANIFEST_PATH.read_text(encoding="utf-8"))
        if data.get("version") == 2 and isinstance(data.get("resources"), dict):
            return data["resources"]
    except Exception:
        pass
    return {}


FRAME_REPORT = []   # 每个多帧 GAL 一行：路径、帧数、单帧尺寸、帧条状态；结束时写 assets/frames_report.txt
STRIP_MAX_TOTAL_PIXELS = 4_000_000


@functools.lru_cache(maxsize=2)
def _decode(raw_bytes):
    return galx.decode(raw_bytes)


def gal_frame_info(raw_bytes, rel_png: Path, skipped: bool):
    """多帧 GAL：返回 {frames, frame_w, frame_h, delays[, layers][, strip][, frame_files]}；单帧返回 None。
    小图写横向帧条 xxx.frames.png；--frame-files 时大图（如 800x600 地图）每帧写 xxx.fN.png (N>=1)。"""
    try:
        g = _decode(raw_bytes)
    except Exception as e:
        return None          # 单帧/回退情形：convert_gal_to_png 已经报过
    n = g.n_frames
    if n <= 1:
        return None
    w, h = g.width, g.height
    info = {"frames": n, "frame_w": w, "frame_h": h, "delays": [f.delay for f in g.frames]}
    lay = g.frames[0].layers
    if len(lay) > 1:
        info["layers"] = [{"name": l.name, "visible": bool(l.visible)} for l in lay]
    line = f"{rel_png.as_posix()}\t{n}\t{w}x{h}"
    if w * h <= MAX_STRIP_FRAME_PIXELS and w * h * n <= STRIP_MAX_TOTAL_PIXELS:
        strip_rel = rel_png.with_suffix(".frames.png")
        strip_file = ASSETS_DIR / strip_rel
        if not skipped or not strip_file.exists():
            strip_file.parent.mkdir(parents=True, exist_ok=True)
            g.strip().save(strip_file, format="PNG", optimize=True)
        info["strip"] = "assets/" + str(strip_rel).replace("\\", "/")
        FRAME_REPORT.append(line + "\tstrip")
    elif "--frame-files" in sys.argv:
        files = []
        for i in range(1, n):
            fr_rel = rel_png.with_suffix(f".f{i}.png")
            fr_file = ASSETS_DIR / fr_rel
            if not skipped or not fr_file.exists():
                fr_file.parent.mkdir(parents=True, exist_ok=True)
                g.compose(i).convert("RGB" if _opaque(g, i) else "RGBA").save(fr_file, format="PNG")
            files.append("assets/" + str(fr_rel).replace("\\", "/"))
        info["frame_files"] = files          # frame 0 = 主 PNG
        FRAME_REPORT.append(line + "\tframe-files")
    else:
        FRAME_REPORT.append(line + "\tno-strip(too large; use --frame-files)")
    return info


def _opaque(g, i):
    return g.compose(i).getchannel("A").getextrema()[0] == 255


def convert_gal_to_png(raw_bytes, dest_png: Path):
    dest_png.parent.mkdir(parents=True, exist_ok=True)
    try:
        g = _decode(raw_bytes)
        img = g.compose(0)
        if _opaque(g, 0):
            img = img.convert("RGB")
        img.save(dest_png, format="PNG")
        return True
    except Exception as e:
        print(f"  [WARN] galx 解码失败: {dest_png.name} ({type(e).__name__}: {e}) -> 回退 pylivemaker")
    try:
        gal = GalImageFile(io.BytesIO(raw_bytes))
        if gal.mode in ("RGBA", "LA") or (gal.mode == "P" and "transparency" in gal.info):
            img = gal.convert("RGBA")
        elif gal.mode == "P":
            img = gal.convert("RGB")
        else:
            img = gal
        img.save(dest_png, format="PNG")
        FALLBACKS.append(dest_png.name)
        print(f"  [FALLBACK] {dest_png.name}: pylivemaker 结果只含第 1 帧第 1 层")
        return True
    except Exception as e:
        print(f"  [WARN] 解码 GAL 失败: {dest_png.name} ({e})")
        return False


def main():
    if not os.path.exists(EXE_PATH):
        print(f"未找到游戏 EXE: {EXE_PATH}")
        sys.exit(1)

    print(f"打开归档: {EXE_PATH} ...")
    ASSETS_DIR.mkdir(parents=True, exist_ok=True)

    prev_resources = load_prev_v2_resources()
    needed = load_needed(sys.argv)
    manifest = {}
    source_meta = {}
    converted_images = 0
    skipped_images = 0
    extracted_audio = 0
    skipped_audio = 0
    multi_frame = 0
    strips = 0

    with LMArchive(EXE_PATH) as arc:
        infos = arc.infolist()
        print(f"归档内总文件数: {len(infos)}")

        for info in infos:
            norm_name = info.name.replace("\\", "/")
            is_opening = (any(pat.lower() in norm_name.lower() for pat in OPENING_PATTERNS) or norm_name.lower() in needed
                          or ("--all" in sys.argv and norm_name.lower().endswith((".gal", ".galx")))
                          or ("--audio" in sys.argv and norm_name.lower().endswith((".wav", ".ogg", ".mp3"))))
            if not is_opening:
                continue

            raw = arc.read(info)
            if norm_name.lower().endswith((".wav", ".ogg", ".mp3")):
                print(f"  音频 {norm_name} ({len(raw) // 1024} KB)", flush=True)
            src_sha256 = hashlib.sha256(raw).hexdigest()
            src_bytes = len(raw)
            prev = prev_resources.get(norm_name)

            if norm_name.lower().endswith((".gal", ".galx")):
                rel_png = Path(norm_name).with_suffix(".png")
                dest_file = ASSETS_DIR / rel_png
                can_skip = (
                    isinstance(prev, dict)
                    and prev.get("status") == "ok"
                    and prev.get("source_sha256") == src_sha256
                    and prev.get("converter_version") == GAL_CONVERTER_VERSION
                    and dest_file.exists()
                )
                if can_skip:
                    ok = True
                    skipped_images += 1
                else:
                    ok = convert_gal_to_png(raw, dest_file)
                    if ok:
                        converted_images += 1

                if ok:
                    source_meta[norm_name] = {
                        "source_sha256": src_sha256,
                        "source_bytes": src_bytes,
                        "converter_version": GAL_CONVERTER_VERSION,
                    }
                    anim = gal_frame_info(raw, rel_png, can_skip)
                    if anim:
                        source_meta[norm_name]["animation"] = anim
                        multi_frame += 1
                        if "strip" in anim:
                            strips += 1
                    web_url = "assets/" + str(rel_png).replace("\\", "/")
                    manifest[info.name] = web_url
                    manifest[norm_name] = web_url
                    if norm_name.startswith("グラフィック/"):
                        manifest[norm_name[len("グラフィック/"):]] = web_url
                        manifest[norm_name[len("グラフィック/"):].replace("/", "\\")] = web_url

            elif norm_name.lower().endswith((".wav", ".ogg", ".mp3")):
                dest_file = ASSETS_DIR / norm_name
                orig_audio_copy = ORIG_AUDIO_DIR / norm_name
                prev_out_exists = isinstance(prev, dict) and prev.get("path") and Path(prev["path"]).exists()
                can_skip = (
                    isinstance(prev, dict)
                    and prev.get("status") == "ok"
                    and prev.get("source_sha256") == src_sha256
                    and (dest_file.exists() or (orig_audio_copy.exists() and prev_out_exists))
                )
                if can_skip:
                    skipped_audio += 1
                else:
                    dest_file.parent.mkdir(parents=True, exist_ok=True)
                    dest_file.write_bytes(raw)
                    extracted_audio += 1

                source_meta[norm_name] = {
                    "source_sha256": src_sha256,
                    "source_bytes": src_bytes,
                }
                web_url = "assets/" + norm_name
                manifest[info.name] = web_url
                manifest[norm_name] = web_url
                if norm_name.startswith("サウンド/"):
                    manifest[norm_name[len("サウンド/"):]] = web_url
                    manifest[norm_name[len("サウンド/"):].replace("/", "\\")] = web_url

    v1_text = json.dumps(manifest, ensure_ascii=False, indent=2)
    V1_MANIFEST_PATH.write_text(v1_text, encoding="utf-8")
    SOURCE_META_PATH.write_text(json.dumps(source_meta, ensure_ascii=False, indent=2), encoding="utf-8")
    (ASSETS_DIR / "frames_report.txt").write_text("\n".join(sorted(FRAME_REPORT)) + "\n", encoding="utf-8")
    if not prev_resources:
        MANIFEST_PATH.write_text(v1_text, encoding="utf-8")

    print(f"\n★ 提取转换完成:")
    print(f"  - 转换 GAL -> PNG: {converted_images} 张 (幂等跳过: {skipped_images} 张)")
    print(f"  - 提取 音频: {extracted_audio} 首 (幂等跳过: {skipped_audio} 首)")
    if "--audio" in sys.argv:
        print("    音频已提取为 WAV；接着运行 python3 tools/build_manifest.py 转 OGG（原 WAV 会移到 target/orig_audio）")
    print(f"  - v1 清单写入: {V1_MANIFEST_PATH} (共 {len(manifest)} 条路径别名)")
    print(f"  - 源文件元数据写入: {SOURCE_META_PATH} (共 {len(source_meta)} 条)")
    print(f"  - 多帧 GAL: {multi_frame} 个 (帧条 {strips} 个)")
    print(f"  - 回退 pylivemaker: {len(FALLBACKS)} 个" + ("  " + ", ".join(FALLBACKS[:5]) if FALLBACKS else ""))


if __name__ == "__main__":
    main()

#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-or-later
"""把 assets/manifest.json（v1：别名->路径）升级为 v2（资源元数据 + 页面端派生别名），
并把 WAV 转成 OGG。只用标准库 + ffmpeg/ffprobe。可重复运行：始终以 assets/manifest.v1.json 为输入。"""
import hashlib, json, re, shutil, struct, subprocess, sys
from pathlib import Path

ASSETS = Path("assets")
V1 = ASSETS / "manifest.v1.json"
SOURCE_META = ASSETS / "source_meta.json"
OUT = ASSETS / "manifest.json"
ORIG_AUDIO = Path("target/orig_audio")


def png_size(p):   # sizes-frames-v1：读 PNG 头得到像素尺寸
    try:
        with open(p, "rb") as f:
            h = f.read(24)
        if h[:8] != b"\x89PNG\r\n\x1a\n":
            return None
        return struct.unpack(">II", h[16:24])
    except OSError:
        return None


def sha256_file(p):
    return hashlib.sha256(Path(p).read_bytes()).hexdigest()


def variants(key):
    """必须与 index.html 的 buildAliasMap 保持一致。"""
    v = {key, key.replace("/", "\\")}
    i = key.find("/")
    if i > 0:
        rest = key[i + 1:]
        v |= {rest, rest.replace("/", "\\")}
    return v


def pick_encoder():
    try:
        out = subprocess.run(["ffmpeg", "-hide_banner", "-encoders"], capture_output=True, text=True).stdout
    except FileNotFoundError:
        return None, None
    for name, args in (("libvorbis", ["-c:a", "libvorbis", "-q:a", "4"]),
                       ("vorbis", ["-c:a", "vorbis", "-strict", "-2", "-b:a", "96k"]),
                       ("libopus", ["-c:a", "libopus", "-b:a", "64k"])):
        if re.search(r"^\s*[VAS][.\w]{5}\s+" + re.escape(name) + r"\s", out, re.M):
            return name, args
    return None, None


def duration(p):
    r = subprocess.run(["ffprobe", "-v", "error", "-show_entries", "format=duration",
                        "-of", "csv=p=0", str(p)], capture_output=True, text=True)
    try:
        return float(r.stdout.strip())
    except ValueError:
        return None


def to_ogg(src, dst, args):
    dst.parent.mkdir(parents=True, exist_ok=True)
    r = subprocess.run(["ffmpeg", "-y", "-v", "error", "-i", str(src), "-vn", *args, str(dst)],
                       capture_output=True, text=True)
    if r.returncode != 0 or not dst.exists():
        return False, "ffmpeg: " + r.stderr.strip()[:120]
    a, b = duration(src), duration(dst)
    if a is None or b is None or abs(a - b) > 0.15:
        dst.unlink(missing_ok=True)
        return False, f"duration mismatch {a} vs {b}"
    return True, ""


def load_prev_v2_resources():
    if not OUT.exists():
        return {}
    try:
        cur = json.loads(OUT.read_text(encoding="utf-8"))
        if cur.get("version") == 2 and isinstance(cur.get("resources"), dict):
            return cur["resources"]
    except Exception:
        pass
    return {}


def main():
    if not V1.exists():
        cur = json.loads(OUT.read_text(encoding="utf-8"))
        if cur.get("version") == 2:
            sys.exit("manifest.json 已是 v2 且没有 v1 备份，无法重建")
        shutil.copy2(OUT, V1)
    v1 = json.loads(V1.read_text(encoding="utf-8"))
    source_meta = json.loads(SOURCE_META.read_text(encoding="utf-8")) if SOURCE_META.exists() else {}
    prev_resources = load_prev_v2_resources()

    enc_name, enc_args = pick_encoder()
    print("音频编码器:", enc_name or "(无，保留 WAV)")

    by_target = {}
    for alias, tgt in v1.items():
        by_target.setdefault(tgt, []).append(alias)

    resources, owner, collisions = {}, {}, []
    a_before = a_after = 0
    for tgt in sorted(by_target):
        aliases = by_target[tgt]
        cands = [a for a in aliases if "\\" not in a] or [a.replace("\\", "/") for a in aliases]
        key = max(cands, key=len)
        assert key not in resources, "规范名重复: " + key
        rel = tgt[len("assets/"):] if tgt.startswith("assets/") else tgt
        cur = Path(tgt)
        entry = {"status": "ok"}
        if tgt.lower().endswith(".wav"):
            src = cur if cur.exists() else ORIG_AUDIO / rel
            entry["type"] = "audio"
            entry["source_bytes"] = src.stat().st_size
            entry["source_sha256"] = sha256_file(src)
            a_before += entry["source_bytes"]
            done = False
            if enc_name:
                dst = ASSETS / Path(rel).with_suffix(".ogg")
                expected_ver = f"wav->ogg@1 ({enc_name})"
                prev = prev_resources.get(key)
                can_skip = (
                    isinstance(prev, dict)
                    and prev.get("status") == "ok"
                    and prev.get("source_sha256") == entry["source_sha256"]
                    and prev.get("converter_version") == expected_ver
                    and dst.exists()
                )
                if can_skip:
                    final, done = dst, True
                    entry["converter_version"] = expected_ver
                else:
                    ok, why = to_ogg(src, dst, enc_args)
                    if ok:
                        if src == cur:
                            moved = ORIG_AUDIO / rel
                            moved.parent.mkdir(parents=True, exist_ok=True)
                            shutil.move(str(src), str(moved))
                        final, done = dst, True
                        entry["converter_version"] = expected_ver
                    else:
                        entry["status"], entry["converter_version"] = "convert_failed", "none@1: " + why
                        print("  [WARN]", rel, why)
            if not done:
                final = src
                if entry["status"] == "ok":
                    entry["status"], entry["converter_version"] = "convert_skipped", "none@1"
                if src != cur:
                    cur.parent.mkdir(parents=True, exist_ok=True)
                    shutil.copy2(src, cur)
                    final = cur
            a_after += final.stat().st_size
        else:
            final = cur
            meta = source_meta.get(key)
            if not meta or not meta.get("source_sha256"):
                sys.exit(f"缺少源文件哈希 ({key})，请先运行 python3 tools/export_assets.py 生成 {SOURCE_META}")
            entry["type"] = "image"
            entry["source_bytes"] = meta.get("source_bytes")
            entry["source_sha256"] = meta["source_sha256"]
            entry["converter_version"] = meta.get("converter_version") or "gal->png@1 (tools/export_assets.py)"
            anim = meta.get("animation") or {}
            if anim.get("strip") and anim.get("frames", 1) > 1 and Path(anim["strip"]).exists():
                # 多帧小图：路径指向横向帧条，页面按 frames 切帧播放（帧间隔取对象的 PR_DELAY）
                final = Path(anim["strip"])
                entry["frames"] = anim["frames"]
                entry["frame_w"] = anim.get("frame_w")
                entry["frame_h"] = anim.get("frame_h")
                entry["delays"] = anim.get("delays")
            else:   # sizes-frames-v1：大图多帧（--frame-files）：第 0 帧是主 PNG，其余帧各一个文件
                files = []
                for f in anim.get("frame_files") or []:
                    q = Path(f) if Path(f).exists() else ASSETS / f
                    if q.exists():
                        files.append(q.as_posix())
                if files:
                    entry["frame_files"] = files
                    entry["delays"] = anim.get("delays")
                    entry["frame_w"] = anim.get("frame_w")
                    entry["frame_h"] = anim.get("frame_h")
        entry["path"] = final.as_posix()
        entry["bytes"] = final.stat().st_size
        entry["sha256"] = sha256_file(final)
        if entry.get("type") == "image":   # sizes-frames-v1：页面把它当作“图片尺寸表”（单帧宽高）
            if entry.get("frame_w") and entry.get("frame_h"):
                entry["width"], entry["height"] = entry["frame_w"], entry["frame_h"]
            else:
                sz = png_size(final)
                if sz:
                    entry["width"], entry["height"] = sz
        extra = sorted(set(aliases) - variants(key))
        if extra:
            entry["extra_aliases"] = extra
        resources[key] = entry
        for v in variants(key) | set(aliases):
            if v in owner and owner[v] != key:
                collisions.append((v, owner[v], key))
            owner[v] = key

    if collisions:
        for c in collisions[:10]:
            print("  别名冲突:", c)
        sys.exit(f"{len(collisions)} 个别名冲突，未写入")

    for lp in sorted(ASSETS.rglob("*.lcm.json")):   # lcm-in-manifest-v1
        lkey = lp.as_posix()[len("assets/"):-len(".json")]   # 例：グラフィック/…/奥まで移動ムービー.lcm
        if lkey not in resources:
            resources[lkey] = {"status": "ok", "type": "cinema", "path": lp.as_posix(),
                               "bytes": lp.stat().st_size, "sha256": sha256_file(lp)}
    print("cinema (.lcm.json) 资源:", sum(1 for r in resources.values() if r.get("type") == "cinema"), "个")

    kinds = {}
    for r in resources.values():
        k = kinds.setdefault(r["type"], {"count": 0, "bytes": 0})
        k["count"] += 1
        k["bytes"] += r["bytes"]
    m = {"version": 2, "generated_by": "tools/build_manifest.py", "audio_encoder": enc_name,
         "totals": kinds, "resources": resources}
    OUT.write_text(json.dumps(m, ensure_ascii=False, separators=(",", ":")), encoding="utf-8")
    print(f"v1 索引 {V1.stat().st_size} 字节 -> v2 索引 {OUT.stat().st_size} 字节")
    print(f"资源 {len(resources)} 个; 音频 {a_before} -> {a_after} 字节; totals={kinds}")


if __name__ == "__main__":
    main()

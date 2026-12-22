#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-or-later
"""LiveMaker GAL / GaleX decoder (standalone: stdlib + Pillow, no lxml, no pylivemaker).

File layout (verified on GaleX200 samples, 外MAP*.gal / グロス8000 / スカロトール / レベルアップ):
  "GaleX200" + i32 xml_size + zlib(XML, cp932) + for every frame, for every layer:
      [i32 size][layer data] [i32 size][alpha data]      <- the alpha chunk is ALWAYS present (size 0 = none)
  The chunk walk must end exactly at EOF; that is how the layout is validated.

CompType (XML) : 0 = zlib, 1 = raw (no zlib), 2 = JPEG (24 bpp RGB).
Block table (BlockWidth/Height > 0): per block (i32 frame_ref, i32 layer_ref), then the block data.
  frame_ref == -1 : raw rows follow;  -2 : copy block `layer_ref` of the same layer;
  >= 0            : copy the same block position from frame `frame_ref`, layer `layer_ref` (earlier frames only).
Palette: <RGB> hex text, BGR triples (Windows system palette order confirmed by entries 1..7).

Why pylivemaker could not do this (the reason this file exists):
  - it only decodes frame 0 / layer 0 (the others were never walked: no alpha-chunk skip -> wrong offsets, zlib -5);
  - each frame was decoded with a fresh decoder, so cross-frame block refs hit KeyError 'data';
  - the "copy from another frame" branch never advanced dst per row (only the first row was copied);
  - CompType 1 (raw) was not in its table.

Untested (no sample in the corpus yet): legacy "Gale1xx" (> 102) files, 4 bpp, 16 bpp, 32 bpp, COLORREF TransColor on
24 bpp, Randomized (encrypted) files.  They are implemented from pylivemaker's layout and raise GalError if inconsistent.

CLI:  python3 tools/galx.py FILE.gal [--out DIR] [--layers] [--info]
"""
import html
import io
import re
import struct
import sys
import zlib
from pathlib import Path

from PIL import Image, ImageChops

COMP_ZIP, COMP_RAW, COMP_JPEG = 0, 1, 2
_RAWMODE = {4: ("P", "P;4"), 8: ("P", "P"), 16: ("RGB", "BGR;15"), 24: ("RGB", "BGR"), 32: ("RGBA", "BGRA")}


class GalError(Exception):
    pass


class Layer:
    __slots__ = ("name", "left", "top", "visible", "trans_color", "alpha", "alpha_on", "lock",
                 "width", "height", "bpp", "data", "alpha_data", "img", "jpeg")

    def __init__(self):
        self.name = ""
        self.left = self.top = 0
        self.visible = 1
        self.trans_color = -1
        self.alpha = 255
        self.alpha_on = 0
        self.lock = 0
        self.width = self.height = self.bpp = 0
        self.data = None        # raw pixel buffer (kept for block refs of later frames)
        self.alpha_data = None  # raw 8-bit alpha buffer (stride (w+3)&~3)
        self.img = None         # RGBA PIL image of this layer alone (trans colour + alpha applied)
        self.jpeg = False


class Frame:
    def __init__(self):
        self.name = ""
        self.delay = 0
        self.width = self.height = self.bpp = 0
        self.palette = None     # flat [r,g,b,...] for <=8 bpp
        self.rects = None       # 旧版 Gale105/106 帧尾部的两组矩形 [[(l,t,r,b)..],[..]]，含义未知
        self.layers = []


class Gal:
    def __init__(self):
        self.fmt = ""
        self.version = ""
        self.width = self.height = self.bpp = 0
        self.comp = 0
        self.block_w = self.block_h = 0
        self.randomized = 0
        self.bg_color = 0xFFFFFF
        self.frames = []
        self._cache = {}

    @property
    def n_frames(self):
        return len(self.frames)

    def compose(self, frame=0, visible=None, background=None):
        """RGBA image of one frame: visible layers bottom->top at (Left,Top).
        visible: optional {layer_index: bool} override. background: None (transparent) or (r,g,b).
        默认参数的结果按帧缓存（导出时同一帧会被取多次）；返回的是缓存对象，调用方不要原地修改。"""
        key = (frame, background) if not visible else None
        if key is not None and key in self._cache:
            return self._cache[key]
        fr = self.frames[frame]
        canvas = Image.new("RGBA", (self.width, self.height), (background + (255,)) if background else (0, 0, 0, 0))
        for i, ly in enumerate(fr.layers):
            on = ly.visible if not visible or i not in visible else visible[i]
            if not on or ly.img is None:
                continue
            if ly.img.size == canvas.size and ly.left == 0 and ly.top == 0:
                canvas = Image.alpha_composite(canvas, ly.img)           # 快路径：整幅图层，不需要临时画布
            else:
                tmp = Image.new("RGBA", canvas.size, (0, 0, 0, 0))
                tmp.paste(ly.img, (ly.left, ly.top))
                canvas = Image.alpha_composite(canvas, tmp)
        if key is not None:
            self._cache[key] = canvas
        return canvas

    def strip(self, background=None):
        """All frames side by side (frame i at x = i*width)."""
        sheet = Image.new("RGBA", (self.width * self.n_frames, self.height), (0, 0, 0, 0))
        for i in range(self.n_frames):
            sheet.paste(self.compose(i, background=background), (i * self.width, 0))
        return sheet


# ---------------------------------------------------------------- XML (tolerant: LiveMaker writes duplicate attrs)

class _Node:
    def __init__(self, tag, attrs):
        self.tag, self.attrs, self.kids, self.text = tag, attrs, [], ""

    def get(self, k, d=None):
        return self.attrs.get(k, d)

    def geti(self, k, d=0):
        try:
            return int(self.attrs.get(k, d))
        except (TypeError, ValueError):
            return d


_TAG = re.compile(r"<(/?)([A-Za-z_][\w.\-]*)([^<>]*?)(/?)>")
_ATTR = re.compile(r"([A-Za-z_][\w.\-]*)\s*=\s*\"([^\"]*)\"")


def _parse_xml(text):
    root, stack, pos = None, [], 0
    for m in _TAG.finditer(text):
        if stack:
            stack[-1].text += text[pos:m.start()]
        pos = m.end()
        closing, tag, attrs, selfclose = m.groups()
        if closing:
            if stack:
                stack.pop()
            continue
        a = {}
        for k, v in _ATTR.findall(attrs):
            a.setdefault(k, html.unescape(v))      # first wins (duplicate "Count" attributes exist)
        n = _Node(tag, a)
        if stack:
            stack[-1].kids.append(n)
        elif root is None:
            root = n
        if not selfclose:
            stack.append(n)
    if root is None:
        raise GalError("GaleX XML has no root element")
    return root


# ---------------------------------------------------------------- chunk walk / pixel decode

def _i32(d, p):
    if p + 4 > len(d):
        raise GalError("truncated file")
    return struct.unpack_from("<i", d, p)[0]


def _walk_chunks(d, off, layer_counts, mode):
    """-> list of (layer_pos, layer_size, alpha_pos, alpha_size) per layer, or None if the walk does not end at EOF."""
    out, p = [], off
    for count, alpha_flags in layer_counts:
        for k in range(count):
            try:
                ls = _i32(d, p)
            except GalError:
                return None
            if ls < 0 or p + 4 + ls > len(d):
                return None
            lp = p + 4
            p = lp + ls
            as_, ap = 0, p + 4
            if mode == "always" or alpha_flags[k]:
                try:
                    as_ = _i32(d, p)
                except GalError:
                    return None
                if as_ < 0 or p + 4 + as_ > len(d):
                    return None
                p = ap + as_
            out.append((lp, ls, ap, as_))
    return out if p == len(d) else None


def _stride(w, bpp):
    s = (w * bpp + 7) // 8
    return (s + 3) & ~3 if bpp >= 8 else s


def _unpack(buf, w, h, bpp, stride, bw, bh, ref_lookup, what):
    if bw <= 0 or bh <= 0:
        if len(buf) < stride * h:
            raise GalError(f"not enough image data ({what}: {len(buf)} < {stride * h})")
        return bytes(buf[:stride * h])
    nx, ny = (w + bw - 1) // bw, (h + bh - 1) // bh
    n = nx * ny
    if len(buf) < 8 * n:
        raise GalError(f"block table truncated ({what})")
    tab = struct.unpack_from("<%di" % (2 * n), buf, 0)
    p, i = 8 * n, 0
    out = bytearray(stride * h)
    for y in range(0, h, bh):
        rh = min(bh, h - y)
        for x in range(0, w, bw):
            fr, lr = tab[2 * i], tab[2 * i + 1]
            i += 1
            cs = (min(bw, w - x) * bpp + 7) // 8
            dst = y * stride + (x * bpp + 7) // 8
            if fr == -1:
                for j in range(rh):
                    if p + cs > len(buf):
                        raise GalError(f"block data truncated ({what})")
                    out[dst + j * stride:dst + j * stride + cs] = buf[p:p + cs]
                    p += cs
            elif fr == -2:
                src = bh * (lr // nx) * stride + (bw * (lr % nx) * bpp + 7) // 8
                for j in range(rh):
                    out[dst + j * stride:dst + j * stride + cs] = out[src + j * stride:src + j * stride + cs]
            else:
                ref = ref_lookup(fr, lr)
                for j in range(rh):
                    o = dst + j * stride
                    out[o:o + cs] = ref[o:o + cs]
    return bytes(out)


def _inflate(chunk, comp, what):
    if comp == COMP_RAW:
        return chunk
    try:
        return zlib.decompress(chunk)
    except zlib.error as e:
        raise GalError(f"zlib failed ({what}): {e}")


def _layer_to_rgba(ly, frame, gal):
    w, h, bpp = ly.width, ly.height, ly.bpp
    if ly.jpeg:
        return ly.img
    mode, raw = _RAWMODE[bpp]
    stride = _stride(w, bpp)
    im = Image.frombytes(mode, (w, h), ly.data, "raw", raw, stride, 1)
    if mode == "P":
        pal = list(frame.palette or [])
        pal += [0] * (768 - len(pal))
        im.putpalette(pal[:768])
    rgba = im.convert("RGBA")
    if bpp <= 8 and ly.trans_color >= 0:
        # colour-key on palette index
        planes = Image.frombytes("L", (w, h), im.tobytes())          # palette indices as 8-bit
        rgba.putalpha(planes.point([0 if v == ly.trans_color else 255 for v in range(256)]))
    elif bpp in (16, 24) and ly.trans_color >= 0:
        t = ly.trans_color
        key = (t & 0xFF, (t >> 8) & 0xFF, (t >> 16) & 0xFF)     # COLORREF 0x00BBGGRR (unverified)
        px = rgba.load()
        for yy in range(h):
            for xx in range(w):
                if px[xx, yy][:3] == key:
                    px[xx, yy] = (0, 0, 0, 0)
    if ly.alpha_data is not None:
        a = Image.frombytes("L", (w, h), ly.alpha_data, "raw", "L", (w + 3) & ~3, 1)
        rgba.putalpha(ImageChops.multiply(rgba.getchannel("A"), a))
    if ly.alpha < 255:
        a = rgba.getchannel("A").point(lambda v, o=ly.alpha: v * o // 255)
        rgba.putalpha(a)
    return rgba


# ---------------------------------------------------------------- GaleX200

def _parse_galex(d):
    if d[4:5] != b"X" or d[5:8] != b"200":
        raise GalError(f"unsupported GaleX version {d[4:8]!r}")
    xml_size = _i32(d, 8)
    try:
        xml = zlib.decompress(d[12:12 + xml_size]).decode("cp932", "replace")
    except zlib.error as e:
        raise GalError(f"GaleX XML zlib failed: {e}")
    root = _parse_xml(xml)
    g = Gal()
    g.fmt, g.version = "galex", "X200"
    g.width, g.height, g.bpp = root.geti("Width"), root.geti("Height"), root.geti("Bpp")
    g.comp = root.geti("CompType")
    g.block_w, g.block_h = root.geti("BlockWidth"), root.geti("BlockHeight")
    g.randomized = root.geti("Randomized")
    g.bg_color = root.geti("BGColor", 0xFFFFFF)
    if g.randomized:
        raise GalError("LiveMaker Pro encrypted (Randomized=1) images are not supported")
    if g.comp not in (COMP_ZIP, COMP_RAW, COMP_JPEG):
        raise GalError(f"unknown CompType {g.comp}")
    metas, layer_counts = [], []
    for fn in root.kids:
        fr = Frame()
        fr.name, fr.delay = fn.get("Name", ""), fn.geti("Delay")
        for ls in fn.kids:
            fr.width, fr.height = ls.geti("Width", g.width), ls.geti("Height", g.height)
            fr.bpp = ls.geti("Bpp", ls.geti("bpp", g.bpp))
            if fr.bpp not in _RAWMODE:
                raise GalError(f"unsupported bpp {fr.bpp}")
            for rgb in ls.kids:
                if rgb.tag == "RGB":
                    hx = re.sub(r"\s+", "", rgb.text)
                    b = bytes.fromhex(hx[:len(hx) // 2 * 2])
                    fr.palette = [c for i in range(0, len(b) - 2, 3) for c in (b[i + 2], b[i + 1], b[i])]   # BGR -> RGB
            for ln in ls.kids:
                if ln.tag != "Layer":
                    continue
                ly = Layer()
                ly.name, ly.left, ly.top = ln.get("Name", ""), ln.geti("Left"), ln.geti("Top")
                ly.visible, ly.trans_color = ln.geti("Visible", 1), ln.geti("TransColor", -1)
                ly.alpha, ly.alpha_on, ly.lock = ln.geti("Alpha", 255), ln.geti("AlphaOn"), ln.geti("Lock")
                ly.width, ly.height, ly.bpp = fr.width, fr.height, fr.bpp
                fr.layers.append(ly)
        g.frames.append(fr)
        layer_counts.append((len(fr.layers), [ly.alpha_on for ly in fr.layers]))
    declared = root.geti("Count", len(g.frames))
    if declared != len(g.frames):
        print(f"[galx] note: Count={declared} but {len(g.frames)} <Frame> elements", file=sys.stderr)
    return g, 12 + xml_size, layer_counts


def _decode_layers(g, d, walk):
    if walk is None:
        raise GalError("chunk walk does not end at EOF (layout mismatch)")
    k = 0
    for fi, fr in enumerate(g.frames):
        for li, ly in enumerate(fr.layers):
            lp, ls, ap, as_ = walk[k]
            k += 1
            what = f"frame {fi} layer {li} '{ly.name}'"
            chunk = d[lp:lp + ls]
            stride = _stride(ly.width, ly.bpp)

            def ref_data(f, l, alpha=False):
                if not (0 <= f < fi or (f == fi and l < li)) or l >= len(g.frames[f].layers):
                    raise GalError(f"bad block ref ({f},{l}) from {what}")
                v = g.frames[f].layers[l].alpha_data if alpha else g.frames[f].layers[l].data
                if v is None:
                    raise GalError(f"block ref ({f},{l}) from {what} has no {'alpha' if alpha else 'pixel'} data")
                return v

            if g.comp == COMP_JPEG:
                if g.block_w > 0:
                    raise GalError("JPEG with block table is unsupported")
                try:
                    im = Image.open(io.BytesIO(chunk))
                    im.load()
                except Exception as e:
                    raise GalError(f"JPEG decode failed ({what}): {e}")
                ly.img, ly.jpeg = im.convert("RGBA"), True
            else:
                ly.data = _unpack(_inflate(chunk, g.comp, what), ly.width, ly.height, ly.bpp, stride,
                                  g.block_w, g.block_h, ref_data, what)
            if as_ > 0:
                abuf = d[ap:ap + as_]
                if g.comp != COMP_RAW:
                    try:
                        abuf = zlib.decompress(abuf)
                    except zlib.error:
                        pass        # stored raw
                ly.alpha_data = _unpack(abuf, ly.width, ly.height, 8, (ly.width + 3) & ~3, g.block_w, g.block_h,
                                        lambda f, l: ref_data(f, l, True), what + " alpha")
            ly.img = _layer_to_rgba(ly, fr, g)
            if ly.jpeg and ly.alpha_data is not None:
                a = Image.frombytes("L", (ly.width, ly.height), ly.alpha_data, "raw", "L", (ly.width + 3) & ~3, 1)
                ly.img.putalpha(a)


# ---------------------------------------------------------------- legacy Gale1xx (105/106 verified on real files)

def _parse_gale_legacy(d, trailer):
    """单遍解析：返回 (Gal, walk)。trailer=True 时每帧图层之后有 [n][n×16][m][m×16] 尾部
    （105/106 实测：menu_bg n=1 矩形=(0,0,32,32)；メッセージ続き n=0）。解析不以 EOF 结束则抛 GalError。"""
    try:
        ver = int(d[4:7])
    except ValueError:
        raise GalError(f"unsupported GAL version {d[:8]!r}")
    if ver <= 102:
        raise GalError(f"Gale{ver}: fixed-header variant unsupported (no sample in the corpus)")
    hs = _i32(d, 7)
    if not 0x24 <= hs <= 4096:
        raise GalError("bad Gale header size")
    h = d[11:11 + hs]
    g = Gal()
    g.fmt, g.version = "gale", str(ver)
    g.width, g.height, g.bpp = struct.unpack_from("<iii", h, 4)
    nframes = struct.unpack_from("<i", h, 0x10)[0]
    g.randomized, g.comp = h[0x15], h[0x16]
    g.bg_color = struct.unpack_from("<i", h, 0x18)[0]
    g.block_w, g.block_h = struct.unpack_from("<ii", h, 0x1C)
    if g.randomized:
        raise GalError("LiveMaker Pro encrypted images are not supported")
    if g.comp not in (COMP_ZIP, COMP_RAW, COMP_JPEG):
        raise GalError(f"unknown CompType {g.comp}")
    p, walk = 11 + hs, []
    for _ in range(nframes):
        fr = Frame()
        nl = _i32(d, p)
        if not 0 <= nl < 256:
            raise GalError("invalid Gale frame (name length)")
        fr.name = d[p + 4:p + 4 + nl].decode("cp932", "replace")
        mask = _i32(d, p + 4 + nl)      # 帧头 colorkey (COLORREF 0x00BBGGRR, -1 = 无)；メッセージ続き 实测 0x00FF00 = 绿底
        p += 4 + nl + 4 + 9
        lc = _i32(d, p)
        fr.width, fr.height, fr.bpp = struct.unpack_from("<iii", d, p + 4)
        p += 16
        if not 1 <= lc <= 256 or fr.bpp not in _RAWMODE:
            raise GalError("invalid Gale frame")
        if fr.bpp <= 8:
            n = 1 << fr.bpp
            pal = d[p:p + n * 4]
            p += n * 4
            fr.palette = [c for i in range(0, len(pal) - 3, 4) for c in (pal[i + 2], pal[i + 1], pal[i])]
        for _l in range(lc):
            ly = Layer()
            ly.left, ly.top = struct.unpack_from("<ii", d, p)
            ly.visible = d[p + 8]
            ly.trans_color, ly.alpha = struct.unpack_from("<ii", d, p + 9)
            ly.alpha_on = d[p + 17]
            nl = _i32(d, p + 18)
            if not 0 <= nl < 256:
                raise GalError("invalid Gale layer (name length)")
            ly.name = d[p + 22:p + 22 + nl].decode("cp932", "replace")
            p += 22 + nl
            if ver >= 107:
                ly.lock = d[p]
                p += 1
            ly.width, ly.height, ly.bpp = fr.width, fr.height, fr.bpp
            ly.trans_color = mask if mask >= 0 else -1      # 层自带的 trans 字段实测为 0xFFFFFF（会误抠白色），不用
            ls = _i32(d, p)
            lp = p + 4
            p = lp + ls
            as_ = _i32(d, p)
            ap = p + 4
            p = ap + as_
            if ls < 0 or as_ < 0 or p > len(d):
                raise GalError("Gale chunk out of range")
            walk.append((lp, ls, ap, as_))
            fr.layers.append(ly)
        if trailer:
            # 帧尾部 = [n][n×(l,t,r,b)][m][m×(l,t,r,b)]，两组矩形（用途未知，像按钮/区域；11 个标题按钮 + 4 个旧样本核对过）
            rects = []
            for _grp in range(2):
                n = _i32(d, p)
                if not 0 <= n < 4096 or p + 4 + 16 * n > len(d):
                    raise GalError("bad Gale frame trailer")
                rects.append([struct.unpack_from("<4i", d, p + 4 + 16 * i) for i in range(n)])
                p += 4 + 16 * n
            fr.rects = rects
        g.frames.append(fr)
    if p != len(d):
        raise GalError(f"Gale walk ends at {p}, file is {len(d)}")
    return g, walk


# ---------------------------------------------------------------- public API

def decode(data):
    if data[:4] != b"Gale":
        raise GalError("not a GAL file (no 'Gale' signature)")
    if data[4:5] == b"X":
        g, off, counts = _parse_galex(data)
        _decode_layers(g, data, _walk_chunks(data, off, counts, "always") or _walk_chunks(data, off, counts, "alpha_on"))
        return g
    err = None
    for trailer in (True, False):
        try:
            g, walk = _parse_gale_legacy(data, trailer)
        except (GalError, struct.error) as e:
            err = err or e
            continue
        _decode_layers(g, data, walk)
        return g
    raise GalError(f"legacy Gale layout mismatch: {err}")


def decode_file(path):
    return decode(Path(path).read_bytes())


def info(g):
    lines = [f"{g.fmt} {g.version} {g.width}x{g.height} bpp={g.bpp} frames={g.n_frames} comp={g.comp} "
             f"block={g.block_w}x{g.block_h}"]
    for i, fr in enumerate(g.frames):
        lines.append(f"  frame {i} '{fr.name}' delay={fr.delay} layers={len(fr.layers)}")
        for j, ly in enumerate(fr.layers):
            lines.append(f"    layer {j} '{ly.name}' vis={ly.visible} at=({ly.left},{ly.top}) {ly.width}x{ly.height} "
                         f"trans={ly.trans_color} opacity={ly.alpha} alpha={'yes' if ly.alpha_data else 'no'}")
    return "\n".join(lines)


def main(argv):
    if len(argv) < 2:
        print(__doc__)
        return 2
    src = Path(argv[1])
    out = Path(argv[argv.index("--out") + 1]) if "--out" in argv else Path(".")
    g = decode_file(src)
    if "--info" in argv:
        print(info(g))
    out.mkdir(parents=True, exist_ok=True)
    stem = src.stem
    g.compose(0).save(out / f"{stem}.png")
    if g.n_frames > 1:
        g.strip().save(out / f"{stem}.frames.png")
    if "--layers" in argv:
        for i, fr in enumerate(g.frames):
            for j, ly in enumerate(fr.layers):
                ly.img.save(out / f"{stem}.f{i}.l{j}.png")
    print(f"{src.name}: {g.n_frames} frame(s), {sum(len(f.layers) for f in g.frames)} layer(s) -> {out}")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
